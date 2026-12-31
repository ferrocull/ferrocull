//! Owns the media item store and every index derived from it: the source of
//! truth for the loaded photos and the derived structures the grid,
//! navigation, and burst grouping depend on.
//!
//! Every mutation keeps all derived indices consistent and bumps the
//! render-cache version internally, so no caller can forget to update one map
//! or invalidate the grid cache.
//!
//! Data-oriented design (see `docs/data-oriented-design.md`): columnar
//! `items`, integer indices into it, and free-standing transforms over slices
//! (no per-item entity objects, no `Rc`/`RefCell`).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Bound::{Excluded, Unbounded},
    path::{Path, PathBuf},
};

use ferrocull_core::{
    ColorLabel,
    media::{
        CaptureTime, DateSelection, FilterMode, Item, SortKey, SortOrder, burst_runs,
        matches_date_filter,
    },
};
use jiff::Timestamp;

use crate::sharpness::{Check, SharpnessIndex};

/// Whether the item at `path` belongs to one of `sources`.
pub(crate) fn is_in_sources(path: &Path, sources: &BTreeSet<PathBuf>) -> bool {
    sources.iter().any(|source| path.starts_with(source))
}

/// The user-chosen filter/sort/grouping configuration that defines what the
/// view shows, borrowed from the owning application state.
///
/// `ascending` is intentionally absent — the view is stored in ascending
/// sort-key order and direction is applied at read time, so it never affects
/// the derived indices. Per-burst expansion is likewise absent, since only
/// `MediaView`'s burst re-keying logic can keep it consistent; only the durable
/// default (`expand_bursts`) travels here.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent view-filter axes, mirroring the durable ViewPrefs"
)]
pub(crate) struct ViewParams<'a> {
    pub(crate) sort_order: SortOrder,
    pub(crate) filter_mode: FilterMode,
    /// Independent "not-yet-ingested only" axis. ANDs with `filter_mode`.
    pub(crate) new_only: bool,
    /// Only the photos that the sharpness check found blurred.
    pub(crate) blurred_only: bool,
    pub(crate) hide_rejected: bool,
    pub(crate) group_raw_jpeg: bool,
    pub(crate) group_bursts: bool,
    /// Whether a burst shows its members unless the photographer says otherwise.
    pub(crate) expand_bursts: bool,
    pub(crate) selected_sources: &'a BTreeSet<PathBuf>,
    pub(crate) selected_dates: Option<DateSelection>,
    pub(crate) selected_ratings: &'a BTreeSet<i8>,
    pub(crate) selected_color_labels: &'a BTreeSet<Option<ColorLabel>>,
}

/// How much of what a grid cell stands for is tagged.
///
/// A cell that hides other frames — a collapsed burst representative, a RAW
/// standing in for its JPEG sibling — reports its whole group, so collapsing a
/// group can never make the working set look smaller than it is. A frame
/// judged on its own is only ever [`Self::Untagged`] or [`Self::Tagged`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagState {
    Untagged,
    /// Some but not all of the hidden group is tagged.
    Partial,
    Tagged,
}

impl TagState {
    /// The state of a single frame on its own, for views (preview, compare)
    /// that show one frame and have no hidden group to under-report.
    #[must_use]
    pub(crate) const fn of_frame(is_tagged: bool) -> Self {
        if is_tagged {
            Self::Tagged
        } else {
            Self::Untagged
        }
    }
}

/// How many of the photos a grid cell stands for are blurred. Like [`TagState`], a
/// collapsed burst speaks for all of its members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlurState {
    /// None that the check knows of.
    Clear,
    /// This many of a collapsed burst, but not all.
    Some(usize),
    All,
}

/// What a frame's burst membership means for the view showing it: how many
/// frames a collapsed representative fronts, or where an expanded member sits
/// in the run. A frame outside any burst has no status at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BurstStatus {
    /// The burst is folded; this frame is its representative and stands for
    /// `count` frames in total.
    Collapsed { key: Timestamp, count: usize },
    /// The burst is open; this frame is the `position`-th of `count` in display
    /// order (1-based).
    Expanded {
        key: Timestamp,
        position: usize,
        count: usize,
    },
}

impl BurstStatus {
    /// The burst to toggle when the photographer acts on this frame.
    #[must_use]
    pub(crate) const fn key(self) -> Timestamp {
        match self {
            Self::Collapsed { key, .. } | Self::Expanded { key, .. } => key,
        }
    }
}

#[derive(Default)]
pub(crate) struct MediaView {
    /// Append-only columnar store. Indices into this are stable for the session.
    items: Vec<Item>,
    /// Path → index into `items`. Every path in `items` has exactly one entry.
    item_index: HashMap<PathBuf, usize>,
    /// Visible items in ascending sort-key order (the display sequence).
    sorted_view: BTreeMap<SortKey, usize>,
    /// Reverse of `sorted_view` for O(1) key lookup / visibility test.
    /// Invariant: `sort_key_by_idx.contains_key(i)` iff `sorted_view` contains `i`.
    sort_key_by_idx: HashMap<usize, SortKey>,
    /// All passing (filter-visible, pre burst-collapse) items in capture-time
    /// order, for incremental burst maintenance. Key is `(capture_time, idx)`
    /// so equal timestamps break by index — matching the stable order a full
    /// rebuild would produce.
    burst_order: BTreeSet<(CaptureTime, usize)>,
    /// Burst key (first member's second) → members, in capture-time order.
    /// The burst count is `members.len()`, never duplicated per member.
    burst_map: HashMap<Timestamp, Vec<usize>>,
    /// Item index → its burst key, for every burst member.
    burst_of: HashMap<usize, Timestamp>,
    /// Whether bursts expand by default, mirrored from
    /// [`ViewParams::expand_bursts`].
    expand_bursts: bool,
    /// Bursts the photographer has folded or unfolded *against*
    /// [`Self::expand_bursts`], keyed by burst key: a burst is expanded when
    /// exactly one of the two holds, so `B` folds an open burst and opens a
    /// folded one at either setting. Owned here so burst re-keying can migrate
    /// expansion atomically.
    burst_exceptions: BTreeSet<Timestamp>,
    /// JPEG-side path of every known RAW+JPEG pair → the index of the RAW that
    /// hides it (its group representative). Rebuilt from scratch on
    /// [`Self::rebuild`].
    hidden_jpeg_paths: HashMap<PathBuf, usize>,
    /// Live count of items with a star rating (`rating >= 1`), maintained at
    /// every insertion and rating mutation so the status-bar tally never scans
    /// the store. Counts all loaded items, visible or not.
    rated_count: usize,
    /// Live count of rejected items (`rating == -1`), maintained alongside
    /// [`Self::rated_count`].
    rejected_count: usize,
    /// What the sharpness check found, for every item.
    checks: SharpnessIndex,
    /// Monotonic counter for grid render-cache invalidation.
    version: u64,
}

/// Whether a rating counts as rated (`>= 1`) and/or rejected (`== -1`).
const fn rating_class(rating: i8) -> (bool, bool) {
    (rating >= 1, rating == -1)
}

impl MediaView {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }

    #[must_use]
    pub(crate) fn item(&self, idx: usize) -> &Item {
        &self.items[idx]
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Number of loaded items with a star rating (`rating >= 1`).
    #[must_use]
    pub(crate) fn rated_count(&self) -> usize {
        self.rated_count
    }

    /// Number of loaded items that are rejected (`rating == -1`).
    #[must_use]
    pub(crate) fn rejected_count(&self) -> usize {
        self.rejected_count
    }

    #[must_use]
    pub(crate) fn index_of(&self, path: &Path) -> Option<usize> {
        self.item_index.get(path).copied()
    }

    #[must_use]
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    #[must_use]
    pub(crate) fn sorted_view(&self) -> &BTreeMap<SortKey, usize> {
        &self.sorted_view
    }

    #[must_use]
    pub(crate) fn burst_of(&self) -> &HashMap<usize, Timestamp> {
        &self.burst_of
    }

    #[must_use]
    pub(crate) fn burst_map(&self) -> &HashMap<Timestamp, Vec<usize>> {
        &self.burst_map
    }

    /// Number of currently visible (post-filter, post burst-collapse) items.
    #[must_use]
    pub(crate) fn visible_len(&self) -> usize {
        self.sorted_view.len()
    }

    #[must_use]
    pub(crate) fn is_view_empty(&self) -> bool {
        self.sorted_view.is_empty()
    }

    /// Whether `idx` is part of the current visible sequence.
    #[must_use]
    pub(crate) fn is_visible(&self, idx: usize) -> bool {
        self.sort_key_by_idx.contains_key(&idx)
    }

    /// If `idx` is in a *collapsed* burst, the full member set to fan an action
    /// (rating, tagging) out over; otherwise `None`.
    #[must_use]
    pub(crate) fn collapsed_burst_members(
        &self,
        idx: usize,
        group_bursts: bool,
    ) -> Option<&[usize]> {
        if !group_bursts {
            return None;
        }
        let key = *self.burst_of.get(&idx)?;
        if self.is_burst_expanded(key) {
            return None;
        }
        Some(&self.burst_map[&key])
    }

    /// How `idx`'s burst membership should read to the photographer, or `None`
    /// when `idx` belongs to no burst (including when burst grouping is off,
    /// which leaves the burst indices empty).
    #[must_use]
    pub(crate) fn burst_status(
        &self,
        idx: usize,
        ascending: bool,
        sort_order: SortOrder,
    ) -> Option<BurstStatus> {
        let key = *self.burst_of.get(&idx)?;
        let members = &self.burst_map[&key];
        let count = members.len();
        if !self.is_burst_expanded(key) {
            return Some(BurstStatus::Collapsed { key, count });
        }

        // Rank by display key rather than by capture-time member order: the
        // position must count the way next/previous walks, which a descending
        // direction or a non-time sort order reverses or reorders.
        let own = self.display_key(idx, sort_order);
        let preceding = members
            .iter()
            .filter(|&&member| {
                let member_key = self.display_key(member, sort_order);
                if ascending {
                    member_key < own
                } else {
                    member_key > own
                }
            })
            .count();
        Some(BurstStatus::Expanded {
            key,
            position: preceding + 1,
            count,
        })
    }

    /// Where a cursor sitting on `idx` must move now that burst `key` has
    /// folded: onto the burst's [representative](Self::burst_status), the face
    /// of the folded burst.
    ///
    /// `None` means the cursor stays put. A frame can be off screen for reasons
    /// this fold knows nothing about (filtered out, or hidden by another burst),
    /// and only the fold that hid it may move the cursor.
    #[must_use]
    pub(crate) fn burst_repair_target(&self, idx: usize, key: Timestamp) -> Option<usize> {
        if self.is_visible(idx) || self.burst_of.get(&idx) != Some(&key) {
            return None;
        }
        Some(self.burst_map[&key][0])
    }

    /// Where a cursor sitting on `idx` must move now that some set of bursts has
    /// folded: onto the representative of `idx`'s own burst.
    ///
    /// The bulk counterpart to [`Self::burst_repair_target`], for a fold that
    /// names no single burst, as flipping the expand preference folds every
    /// burst at once. `None` means the cursor stays put: `idx` is on screen, or
    /// it belongs to no burst and so nothing stands in for it.
    #[must_use]
    pub(crate) fn folded_burst_representative(&self, idx: usize) -> Option<usize> {
        if self.is_visible(idx) {
            return None;
        }
        let key = self.burst_of.get(&idx)?;
        Some(self.burst_map[key][0])
    }

    /// The item on screen that shows `idx`: the RAW whose pair hides it, the
    /// [representative](Self::folded_burst_representative) of the collapsed
    /// burst it belongs to, or both in turn when the RAW is itself a folded
    /// member.
    ///
    /// `None` when `idx` is on screen already, and when nothing shows it: a
    /// filter hid it, or hid the RAW that would have stood in.
    #[must_use]
    pub(crate) fn shown_stand_in(&self, idx: usize) -> Option<usize> {
        if self.is_visible(idx) {
            return None;
        }
        let owner = self
            .hidden_jpeg_paths
            .get(&self.items[idx].path)
            .copied()
            .unwrap_or(idx);
        if self.is_visible(owner) {
            return Some(owner);
        }
        self.folded_burst_representative(owner)
    }

    /// The deduplicated logical unit an action fans out over: `idx` plus its
    /// collapsed-burst members (an expanded burst does not fan out) plus each
    /// member's hidden JPEG sibling.
    #[must_use]
    pub(crate) fn group_of(
        &self,
        idx: usize,
        group_bursts: bool,
        group_raw_jpeg: bool,
    ) -> Vec<usize> {
        let members = self
            .collapsed_burst_members(idx, group_bursts)
            .unwrap_or_else(|| std::slice::from_ref(&idx));

        let mut seen = HashSet::with_capacity(members.len());
        let mut group: Vec<usize> = Vec::with_capacity(members.len());
        for &member in members {
            if seen.insert(member) {
                group.push(member);
            }
            if group_raw_jpeg
                && let Some(jpeg) = &self.items[member].jpeg_pair
                && let Some(jpeg_idx) = self.item_index.get(jpeg).copied()
                && seen.insert(jpeg_idx)
            {
                group.push(jpeg_idx);
            }
        }
        group
    }

    /// How many files [`Self::group_of`] returns for `idx`. The date headers ask
    /// for every card on each frame, so a lone card is counted without building
    /// its group.
    #[must_use]
    pub(crate) fn files_behind(
        &self,
        idx: usize,
        group_bursts: bool,
        group_raw_jpeg: bool,
    ) -> usize {
        if self.collapsed_burst_members(idx, group_bursts).is_some() {
            return self.group_of(idx, group_bursts, group_raw_jpeg).len();
        }
        let hides_jpeg = group_raw_jpeg
            && self.items[idx]
                .jpeg_pair
                .as_ref()
                .is_some_and(|jpeg| self.item_index.contains_key(jpeg));
        1 + usize::from(hides_jpeg)
    }

    /// Tag state of the logical unit `idx` stands for, over the same
    /// deduplicated fan-out [`Self::group_of`] tags — so what a cell reports
    /// and what the tag keystroke acts on can never disagree.
    #[must_use]
    pub(crate) fn tag_state(
        &self,
        idx: usize,
        selected: &BTreeSet<usize>,
        group_bursts: bool,
        group_raw_jpeg: bool,
    ) -> TagState {
        let group = self.group_of(idx, group_bursts, group_raw_jpeg);
        let tagged = group.iter().filter(|m| selected.contains(m)).count();
        if tagged == 0 {
            TagState::Untagged
        } else if tagged == group.len() {
            TagState::Tagged
        } else {
            TagState::Partial
        }
    }

    /// The items shown, in display order.
    pub(crate) fn displayed(&self, ascending: bool) -> impl Iterator<Item = usize> {
        let forward = ascending.then(|| self.sorted_view.values());
        let backward = (!ascending).then(|| self.sorted_view.values().rev());
        forward
            .into_iter()
            .flatten()
            .chain(backward.into_iter().flatten())
            .copied()
    }

    /// First item index in display order.
    #[must_use]
    pub(crate) fn first_index(&self, ascending: bool) -> Option<usize> {
        if ascending {
            self.sorted_view.values().next().copied()
        } else {
            self.sorted_view.values().next_back().copied()
        }
    }

    /// Last item index in display order.
    #[must_use]
    pub(crate) fn last_index(&self, ascending: bool) -> Option<usize> {
        if ascending {
            self.sorted_view.values().next_back().copied()
        } else {
            self.sorted_view.values().next().copied()
        }
    }

    /// Where `idx` sits in the display sequence. Falls back to a computed key
    /// for an item that is being viewed but filtered or collapsed out of the
    /// view, so it can still be ordered against the items that are shown.
    #[must_use]
    fn display_key(&self, idx: usize, sort_order: SortOrder) -> SortKey {
        self.sort_key_by_idx
            .get(&idx)
            .cloned()
            .unwrap_or_else(|| SortKey::from_item(&self.items[idx], sort_order))
    }

    /// The photos that the cell of `idx` stands for: those of a collapsed burst, or
    /// itself.
    pub(crate) fn represented(
        &self,
        idx: usize,
        group_bursts: bool,
    ) -> impl Iterator<Item = usize> + Clone {
        let members = self.collapsed_burst_members(idx, group_bursts);
        let alone = members.is_none().then_some(idx);
        members.unwrap_or_default().iter().copied().chain(alone)
    }

    /// Which of the photos that `idx` stands for are blurred.
    #[must_use]
    pub(crate) fn blur_state(&self, idx: usize, group_bursts: bool) -> BlurState {
        let photos = self.represented(idx, group_bursts);
        let total = photos.clone().count();
        match photos
            .filter(|&photo| self.checks.verdict(photo).is_blurred)
            .count()
        {
            0 => BlurState::Clear,
            blurred if blurred == total => BlurState::All,
            blurred => BlurState::Some(blurred),
        }
    }

    /// Adjacent item in display order, or `None` at a boundary. Falls back to a
    /// computed key when `current` is being viewed but filtered out of the view.
    #[must_use]
    pub(crate) fn adjacent_index(
        &self,
        current: usize,
        forward: bool,
        ascending: bool,
        sort_order: SortOrder,
    ) -> Option<usize> {
        let current_key = self.display_key(current, sort_order);

        if forward == ascending {
            self.sorted_view
                .range((Excluded(&current_key), Unbounded))
                .next()
                .map(|(_, &idx)| idx)
        } else {
            self.sorted_view
                .range((Unbounded, Excluded(&current_key)))
                .next_back()
                .map(|(_, &idx)| idx)
        }
    }

    /// Ordinal position (0-based) of `idx` within the display sequence, or
    /// `None` if `idx` is not currently visible (filtered out or collapsed).
    #[must_use]
    pub(crate) fn ordinal_position(&self, idx: usize, ascending: bool) -> Option<usize> {
        let key = self.sort_key_by_idx.get(&idx)?;
        Some(if ascending {
            self.sorted_view.range(..key).count()
        } else {
            self.sorted_view.range((Excluded(key), Unbounded)).count()
        })
    }

    /// Item index at display-order position `ordinal`, or `None` if out of
    /// range. The inverse of [`ordinal_position`](Self::ordinal_position).
    #[must_use]
    pub(crate) fn index_at_ordinal(&self, ordinal: usize, ascending: bool) -> Option<usize> {
        if ascending {
            self.sorted_view.values().nth(ordinal).copied()
        } else {
            self.sorted_view.values().rev().nth(ordinal).copied()
        }
    }

    /// Item indices for the `len` display-order positions starting at `start`.
    /// Used to resolve the grid's scroll-window rows to concrete items.
    #[must_use]
    pub(crate) fn indices_in_ordinal_range(
        &self,
        start: usize,
        len: usize,
        ascending: bool,
    ) -> Vec<usize> {
        self.displayed(ascending).skip(start).take(len).collect()
    }

    /// Item indices between `a` and `b` in display order, inclusive of both
    /// endpoints, returned in display order. Both endpoints must be visible.
    #[must_use]
    pub(crate) fn indices_between(&self, a: usize, b: usize, ascending: bool) -> Vec<usize> {
        let oa = self
            .ordinal_position(a, ascending)
            .expect("range endpoint not visible");
        let ob = self
            .ordinal_position(b, ascending)
            .expect("range endpoint not visible");
        let (start, end) = if oa <= ob { (oa, ob) } else { (ob, oa) };
        self.indices_in_ordinal_range(start, end - start + 1, ascending)
    }

    /// Adjust the rated/rejected tallies for one item's rating change.
    fn apply_rating_delta(&mut self, prev: i8, next: i8) {
        let (was_rated, was_rejected) = rating_class(prev);
        let (now_rated, now_rejected) = rating_class(next);
        match (was_rated, now_rated) {
            (true, false) => self.rated_count -= 1,
            (false, true) => self.rated_count += 1,
            _ => {}
        }
        match (was_rejected, now_rejected) {
            (true, false) => self.rejected_count -= 1,
            (false, true) => self.rejected_count += 1,
            _ => {}
        }
    }

    /// Apply `mutate` to a single item and reconcile the derived view for it in
    /// place — O(log n) plus the affected burst run, never a full rebuild.
    ///
    /// `mutate` must not change `capture_time` (bursts are keyed on it);
    /// rating/color/ingest changes are all it is used for.
    pub(crate) fn mutate_item(
        &mut self,
        idx: usize,
        params: &ViewParams,
        mutate: impl FnOnce(&mut Item),
    ) {
        let capture_time = self.items[idx].capture_time;
        let prev_rating = self.items[idx].rating;

        mutate(&mut self.items[idx]);
        debug_assert_eq!(
            capture_time, self.items[idx].capture_time,
            "mutate_item must not change capture_time"
        );
        self.apply_rating_delta(prev_rating, self.items[idx].rating);
        self.refilter(idx, params);
    }

    /// Bring the view in line with a change of what the filters and the sort order
    /// see of `idx`.
    fn refilter(&mut self, idx: usize, params: &ViewParams) {
        self.version += 1;
        let was_passing = self
            .burst_order
            .contains(&(self.items[idx].capture_time, idx));
        let was_shown = self.is_visible(idx);
        let now_passing = self.passes(idx, params);
        if was_passing == now_passing {
            // Membership and `capture_time` unchanged → bursts untouched; only
            // this item's own sort key can have moved, so reposition it.
            if was_shown {
                self.replace_sort_key(idx, params.sort_order);
            }
        } else if now_passing {
            self.admit(idx, params);
        } else {
            self.retract(idx, params);
        }
    }

    #[must_use]
    pub(crate) fn checks(&self) -> &SharpnessIndex {
        &self.checks
    }

    /// Record how far the sharpness check of `idx` is, and show what follows for it
    /// and its burst.
    ///
    /// Focus is not touched here, as in [`Self::insert`].
    pub(crate) fn record_check(&mut self, idx: usize, check: Check, params: &ViewParams) {
        let changed = self.checks.record(idx, check);
        self.show_verdicts(&changed, params);
    }

    /// Form the bursts that the sharpness check compares, after items were added.
    ///
    /// They are not those of the grid, which hold only what passes the filters.
    pub(crate) fn regroup_for_sharpness(&mut self, params: &ViewParams) {
        let changed = self
            .checks
            .regroup(&self.items, |path| self.item_index.get(path).copied());
        self.show_verdicts(&changed, params);
    }

    fn show_verdicts(&mut self, changed: &[usize], params: &ViewParams) {
        // Only this filter depends on verdicts. Refiltering for nothing would rebuild
        // the date tree and the grid rows, which `version` stands for.
        if !params.blurred_only {
            return;
        }
        for &idx in changed {
            self.refilter(idx, params);
            let jpeg = self.items[idx].jpeg_pair.as_ref();
            if let Some(jpeg) = jpeg.and_then(|path| self.index_of(path)) {
                self.refilter(jpeg, params);
            }
        }
    }

    /// Insert a freshly-scanned item, keeping every derived index correct
    /// (including bursts and burst expansion) incrementally. Returns the index
    /// the item now lives at.
    ///
    /// The caller guarantees the path is fresh. Focus is not touched here: the
    /// caller reconciles it against the new visible set, with
    /// [`Self::shown_stand_in`] for an arrival that hides the focused item.
    /// Filter/sort changes go through [`Self::rebuild`], which pairs with
    /// [`Self::prune_hidden_focus`].
    pub(crate) fn insert(&mut self, item: Item, params: &ViewParams) -> usize {
        debug_assert!(
            !self.item_index.contains_key(&item.path),
            "insert() requires a fresh path; the caller must dedup"
        );

        self.adopt_expand_preference(params.expand_bursts);

        let idx = self.items.len();
        let jpeg_pair = item.jpeg_pair.clone();
        let path = item.path.clone();
        let (rated, rejected) = rating_class(item.rating);
        self.rated_count += usize::from(rated);
        self.rejected_count += usize::from(rejected);
        self.checks.push(&item);
        self.items.push(item);
        self.item_index.insert(path, idx);
        self.version += 1;

        // A RAW hides its JPEG sibling. If that sibling was already scanned and
        // is currently shown, retract it now that grouping hides it.
        if params.group_raw_jpeg
            && let Some(jpeg) = jpeg_pair
            && !self.hidden_jpeg_paths.contains_key(&jpeg)
        {
            let sibling = self.item_index.get(&jpeg).copied();
            self.hidden_jpeg_paths.insert(jpeg, idx);
            if let Some(jidx) = sibling {
                let jt = self.items[jidx].capture_time;
                if self.burst_order.contains(&(jt, jidx)) && !self.passes(jidx, params) {
                    self.retract(jidx, params);
                }
            }
        }

        if self.passes(idx, params) {
            self.admit(idx, params);
        }

        idx
    }

    /// Rebuild every derived index from scratch for the given view params.
    ///
    /// Focus is not touched here: call [`Self::prune_hidden_focus`] afterwards
    /// to reconcile it against the new visible set.
    pub(crate) fn rebuild(&mut self, params: &ViewParams) {
        self.adopt_expand_preference(params.expand_bursts);
        self.version += 1;
        self.sorted_view.clear();
        self.sort_key_by_idx.clear();
        self.burst_order.clear();
        self.burst_map.clear();
        self.burst_of.clear();

        // Only the JPEG-grouping path consults this map; skip the clones when off.
        self.hidden_jpeg_paths = if params.group_raw_jpeg {
            self.items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| item.jpeg_pair.clone().map(|jpeg| (jpeg, idx)))
                .collect()
        } else {
            HashMap::new()
        };

        let passing: Vec<usize> = (0..self.items.len())
            .filter(|&idx| self.passes(idx, params))
            .collect();

        for &idx in &passing {
            self.burst_order.insert((self.items[idx].capture_time, idx));
        }

        if params.group_bursts {
            // `burst_order` already yields capture-time order — no separate sort.
            let ordered: Vec<usize> = self.burst_order.iter().map(|&(_, idx)| idx).collect();
            for burst in self.group_bursts_in(&ordered) {
                self.register_burst(burst);
            }
            self.burst_exceptions
                .retain(|key| self.burst_map.contains_key(key));
        } else {
            self.burst_exceptions.clear();
        }

        for &idx in &passing {
            if self.should_show(idx, params) {
                self.set_shown(idx, true, params.sort_order);
            }
        }
    }

    /// Adopt the durable expand-by-default preference. A change of preference
    /// retires every per-burst exception, since an exception only has meaning
    /// as a departure from the default it was made against, so what the
    /// checkbox says is what the grid shows.
    ///
    /// Called from every entry point that carries [`ViewParams`] and can create
    /// a burst, [`Self::insert`] included: a scan streams frames in without a
    /// rebuild, and the bursts forming as it runs must honour the preference.
    /// Changing the preference always rebuilds, so `insert` only ever sees the
    /// value already adopted and never retires an exception mid-scan.
    fn adopt_expand_preference(&mut self, expand_bursts: bool) {
        if self.expand_bursts != expand_bursts {
            self.expand_bursts = expand_bursts;
            self.burst_exceptions.clear();
        }
    }

    /// Whether burst `key` is currently expanded: the default, inverted for a
    /// burst the photographer has since folded or unfolded by hand.
    #[must_use]
    pub(crate) fn is_burst_expanded(&self, key: Timestamp) -> bool {
        self.expand_bursts != self.burst_exceptions.contains(&key)
    }

    /// Toggle whether a burst is expanded, updating only its members'
    /// visibility. A no-op when `key` no longer names a live burst.
    pub(crate) fn toggle_burst_expansion(&mut self, key: Timestamp, params: &ViewParams) {
        let expanded = !self.is_burst_expanded(key);
        self.set_burst_expansion(key, expanded, params);
    }

    /// Set whether burst `key` is expanded to an explicit state, updating only
    /// its members' visibility. Returns `false` without mutating anything when
    /// `key` no longer names a live burst — an undo/redo replaying a toggle of a
    /// burst a later rebuild has since dissolved or re-keyed.
    pub(crate) fn set_burst_expansion(
        &mut self,
        key: Timestamp,
        expanded: bool,
        params: &ViewParams,
    ) -> bool {
        if !self.burst_map.contains_key(&key) {
            return false;
        }
        if expanded == self.expand_bursts {
            self.burst_exceptions.remove(&key);
        } else {
            self.burst_exceptions.insert(key);
        }
        self.version += 1;
        for m in self.burst_map[&key].clone() {
            let show = self.should_show(m, params);
            if show != self.is_visible(m) {
                self.set_shown(m, show, params.sort_order);
            }
        }
        true
    }

    /// Move `focused` off an item the current visible set no longer shows,
    /// reporting whether it was.
    ///
    /// Focus is a cursor position with no group semantics, so it follows plain
    /// visibility. The tagged set is deliberately not touched: hiding a frame,
    /// whether by a filter or by collapsing the group it belongs to, changes
    /// what the photographer sees and never what is in their working set.
    pub(crate) fn prune_hidden_focus(&self, focused: &mut Option<usize>) -> bool {
        let focused_lost = focused.is_some_and(|idx| !self.is_visible(idx));
        *focused = focused.filter(|idx| self.is_visible(*idx));
        focused_lost
    }

    /// Admit a passing item into the view, maintaining bursts.
    fn admit(&mut self, idx: usize, params: &ViewParams) {
        self.burst_order.insert((self.items[idx].capture_time, idx));

        if !params.group_bursts {
            self.set_shown(idx, true, params.sort_order);
            return;
        }

        let region = self.run_members_containing(idx);
        self.resync_region(&region, params);
    }

    /// Retract an item that no longer passes filters, maintaining bursts.
    fn retract(&mut self, idx: usize, params: &ViewParams) {
        let key = (self.items[idx].capture_time, idx);

        if !params.group_bursts {
            self.burst_order.remove(&key);
            self.set_shown(idx, false, params.sort_order);
            return;
        }

        // The old run still contains `idx`; capture it, then drop `idx` and
        // regroup the rest — removal can split or dissolve a burst.
        let region = self.run_members_containing(idx);
        self.burst_order.remove(&key);
        self.burst_of.remove(&idx);
        self.set_shown(idx, false, params.sort_order);
        let remaining: Vec<usize> = region.into_iter().filter(|&i| i != idx).collect();
        self.resync_region(&remaining, params);
    }

    /// Recompute burst grouping + visibility for one affected time region
    /// (capture-time ordered, all currently in `burst_order`). Diff-based: only
    /// members whose burst key or visibility actually changed are written, and
    /// burst expansion is migrated across any re-keying. `group_bursts` on.
    fn resync_region(&mut self, region: &[usize], params: &ViewParams) {
        let old_keys: BTreeSet<Timestamp> = region
            .iter()
            .filter_map(|i| self.burst_of.get(i).copied())
            .collect();
        let region_had_exception = old_keys.iter().any(|k| self.burst_exceptions.contains(k));

        let new_bursts = self.group_bursts_in(region);
        let mut new_key_of: HashMap<usize, Timestamp> = HashMap::new();
        let mut new_keys: BTreeSet<Timestamp> = BTreeSet::new();
        for burst in &new_bursts {
            let key = self.items[burst[0]].capture_time.second;
            new_keys.insert(key);
            for &m in burst {
                new_key_of.insert(m, key);
            }
        }

        // Update `burst_of` only for members whose key changed.
        for &m in region {
            let old = self.burst_of.get(&m).copied();
            let new = new_key_of.get(&m).copied();
            if old != new {
                match new {
                    Some(k) => self.burst_of.insert(m, k),
                    None => self.burst_of.remove(&m),
                };
            }
        }

        // Update `burst_map`: drop vanished bursts, (re)insert the current ones.
        for key in &old_keys {
            if !new_keys.contains(key) {
                self.burst_map.remove(key);
            }
        }
        for burst in new_bursts {
            let key = self.items[burst[0]].capture_time.second;
            self.burst_map.insert(key, burst);
        }

        // Migrate expansion: drop keys that vanished; carry a cluster that
        // departed from the default onto its new key(s), so a hand-folded or
        // hand-opened run survives an edit that re-keys it.
        for key in &old_keys {
            if !new_keys.contains(key) {
                self.burst_exceptions.remove(key);
            }
        }
        if region_had_exception {
            self.burst_exceptions.extend(new_keys.iter().copied());
        }

        // Flip only the members whose visibility actually changed.
        for &m in region {
            let show = self.should_show(m, params);
            if show != self.is_visible(m) {
                self.set_shown(m, show, params.sort_order);
            }
        }
    }

    /// The maximal run of passing items connected to `idx` by ≤threshold gaps,
    /// in capture-time order. `idx` must already be in `burst_order`.
    ///
    /// Walks outward with a single directional iterator per side, stopping at
    /// the first over-threshold gap: O(run length + log n).
    fn run_members_containing(&self, idx: usize) -> Vec<usize> {
        let anchor = (self.items[idx].capture_time, idx);

        let mut start = anchor;
        for &prev in self.burst_order.range(..anchor).rev() {
            if prev.0.within_burst_threshold(&start.0) {
                start = prev;
            } else {
                break;
            }
        }

        let mut end = anchor;
        for &next in self.burst_order.range((Excluded(anchor), Unbounded)) {
            if end.0.within_burst_threshold(&next.0) {
                end = next;
            } else {
                break;
            }
        }

        self.burst_order
            .range(start..=end)
            .map(|&(_, i)| i)
            .collect()
    }

    /// Set an item's presence in the sorted view. The sort key is stable across
    /// burst recomputation (item fields don't change), so a currently-shown item
    /// keeps its key.
    fn set_shown(&mut self, idx: usize, show: bool, sort_order: SortOrder) {
        let currently = self.sort_key_by_idx.contains_key(&idx);
        if show {
            if !currently {
                let key = SortKey::from_item(&self.items[idx], sort_order);
                self.sorted_view.insert(key.clone(), idx);
                self.sort_key_by_idx.insert(idx, key);
            }
        } else if let Some(key) = self.sort_key_by_idx.remove(&idx) {
            self.sorted_view.remove(&key);
        }
    }

    /// Re-position a shown item after a field change moved its sort key.
    fn replace_sort_key(&mut self, idx: usize, sort_order: SortOrder) {
        if let Some(old) = self.sort_key_by_idx.remove(&idx) {
            self.sorted_view.remove(&old);
        }
        let key = SortKey::from_item(&self.items[idx], sort_order);
        self.sorted_view.insert(key.clone(), idx);
        self.sort_key_by_idx.insert(idx, key);
    }

    /// The bursts among passing indices that are ordered by capture time.
    fn group_bursts_in(&self, ordered: &[usize]) -> Vec<Vec<usize>> {
        burst_runs(ordered, |idx| self.items[idx].capture_time)
            .map(<[usize]>::to_vec)
            .collect()
    }

    /// Record a burst (≥3 members) in `burst_map` and `burst_of`.
    fn register_burst(&mut self, burst: Vec<usize>) {
        let key = self.items[burst[0]].capture_time.second;
        for &member in &burst {
            self.burst_of.insert(member, key);
        }
        self.burst_map.insert(key, burst);
    }

    /// Whether an item should appear in the grid (collapsed bursts show only
    /// their first member). Assumes `idx` passes filters.
    fn should_show(&self, idx: usize, params: &ViewParams) -> bool {
        if !params.group_bursts {
            return true;
        }
        let Some(&key) = self.burst_of.get(&idx) else {
            return true;
        };
        if self.is_burst_expanded(key) {
            return true;
        }
        self.burst_map[&key].first() == Some(&idx)
    }

    /// Whether an item passes the current filters.
    fn passes(&self, idx: usize, params: &ViewParams) -> bool {
        let item = &self.items[idx];
        let from_source = is_in_sources(&item.path, params.selected_sources);
        let passes_mode = params.filter_mode.matches(item);
        let passes_new = !params.new_only || !item.is_ingested;
        let passes_blurred = !params.blurred_only || self.checks.verdict(idx).is_blurred;
        let not_rejected = !(params.hide_rejected && item.rating == -1);
        let not_hidden = !params.group_raw_jpeg || !self.hidden_jpeg_paths.contains_key(&item.path);
        let passes_date = matches_date_filter(item, params.selected_dates);
        let passes_rating =
            params.selected_ratings.is_empty() || params.selected_ratings.contains(&item.rating);
        let passes_color = params.selected_color_labels.is_empty()
            || params.selected_color_labels.contains(&item.color_label);

        from_source
            && passes_mode
            && passes_new
            && passes_blurred
            && not_rejected
            && not_hidden
            && passes_date
            && passes_rating
            && passes_color
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ferrocull_core::{
        FileCategory,
        media::{CaptureSettings, CaptureTime, FilterMode, Item, SortOrder},
    };
    use jiff::{SignedDuration, Timestamp};

    use super::{BlurState, BurstStatus, MediaView, TagState, ViewParams};
    use crate::sharpness::tests::{blurred, sharp};

    fn base_time() -> Timestamp {
        "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap()
    }

    /// An item captured `secs` seconds (+`subsec_nanos`) after `base_time`,
    /// living under `/src` so the default source filter admits it.
    fn item_at(name: &str, secs: i64, subsec_nanos: u32) -> Item {
        let second = base_time() + SignedDuration::from_secs(secs);
        Item {
            path: PathBuf::from(format!("/src/{name}")),
            size: 0,
            media_type: FileCategory::Raw,
            capture_time: CaptureTime::new(second, subsec_nanos),
            capture_settings: CaptureSettings {
                model: Some("Z 9".to_owned()),
                ..CaptureSettings::default()
            },
            is_ingested: false,
            jpeg_pair: None,
            paired: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating: 0,
            color_label: None,
        }
    }

    /// An `item_at`-style item with an explicit media type and ingest state,
    /// for exercising the type-mode and New (not-yet-ingested) filter axes.
    fn typed_item(name: &str, secs: i64, media_type: FileCategory, is_ingested: bool) -> Item {
        Item {
            media_type,
            is_ingested,
            ..item_at(name, secs, 0)
        }
    }

    /// Owns the `BTreeSet`s so a `ViewParams` can borrow them.
    #[expect(
        clippy::struct_excessive_bools,
        reason = "independent view-filter axes, mirroring ViewParams"
    )]
    struct Params {
        sources: std::collections::BTreeSet<PathBuf>,
        ratings: std::collections::BTreeSet<i8>,
        colors: std::collections::BTreeSet<Option<ferrocull_core::ColorLabel>>,
        sort_order: SortOrder,
        group_bursts: bool,
        expand_bursts: bool,
        group_raw_jpeg: bool,
        filter_mode: FilterMode,
        new_only: bool,
        blurred_only: bool,
    }

    impl Params {
        fn new() -> Self {
            let mut sources = std::collections::BTreeSet::new();
            sources.insert(PathBuf::from("/src"));
            Self {
                sources,
                ratings: std::collections::BTreeSet::new(),
                colors: std::collections::BTreeSet::new(),
                sort_order: SortOrder::Time,
                group_bursts: true,
                expand_bursts: false,
                group_raw_jpeg: true,
                filter_mode: FilterMode::All,
                new_only: false,
                blurred_only: false,
            }
        }

        fn view(&self) -> ViewParams<'_> {
            ViewParams {
                sort_order: self.sort_order,
                filter_mode: self.filter_mode,
                new_only: self.new_only,
                blurred_only: self.blurred_only,
                hide_rejected: false,
                group_raw_jpeg: self.group_raw_jpeg,
                group_bursts: self.group_bursts,
                expand_bursts: self.expand_bursts,
                selected_sources: &self.sources,
                selected_dates: None,
                selected_ratings: &self.ratings,
                selected_color_labels: &self.colors,
            }
        }
    }

    /// Build a view by inserting `items` in the given order (incremental path).
    fn build_incremental(items: &[Item], params: &Params) -> MediaView {
        let mut view = MediaView::new();
        for item in items {
            view.insert(item.clone(), &params.view());
        }
        view
    }

    /// Build a view by appending `items` then doing one full rebuild.
    fn build_rebuilt(items: &[Item], params: &Params) -> MediaView {
        let mut view = MediaView::new();
        for item in items {
            let idx = view.items.len();
            view.checks.push(item);
            view.items.push(item.clone());
            view.item_index.insert(item.path.clone(), idx);
        }
        view.rebuild(&params.view());
        view
    }

    /// Assert two views agree on every derived index (ignoring `version`,
    /// which legitimately differs by construction path).
    fn assert_same_derived_state(a: &MediaView, b: &MediaView) {
        assert_eq!(a.sorted_view, b.sorted_view, "sorted_view differs");
        assert_eq!(
            a.sort_key_by_idx, b.sort_key_by_idx,
            "sort_key_by_idx differs"
        );
        assert_eq!(a.burst_order, b.burst_order, "burst_order differs");
        assert_eq!(a.burst_of, b.burst_of, "burst_of differs");
        assert_eq!(a.burst_map, b.burst_map, "burst_map differs");
        assert_eq!(a.expand_bursts, b.expand_bursts, "expand_bursts differs");
        assert_eq!(
            a.burst_exceptions, b.burst_exceptions,
            "burst_exceptions differs"
        );
        assert_eq!(
            a.hidden_jpeg_paths, b.hidden_jpeg_paths,
            "hidden_jpeg_paths differs"
        );
    }

    fn visible_names(view: &MediaView) -> Vec<String> {
        view.sorted_view
            .values()
            .map(|&idx| {
                view.items[idx]
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    #[test]
    fn insertion_keeps_sorted_order_by_capture_time() {
        let params = Params::new();
        let items = [
            item_at("c.raw", 30, 0),
            item_at("a.raw", 10, 0),
            item_at("b.raw", 20, 0),
        ];
        let view = build_incremental(&items, &params);
        assert_eq!(visible_names(&view), ["a.raw", "b.raw", "c.raw"]);
    }

    #[test]
    fn three_shots_within_one_second_form_a_burst() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 0, 400_000_000),
            item_at("c.raw", 0, 800_000_000),
        ];
        let view = build_incremental(&items, &params);
        assert_eq!(view.burst_map.len(), 1, "expected exactly one burst");
        assert_eq!(view.burst_map.values().next().unwrap().len(), 3);
        assert_eq!(
            visible_names(&view),
            ["a.raw"],
            "collapsed burst shows first only"
        );
    }

    #[test]
    fn two_shots_do_not_form_a_burst() {
        let params = Params::new();
        let items = [item_at("a.raw", 0, 0), item_at("b.raw", 0, 500_000_000)];
        let view = build_incremental(&items, &params);
        assert!(view.burst_map.is_empty(), "two shots are not a burst");
        assert_eq!(visible_names(&view), ["a.raw", "b.raw"]);
    }

    #[test]
    fn gap_over_one_second_breaks_the_burst() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 0, 400_000_000),
            item_at("c.raw", 0, 800_000_000),
            item_at("d.raw", 3, 0),
        ];
        let view = build_incremental(&items, &params);
        assert_eq!(view.burst_map.len(), 1);
        assert_eq!(visible_names(&view), ["a.raw", "d.raw"]);
    }

    #[test]
    fn inserting_a_bridge_merges_two_runs_into_one_burst() {
        let params = Params::new();
        let a = item_at("a.raw", 0, 0);
        let b = item_at("b.raw", 0, 500_000_000);
        let c = item_at("c.raw", 2, 0);
        let d = item_at("d.raw", 2, 500_000_000);
        let bridge = item_at("bridge.raw", 1, 250_000_000);
        let items = [a, b, c, d, bridge];
        let view = build_incremental(&items, &params);
        assert_eq!(
            view.burst_map.len(),
            1,
            "bridge should merge into one burst"
        );
        assert_eq!(view.burst_map.values().next().unwrap().len(), 5);
        assert_eq!(visible_names(&view), ["a.raw"]);
    }

    #[test]
    fn incremental_matches_rebuild_for_many_orderings() {
        let pool = [
            item_at("s1.raw", 0, 0),
            item_at("burst1.raw", 10, 0),
            item_at("burst2.raw", 10, 300_000_000),
            item_at("burst3.raw", 10, 600_000_000),
            item_at("burst4.raw", 10, 900_000_000),
            item_at("s2.raw", 40, 0),
            item_at("pairA.raw", 60, 0),
            item_at("pairB.raw", 60, 400_000_000),
            item_at("s3.raw", 200, 0),
        ];
        let params = Params::new();

        let n = pool.len();
        for seed in 0u64..64 {
            let mut order: Vec<usize> = (0..n).collect();
            let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            for i in (1..n).rev() {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let j = (state >> 33) as usize % (i + 1);
                order.swap(i, j);
            }
            let shuffled: Vec<Item> = order.iter().map(|&i| pool[i].clone()).collect();

            let incremental = build_incremental(&shuffled, &params);
            let rebuilt = build_rebuilt(&shuffled, &params);
            assert_same_derived_state(&incremental, &rebuilt);
        }
    }

    #[test]
    fn incremental_matches_rebuild_with_raw_jpeg_pairs() {
        let params = Params::new();
        let mut raw = item_at("photo.raw", 5, 0);
        raw.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let jpeg = item_at("photo.jpg", 5, 0);
        let other = item_at("other.raw", 50, 0);

        // JPEG arrives before its RAW → RAW must retract the shown JPEG.
        let jpeg_first = [jpeg.clone(), other.clone(), raw.clone()];
        let inc = build_incremental(&jpeg_first, &params);
        let reb = build_rebuilt(&jpeg_first, &params);
        assert_same_derived_state(&inc, &reb);
        assert_eq!(
            visible_names(&inc),
            ["photo.raw", "other.raw"],
            "jpeg sibling must be hidden, raw kept"
        );

        // RAW arrives first → JPEG never admitted.
        let raw_first = [raw, other, jpeg];
        let inc2 = build_incremental(&raw_first, &params);
        let reb2 = build_rebuilt(&raw_first, &params);
        assert_same_derived_state(&inc2, &reb2);
    }

    #[test]
    fn insert_does_not_hide_existing_group_members() {
        // A selected hidden JPEG sibling and collapsed-burst members must survive
        // an unrelated insert: `insert` never prunes, and only the new item's own
        // region changes. (The caller's selection set is therefore never wiped.)
        let params = Params::new();
        let mut raw = item_at("photo.raw", 5, 0);
        raw.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let mut view = MediaView::new();
        view.insert(raw, &params.view());
        view.insert(item_at("photo.jpg", 5, 0), &params.view());
        // burst b,c,d collapsed → c,d hidden.
        view.insert(item_at("b.raw", 100, 0), &params.view());
        view.insert(item_at("c.raw", 100, 300_000_000), &params.view());
        view.insert(item_at("d.raw", 100, 600_000_000), &params.view());

        let jpeg_idx = view.index_of(Path::new("/src/photo.jpg")).unwrap();
        let c_idx = view.index_of(Path::new("/src/c.raw")).unwrap();
        assert!(!view.is_visible(jpeg_idx), "jpeg starts hidden");
        assert!(
            !view.is_visible(c_idx),
            "collapsed burst member starts hidden"
        );

        // Stream in an unrelated far-away item.
        view.insert(item_at("far.raw", 5000, 0), &params.view());

        // The pre-existing hidden members are untouched.
        assert!(!view.is_visible(jpeg_idx), "jpeg still hidden, not pruned");
        assert!(!view.is_visible(c_idx), "burst member still hidden");
        assert!(
            view.is_visible(view.index_of(Path::new("/src/far.raw")).unwrap()),
            "the new item is visible"
        );
    }

    #[test]
    fn re_keyed_burst_keeps_expansion() {
        // Expand a burst, then insert an earlier frame that joins it as the new
        // first member (re-keying the burst). The expansion must migrate to the
        // new key and the stale key must be dropped.
        let params = Params::new();
        let mut view = MediaView::new();
        for it in [
            item_at("b.raw", 10, 100_000_000),
            item_at("c.raw", 10, 400_000_000),
            item_at("d.raw", 10, 700_000_000),
        ] {
            view.insert(it, &params.view());
        }
        let old_key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(old_key, &params.view());
        assert!(view.is_burst_expanded(old_key));
        assert_eq!(visible_names(&view).len(), 3, "expanded → all shown");

        // Earlier frame within 1s of b → joins as new first, re-keying the burst.
        view.insert(item_at("a.raw", 9, 800_000_000), &params.view());
        let new_key = base_time() + SignedDuration::from_secs(9);
        assert_ne!(new_key, old_key);
        assert!(
            view.is_burst_expanded(new_key),
            "expansion carried to the new key"
        );
        assert!(!view.burst_map.contains_key(&old_key), "stale key dropped");
        assert_eq!(visible_names(&view).len(), 4, "still expanded → 4 shown");
    }

    #[test]
    fn mutate_item_incremental_matches_full_rebuild() {
        // A rating change that a rating filter excludes: the mutated item must
        // leave the view and its burst dissolve, matching a full rebuild.
        let mut params = Params::new();
        params.ratings.insert(0); // only unrated (0) pass
        let items = [
            item_at("s.raw", 0, 0),
            item_at("b.raw", 10, 0),
            item_at("b2.raw", 10, 300_000_000),
            item_at("b3.raw", 10, 600_000_000),
        ];
        let mut inc = build_incremental(&items, &params);
        // b3 (index 3) becomes 5-star → filtered out → burst of 3 becomes 2.
        inc.mutate_item(3, &params.view(), |item| item.rating = 5);

        let mut mutated = items.to_vec();
        mutated[3].rating = 5;
        let reb = build_rebuilt(&mutated, &params);
        assert_same_derived_state(&inc, &reb);
    }

    #[test]
    fn a_collapsed_burst_says_how_many_of_it_are_blurred() {
        let items: Vec<Item> = (0..9).map(|n| item_at(&n.to_string(), 0, n)).collect();
        let params = Params::new();
        let mut view = build_incremental(&items, &params);
        view.regroup_for_sharpness(&params.view());
        assert_eq!(view.blur_state(0, true), BlurState::Clear);
        for idx in 0..9 {
            let check = if idx < 3 { blurred() } else { sharp(0.5) };
            view.record_check(idx, check, &params.view());
        }
        assert_eq!(view.blur_state(0, true), BlurState::Some(3));

        for idx in 3..9 {
            view.record_check(idx, blurred(), &params.view());
        }
        assert_eq!(view.blur_state(0, true), BlurState::All);
    }

    /// Photos of one burst: 0 is blurred by itself, 1 only next to the others.
    #[test]
    fn a_result_shows_the_jpeg_next_to_a_raw() {
        let mut raw = item_at("a.raw", 0, 0);
        let jpeg = item_at("a.jpg", 0, 0);
        raw.jpeg_pair = Some(jpeg.path.clone());
        let mut params = Params::new();
        params.blurred_only = true;
        params.group_raw_jpeg = false;
        let mut view = build_incremental(&[jpeg, raw], &params);
        view.regroup_for_sharpness(&params.view());
        view.record_check(1, blurred(), &params.view());
        assert_eq!(view.visible_len(), 2);
    }

    #[test]
    fn a_result_brings_a_photo_into_the_blurred_ones() {
        let items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 0, 1),
            item_at("c.raw", 0, 2),
            item_at("d.raw", 20, 0),
        ];
        let mut params = Params::new();
        params.blurred_only = true;
        let mut view = build_incremental(&items, &params);
        view.regroup_for_sharpness(&params.view());
        assert!(view.is_view_empty());

        let shown = [vec!["a.raw"], vec!["a.raw"], vec!["a.raw", "b.raw"]];
        let checks = [blurred(), sharp(0.1), sharp(0.8)];
        for (idx, (check, names)) in checks.into_iter().zip(shown).enumerate() {
            view.record_check(idx, check, &params.view());
            assert_eq!(visible_names(&view), names, "after {idx}");
        }

        let mut rebuilt = MediaView::new();
        std::mem::swap(&mut rebuilt.checks, &mut view.checks);
        rebuilt.items.clone_from(&view.items);
        rebuilt.item_index.clone_from(&view.item_index);
        rebuilt.rebuild(&params.view());
        assert_same_derived_state(&view, &rebuilt);

        // It narrows what the other filters let through.
        params.ratings.insert(5);
        rebuilt.mutate_item(1, &params.view(), |item| item.rating = 5);
        rebuilt.rebuild(&params.view());
        assert_eq!(visible_names(&rebuilt), ["b.raw"]);
        assert_eq!(rebuilt.blur_state(1, true), BlurState::All);
    }

    #[test]
    fn mutate_item_reorders_under_rating_sort() {
        // Under rating sort, raising an item's rating moves it earlier.
        let mut params = Params::new();
        params.sort_order = SortOrder::Rating;
        let items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 10, 0),
            item_at("c.raw", 20, 0),
        ];
        let mut inc = build_incremental(&items, &params);
        inc.mutate_item(2, &params.view(), |item| item.rating = 5); // c → 5 stars

        let mut mutated = items.to_vec();
        mutated[2].rating = 5;
        let reb = build_rebuilt(&mutated, &params);
        assert_same_derived_state(&inc, &reb);
        // Rating sort: 5-star c first, then unrated by time.
        assert_eq!(visible_names(&inc), ["c.raw", "a.raw", "b.raw"]);
    }

    #[test]
    fn mutating_expanded_burst_member_keeps_expansion() {
        // Rating a member of an expanded burst (no filter change) must not
        // collapse it.
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("a2.raw", 0, 300_000_000),
            item_at("a3.raw", 0, 600_000_000),
        ];
        let mut view = build_incremental(&items, &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());
        assert_eq!(visible_names(&view).len(), 3, "expanded");

        view.mutate_item(1, &params.view(), |item| item.rating = 4);

        assert!(
            view.is_burst_expanded(key),
            "expansion survives rating a member"
        );
        assert_eq!(visible_names(&view).len(), 3, "still all shown");
    }

    #[test]
    fn collapsing_a_burst_drops_focus_on_a_member_it_hides() {
        // Focus is a cursor position with no group semantics, so it follows
        // plain visibility: folding a member behind its representative moves
        // the cursor off it.
        let params = Params::new();
        let items = [
            item_at("b.raw", 100, 0),
            item_at("c.raw", 100, 300_000_000),
            item_at("d.raw", 100, 600_000_000),
        ];
        let mut view = build_incremental(&items, &params);
        let c = view.index_of(Path::new("/src/c.raw")).unwrap();
        let key = view.burst_of[&c];

        view.set_burst_expansion(key, true, &params.view());
        let mut focused = Some(c);
        view.set_burst_expansion(key, false, &params.view());

        assert!(
            view.prune_hidden_focus(&mut focused),
            "focus falls back on plain visibility"
        );
        assert_eq!(focused, None);
    }

    #[test]
    fn ordinal_position_is_none_for_hidden_item() {
        // A filtered-out / collapsed item has no ordinal, reported explicitly
        // rather than as a misleading 0.
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("a2.raw", 0, 300_000_000),
            item_at("a3.raw", 0, 600_000_000),
        ];
        let view = build_incremental(&items, &params);
        assert_eq!(
            view.ordinal_position(0, true),
            Some(0),
            "visible first member"
        );
        assert_eq!(
            view.ordinal_position(1, true),
            None,
            "collapsed burst member has no ordinal position"
        );
    }

    #[test]
    fn indices_between_covers_the_inclusive_display_range_in_either_direction() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 10, 0),
            item_at("b.raw", 20, 0),
            item_at("c.raw", 30, 0),
            item_at("d.raw", 40, 0),
        ];
        let view = build_incremental(&items, &params);
        let idx = |name: &str| view.index_of(Path::new(name)).unwrap();
        let (a, b, c, d) = (
            idx("/src/a.raw"),
            idx("/src/b.raw"),
            idx("/src/c.raw"),
            idx("/src/d.raw"),
        );

        // Anchor before target and after target yield the same inclusive range.
        assert_eq!(view.indices_between(b, d, true), vec![b, c, d]);
        assert_eq!(view.indices_between(d, b, true), vec![b, c, d]);
        // Single item range.
        assert_eq!(view.indices_between(c, c, true), vec![c]);
        // Descending display order returns the range in display order.
        assert_eq!(view.indices_between(d, b, false), vec![d, c, b]);
        assert_eq!(view.indices_between(a, a, false), vec![a]);
    }

    #[test]
    fn version_bumps_on_every_mutation() {
        let params = Params::new();
        let mut view = MediaView::new();
        let v0 = view.version();

        view.insert(item_at("a.raw", 0, 0), &params.view());
        let v1 = view.version();
        assert!(v1 > v0, "insert must bump version");

        view.rebuild(&params.view());
        let v2 = view.version();
        assert!(v2 > v1, "rebuild must bump version");

        view.mutate_item(0, &params.view(), |item| item.rating = 5);
        let v3 = view.version();
        assert!(v3 > v2, "mutate_item must bump version");
    }

    #[test]
    fn a_verdict_rebuilds_nothing_unless_the_filter_depends_on_it() {
        for blurred_only in [false, true] {
            let mut params = Params::new();
            params.blurred_only = blurred_only;
            let mut view = build_incremental(&[item_at("a.raw", 0, 0)], &params);
            let before = view.version();
            view.record_check(0, blurred(), &params.view());
            assert_eq!(view.version() != before, blurred_only);
            assert_eq!(view.blur_state(0, true), BlurState::All);
        }
    }

    #[test]
    #[should_panic(expected = "fresh path")]
    fn insert_requires_a_fresh_path() {
        let params = Params::new();
        let mut view = MediaView::new();
        view.insert(item_at("a.raw", 0, 0), &params.view());
        view.insert(item_at("a.raw", 0, 0), &params.view());
    }

    #[test]
    fn prune_hidden_focus_leaves_filtered_out_items_addressable() {
        // A filter changes what is visible, never what is tagged. The prune
        // moves the cursor off a frame the filter hid, and that frame stays in
        // the view, so a tag made before the filter still names a live item.
        let mut params = Params::new();
        let mut items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 100, 0),
            item_at("c.raw", 200, 0),
        ];
        items[0].rating = 5;
        let mut view = build_incremental(&items, &params);
        params.ratings.insert(5);
        view.rebuild(&params.view());

        // a=0 passes the rating filter; b=1 and c=2 are filtered out.
        let mut focused = Some(2usize);
        assert!(
            view.prune_hidden_focus(&mut focused),
            "focused c was hidden"
        );
        assert_eq!(focused, None);

        assert!(!view.is_visible(1) && !view.is_visible(2), "b and c hidden");
        assert_eq!(view.index_of(Path::new("/src/b.raw")), Some(1));
        assert_eq!(view.index_of(Path::new("/src/c.raw")), Some(2));
    }

    /// Sort `group_of`'s output so tests can compare as a set (order is an
    /// internal detail — callers treat the group as a set).
    fn sorted_group(view: &MediaView, idx: usize) -> Vec<usize> {
        let mut g = view.group_of(idx, true, true);
        g.sort_unstable();
        g
    }

    #[test]
    fn group_of_plain_item_is_itself() {
        let params = Params::new();
        let items = [item_at("a.raw", 0, 0), item_at("b.raw", 100, 0)];
        let view = build_incremental(&items, &params);
        let a = view.index_of(Path::new("/src/a.raw")).unwrap();
        assert_eq!(view.group_of(a, true, true), vec![a], "lone item = itself");
    }

    #[test]
    fn group_of_plain_item_includes_its_jpeg_pair() {
        let params = Params::new();
        let mut raw = item_at("photo.raw", 0, 0);
        raw.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let items = [raw, item_at("photo.jpg", 0, 0)];
        let view = build_incremental(&items, &params);
        let raw_i = view.index_of(Path::new("/src/photo.raw")).unwrap();
        let jpeg_i = view.index_of(Path::new("/src/photo.jpg")).unwrap();
        assert_eq!(
            sorted_group(&view, raw_i),
            {
                let mut e = vec![raw_i, jpeg_i];
                e.sort_unstable();
                e
            },
            "a RAW fans out to its hidden JPEG sibling"
        );
    }

    #[test]
    fn group_of_collapsed_burst_member_fans_to_all_members_and_pairs() {
        let params = Params::new();
        // Three RAWs in a collapsed burst, each with a JPEG sibling.
        let mut a = item_at("a.raw", 0, 0);
        a.jpeg_pair = Some(PathBuf::from("/src/a.jpg"));
        let mut b = item_at("b.raw", 0, 300_000_000);
        b.jpeg_pair = Some(PathBuf::from("/src/b.jpg"));
        let mut c = item_at("c.raw", 0, 600_000_000);
        c.jpeg_pair = Some(PathBuf::from("/src/c.jpg"));
        let items = [
            a,
            b,
            c,
            item_at("a.jpg", 0, 0),
            item_at("b.jpg", 0, 300_000_000),
            item_at("c.jpg", 0, 600_000_000),
        ];
        let view = build_incremental(&items, &params);
        let idx = |name| view.index_of(Path::new(name)).unwrap();
        let expected = {
            let mut e = vec![
                idx("/src/a.raw"),
                idx("/src/b.raw"),
                idx("/src/c.raw"),
                idx("/src/a.jpg"),
                idx("/src/b.jpg"),
                idx("/src/c.jpg"),
            ];
            e.sort_unstable();
            e
        };
        // Fanning from any member yields the same whole logical unit.
        assert_eq!(sorted_group(&view, idx("/src/a.raw")), expected);
        assert_eq!(sorted_group(&view, idx("/src/b.raw")), expected);
    }

    #[test]
    fn group_of_expanded_burst_does_not_fan_out() {
        let params = Params::new();
        let mut a = item_at("a.raw", 0, 0);
        a.jpeg_pair = Some(PathBuf::from("/src/a.jpg"));
        let items = [
            a,
            item_at("b.raw", 0, 300_000_000),
            item_at("c.raw", 0, 600_000_000),
            item_at("a.jpg", 0, 0),
        ];
        let mut view = build_incremental(&items, &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());

        let a_i = view.index_of(Path::new("/src/a.raw")).unwrap();
        let a_jpeg = view.index_of(Path::new("/src/a.jpg")).unwrap();
        let b_i = view.index_of(Path::new("/src/b.raw")).unwrap();
        // Expanded: no fan-out to burst siblings, but the item's own JPEG rides along.
        assert_eq!(
            sorted_group(&view, a_i),
            {
                let mut e = vec![a_i, a_jpeg];
                e.sort_unstable();
                e
            },
            "expanded burst member = itself + own pair only"
        );
        assert_eq!(
            view.group_of(b_i, true, true),
            vec![b_i],
            "expanded burst member with no pair = itself"
        );
    }

    #[test]
    fn group_of_dedups_when_burst_members_share_a_jpeg_sibling() {
        // Two RAWs with the same stem but different extensions (e.g. dual-format
        // capture) both pair the same `photo.jpg`. Both are burst members, so
        // fanning out would add the shared JPEG twice — the group must dedup it.
        let params = Params::new();
        let mut cr2 = item_at("photo.cr2", 0, 0);
        cr2.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let mut nef = item_at("photo.nef", 0, 300_000_000);
        nef.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let items = [
            cr2,
            nef,
            item_at("x.raw", 0, 600_000_000),
            item_at("photo.jpg", 0, 0),
        ];
        let view = build_incremental(&items, &params);
        let idx = |name| view.index_of(Path::new(name)).unwrap();
        let group = view.group_of(idx("/src/photo.cr2"), true, true);

        let mut unique = group.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(
            group.len(),
            unique.len(),
            "the shared JPEG must not be duplicated"
        );
        let mut sorted = group;
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            {
                let mut e = vec![
                    idx("/src/photo.cr2"),
                    idx("/src/photo.nef"),
                    idx("/src/x.raw"),
                    idx("/src/photo.jpg"),
                ];
                e.sort_unstable();
                e
            },
            "both RAWs, the third member, and the single shared JPEG"
        );
    }

    #[test]
    fn expanding_a_burst_shows_all_members() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("a2.raw", 0, 300_000_000),
            item_at("a3.raw", 0, 600_000_000),
        ];
        let mut view = build_incremental(&items, &params);
        assert_eq!(visible_names(&view), ["a.raw"], "collapsed");

        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());
        assert_eq!(visible_names(&view), ["a.raw", "a2.raw", "a3.raw"]);

        view.toggle_burst_expansion(key, &params.view());
        assert_eq!(visible_names(&view), ["a.raw"], "collapsed again");
    }

    /// A burst of three between two lone frames, for the status and navigation
    /// cases the preview's burst control reads.
    fn burst_between_singles() -> [Item; 5] {
        [
            item_at("before.raw", 0, 0),
            item_at("a.raw", 10, 0),
            item_at("a2.raw", 10, 300_000_000),
            item_at("a3.raw", 10, 600_000_000),
            item_at("after.raw", 20, 0),
        ]
    }

    #[test]
    fn a_frame_outside_any_burst_has_no_burst_status() {
        let params = Params::new();
        let view = build_incremental(&burst_between_singles(), &params);
        let lone = view.index_of(Path::new("/src/before.raw")).unwrap();
        assert_eq!(view.burst_status(lone, true, SortOrder::Time), None);
    }

    #[test]
    fn a_collapsed_burst_reports_its_member_count() {
        let params = Params::new();
        let view = build_incremental(&burst_between_singles(), &params);
        let representative = view.index_of(Path::new("/src/a.raw")).unwrap();
        let key = *view.burst_map.keys().next().unwrap();
        assert_eq!(
            view.burst_status(representative, true, SortOrder::Time),
            Some(BurstStatus::Collapsed { key, count: 3 })
        );
    }

    #[test]
    fn every_expanded_member_reports_its_own_position() {
        let params = Params::new();
        let mut view = build_incremental(&burst_between_singles(), &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());

        for (offset, name) in ["a.raw", "a2.raw", "a3.raw"].into_iter().enumerate() {
            let idx = view
                .index_of(&PathBuf::from(format!("/src/{name}")))
                .unwrap();
            assert_eq!(
                view.burst_status(idx, true, SortOrder::Time),
                Some(BurstStatus::Expanded {
                    key,
                    position: offset + 1,
                    count: 3,
                }),
                "{name} is frame {} of the open burst",
                offset + 1
            );
        }
    }

    #[test]
    fn a_descending_view_counts_burst_positions_the_way_it_navigates() {
        let params = Params::new();
        let mut view = build_incremental(&burst_between_singles(), &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());

        let newest = view.index_of(Path::new("/src/a3.raw")).unwrap();
        assert_eq!(
            view.burst_status(newest, false, SortOrder::Time),
            Some(BurstStatus::Expanded {
                key,
                position: 1,
                count: 3,
            }),
            "the last shot leads the burst when the newest frame comes first"
        );
    }

    /// Two bursts of three, far enough apart to stay separate, for the cases
    /// where folding one must leave the other alone.
    fn two_bursts() -> Vec<Item> {
        vec![
            item_at("a.raw", 10, 0),
            item_at("a2.raw", 10, 300_000_000),
            item_at("a3.raw", 10, 600_000_000),
            item_at("b.raw", 40, 0),
            item_at("b2.raw", 40, 300_000_000),
            item_at("b3.raw", 40, 600_000_000),
        ]
    }

    /// The view's burst keys in capture order.
    fn burst_keys(view: &MediaView) -> Vec<Timestamp> {
        let mut keys: Vec<Timestamp> = view.burst_map.keys().copied().collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn the_expand_preference_opens_every_burst() {
        let mut params = Params::new();
        params.expand_bursts = true;
        let view = build_incremental(&two_bursts(), &params);
        assert!(
            burst_keys(&view).iter().all(|&k| view.is_burst_expanded(k)),
            "every burst honours the preference"
        );
        assert_eq!(visible_names(&view).len(), 6, "all six frames on screen");
    }

    #[test]
    fn a_hand_folded_burst_leaves_its_neighbours_open() {
        let mut params = Params::new();
        params.expand_bursts = true;
        let mut view = build_incremental(&two_bursts(), &params);
        let [first, second]: [Timestamp; 2] = burst_keys(&view).try_into().unwrap();

        view.toggle_burst_expansion(first, &params.view());

        assert!(!view.is_burst_expanded(first), "the acted-on burst folded");
        assert!(view.is_burst_expanded(second), "its neighbour stayed open");
        assert_eq!(
            visible_names(&view),
            ["a.raw", "b.raw", "b2.raw", "b3.raw"],
            "one folded run, one open"
        );
    }

    #[test]
    fn one_fold_action_reads_the_same_at_either_preference() {
        // The two settings store this fold as opposite states, so the assertion
        // is on what the photographer sees rather than on what was written.
        for expand in [false, true] {
            let mut params = Params::new();
            params.expand_bursts = expand;
            let mut view = build_incremental(&two_bursts(), &params);
            let [first, second]: [Timestamp; 2] = burst_keys(&view).try_into().unwrap();

            view.set_burst_expansion(first, false, &params.view());

            assert!(!view.is_burst_expanded(first), "folded at either default");
            assert_eq!(
                view.is_burst_expanded(second),
                expand,
                "the fold speaks for its own burst only"
            );
            assert_eq!(
                visible_names(&view)[0],
                "a.raw",
                "the folded run shows its representative alone"
            );
        }
    }

    #[test]
    fn the_burst_toggle_flips_whichever_way_the_burst_is_currently_set() {
        for expand in [false, true] {
            let mut params = Params::new();
            params.expand_bursts = expand;
            let mut view = build_incremental(&two_bursts(), &params);
            let first = burst_keys(&view)[0];

            view.toggle_burst_expansion(first, &params.view());
            assert_eq!(view.is_burst_expanded(first), !expand, "one press flips it");
            view.toggle_burst_expansion(first, &params.view());
            assert_eq!(view.is_burst_expanded(first), expand, "the next flips back");
        }
    }

    #[test]
    fn flipping_the_preference_clears_hand_made_exceptions() {
        for expand in [false, true] {
            let mut params = Params::new();
            params.expand_bursts = expand;
            let mut view = build_incremental(&two_bursts(), &params);
            let first = burst_keys(&view)[0];
            view.toggle_burst_expansion(first, &params.view());

            let flipped = !expand;
            params.expand_bursts = flipped;
            view.rebuild(&params.view());

            assert!(
                burst_keys(&view)
                    .iter()
                    .all(|&k| view.is_burst_expanded(k) == flipped),
                "every burst reads the new preference, exceptions retired"
            );
        }
    }

    #[test]
    fn a_burst_forming_after_the_preference_was_set_honours_it() {
        let mut params = Params::new();
        params.expand_bursts = true;
        let mut view = build_incremental(&[item_at("lone.raw", 0, 0)], &params);
        for it in [
            item_at("a.raw", 10, 0),
            item_at("a2.raw", 10, 300_000_000),
            item_at("a3.raw", 10, 600_000_000),
        ] {
            view.insert(it, &params.view());
        }

        assert_eq!(
            visible_names(&view),
            ["lone.raw", "a.raw", "a2.raw", "a3.raw"],
            "a burst that forms mid-scan opens as the preference asks"
        );
    }

    #[test]
    fn a_re_keyed_burst_honours_the_preference() {
        let mut params = Params::new();
        params.expand_bursts = true;
        let mut view = build_incremental(
            &[
                item_at("b.raw", 10, 100_000_000),
                item_at("c.raw", 10, 400_000_000),
                item_at("d.raw", 10, 700_000_000),
            ],
            &params,
        );
        // An earlier frame joins as the new first member, re-keying the burst.
        view.insert(item_at("a.raw", 9, 800_000_000), &params.view());

        let key = burst_keys(&view)[0];
        assert!(view.is_burst_expanded(key), "the re-keyed burst stays open");
        assert_eq!(visible_names(&view).len(), 4);
    }

    #[test]
    fn the_preference_does_nothing_while_burst_grouping_is_off() {
        let mut params = Params::new();
        params.group_bursts = false;
        let collapsed_default = build_incremental(&two_bursts(), &params);
        params.expand_bursts = true;
        let expanded_default = build_incremental(&two_bursts(), &params);

        assert_eq!(
            visible_names(&collapsed_default),
            visible_names(&expanded_default),
            "with grouping off there are no bursts for the preference to open"
        );
        assert_eq!(visible_names(&expanded_default).len(), 6);
    }

    #[test]
    fn the_preference_reaches_the_same_state_as_hand_expanding() {
        let by_hand_params = Params::new();
        let mut by_hand = build_incremental(&two_bursts(), &by_hand_params);
        for key in burst_keys(&by_hand) {
            by_hand.toggle_burst_expansion(key, &by_hand_params.view());
        }

        let mut preferred = Params::new();
        preferred.expand_bursts = true;
        let by_preference = build_incremental(&two_bursts(), &preferred);

        // Hand-expanding records an exception per burst where the preference
        // records none, so compare what the photographer sees, not the storage.
        assert_eq!(visible_names(&by_hand), visible_names(&by_preference));
        for idx in 0..by_hand.len() {
            assert_eq!(
                by_hand.burst_status(idx, true, SortOrder::Time),
                by_preference.burst_status(idx, true, SortOrder::Time),
                "the two routes to an open burst are indistinguishable"
            );
        }
    }

    #[test]
    fn folding_every_burst_sends_a_hidden_frame_to_its_representative() {
        let mut params = Params::new();
        params.expand_bursts = true;
        let mut view = build_incremental(&two_bursts(), &params);
        let idx = |name: &str| {
            view.index_of(&PathBuf::from(format!("/src/{name}")))
                .unwrap()
        };
        let (hidden, representative, lone) = (idx("b3.raw"), idx("b.raw"), idx("a.raw"));

        params.expand_bursts = false;
        view.rebuild(&params.view());

        assert_eq!(
            view.folded_burst_representative(hidden),
            Some(representative),
            "a frame the bulk fold hid follows its run"
        );
        assert_eq!(
            view.folded_burst_representative(representative),
            None,
            "a frame still on screen stays put"
        );
        assert_eq!(
            view.folded_burst_representative(lone),
            None,
            "the other burst's face is on screen too"
        );
    }

    #[test]
    fn a_hidden_frame_outside_any_burst_has_no_representative() {
        let params = Params::new();
        let mut items = two_bursts();
        items.push(Item {
            rating: -1,
            ..item_at("rejected.raw", 100, 0)
        });
        let mut view = build_incremental(&items, &params);
        let rejected = view.index_of(Path::new("/src/rejected.raw")).unwrap();

        let mut hidden = params.view();
        hidden.hide_rejected = true;
        view.rebuild(&hidden);

        assert!(!view.is_visible(rejected));
        assert_eq!(
            view.folded_burst_representative(rejected),
            None,
            "a filtered-out frame belongs to no run, so nothing stands in for it"
        );
    }

    #[test]
    fn folding_a_burst_sends_its_hidden_members_to_the_representative() {
        let params = Params::new();
        let mut view = build_incremental(&burst_between_singles(), &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());
        let representative = view.index_of(Path::new("/src/a.raw")).unwrap();
        let hidden = view.index_of(Path::new("/src/a3.raw")).unwrap();
        view.toggle_burst_expansion(key, &params.view());

        assert_eq!(view.burst_repair_target(hidden, key), Some(representative));
        assert_eq!(
            view.burst_repair_target(representative, key),
            None,
            "the face of the folded burst is still on screen"
        );
    }

    #[test]
    fn folding_a_burst_leaves_a_frame_it_did_not_hide_alone() {
        let params = Params::new();
        let mut items = burst_between_singles().to_vec();
        items.extend([
            item_at("b.raw", 40, 0),
            item_at("b2.raw", 40, 300_000_000),
            item_at("b3.raw", 40, 600_000_000),
        ]);
        let mut view = build_incremental(&items, &params);
        let [first, second]: [Timestamp; 2] = {
            let mut keys: Vec<Timestamp> = view.burst_map.keys().copied().collect();
            keys.sort_unstable();
            keys.try_into().unwrap()
        };
        // A frame the *other* burst is hiding: folding `first` must not claim it.
        view.toggle_burst_expansion(second, &params.view());
        let stranger = view.index_of(Path::new("/src/b3.raw")).unwrap();
        view.toggle_burst_expansion(second, &params.view());

        assert!(!view.is_visible(stranger), "the other burst hides it");
        assert_eq!(view.burst_repair_target(stranger, first), None);
    }

    /// A RAW paired with the JPEG sibling `/src/{name}.jpg`, captured `secs`
    /// (+`subsec_nanos`) after `base_time`.
    fn paired_raw(name: &str, secs: i64, subsec_nanos: u32) -> Item {
        Item {
            jpeg_pair: Some(PathBuf::from(format!("/src/{name}.jpg"))),
            ..item_at(&format!("{name}.raw"), secs, subsec_nanos)
        }
    }

    #[test]
    fn an_arriving_raw_stands_in_for_the_jpeg_it_hides() {
        let params = Params::new();
        let mut view = MediaView::new();
        view.insert(item_at("photo.jpg", 0, 0), &params.view());
        let jpeg = view.index_of(Path::new("/src/photo.jpg")).unwrap();
        assert!(view.is_visible(jpeg), "the jpeg shows until its raw lands");

        view.insert(paired_raw("photo", 0, 0), &params.view());
        let raw = view.index_of(Path::new("/src/photo.raw")).unwrap();

        assert!(!view.is_visible(jpeg));
        assert_eq!(view.shown_stand_in(jpeg), Some(raw));
    }

    #[test]
    fn a_frame_folded_into_an_arriving_burst_stands_behind_the_representative() {
        let params = Params::new();
        let mut view = MediaView::new();
        view.insert(item_at("a.raw", 0, 0), &params.view());
        view.insert(item_at("b.raw", 0, 300_000_000), &params.view());
        let representative = view.index_of(Path::new("/src/a.raw")).unwrap();
        let member = view.index_of(Path::new("/src/b.raw")).unwrap();
        assert!(view.is_visible(member), "two shots form no burst");

        view.insert(item_at("c.raw", 0, 600_000_000), &params.view());

        assert!(!view.is_visible(member), "the third shot folds the burst");
        assert_eq!(view.shown_stand_in(member), Some(representative));
        assert_eq!(
            view.shown_stand_in(representative),
            None,
            "the face of the burst is on screen"
        );
    }

    #[test]
    fn a_jpeg_follows_its_raw_into_a_folded_burst() {
        let params = Params::new();
        let mut view = MediaView::new();
        view.insert(item_at("photo.jpg", 0, 600_000_000), &params.view());
        view.insert(paired_raw("photo", 0, 600_000_000), &params.view());
        view.insert(item_at("a.raw", 0, 0), &params.view());
        view.insert(item_at("b.raw", 0, 300_000_000), &params.view());
        let jpeg = view.index_of(Path::new("/src/photo.jpg")).unwrap();
        let raw = view.index_of(Path::new("/src/photo.raw")).unwrap();
        let representative = view.index_of(Path::new("/src/a.raw")).unwrap();

        assert!(!view.is_visible(raw), "the raw is a folded burst member");
        assert_eq!(view.shown_stand_in(jpeg), Some(representative));
    }

    #[test]
    fn a_filtered_out_frame_has_no_stand_in() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            Item {
                rating: -1,
                ..item_at("rejected.raw", 100, 0)
            },
        ];
        let mut view = build_incremental(&items, &params);
        let rejected = view.index_of(Path::new("/src/rejected.raw")).unwrap();

        let mut hidden = params.view();
        hidden.hide_rejected = true;
        view.rebuild(&hidden);

        assert!(!view.is_visible(rejected));
        assert_eq!(view.shown_stand_in(rejected), None);
    }

    #[test]
    fn a_jpeg_whose_raw_a_filter_hides_has_no_stand_in() {
        let params = Params::new();
        let mut hidden = params.view();
        hidden.hide_rejected = true;
        let mut view = MediaView::new();
        view.insert(item_at("photo.jpg", 0, 0), &hidden);
        let jpeg = view.index_of(Path::new("/src/photo.jpg")).unwrap();

        view.insert(
            Item {
                rating: -1,
                ..paired_raw("photo", 0, 0)
            },
            &hidden,
        );

        assert!(
            !view.is_visible(jpeg),
            "pairing hides the jpeg whether or not the raw shows"
        );
        assert_eq!(view.shown_stand_in(jpeg), None);
    }

    #[test]
    fn navigation_skips_a_collapsed_burst_and_walks_an_expanded_one() {
        let params = Params::new();
        let mut view = build_incremental(&burst_between_singles(), &params);
        let before = view.index_of(Path::new("/src/before.raw")).unwrap();
        let after = view.index_of(Path::new("/src/after.raw")).unwrap();
        let representative = view.index_of(Path::new("/src/a.raw")).unwrap();

        let step = |media: &MediaView, from| {
            media
                .adjacent_index(from, true, true, SortOrder::Time)
                .unwrap()
        };
        assert_eq!(step(&view, before), representative);
        assert_eq!(
            step(&view, representative),
            after,
            "a folded burst is one frame in the sequence"
        );

        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());
        let second = step(&view, representative);
        let third = step(&view, second);
        assert_eq!(
            [second, third].map(|idx| view.items[idx].path.clone()),
            [PathBuf::from("/src/a2.raw"), PathBuf::from("/src/a3.raw")],
            "an open burst is walked frame by frame"
        );
        assert_eq!(step(&view, third), after);
    }

    /// The four New × type-mode combinations the ticket calls out: New ANDs with
    /// the active type mode, and turning New off restores the hidden ingested
    /// items. Ingest state is set directly on the constructed items.
    #[test]
    fn new_toggle_ands_with_the_type_mode() {
        let items = [
            typed_item("fresh.raw", 10, FileCategory::Raw, false),
            typed_item("done.raw", 20, FileCategory::Raw, true),
            typed_item("fresh.jpg", 30, FileCategory::Photo, false),
            typed_item("done.jpg", 40, FileCategory::Photo, true),
        ];

        // New + RAW: only the not-yet-ingested RAW survives.
        let mut params = Params::new();
        params.filter_mode = FilterMode::RawOnly;
        params.new_only = true;
        assert_eq!(
            visible_names(&build_incremental(&items, &params)),
            ["fresh.raw"],
            "New+RAW hides the ingested RAW and every Photo"
        );

        // New + All: every not-yet-ingested item, regardless of type.
        params.filter_mode = FilterMode::All;
        assert_eq!(
            visible_names(&build_incremental(&items, &params)),
            ["fresh.raw", "fresh.jpg"],
            "New+All hides only the ingested items"
        );

        // New off + RAW: the ingested RAW returns; the type filter still holds.
        params.filter_mode = FilterMode::RawOnly;
        params.new_only = false;
        assert_eq!(
            visible_names(&build_incremental(&items, &params)),
            ["fresh.raw", "done.raw"],
            "turning New off restores the previously-hidden ingested RAW"
        );
    }

    /// A burst of three RAWs, the first two carrying JPEG siblings.
    fn burst_with_pairs() -> Vec<Item> {
        let mut a = item_at("a.raw", 0, 0);
        a.jpeg_pair = Some(PathBuf::from("/src/a.jpg"));
        let mut b = item_at("b.raw", 0, 300_000_000);
        b.jpeg_pair = Some(PathBuf::from("/src/b.jpg"));
        vec![
            a,
            b,
            item_at("c.raw", 0, 600_000_000),
            item_at("a.jpg", 0, 0),
            item_at("b.jpg", 0, 300_000_000),
        ]
    }

    fn tag_state_of(view: &MediaView, name: &str, tagged: &[&str]) -> TagState {
        let idx = |n: &str| view.index_of(Path::new(n)).unwrap();
        let selected: std::collections::BTreeSet<usize> = tagged.iter().map(|&n| idx(n)).collect();
        view.tag_state(idx(name), &selected, true, true)
    }

    #[test]
    fn ungrouped_item_reports_its_own_tag_state() {
        let params = Params::new();
        let items = [item_at("a.raw", 0, 0), item_at("b.raw", 100, 0)];
        let view = build_incremental(&items, &params);
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &[]),
            TagState::Untagged,
            "untagged lone item"
        );
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/a.raw"]),
            TagState::Tagged,
            "tagged lone item"
        );
    }

    #[test]
    fn collapsed_burst_with_no_tagged_member_is_untagged() {
        let params = Params::new();
        let view = build_incremental(&burst_with_pairs(), &params);
        assert_eq!(tag_state_of(&view, "/src/a.raw", &[]), TagState::Untagged);
    }

    #[test]
    fn collapsed_burst_with_every_member_tagged_is_tagged() {
        let params = Params::new();
        let view = build_incremental(&burst_with_pairs(), &params);
        assert_eq!(
            tag_state_of(
                &view,
                "/src/a.raw",
                &[
                    "/src/a.raw",
                    "/src/b.raw",
                    "/src/c.raw",
                    "/src/a.jpg",
                    "/src/b.jpg",
                ],
            ),
            TagState::Tagged,
            "the whole fan-out unit, hidden JPEG pairs included"
        );
    }

    #[test]
    fn collapsed_burst_with_some_members_tagged_is_partial() {
        let params = Params::new();
        let view = build_incremental(&burst_with_pairs(), &params);
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/c.raw"]),
            TagState::Partial,
            "a tag on a hidden member must still show on the representative"
        );
    }

    /// A member's tag can live only on its hidden JPEG — the representative
    /// still has to report it.
    #[test]
    fn collapsed_burst_is_partial_when_only_a_hidden_jpeg_is_tagged() {
        let params = Params::new();
        let view = build_incremental(&burst_with_pairs(), &params);
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/b.jpg"]),
            TagState::Partial
        );
    }

    #[test]
    fn expanded_burst_member_reports_only_itself_and_its_pair() {
        let params = Params::new();
        let mut view = build_incremental(&burst_with_pairs(), &params);
        let key = *view.burst_map.keys().next().unwrap();
        view.toggle_burst_expansion(key, &params.view());

        assert_eq!(
            tag_state_of(&view, "/src/c.raw", &["/src/a.raw"]),
            TagState::Untagged,
            "an expanded member does not stand in for its siblings"
        );
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/a.raw"]),
            TagState::Partial,
            "a member's own hidden JPEG still counts"
        );
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/a.raw", "/src/a.jpg"]),
            TagState::Tagged
        );
    }

    #[test]
    fn raw_with_a_tagged_hidden_jpeg_is_partial() {
        let params = Params::new();
        let mut raw = item_at("photo.raw", 0, 0);
        raw.jpeg_pair = Some(PathBuf::from("/src/photo.jpg"));
        let items = [raw, item_at("photo.jpg", 0, 0)];
        let view = build_incremental(&items, &params);
        assert_eq!(
            tag_state_of(&view, "/src/photo.raw", &["/src/photo.jpg"]),
            TagState::Partial
        );
        assert_eq!(
            tag_state_of(&view, "/src/photo.raw", &["/src/photo.raw"]),
            TagState::Partial,
            "the RAW alone leaves its hidden JPEG untagged"
        );
    }

    /// Re-collapsing must surface the tag a member picked up while expanded.
    #[test]
    fn re_collapsing_reports_a_tag_made_while_expanded() {
        let params = Params::new();
        let items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 0, 300_000_000),
            item_at("c.raw", 0, 600_000_000),
        ];
        let mut view = build_incremental(&items, &params);
        let key = *view.burst_map.keys().next().unwrap();

        view.toggle_burst_expansion(key, &params.view());
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/b.raw"]),
            TagState::Untagged,
            "expanded: b carries its own tag"
        );

        view.toggle_burst_expansion(key, &params.view());
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/b.raw"]),
            TagState::Partial,
            "collapsed: the representative reports b's tag"
        );
    }

    /// A filter that drops a burst member must drop it from the reported state
    /// too: the count may only speak for frames still in the working set.
    #[test]
    fn filtered_out_member_no_longer_counts_toward_the_state() {
        let params = Params::new();
        let mut items = [
            item_at("a.raw", 0, 0),
            item_at("b.raw", 0, 300_000_000),
            item_at("c.raw", 0, 600_000_000),
            item_at("d.raw", 0, 900_000_000),
        ];
        items[3].rating = -1;
        let mut view = build_incremental(&items, &params);
        assert_eq!(
            tag_state_of(&view, "/src/a.raw", &["/src/d.raw"]),
            TagState::Partial,
            "d is a burst member while it is still shown"
        );

        let mut hidden = params.view();
        hidden.hide_rejected = true;
        view.rebuild(&hidden);
        assert_eq!(
            view.tag_state(
                view.index_of(Path::new("/src/a.raw")).unwrap(),
                &[view.index_of(Path::new("/src/d.raw")).unwrap()]
                    .into_iter()
                    .collect(),
                true,
                true,
            ),
            TagState::Untagged,
            "the rejected member left the burst, so it no longer counts"
        );
    }

    #[test]
    fn tag_state_of_frame_is_never_partial() {
        assert_eq!(TagState::of_frame(true), TagState::Tagged);
        assert_eq!(TagState::of_frame(false), TagState::Untagged);
    }
}
