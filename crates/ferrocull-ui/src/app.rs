mod compare;
mod destination;
mod devices;
mod filters;
mod grid;
mod keys;
mod preview;
mod profile;
mod settings;
mod shortcuts;
mod sources;
mod window;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use ferrocull_core::{
    AppSettings, ColorLabel, FileCategory, Hook, IngestConfig, JobCodeHistory, NamedProfile,
    Preferences, ViewPrefs,
    cache::{PreviewCache, ThumbnailCache, default_cache_root},
    media::{DateSelection, FilterMode},
    metadata_store,
    persistence::{MediaDatabase, PanelWidths},
    scan,
};
use ferrocull_devices::{ScannedFile, Source};
use iced::{
    Subscription, Task, Theme,
    advanced::widget::{
        operate,
        operation::{
            focusable::{focus_next, focus_previous, unfocus},
            scope,
        },
    },
    keyboard::{Event as KeyboardEvent, Key, Modifiers, key::Named},
    task::sipper,
};

use crate::{
    media_view::{BurstStatus, MediaView, TagState, ViewParams},
    messages::{
        Message, Panel, Popover, ScanEvent, Section, Step, compare as compare_msg, profile::HookId,
    },
    motion::{self, Reveal},
    undo, views,
    widgets::is_modifier,
};

/// Transient status-bar message. Errors render in the error ink; action
/// echoes (rating/label/tag/undo feedback) render in the normal text color.
enum StatusMessage {
    Error(String),
    Echo(String),
}

/// Tracks which ingest panel sections are expanded (present = expanded).
#[derive(Debug, Clone)]
struct SectionState(HashSet<Section>);

impl SectionState {
    fn is_expanded(&self, section: Section) -> bool {
        self.0.contains(&section)
    }

    fn toggle(&mut self, section: Section) {
        if !self.0.remove(&section) {
            self.0.insert(section);
        }
    }

    fn with_defaults() -> Self {
        Self(HashSet::from([
            Section::Destination,
            Section::Rename,
            Section::JobCode,
        ]))
    }
}

/// What an "All" tag command pressed mid-scan does to the frames the same scan
/// streams in afterwards. Both commands cover every later arrival, so the
/// window stays open until the scan settles. Only one direction can be open:
/// the most recent press decides.
///
/// The active filter does not narrow the window: a frame it hides still
/// arrives tagged or untagged, although Tag all skips the hidden frames that
/// were loaded at the press. Arrivals record no undo entry, so undoing the
/// command restores only the frames present at the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ArrivalsWindow {
    #[default]
    Closed,
    Tag,
    Untag,
}

impl ArrivalsWindow {
    /// Keeps this window open while a scan is in flight and closes it
    /// otherwise: an "All" command pressed with no scan running has no
    /// arrivals to cover.
    fn only_during_scan(self, scan_in_flight: bool) -> Self {
        if scan_in_flight { self } else { Self::Closed }
    }

    /// The tag state a frame arriving from a scan lands in, given the `stored`
    /// tag held under its fingerprint.
    fn tag_for_arrival(self, stored: bool, is_ingested: bool) -> bool {
        match self {
            // An open window carries the command over every frame the scan
            // produces, ingested ones and ones the filter hides included.
            Self::Tag => true,
            Self::Untag => false,
            // A tag stored against an already-ingested frame is stale: a crash
            // landed between recording the ingest and clearing the tag.
            // Resurrecting it would re-ingest the frame.
            Self::Closed => stored && !is_ingested,
        }
    }
}

const PANEL_MIN_WIDTH: f32 = 150.0;
const PANEL_MAX_WIDTH: f32 = 600.0;

/// Pluralization suffix for a count: empty for exactly one, `"s"` otherwise.
fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `n` with its unit, as the status bar and the date headers word it.
pub(crate) fn file_count(n: usize) -> String {
    format!("{n} file{}", plural(n))
}

/// Max scan events drained into one [`Message::ScanBatch`]. The pipeline emits
/// two events per file, so this caps a batch at ~128 files — large enough to
/// collapse the per-event rebuild storm, small enough to keep progress
/// responsive.
const SCAN_BATCH_LIMIT: usize = 256;

struct ThumbnailProgress {
    total: usize,
    completed: usize,
}

struct IngestProgress {
    total_files: usize,
    files_completed: usize,
    /// Primary media bytes only; extras and XMP writes advance the file count.
    total_bytes: u64,
    bytes_copied: u64,
    /// How many backup destinations the ingest started with. The list can be
    /// edited while it runs.
    backups: usize,
}

/// State for full-screen preview mode. Created on enter, dropped on exit.
struct PreviewState {
    index: usize,
    /// Used to detect navigation on close (scroll grid to new position).
    opened_at: usize,
    view_state: crate::widgets::ViewState,
}

/// State for compare mode. Created on enter, dropped on exit.
struct CompareState {
    /// Left/top pane -- the "keeper".
    select_index: usize,
    /// Right/bottom pane -- the "challenger".
    candidate_index: usize,
    active_pane: compare_msg::Pane,
    sync_zoom: bool,
    select_view_state: crate::widgets::ViewState,
    candidate_view_state: crate::widgets::ViewState,
    layout: compare_msg::Layout,
}

enum ViewMode {
    Grid,
    Preview(PreviewState),
    Compare(CompareState),
}

/// State for the Settings popup overlay. Created on open, dropped on close.
/// Committed values live on [`Ferrocull`]; this holds only transient UI state
/// and the destructive changes staged for confirmation.
pub(crate) struct SettingsState {
    /// Thumbnail resolution staged awaiting confirmation (destructive: clears
    /// and regenerates the thumbnail cache). `None` when nothing is staged.
    pub(crate) pending_thumbnail_resolution: Option<u32>,
    /// Cache directory staged awaiting confirmation (destructive: moves files).
    pub(crate) pending_cache_dir: Option<PathBuf>,
    /// A cache relocation is running; its confirm control stays disabled until
    /// the move settles.
    pub(crate) cache_move_in_flight: bool,
}

impl SettingsState {
    fn new() -> Self {
        Self {
            pending_thumbnail_resolution: None,
            pending_cache_dir: None,
            cache_move_in_flight: false,
        }
    }
}

/// The single active modal overlay, if any. Exactly one modal shows at a time,
/// so holding them in one `Option` makes that exclusivity structural rather
/// than a property of guard order in `handle_key_press`.
enum Modal {
    Settings(SettingsState),
    IngestFailures,
    Shortcuts,
}

/// The user's filter/sort/grouping choices — the source of truth for what the
/// grid shows. A distinct struct so `config.params()` borrows only these
/// fields, leaving `&mut self.media` free at rebuild/insert sites.
///
/// The durable subset (persisted across launches) lives in the embedded
/// [`ViewPrefs`]; the selection sets below are session-only and never
/// persisted. Burst *expansion* is not here — `MediaView` owns it, since only
/// its burst re-keying logic can keep it consistent.
struct ViewConfig {
    /// Durable prefs restored at startup and written back on change.
    view: ViewPrefs,
    selected_sources: BTreeSet<PathBuf>,
    selected_dates: Option<DateSelection>,
    selected_ratings: BTreeSet<i8>,
    selected_color_labels: BTreeSet<Option<ColorLabel>>,
}

impl ViewConfig {
    /// Seed the view from persisted durable prefs. Selection sets start empty —
    /// they reference session-specific content and are never persisted.
    fn from_prefs(mut view: ViewPrefs) -> Self {
        view.thumbnail_size = views::thumbnails::clamp_thumbnail_size(view.thumbnail_size);
        Self {
            view,
            selected_sources: BTreeSet::new(),
            selected_dates: None,
            selected_ratings: BTreeSet::new(),
            selected_color_labels: BTreeSet::new(),
        }
    }

    /// Borrow the config as [`ViewParams`] for a `MediaView` operation.
    fn params(&self) -> ViewParams<'_> {
        ViewParams {
            sort_order: self.view.sort_order,
            filter_mode: self.view.filter_mode,
            new_only: self.view.new_only,
            hide_rejected: self.view.hide_rejected,
            group_raw_jpeg: self.view.group_raw_jpeg,
            group_bursts: self.view.group_bursts,
            expand_bursts: self.view.expand_bursts,
            selected_sources: &self.selected_sources,
            selected_dates: self.selected_dates,
            selected_ratings: &self.selected_ratings,
            selected_color_labels: &self.selected_color_labels,
        }
    }

    /// The stackable filter axes. The empty-view indicator and Clear Filters
    /// must agree on what counts as a filter, so both lists live here —
    /// `clear_filters` resets exactly the axes this checks.
    fn has_active_filters(&self) -> bool {
        self.view.filter_mode != FilterMode::default()
            || self.view.new_only
            || self.view.hide_rejected
            || self.selected_dates.is_some()
            || !self.selected_ratings.is_empty()
            || !self.selected_color_labels.is_empty()
    }

    fn clear_filters(&mut self) {
        self.view.filter_mode = FilterMode::default();
        self.view.new_only = false;
        self.view.hide_rejected = false;
        self.selected_dates = None;
        self.selected_ratings.clear();
        self.selected_color_labels.clear();
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "TEA pattern requires flat state struct with independent toggle flags"
)]
#[expect(
    clippy::multiple_inherent_impl,
    reason = "impl blocks split across feature child modules (grid, sources, filters, etc.)"
)]
struct Ferrocull {
    /// Owns the media items and every index derived from them (sorted view,
    /// bursts, burst expansion, RAW+JPEG hiding, render-cache version).
    media: MediaView,
    /// The user's filter/sort/grouping choices, passed to `MediaView` as
    /// [`ViewParams`].
    config: ViewConfig,
    /// The active modal overlay (Settings, ingest failures, or shortcuts),
    /// present only while one is open (rendered as a top overlay layer over the
    /// dimmed grid). At most one is ever open.
    modal: Option<Modal>,
    /// Committed theme preference (source of truth for persistence; mirrored
    /// into the render-time cache via `theme::set_preference`).
    theme_preference: ferrocull_core::ThemePreference,
    /// Committed grid thumbnail resolution (longest edge, px), fed into the
    /// thumbnail scan.
    thumbnail_resolution: u32,
    /// Committed cache root override. `None` uses the platform default
    /// (`cache::default_cache_root`); the resolved root is
    /// [`Self::cache_root`].
    cache_dir: Option<PathBuf>,
    selected: BTreeSet<usize>,
    sources: Vec<Source>,
    photos_dest: String,
    videos_dest: String,
    photo_pattern: String,
    video_pattern: String,
    /// App-level rename patterns the user saved for reuse, most-recent first.
    saved_patterns: Vec<String>,
    ingest_progress: Option<IngestProgress>,
    /// Per-file failures from the last ingest (shown in the status bar until
    /// the next ingest; expandable into a details popup with retry).
    last_ingest_failures: Vec<crate::messages::FailureInfo>,
    /// Transient status message shown in status bar: errors (profile save, DB)
    /// and action echoes (rating/label/tag/undo feedback).
    status_message: Option<StatusMessage>,
    /// Bounded stack of undoable grid metadata mutations (Ctrl+Z).
    undo_stack: undo::Stack,
    thumbnail_progress: Option<ThumbnailProgress>,
    scan_jobs_in_flight: usize,
    thumbnail_jobs_in_flight: usize,
    scanning: bool,
    /// What Tag All / Untag All fired mid-scan does to the frames still
    /// streaming in, which belong to the set the photographer just tagged or
    /// cleared wholesale. Closed as soon as no scan is in flight.
    arrivals_window: ArrivalsWindow,
    job_code: String,
    job_code_history: JobCodeHistory,
    backup_destinations: Vec<PathBuf>,
    profiles: Vec<NamedProfile>,
    current_profile: Option<String>,
    profile_name_input: String,
    /// In the order they were added, which is the order they run in.
    hooks: BTreeMap<HookId, Hook>,
    next_hook_id: HookId,
    delete_after_ingest: bool,
    /// The seam for culling metadata (rating, color label) and ingest history.
    /// Sync reads and writes are acceptable: `SQLite` WAL writes are sub-ms for
    /// local storage, well under iced's 16ms frame budget.
    metadata: metadata_store::Store,
    sections: SectionState,
    expanded_years: BTreeSet<i16>,
    expanded_months: BTreeSet<(i16, i8)>,
    /// Shared thumbnail disk cache, opened once at startup. Cloned into each
    /// blocking thumbnail-load task so no task re-opens the cache (a `dirs`
    /// lookup + `create_dir_all` per thumbnail otherwise).
    thumbnail_cache: Arc<ThumbnailCache>,
    /// Shared on-disk cache of extracted full-screen preview JPEGs, opened once
    /// at startup. Distinct from `preview_cache` (in-memory GPU allocations).
    preview_disk_cache: Arc<PreviewCache>,
    loaded_thumbs: HashMap<PathBuf, iced::widget::image::Handle>,
    /// Item indices whose thumbnails are currently in the load window (viewport
    /// plus overscan). Drives which thumbnails load and which are evicted as the
    /// grid scrolls — the update-side replacement for the old per-cell sensors.
    thumb_window: HashSet<usize>,
    /// Set when a scan batch reported freshly-cached thumbnails, so the next
    /// window reconcile retries loading every in-window thumbnail that is now on
    /// disk (not just cells that just entered the window).
    thumb_generation_dirty: bool,
    hovered_thumbnail: Option<usize>,
    hovered_star: Option<i8>,
    focused_index: Option<usize>,
    modifiers: Modifiers,
    sources_panel: Reveal,
    ingest_panel: Reveal,
    popover: Option<Popover>,
    /// How far the open popover or dialog has faded in.
    float: Reveal,
    reduce_motion: bool,
    /// When the frame being drawn was asked for, which places what moves.
    now: Instant,
    window_size: iced::Size,
    panel_widths: PanelWidths,
    /// Whether compare mode and the preview show the info strip beneath the
    /// photo. One flag for both views, persisted, so a photographer who culls
    /// with settings visible never re-opens it.
    info_strip_open: bool,
    preview_cache: HashMap<PathBuf, iced::widget::image::Allocation>,
    /// In-flight preview requests, keyed by path and tagged with generation.
    preview_loading: HashMap<PathBuf, u64>,
    /// Monotonic generation to discard stale async preview loads.
    preview_generation: u64,
    view_mode: ViewMode,
    /// Current date for "Today"/"Yesterday" headers. Updated on each message.
    today: jiff::civil::Date,
    /// OS window scale factor, tracked via `window::Event::Rescaled` — the
    /// thumbnail grid floors cell widths to whole physical pixels with it.
    window_scale: f32,
    /// Tracked absolute y offset of the thumbnail scrollable, kept in sync via
    /// the scrollable's `on_scroll` (drags, keyboard, and programmatic scrolls).
    grid_scroll_y: f32,
    /// Width the grid lays its columns out against, reported by the sensor
    /// wrapping the grid (`None` until the first layout). Drives row math and
    /// resize re-anchoring.
    grid_area_width: Option<f32>,
    /// Display ordinal of the card whose row is pinned at the viewport top.
    /// Updated when the user scrolls; reflows re-anchor to it unchanged, so a
    /// resize drag keeps pinning the same card (and resizing back restores it).
    grid_anchor: usize,
    /// Media index of the focused card a width resize follows, held until the
    /// next viewport report, which carries the post-resize heights. iced sends
    /// no report while the content fits its viewport, so the follow can outlive
    /// the resize: it stores the card rather than its ordinal, and applies only
    /// while that card keeps the focus. A scroll, anchor pin, or thumbnail
    /// reflow the app makes itself drops it.
    grid_pending_follow: Option<usize>,
    /// Last seen scrollable viewport height, to tell user scrolls from clamps.
    grid_viewport_height: f32,
    /// Last seen scrollable content height, to tell user scrolls from clamps.
    grid_content_height: f32,
    /// Fractional carry for hi-res wheels: whole line steps move a row, the
    /// remainder accumulates toward the next.
    grid_wheel_lines: f32,
    /// Memoized grid row model. The row starts only change when the media view,
    /// sort/grouping, or derived column geometry change, but `on_scroll` fires
    /// many times per second, so this caches the `O(items)` `sections` walk to
    /// keep a scroll frame from rebuilding it. Held behind an `Rc` so the hot path
    /// hands out a cheap refcount bump instead of cloning the row vector.
    grid_rows_cache: Option<(GridRowsKey, Rc<[views::thumbnails::RowStart]>)>,
    /// Bumped on every thumbnail size slider change, so a settle timer can tell
    /// whether the change it was started for is still the latest one.
    thumbnail_size_generation: u64,
    /// The generation of the slider change still waiting to settle, or `None`
    /// once it has. While a change is pending, the thumbnail load window is not
    /// reconciled and the preference is not written.
    thumbnail_size_pending: Option<u64>,
    /// Fractional carry for hi-res wheels stepping the thumbnail size: whole
    /// notches resize the grid, the remainder accumulates toward the next.
    thumbnail_size_wheel_lines: f32,
}

/// Invalidation key for [`Ferrocull::grid_rows`]'s memoized row model. Captures
/// everything the row starts depend on: the media view (`media_version`), the
/// section layout (`ascending`, `grouped`), and the column geometry
/// (`width_bits`, `scale_bits`, `thumbnail_size`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GridRowsKey {
    media_version: u64,
    ascending: bool,
    grouped: bool,
    width_bits: u32,
    scale_bits: u32,
    thumbnail_size: u32,
}

impl Default for Ferrocull {
    fn default() -> Self {
        let data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Ferrocull");
        Self::open(&data_dir.join("ferrocull.db"))
    }
}

impl Ferrocull {
    /// The startup state restored from the database at `db_path`.
    fn open(db_path: &std::path::Path) -> Self {
        let db = match MediaDatabase::open(db_path) {
            Ok(db) => db,
            Err(e) => {
                tracing::error!(
                    path = %db_path.display(),
                    "cannot open database: {e} — the file may be corrupt, move or delete it then relaunch"
                );
                panic!("cannot open database at {}: {e}", db_path.display());
            }
        };
        let metadata = metadata_store::Store::new(db);
        let profiles = metadata.profiles();
        let job_code_history = JobCodeHistory::from_codes(metadata.job_code_history());
        let settings = metadata.settings();

        // Apply the persisted theme preference before the first frame so it
        // opens with the correct appearance rather than the OS-detected one.
        let theme_preference = settings.preferences.theme;
        crate::theme::set_preference(theme_preference);

        let thumbnail_resolution = settings.preferences.thumbnail_resolution;
        let cache_dir = settings.preferences.cache_dir.clone();
        let cache_root = cache_dir
            .clone()
            .or_else(default_cache_root)
            .expect("cache root unresolved");

        // Opened once here and shared (via `Arc`) into every blocking load task.
        // A failure to create the cache directory would leave thumbnails
        // unloadable for the whole session, so fail loudly at boot like the DB
        // rather than degrade to a permanently blank grid.
        let thumbnail_cache = Arc::new(
            ThumbnailCache::open_in_root(&cache_root)
                .unwrap_or_else(|e| panic!("cannot open thumbnail cache: {e}")),
        );
        let preview_disk_cache = Arc::new(
            PreviewCache::open_in_root(&cache_root)
                .unwrap_or_else(|e| panic!("cannot open preview cache: {e}")),
        );

        Self {
            media: MediaView::new(),
            config: ViewConfig::from_prefs(settings.view),
            modal: None,
            theme_preference,
            thumbnail_resolution,
            cache_dir,
            selected: BTreeSet::new(),
            sources: Vec::new(),
            photos_dest: settings.ingest.photos_dest.to_string_lossy().into_owned(),
            videos_dest: settings.ingest.videos_dest.to_string_lossy().into_owned(),
            photo_pattern: settings.ingest.photo_pattern,
            video_pattern: settings.ingest.video_pattern,
            saved_patterns: settings.saved_patterns,
            ingest_progress: None,
            last_ingest_failures: Vec::new(),
            status_message: None,
            undo_stack: undo::Stack::default(),
            thumbnail_progress: None,
            scan_jobs_in_flight: 0,
            thumbnail_jobs_in_flight: 0,
            arrivals_window: ArrivalsWindow::default(),
            scanning: false,
            job_code: String::new(),
            job_code_history,
            backup_destinations: settings.ingest.backup_destinations,
            profiles,
            current_profile: None,
            profile_name_input: String::new(),
            next_hook_id: HookId(settings.post_ingest_hooks.len()),
            hooks: (0..).map(HookId).zip(settings.post_ingest_hooks).collect(),
            delete_after_ingest: settings.delete_after_ingest,
            metadata,
            sections: SectionState::with_defaults(),
            expanded_years: BTreeSet::new(),
            expanded_months: BTreeSet::new(),
            thumbnail_cache,
            preview_disk_cache,
            loaded_thumbs: HashMap::new(),
            thumb_window: HashSet::new(),
            thumb_generation_dirty: false,
            hovered_thumbnail: None,
            hovered_star: None,
            focused_index: None,
            modifiers: Modifiers::default(),
            sources_panel: Reveal::new(true, motion::PANEL),
            ingest_panel: Reveal::new(false, motion::PANEL),
            popover: None,
            float: Reveal::new(false, motion::FLOAT),
            reduce_motion: settings.preferences.reduce_motion,
            now: Instant::now(),
            window_size: iced::window::Settings::default().size,
            panel_widths: settings.panel_widths,
            info_strip_open: settings.info_strip_open,
            preview_cache: HashMap::new(),
            preview_loading: HashMap::new(),
            preview_generation: 0,
            view_mode: ViewMode::Grid,
            today: jiff::ZonedDateTime::now().date(),
            window_scale: 1.0,
            grid_scroll_y: 0.0,
            grid_area_width: None,
            grid_anchor: 0,
            grid_pending_follow: None,
            grid_viewport_height: 0.0,
            grid_content_height: 0.0,
            grid_wheel_lines: 0.0,
            grid_rows_cache: None,
            thumbnail_size_generation: 0,
            thumbnail_size_pending: None,
            thumbnail_size_wheel_lines: 0.0,
        }
    }
}

fn theme(_state: &Ferrocull) -> Theme {
    crate::theme::resolve_theme()
}

fn toggle_set<T: Ord>(set: &mut BTreeSet<T>, item: T) {
    if !set.remove(&item) {
        set.insert(item);
    }
}

impl Ferrocull {
    fn panel(&self, panel: Panel) -> &Reveal {
        match panel {
            Panel::Left => &self.sources_panel,
            Panel::Right => &self.ingest_panel,
        }
    }

    /// Which popover or dialog is open, to notice when another one opens.
    fn floating(&self) -> (Option<Popover>, Option<std::mem::Discriminant<Modal>>) {
        (
            self.popover,
            self.modal.as_ref().map(std::mem::discriminant),
        )
    }

    /// Whether a dialog or a full-screen view lies over the grid and its bars.
    fn is_grid_covered(&self) -> bool {
        self.modal.is_some() || !matches!(self.view_mode, ViewMode::Grid)
    }

    /// Give the keys to a neighbour of the control that has them, among those of
    /// the surface that holds the keyboard. From none, the first or the last one
    /// takes them.
    fn step_control(&self, step: Step) -> Task<Message> {
        let surface = if self.modal.is_some() {
            window::DIALOG_ID
        } else if self.popover.is_some() {
            views::toolbar::MENU_ID
        } else {
            window::BARS_ID
        };
        match step {
            Step::Next => operate(scope(surface.into(), focus_next())),
            Step::Previous => operate(scope(surface.into(), focus_previous())),
        }
    }

    /// Drag the edge of `panel` to `width`, as far as the grid's room allows.
    fn resize_panel(&mut self, panel: Panel, width: f32) {
        // In a narrow window the panels show narrower than they were set to be.
        // The drag starts from what shows, or the edge would leave the pointer.
        let (left, right) = window::open_panel_widths(self);
        if self.sources_panel.is_shown() {
            self.panel_widths.left = left;
        }
        if self.ingest_panel.is_shown() {
            self.panel_widths.right = right;
        }
        let (shown, beside) = match panel {
            Panel::Left => (left, right),
            Panel::Right => (right, left),
        };
        let room = window::panel_room(self.window_size.width, beside);
        // A panel squeezed below its least width stays there until there is room.
        let narrowest = PANEL_MIN_WIDTH.min(shown);
        let widest = room.clamp(narrowest, PANEL_MAX_WIDTH);
        let dragged = width.clamp(narrowest, widest);
        match panel {
            Panel::Left => self.panel_widths.left = dragged,
            Panel::Right => self.panel_widths.right = dragged,
        }
    }

    fn float_shown(&self) -> f32 {
        self.float.amount(self.now)
    }

    fn is_moving(&self) -> bool {
        [&self.sources_panel, &self.ingest_panel, &self.float]
            .iter()
            .any(|reveal| reveal.is_moving(self.now))
    }

    fn first_index(&self) -> Option<usize> {
        self.media.first_index(self.config.view.ascending)
    }

    fn last_index(&self) -> Option<usize> {
        self.media.last_index(self.config.view.ascending)
    }

    fn adjacent_index(&self, current: usize, forward: bool) -> Option<usize> {
        self.media.adjacent_index(
            current,
            forward,
            self.config.view.ascending,
            self.config.view.sort_order,
        )
    }

    fn ordinal_position(&self, item_idx: usize) -> Option<usize> {
        self.media
            .ordinal_position(item_idx, self.config.view.ascending)
    }

    /// How an item's burst membership reads to the photographer, for the views
    /// that mark it.
    fn burst_status(&self, item_idx: usize) -> Option<BurstStatus> {
        self.media.burst_status(
            item_idx,
            self.config.view.ascending,
            self.config.view.sort_order,
        )
    }

    /// The logical group to fan out to: collapsed-burst members plus RAW+JPEG siblings.
    fn group_of(&self, idx: usize) -> Vec<usize> {
        self.media.group_of(
            idx,
            self.config.view.group_bursts,
            self.config.view.group_raw_jpeg,
        )
    }

    /// Whether the item and every burst/pair member have `rating`.
    fn group_has_rating(&self, idx: usize, rating: i8) -> bool {
        self.group_of(idx)
            .iter()
            .all(|&member| self.media.item(member).rating == rating)
    }

    /// Whether the item and every burst/pair member have `label`.
    fn group_has_color_label(&self, idx: usize, label: Option<ColorLabel>) -> bool {
        self.group_of(idx)
            .iter()
            .all(|&member| self.media.item(member).color_label == label)
    }

    /// Tag state of what a grid cell stands for, over the same group the tag
    /// keystroke fans out to.
    fn tag_state(&self, idx: usize) -> TagState {
        self.media.tag_state(
            idx,
            &self.selected,
            self.config.view.group_bursts,
            self.config.view.group_raw_jpeg,
        )
    }

    /// How many files a grid cell stands for: a folded burst's frames, and the
    /// JPEG hidden behind a RAW.
    fn files_behind(&self, idx: usize) -> usize {
        let view = &self.config.view;
        self.media
            .files_behind(idx, view.group_bursts, view.group_raw_jpeg)
    }

    /// Show an action echo (rating/label/tag/undo feedback) in the status bar.
    fn echo(&mut self, message: String) {
        self.status_message = Some(StatusMessage::Echo(message));
    }

    /// Show an error in the status bar.
    fn error(&mut self, message: String) {
        self.status_message = Some(StatusMessage::Error(message));
    }

    /// Filename of item `idx` for status echoes.
    fn display_name(&self, idx: usize) -> String {
        self.media
            .item(idx)
            .path
            .file_name()
            .expect("item path has no filename")
            .to_string_lossy()
            .into_owned()
    }

    /// Snapshots the persisted working settings and writes them to the store.
    /// Called at every mutation site of a persisted field.
    fn persist_settings(&mut self) {
        let settings = AppSettings {
            ingest: IngestConfig {
                photos_dest: PathBuf::from(&self.photos_dest),
                videos_dest: PathBuf::from(&self.videos_dest),
                photo_pattern: self.photo_pattern.clone(),
                video_pattern: self.video_pattern.clone(),
                backup_destinations: self.backup_destinations.clone(),
            },
            post_ingest_hooks: self.hooks.values().cloned().collect(),
            delete_after_ingest: self.delete_after_ingest,
            preferences: Preferences {
                theme: self.theme_preference,
                reduce_motion: self.reduce_motion,
                thumbnail_resolution: self.thumbnail_resolution,
                cache_dir: self.cache_dir.clone(),
            },
            view: self.config.view,
            saved_patterns: self.saved_patterns.clone(),
            panel_widths: self.panel_widths,
            info_strip_open: self.info_strip_open,
        };
        self.metadata.set_settings(&settings);
    }

    /// The open Settings popup's transient state, when Settings is the active
    /// modal.
    fn settings(&self) -> Option<&SettingsState> {
        match &self.modal {
            Some(Modal::Settings(s)) => Some(s),
            _ => None,
        }
    }

    /// Mutable access to the open Settings popup's transient state, when
    /// Settings is the active modal.
    fn settings_mut(&mut self) -> Option<&mut SettingsState> {
        match &mut self.modal {
            Some(Modal::Settings(s)) => Some(s),
            _ => None,
        }
    }

    /// The resolved cache root: the configured override, else the platform
    /// default. Used to display and relocate the cache.
    fn cache_root(&self) -> Option<PathBuf> {
        self.cache_dir.clone().or_else(default_cache_root)
    }

    /// A thumbnail scan is running (source scan or thumbnail regeneration),
    /// which holds cache handles and stalls destructive settings changes.
    fn scan_in_flight(&self) -> bool {
        self.scanning || self.thumbnail_jobs_in_flight > 0
    }

    fn handle_thumbnail_cached(&mut self) {
        if let Some(ref mut progress) = self.thumbnail_progress {
            progress.completed += 1;
            if progress.completed >= progress.total && self.thumbnail_jobs_in_flight == 0 {
                self.thumbnail_progress = None;
            }
        }
    }
}

/// Open folder picker and map result to message.
fn pick_folder<F>(mapper: F) -> Task<Message>
where
    F: FnOnce(Option<PathBuf>) -> Message + Send + 'static,
{
    Task::perform(
        async { rfd::AsyncFileDialog::new().pick_folder().await },
        move |result| mapper(result.map(|h| h.path().to_path_buf())),
    )
}

/// Adapts a [`ScannedFile`] to the core scan pipeline's input contract and
/// carries it back through [`scan::Event::ExifLoaded`] for item construction.
struct ScanFile(ScannedFile);

impl scan::Input for ScanFile {
    fn path(&self) -> &std::path::Path {
        &self.0.path
    }

    fn category(&self) -> FileCategory {
        self.0.media_type
    }

    fn xmp_sidecar(&self) -> Option<&std::path::Path> {
        self.0.xmp_sidecar.as_deref()
    }
}

/// Spawn sipper that extracts EXIF first (creating items), then generates
/// thumbnails, writing them through the shared [`ThumbnailCache`].
fn spawn_thumbnail_sipper(
    files: Vec<ScannedFile>,
    thumbnail_resolution: u32,
    cache: Arc<ThumbnailCache>,
) -> Task<Message> {
    let thumb_sipper = sipper(async move |mut sender| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

        rayon::spawn(move || {
            let inputs = files.into_iter().map(ScanFile).collect();
            scan::run(
                inputs,
                thumbnail_resolution,
                Some(cache.as_ref()),
                |event| {
                    // A send error means the sipper task is gone (UI closed or scan
                    // superseded), so the event has nowhere to go.
                    drop(tx.send(event));
                },
            );
        });

        // The pipeline fires two events per file across many rayon threads.
        // Draining the channel in batches and forwarding one message per drain
        // collapses that firehose into a single `update` pass per batch, so the
        // grid rebuilds O(batches) times during ingest instead of O(events).
        let mut buf = Vec::new();
        while rx.recv_many(&mut buf, SCAN_BATCH_LIMIT).await > 0 {
            let batch: Vec<ScanEvent> = buf
                .drain(..)
                .map(|event| match event {
                    scan::Event::ExifLoaded {
                        file,
                        capture_time,
                        capture_settings,
                        xmp,
                    } => ScanEvent::ExifLoaded {
                        file: Box::new(file.0),
                        capture_time,
                        capture_settings: Box::new(capture_settings),
                        xmp,
                    },
                    scan::Event::ThumbnailReady { path, result } => {
                        ScanEvent::ThumbnailCached(path, result.map_err(|e| e.to_string()))
                    }
                })
                .collect();
            sender.send(batch).await;
        }
    });

    Task::sip(thumb_sipper, Message::ScanBatch, |()| {
        Message::ThumbnailsComplete
    })
}

fn boot() -> (Ferrocull, Task<Message>) {
    // `Ferrocull::default` applies the persisted theme preference (via
    // `theme::set_preference`), seeding the theme cache synchronously so the
    // first frame opens with the correct appearance.
    let state = Ferrocull::default();
    let task = sources::scan_storage_task();
    (state, task)
}

/// Freedesktop application ID. Must stay in sync with the basename of
/// `assets/<APP_ID>.desktop` and of the installed icon: compositors match a
/// window to its desktop entry by this string, and a mismatch costs the dock
/// icon and window grouping.
#[cfg(target_os = "linux")]
const APP_ID: &str = "io.github.ferrocull.Ferrocull";

/// # Errors
/// Returns an error if the iced application fails to initialize or run.
pub fn run() -> iced::Result {
    let app = iced::application(boot, update, window::view)
        .title("Ferrocull")
        .window(window_settings())
        .theme(theme)
        .subscription(subscription)
        .default_font(crate::fonts::SANS);
    crate::fonts::ALL
        .into_iter()
        .fold(app, iced::Application::font)
        .run()
}

#[cfg(target_os = "linux")]
fn window_settings() -> iced::window::Settings {
    iced::window::Settings {
        min_size: Some(window::MIN_SIZE),
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: APP_ID.to_owned(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(not(target_os = "linux"))]
fn window_settings() -> iced::window::Settings {
    iced::window::Settings {
        min_size: Some(window::MIN_SIZE),
        ..Default::default()
    }
}

/// What a key event that no widget took says to the application.
pub(crate) fn key_message(event: KeyboardEvent) -> Option<Message> {
    match event {
        // A held Space, Enter or Escape acts once. What it acted on may be gone by
        // the first repeat, which would then open the preview or drop the focus.
        KeyboardEvent::KeyPressed {
            key: Key::Named(Named::Space | Named::Enter | Named::Escape),
            repeat: true,
            ..
        }
        | KeyboardEvent::KeyReleased { .. } => None,
        // No shortcut is a modifier alone.
        KeyboardEvent::KeyPressed { key, .. } if is_modifier(&key) => None,
        KeyboardEvent::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        } => Some(Message::KeyPressed {
            key,
            modified_key,
            modifiers,
        }),
        KeyboardEvent::ModifiersChanged(modifiers) => Some(Message::ModifiersChanged(modifiers)),
    }
}

fn subscription(state: &Ferrocull) -> Subscription<Message> {
    let tick = iced::time::every(Duration::from_mins(1)).map(|_| Message::Tick);
    let devices = Subscription::run(devices::device_events);
    let window = iced::window::events().filter_map(|(id, event)| match event {
        iced::window::Event::Opened { size, .. } => Some(Message::WindowOpened(id, size)),
        iced::window::Event::Resized(size) => Some(Message::WindowResized(size)),
        iced::window::Event::Rescaled(scale) => Some(Message::WindowScaleChanged(scale)),
        _ => None,
    });
    let frames = if state.is_moving() {
        iced::window::frames().map(|_| Message::Frame)
    } else {
        Subscription::none()
    };
    Subscription::batch([tick, devices, window, frames])
}

fn update(state: &mut Ferrocull, message: Message) -> Task<Message> {
    state.now = Instant::now();
    let floating = state.floating();
    let covered = state.is_grid_covered();
    let task = dispatch(state, message);
    // Preview, compare and dialogs cover the toolbar, so nothing it opened stays.
    if state.is_grid_covered() {
        state.popover = None;
    }
    let now_floating = state.floating();
    if now_floating != floating && now_floating != (None, None) {
        state.float = Reveal::new(false, motion::FLOAT);
        state.float.set(true, state.now, state.reduce_motion);
    }
    // What covers the grid stops presses but no keys, so a control or a text
    // field beneath would go on answering them.
    let release = if state.is_grid_covered() && !covered {
        operate(unfocus())
    } else {
        Task::none()
    };
    // Any message may be the one that ends the scan, so the arrivals window
    // closes here rather than at a single scan-completion site.
    if !state.scan_in_flight() {
        state.arrivals_window = ArrivalsWindow::Closed;
    }
    // Every message may have moved the scroll offset, resized the grid, or
    // changed the visible set, so reconcile which thumbnails should be loaded
    // after the state has settled. It is a cheap no-op when nothing relevant
    // changed (no cells entered or left the window).
    let sync = state.reconcile_thumbnail_window();
    Task::batch([task, sync, release])
}

#[expect(
    clippy::too_many_lines,
    reason = "TEA dispatch: delegates to sub-functions, remaining arms are async result handlers"
)]
fn dispatch(state: &mut Ferrocull, message: Message) -> Task<Message> {
    match message {
        Message::Compare(msg) => compare::update(state, msg),
        Message::Grid(msg) => grid::update(state, msg),
        Message::Sources(msg) => sources::update(state, msg),
        Message::Destination(msg) => destination::update(state, msg),
        Message::Filters(msg) => filters::update(state, msg),
        Message::Preview(msg) => preview::update(state, msg),
        Message::Profile(msg) => profile::update(state, msg),
        Message::Settings(msg) => settings::update(state, msg),

        Message::ToggleSection(section) => {
            state.sections.toggle(section);
            Task::none()
        }
        Message::ToggleShortcuts => {
            state.modal = if matches!(state.modal, Some(Modal::Shortcuts)) {
                None
            } else {
                Some(Modal::Shortcuts)
            };
            Task::none()
        }
        Message::ToggleInfoStrip => {
            state.info_strip_open = !state.info_strip_open;
            state.persist_settings();
            Task::none()
        }
        Message::TogglePanel(panel) => {
            let (now, reduced) = (state.now, state.reduce_motion);
            let reveal = match panel {
                Panel::Left => &mut state.sources_panel,
                Panel::Right => &mut state.ingest_panel,
            };
            reveal.set(!reveal.is_shown(), now, reduced);
            Task::none()
        }
        Message::PopoverShown(popover) => {
            state.popover = popover;
            Task::none()
        }
        Message::ControlsReleased => {
            state.popover = None;
            operate(scope(window::BARS_ID.into(), unfocus()))
        }
        Message::PanelResized(panel, width) => {
            state.resize_panel(panel, width);
            Task::none()
        }
        Message::PanelResizeEnd => {
            state.persist_settings();
            Task::none()
        }
        Message::KeyPressed {
            ref key,
            ref modified_key,
            modifiers,
        } => {
            if let Some(step) = state.step(key, modified_key, modifiers) {
                return state.step_control(step);
            }
            // Applied now rather than queued: iced handles every key that waits
            // before anything a task publishes, so the next one would still read
            // the Focus and the view from before this press.
            let messages = state.handle_key_press(key, modified_key, modifiers);
            Task::batch(messages.into_iter().map(|meant| dispatch(state, meant)))
        }
        Message::ModifiersChanged(modifiers) => {
            state.modifiers = modifiers;
            Task::none()
        }

        Message::ScanBatch(events) => {
            for event in events {
                match event {
                    ScanEvent::ExifLoaded {
                        file,
                        capture_time,
                        capture_settings,
                        xmp,
                    } => {
                        state.handle_exif_loaded(
                            *file,
                            capture_time,
                            *capture_settings,
                            xmp.as_ref(),
                        );
                    }
                    ScanEvent::ThumbnailCached(path, result) => {
                        if let Err(error) = result {
                            tracing::warn!(path = %path.display(), %error, "thumbnail generation failed");
                        }
                        state.handle_thumbnail_cached();
                        // A newly-cached thumbnail is now loadable from disk, so
                        // the next reconcile must retry every in-window thumbnail.
                        state.thumb_generation_dirty = true;
                    }
                }
            }
            Task::none()
        }
        Message::ScanComplete(files) => state.handle_scan_complete(files),
        Message::ThumbnailsComplete => {
            state.thumbnail_jobs_in_flight = state.thumbnail_jobs_in_flight.saturating_sub(1);
            if state.thumbnail_jobs_in_flight == 0 {
                state.thumbnail_progress = None;
            }
            state.rebuild_view();
            // Seed focus onto the first card once a scan settles so the first
            // arrow press moves rather than being swallowed to seed focus.
            if state.focused_index.is_none() {
                state.focused_index = state.first_index();
            }
            Task::none()
        }
        Message::IngestProgressUpdate(snapshot) => {
            if let Some(ref mut dl) = state.ingest_progress {
                dl.files_completed = snapshot.files_completed;
                dl.bytes_copied = snapshot.bytes_copied;
            }
            Task::none()
        }
        Message::IngestComplete(result, post_ingest) => {
            state.handle_ingest_complete(&result, post_ingest)
        }
        Message::PreviewLoaded(generation, path, result) => {
            // Generation mismatch means we navigated away; discard stale result.
            if generation != state.preview_generation {
                state.preview_loading.remove(&path);
                return Task::none();
            }
            match result {
                Ok(jpeg) => {
                    let handle = iced::widget::image::Handle::from_bytes(jpeg);
                    iced::widget::image::allocate(handle).map(move |alloc| {
                        Message::PreviewAllocated(generation, path.clone(), alloc)
                    })
                }
                Err(e) => {
                    tracing::warn!(path = %path.display(), "preview extraction failed: {e}");
                    state.preview_loading.remove(&path);
                    Task::none()
                }
            }
        }
        Message::PreviewAllocated(generation, path, result) => {
            state.preview_loading.remove(&path);
            if generation != state.preview_generation {
                return Task::none();
            }
            match result {
                Ok(allocation) => {
                    state.preview_cache.insert(path, allocation);
                }
                Err(e) => {
                    tracing::warn!(path = %path.display(), "preview GPU allocation failed: {e}");
                }
            }
            Task::none()
        }
        Message::ThumbnailLoaded(path, handle) => {
            state.loaded_thumbs.insert(path, handle);
            Task::none()
        }
        Message::Tick => {
            state.today = jiff::ZonedDateTime::now().date();
            // Storage device changes arrive via the `device_events`
            // subscription; the tick only refreshes the date and OS theme.
            Task::perform(
                tokio::task::spawn_blocking(crate::theme::detect_os_is_dark),
                |r| Message::OsThemeDetected(r.unwrap_or(false)),
            )
        }
        Message::OsThemeDetected(is_dark) => {
            crate::theme::set_os_is_dark(is_dark);
            Task::none()
        }
        Message::WindowOpened(id, size) => {
            state.window_size = size;
            iced::window::scale_factor(id).map(Message::WindowScaleChanged)
        }
        Message::WindowScaleChanged(scale) => {
            // Scale changes cell width at constant grid width, so the same
            // re-anchor keeps the top row pinned.
            match state.grid_area_width {
                Some(width) if (scale - state.window_scale).abs() > f32::EPSILON => {
                    state.window_scale = scale;
                    state.reanchor_grid(width)
                }
                _ => {
                    state.window_scale = scale;
                    Task::none()
                }
            }
        }
        Message::WindowResized(size) => {
            state.window_size = size;
            // The menu would no longer be where it opened.
            state.popover = None;
            Task::none()
        }
        Message::HooksComplete | Message::Frame | Message::Noop => Task::none(),
        Message::SourcesRefreshed(storage_devices) => {
            state.handle_sources_refreshed(storage_devices);
            Task::none()
        }
        Message::MountResult(device_path, result) => {
            state.handle_mount_result(&device_path, result);
            Task::none()
        }
        Message::UnmountResult(device_path, result) => {
            state.handle_unmount_result(&device_path, result);
            Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ferrocull_core::{
        AppSettings, FileCategory, Preferences,
        media::{CaptureSettings, CaptureTime, Item, SortOrder},
        metadata_store,
        persistence::MediaDatabase,
        xmp::Metadata,
    };
    use ferrocull_devices::ScannedFile;
    use iced::{
        Event, Point, Size,
        futures::{FutureExt, StreamExt},
        keyboard::{Key, Modifiers, key::Named},
        mouse, touch,
    };

    use super::{ArrivalsWindow, Ferrocull, Modal, ViewMode, dispatch, update, window};
    use crate::{
        headless,
        messages::{FailureInfo, Message, Panel, Popover, ScanEvent, filters, grid, settings},
        motion::{self, Reveal},
    };

    /// An app holding the frames `a`, `b` and `c`, in that order, with its
    /// database and caches in `dir`.
    pub(super) fn app(dir: &tempfile::TempDir) -> Ferrocull {
        let db_path = dir.path().join("ferrocull.db");
        metadata_store::Store::new(MediaDatabase::open(&db_path).unwrap()).set_settings(
            &AppSettings {
                preferences: Preferences {
                    cache_dir: Some(dir.path().join("cache")),
                    ..Preferences::default()
                },
                ..AppSettings::default()
            },
        );

        let mut state = Ferrocull::open(&db_path);
        state.config.selected_sources.insert(PathBuf::from("/src"));
        for (name, second) in [("a", 0), ("b", 60), ("c", 120)] {
            let item = Item {
                path: PathBuf::from(format!("/src/{name}")),
                size: 0,
                media_type: FileCategory::Raw,
                capture_time: CaptureTime::new(jiff::Timestamp::from_second(second).unwrap(), 0),
                capture_settings: CaptureSettings::default(),
                is_ingested: false,
                jpeg_pair: None,
                paired: Vec::new(),
                sidecars: Vec::new(),
                xmp_sidecar: None,
                rating: 0,
                color_label: None,
            };
            state.media.insert(item, &state.config.params());
        }
        state
    }

    /// Delivers `item` as a scan does, with what its XMP sidecar holds.
    pub(super) fn arrive(state: &mut Ferrocull, item: Item, xmp: Option<Metadata>) {
        let event = ScanEvent::ExifLoaded {
            file: Box::new(ScannedFile {
                path: item.path,
                size: item.size,
                media_type: item.media_type,
                paired: item.paired,
                sidecars: item.sidecars,
                xmp_sidecar: item.xmp_sidecar,
            }),
            capture_time: item.capture_time,
            capture_settings: Box::new(item.capture_settings),
            xmp,
        };
        drop(dispatch(state, Message::ScanBatch(vec![event])));
    }

    #[test]
    fn a_cell_counts_every_file_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        assert_eq!(state.files_behind(2), 1);

        // Two frames within moments of `c` fold into a burst with it, and one
        // of them hides a JPEG.
        let c = state.media.item(2).clone();
        for (name, jpeg_pair) in [("d", None), ("e", Some(PathBuf::from("/src/e.jpg")))] {
            let mut item = c.clone();
            item.path.set_file_name(name);
            item.jpeg_pair = jpeg_pair;
            state.media.insert(item, &state.config.params());
        }
        let mut jpeg = c;
        jpeg.path.set_file_name("e.jpg");
        jpeg.media_type = FileCategory::Photo;
        state.media.insert(jpeg, &state.config.params());
        assert_eq!(state.files_behind(2), 4);

        state.config.view.group_bursts = false;
        state.rebuild_view();
        assert_eq!(state.files_behind(2), 1);
        assert_eq!(state.files_behind(4), 2, "a RAW and its JPEG");
    }

    /// Whatever covers the toolbar, or may take the button away, closes what it
    /// opened.
    #[tokio::test]
    async fn a_popover_never_outlives_the_toolbar() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for leaving in [
            Message::Grid(grid::Message::OpenPreview(0)),
            Message::Settings(settings::Message::Open),
            Message::WindowResized(Size::new(1600.0, 900.0)),
        ] {
            drop(update(
                &mut state,
                Message::PopoverShown(Some(Popover::Filter)),
            ));
            assert_eq!(state.popover, Some(Popover::Filter));
            drop(update(&mut state, leaving.clone()));
            assert_eq!(state.popover, None, "after {leaving:?}");
            state.modal = None;
            state.view_mode = ViewMode::Grid;
        }
    }

    #[test]
    fn an_all_command_with_no_scan_in_flight_opens_no_window() {
        for direction in [ArrivalsWindow::Tag, ArrivalsWindow::Untag] {
            assert_eq!(direction.only_during_scan(false), ArrivalsWindow::Closed);
        }
    }

    #[test]
    fn an_all_command_during_a_scan_opens_its_own_direction() {
        for direction in [ArrivalsWindow::Tag, ArrivalsWindow::Untag] {
            assert_eq!(direction.only_during_scan(true), direction);
        }
    }

    #[test]
    fn a_closed_window_restores_the_stored_tag() {
        assert!(ArrivalsWindow::Closed.tag_for_arrival(true, false));
        assert!(!ArrivalsWindow::Closed.tag_for_arrival(false, false));
    }

    #[test]
    fn a_closed_window_drops_the_stale_tag_of_an_ingested_frame() {
        assert!(!ArrivalsWindow::Closed.tag_for_arrival(true, true));
    }

    /// Both windows cover every frame the scan produces, whatever the frame
    /// arrived holding: that is what "All" promised at press time.
    #[test]
    fn an_open_window_overrides_the_stored_tag() {
        for is_ingested in [false, true] {
            for stored in [false, true] {
                assert!(ArrivalsWindow::Tag.tag_for_arrival(stored, is_ingested));
                assert!(!ArrivalsWindow::Untag.tag_for_arrival(stored, is_ingested));
            }
        }
    }

    /// The app in a window, driven by keys and presses alone.
    struct Driven {
        state: Ferrocull,
        window: headless::Window,
        /// Loading a photograph asks for one.
        runtime: tokio::runtime::Runtime,
        /// What tasks have published for the next turn.
        waiting: Vec<Message>,
    }

    impl Driven {
        fn new(dir: &tempfile::TempDir, size: Size) -> Self {
            let mut driven = Self {
                state: app(dir),
                window: headless::Window::new(size),
                runtime: tokio::runtime::Runtime::new().unwrap(),
                waiting: Vec::new(),
            };
            driven.state.reduce_motion = true;
            driven.run(vec![Message::WindowResized(size)]);
            driven
        }

        /// One turn of iced: `events` go to one view, then the messages that wait
        /// are handled, those of a task behind them left for the next turn, and
        /// last the widget operations run on the view built anew. Returns what the
        /// view published.
        fn turn(&mut self, events: &[Event], at: Option<Point>) -> Vec<String> {
            let runtime = self.runtime.handle().clone();
            let _guard = runtime.enter();
            let (sent, _) = self.window.events(window::view(&self.state), events, at);
            let names = sent.iter().map(|m| format!("{m:?}")).collect();
            let mut messages = std::mem::take(&mut self.waiting);
            messages.extend(sent);
            let mut operations = Vec::new();
            for message in messages {
                let task = update(&mut self.state, message);
                let Some(mut actions) = iced_runtime::task::into_stream(task) else {
                    continue;
                };
                while let Some(Some(action)) = actions.next().now_or_never() {
                    match action {
                        iced_runtime::Action::Output(next) => self.waiting.push(next),
                        iced_runtime::Action::Widget(operation) => operations.push(operation),
                        _ => {}
                    }
                }
            }
            for operation in operations {
                self.window.operate(window::view(&self.state), operation);
            }
            names
        }

        /// Takes turns until nothing waits.
        fn settle(&mut self) {
            while !self.waiting.is_empty() {
                self.turn(&[], None);
            }
        }

        fn run(&mut self, messages: Vec<Message>) {
            self.waiting.extend(messages);
            self.settle();
        }

        fn send(&mut self, event: Event, at: Option<Point>) {
            self.send_together(&[event], at);
        }

        /// Sends `events` in one turn, and nothing more until all is handled.
        fn send_together(&mut self, events: &[Event], at: Option<Point>) -> Vec<String> {
            let sent = self.turn(events, at);
            self.settle();
            sent
        }

        /// What the user would find on the screen.
        fn shown(&mut self) -> String {
            let keys = self.window.keys(window::view(&self.state)).focused;
            let state = &self.state;
            format!(
                "ring {keys:?}, focus {:?}, tagged {:?}, preview {}, dialog {}, menu {:?}, \
                 sources {}, ratings {:?}, sort {:?}",
                state.focused_index,
                state.selected,
                matches!(state.view_mode, ViewMode::Preview(_)),
                state.modal.is_some(),
                state.popover,
                state.sources_panel.is_shown(),
                state.config.selected_ratings,
                state.config.view.sort_order,
            )
        }

        fn press(&mut self, keys: &[Named]) {
            for &key in keys {
                self.send(headless::key_press(key), None);
            }
        }

        /// Whether a control or a text field has the keys.
        fn has_keys(&mut self) -> bool {
            let count = self.window.keys(window::view(&self.state));
            count.focused.is_some()
        }

        /// Presses down the open Ingest panel until a text field has the keys, and
        /// says where that is.
        fn press_a_field(&mut self) -> Point {
            let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
            (60..700_u16)
                .step_by(6)
                .map(|y| Point::new(1250.0, f32::from(y)))
                .find(|&at| {
                    self.send(press.clone(), Some(at));
                    self.has_keys()
                })
                .expect("no text field in the Ingest panel")
        }

        fn walk(&mut self, container: &'static str) -> Vec<String> {
            self.window.walk(|| window::view(&self.state), container)
        }
    }

    const WINDOW: Size = Size::new(1400.0, 800.0);

    /// A filter set from the keyboard, and the photographs again right after.
    #[test]
    fn a_control_in_the_bars_gives_the_keys_back_to_the_photographs() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.sources_panel = Reveal::new(false, motion::PANEL);
        app.state.focused_index = Some(0);

        // Past the Sources button and four file types, the unrated.
        app.press(&[Named::Tab; 6]);
        app.press(&[Named::Enter]);
        assert!(app.state.config.selected_ratings.contains(&0));
        app.press(&[Named::Enter]);
        assert!(app.state.config.selected_ratings.is_empty());

        app.press(&[Named::Escape]);
        assert!(!app.has_keys());
        assert_eq!(app.state.focused_index, Some(0), "Escape moved the focus");

        app.press(&[Named::Tab, Named::ArrowRight]);
        assert!(!app.has_keys());
        assert_eq!(app.state.focused_index, Some(1));
        app.press(&[Named::Space]);
        assert!(matches!(app.state.view_mode, ViewMode::Preview(_)));
    }

    #[test]
    fn a_menu_opened_by_key_returns_the_keys_to_its_button() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.focused_index = Some(0);
        let back = headless::key_event(Key::Named(Named::Tab), Modifiers::SHIFT, false);
        // Ingest, Settings, View.
        for _ in 0..3 {
            app.send(back.clone(), None);
        }
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View));

        app.press(&[Named::ArrowDown, Named::ArrowDown, Named::Space]);
        assert_eq!(app.state.config.view.sort_order, SortOrder::Rating);
        app.press(&[Named::Escape]);
        assert_eq!(app.state.popover, None);
        assert!(app.has_keys());
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View));
        assert_eq!(app.state.focused_index, Some(0), "a key moved the focus");
    }

    #[test]
    fn settings_hold_the_keys_until_they_close() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.focused_index = Some(0);
        let back = headless::key_event(Key::Named(Named::Tab), Modifiers::SHIFT, false);
        app.send(back.clone(), None);
        app.send(back, None);
        app.press(&[Named::Enter]);
        assert!(app.state.settings().is_some());
        assert!(!app.has_keys(), "the button beneath still has the keys");

        // The close button, the three themes, then Reduce motion.
        let reduced = app.state.reduce_motion;
        app.press(&[Named::Tab; 5]);
        app.press(&[Named::Space]);
        assert_eq!(app.state.reduce_motion, !reduced);

        app.press(&[Named::ArrowUp; 4]);
        app.press(&[Named::Enter]);
        assert!(app.state.modal.is_none());
        // Still held, Enter must not open the preview behind the dialog.
        let held = headless::key_event(Key::Named(Named::Enter), Modifiers::NONE, true);
        app.send(held, None);
        assert!(matches!(app.state.view_mode, ViewMode::Grid));
    }

    #[test]
    fn tab_reaches_every_control_of_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.run(vec![Message::Settings(settings::Message::Open)]);
        let resting = [
            "Settings(Close)",
            "Settings(ThemeChanged(Auto))",
            "Settings(ThemeChanged(Dark))",
            "Settings(ThemeChanged(Light))",
            "Settings(ReduceMotionToggled)",
            "Settings(ThumbnailResolutionSelected(256))",
            "Settings(ThumbnailResolutionSelected(512))",
            "Settings(BrowseCacheDir)",
        ];
        assert_eq!(app.walk(window::DIALOG_ID), resting);

        let settings = app.state.settings_mut().unwrap();
        settings.pending_thumbnail_resolution = Some(512);
        settings.pending_cache_dir = Some("/elsewhere".into());
        let asking = app.walk(window::DIALOG_ID);
        let (rebuild, move_cache) = (&asking[7..9], &asking[10..]);
        assert_eq!(
            rebuild,
            [
                "Settings(ConfirmThumbnailResolution)",
                "Settings(CancelThumbnailResolution)"
            ]
        );
        assert_eq!(
            move_cache,
            ["Settings(ConfirmCacheDir)", "Settings(CancelCacheDir)"]
        );

        // Neither can start during a scan.
        app.state.scanning = true;
        let waiting = app.walk(window::DIALOG_ID);
        assert_eq!(waiting.len(), asking.len() - 2, "{waiting:?}");
        assert!(waiting.iter().all(|sent| !sent.contains("Confirm")));
    }

    #[test]
    fn tab_reaches_the_files_that_failed_to_ingest() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.selected.insert(0);
        app.state.last_ingest_failures = vec![FailureInfo {
            source: app.state.media.item(0).path.clone(),
            error: String::new(),
            rendered_dest: None,
        }];
        let toggle = "Destination(ToggleIngestFailures)";
        assert_eq!(app.walk(window::BARS_ID).last().unwrap(), toggle);

        app.state.modal = Some(Modal::IngestFailures);
        assert_eq!(
            app.walk(window::DIALOG_ID),
            [toggle, "Destination(RetryFailedIngest)"]
        );
        app.state.ingest_progress = Some(super::IngestProgress {
            total_files: 1,
            files_completed: 0,
            total_bytes: 1,
            bytes_copied: 0,
            backups: 0,
        });
        assert_eq!(app.walk(window::DIALOG_ID), [toggle], "Retry is disabled");
    }

    #[test]
    fn tab_reaches_the_close_button_of_the_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.run(vec![Message::ToggleShortcuts]);
        assert_eq!(app.walk(window::DIALOG_ID), ["ToggleShortcuts"]);
    }

    /// Opening a panel narrows the toolbar, which then shows fewer filters and
    /// other buttons. The one that was pressed must not lose the keys.
    #[test]
    fn a_panel_button_keeps_the_keys_when_the_toolbar_changes() {
        for (held, panel) in [
            (Modifiers::NONE, Panel::Left),
            (Modifiers::SHIFT, Panel::Right),
        ] {
            for width in [900.0, 1024.0, 1400.0] {
                let dir = tempfile::tempdir().unwrap();
                let mut app = Driven::new(&dir, Size::new(width, 768.0));
                app.state.focused_index = Some(0);
                let tab = headless::key_event(Key::Named(Named::Tab), held, false);
                app.send(tab, None);
                let shown = app.state.panel(panel).is_shown();
                for expected in [!shown, shown] {
                    app.press(&[Named::Enter]);
                    let now = app.state.panel(panel).is_shown();
                    assert_eq!(now, expected, "{panel:?} at {width}");
                }
                assert!(matches!(app.state.view_mode, ViewMode::Grid));
            }
        }
    }

    /// A text field has the keys after a press on it, until Tab or a view that
    /// covers it takes them.
    #[test]
    fn a_text_field_gives_the_keys_up() {
        let dir = tempfile::tempdir().unwrap();
        for leave in [
            headless::key_press(Named::Tab),
            shift_tab(),
            headless::key_press(Named::Enter),
        ] {
            let mut app = Driven::new(&dir, WINDOW);
            app.state.focused_index = Some(0);
            app.state.ingest_panel = Reveal::new(true, motion::PANEL);
            app.press_a_field();
            let unbound = headless::key_event(Key::Named(Named::Tab), Modifiers::CTRL, false);
            app.send(unbound, None);
            assert!(app.has_keys(), "Ctrl+Tab took the keys from the field");
            app.send(leave.clone(), None);
            let kept = app.window.keys(window::view(&app.state)).focused;
            if leave == headless::key_press(Named::Enter) {
                assert!(matches!(app.state.view_mode, ViewMode::Preview(_)));
                assert_eq!(kept, None);
            } else {
                // Not one of the fields, which come after the bars.
                assert!(
                    kept.is_some_and(|at| at < 23),
                    "{leave:?} gave {kept:?} the keys"
                );
                assert!(app.send_together(&[letter("t")], None)[0].starts_with("KeyPressed"));
            }
        }
    }

    /// After a press of the pointer, Space and Enter no longer act on the control
    /// the keyboard was at.
    #[test]
    fn a_press_ends_the_walk() {
        let dir = tempfile::tempdir().unwrap();
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let mut app = Driven::new(&dir, WINDOW);
        app.press(&[Named::Tab]);
        assert!(app.has_keys());
        app.send(press.clone(), Some(Point::new(700.0, 500.0)));
        assert!(!app.has_keys());

        app.run(vec![Message::PopoverShown(Some(Popover::View))]);
        app.press(&[Named::ArrowDown, Named::ArrowDown]);
        assert!(app.has_keys());
        app.send(press, HEADING);
        assert_eq!(app.state.popover, Some(Popover::View), "a press beside it");
        assert!(!app.has_keys());
    }

    #[test]
    fn space_enter_and_escape_do_not_repeat() {
        let held = |key| {
            let Event::Keyboard(event) = headless::key_event(key, Modifiers::NONE, true) else {
                unreachable!("a key event")
            };
            super::key_message(event).is_some()
        };
        for key in [Named::Space, Named::Enter, Named::Escape] {
            assert!(!held(Key::Named(key)), "{key:?}");
        }
        assert!(held(Key::Named(Named::ArrowRight)));
        assert!(held(Key::Character("3".into())));
    }

    #[test]
    fn a_held_escape_acts_once() {
        let dir = tempfile::tempdir().unwrap();
        let held = || headless::key_event(Key::Named(Named::Escape), Modifiers::NONE, true);
        let mut app = Driven::new(&dir, WINDOW);
        app.state.focused_index = Some(0);

        app.press(&[Named::Tab, Named::Escape]);
        app.send(held(), None);
        assert!(!app.has_keys());
        assert_eq!(app.state.focused_index, Some(0), "after the ring");

        let back = headless::key_event(Key::Named(Named::Tab), Modifiers::SHIFT, false);
        for _ in 0..3 {
            app.send(back.clone(), None);
        }
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View));
        app.press(&[Named::Escape]);
        app.send(held(), None);
        assert_eq!(app.state.popover, None);
        assert!(app.has_keys(), "the button of the menu lost the ring");
        assert_eq!(app.state.focused_index, Some(0), "after a menu");

        app.run(vec![Message::Settings(settings::Message::Open)]);
        app.press(&[Named::Escape]);
        app.send(held(), None);
        assert!(app.state.modal.is_none());
        assert_eq!(app.state.focused_index, Some(0), "after a dialog");
    }

    /// iced's text field takes the keys on a left press only, so another button
    /// must not take them away: the next letter would mark the photograph.
    #[test]
    fn a_right_press_leaves_a_text_field_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.focused_index = Some(0);
        app.state.ingest_panel = Reveal::new(true, motion::PANEL);
        let field = app.press_a_field();
        for button in [mouse::Button::Right, mouse::Button::Middle] {
            let press = Event::Mouse(mouse::Event::ButtonPressed(button));
            app.send(press, Some(field));
            assert!(app.has_keys(), "{button:?}");
            let letter = headless::key_event(Key::Character("t".into()), Modifiers::NONE, false);
            app.send(letter, None);
            assert!(app.state.selected.is_empty(), "{button:?}: t tagged");
        }
    }

    #[test]
    fn a_touch_takes_the_keys_from_a_control() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.press(&[Named::Tab]);
        assert!(app.has_keys());
        let position = Point::new(700.0, 500.0);
        let touch = Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(0),
            position,
        });
        app.send(touch, Some(position));
        assert!(!app.has_keys());
    }

    #[test]
    fn a_press_outside_a_menu_opened_by_key_leaves_its_button_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        let back = headless::key_event(Key::Named(Named::Tab), Modifiers::SHIFT, false);
        for _ in 0..3 {
            app.send(back.clone(), None);
        }
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View));

        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        app.send(press, Some(Point::new(700.0, 500.0)));
        assert_eq!(app.state.popover, None);
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View), "the ring moved");
    }

    #[test]
    fn a_tab_that_arrives_with_the_preview_gives_no_control_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Driven::new(&dir, WINDOW);
        app.state.focused_index = Some(0);
        app.send_together(&together(&[Named::Space, Named::Tab]), None);
        assert!(matches!(app.state.view_mode, ViewMode::Preview(_)));
        assert!(!app.has_keys());
    }

    fn together(keys: &[Named]) -> Vec<Event> {
        keys.iter().map(|&key| headless::key_press(key)).collect()
    }

    fn letter(typed: &str) -> Event {
        headless::key_event(Key::Character(typed.into()), Modifiers::NONE, false)
    }

    fn shift_tab() -> Event {
        headless::key_event(Key::Named(Named::Tab), Modifiers::SHIFT, false)
    }

    fn button(button: mouse::Button) -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(button))
    }

    /// Where on the toolbar a click makes `is_found` hold.
    fn on_the_toolbar(start: impl Fn() -> Driven, is_found: impl Fn(&Driven) -> bool) -> Point {
        let points = (0..1400_u16)
            .step_by(20)
            .map(|x| Point::new(x.into(), 32.0));
        let mut found = points.filter(|&at| {
            let mut app = start();
            app.send_together(&[button(mouse::Button::Left), release()], Some(at));
            is_found(&app)
        });
        found.next().expect("nothing on the toolbar does it")
    }

    fn release() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    fn tap(position: Point) -> Vec<Event> {
        let id = touch::Finger(0);
        vec![
            Event::Touch(touch::Event::FingerPressed { id, position }),
            Event::Touch(touch::Event::FingerLifted { id, position }),
        ]
    }

    /// The photograph `a` in focus, and the ring moved on by `tabs`.
    fn on_the_bars(dir: &tempfile::TempDir, tabs: usize) -> Driven {
        let mut app = Driven::new(dir, WINDOW);
        app.state.focused_index = Some(0);
        app.press(&vec![Named::Tab; tabs]);
        app
    }

    fn on_the_view_button(dir: &tempfile::TempDir) -> Driven {
        let mut app = on_the_bars(dir, 0);
        for _ in 0..3 {
            app.send(shift_tab(), None);
        }
        app
    }

    /// The dialog `modal`, with the ring on the control that sends `name`.
    fn on_a_dialog(dir: &tempfile::TempDir, modal: Modal, name: &str) -> Driven {
        let mut app = on_the_bars(dir, 0);
        app.state.selected.insert(0);
        app.state.last_ingest_failures = vec![FailureInfo {
            source: app.state.media.item(0).path.clone(),
            error: String::new(),
            rendered_dest: None,
        }];
        app.state.modal = Some(modal);
        if let Some(settings) = app.state.settings_mut() {
            settings.pending_cache_dir = Some("/elsewhere".into());
        }
        let controls = app.walk(window::DIALOG_ID);
        let at = controls.iter().position(|sent| sent == name).unwrap();
        app.press(&vec![Named::Tab; at + 1]);
        app
    }

    /// What `sent` does to the controls. The rest shows on the screen, and a click
    /// made late sends more than a slow one.
    fn act(mut sent: Vec<String>) -> Vec<String> {
        let shows = ["PopoverShown(None)", "ControlsReleased", "Grid("];
        sent.retain(|sent| !shows.iter().any(|shown| sent.starts_with(shown)));
        sent
    }

    /// Two of the `presses`, for every pair of them, on what `start` gives. In turns
    /// that follow each other they do what they do when made slowly. In one turn
    /// they do too, or the first alone acts. Two rules hold for the pointer: a press
    /// beside an open menu closes it, and one on the photographs, not made slowly,
    /// still gives `b` the focus.
    #[track_caller]
    fn assert_pairs(start: impl Fn() -> Driven, presses: &[(Event, Option<Point>)]) {
        for (first, at) in presses {
            let mut alone = start();
            let (on_dialog, on_menu) = (alone.state.modal.is_some(), alone.state.popover.is_some());
            let sent_alone = alone.send_together(std::slice::from_ref(first), *at);
            let shown_alone = alone.shown();
            for (second, then_at) in presses {
                let pair = [first.clone(), second.clone()];
                let mut slow = start();
                slow.send(first.clone(), *at);
                let then = slow.send_together(&pair[1..], *then_at);
                let sent_slow = [sent_alone.clone(), then].concat();
                let shown_slow = slow.shown();

                let mut turns = start();
                turns.turn(&pair[..1], *at);
                assert_eq!(turns.shown(), shown_alone, "the first turn of {pair:?}");
                turns.turn(&pair[1..], *then_at);
                assert_eq!(turns.shown(), shown_slow, "two turns of {pair:?}");

                let mut together = start();
                let sent = together.turn(&pair, at.or(*then_at));
                let got = (act(sent), together.shown());
                let is_click = matches!(second, Event::Mouse(_));
                if is_click && on_menu {
                    assert_eq!(together.state.popover, None, "{pair:?} in one turn");
                }
                let is_first_alone = if is_click && !on_dialog && !on_menu {
                    got.0 == act(sent_alone.clone()) && together.state.focused_index == Some(1)
                } else {
                    got == (act(sent_alone.clone()), shown_alone.clone())
                };
                assert!(
                    got == (act(sent_slow), shown_slow) || is_first_alone,
                    "{pair:?} in one turn: {got:?}"
                );
            }
        }
    }

    /// A point on the photographs, beside any menu or dialog.
    const OUTSIDE: Option<Point> = Some(Point::new(500.0, 600.0));
    /// A point on the photograph `b`.
    const ON_B: Option<Point> = Some(Point::new(500.0, 96.0));
    /// The heading of the View menu.
    const HEADING: Option<Point> = Some(Point::new(1160.0, 77.0));

    fn presses() -> Vec<(Event, Option<Point>)> {
        let keys = [Named::Tab, Named::Enter, Named::Escape, Named::ArrowDown];
        let keys = keys.map(headless::key_press).into_iter();
        keys.chain([letter("t")])
            .map(|key| (key, None))
            .chain([(button(mouse::Button::Left), ON_B)])
            .collect()
    }

    fn on_an_open_menu(dir: &tempfile::TempDir) -> Driven {
        let mut app = on_the_view_button(dir);
        app.press(&[Named::Enter]);
        assert_eq!(app.state.popover, Some(Popover::View));
        app
    }

    #[test]
    fn two_quick_presses_on_the_bars_act_as_two_slow_ones_or_as_one() {
        let dir = tempfile::tempdir().unwrap();
        for tabs in [0, 6] {
            assert_pairs(|| on_the_bars(&dir, tabs), &presses());
        }
        assert_pairs(|| on_the_view_button(&dir), &presses());
    }

    #[test]
    fn two_quick_presses_on_a_menu_act_as_two_slow_ones_or_as_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_pairs(|| on_an_open_menu(&dir), &presses());
        let on_a_choice = || {
            let mut app = on_an_open_menu(&dir);
            app.press(&[Named::ArrowDown, Named::ArrowDown]);
            app
        };
        assert_pairs(on_a_choice, &presses());
        let by_pointer = || {
            let mut app = on_the_bars(&dir, 0);
            app.run(vec![Message::PopoverShown(Some(Popover::View))]);
            app
        };
        assert_pairs(by_pointer, &presses());
    }

    #[test]
    fn two_quick_presses_on_a_dialog_act_as_two_slow_ones_or_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let on_move = || {
            let settings = Modal::Settings(super::SettingsState::new());
            on_a_dialog(&dir, settings, "Settings(ConfirmCacheDir)")
        };
        assert_pairs(on_move, &presses());
        let shortcuts = || {
            let mut app = on_the_bars(&dir, 0);
            app.state.modal = Some(Modal::Shortcuts);
            app
        };
        assert_pairs(shortcuts, &presses());
    }

    #[test]
    fn enter_and_space_on_its_button_close_a_menu() {
        let dir = tempfile::tempdir().unwrap();
        for key in [Named::Enter, Named::Space] {
            let mut app = on_an_open_menu(&dir);
            app.press(&[key]);
            assert_eq!(app.state.popover, None, "{key:?}");
            assert!(app.has_keys(), "{key:?} took the ring from the button");
        }
    }

    #[test]
    fn only_a_left_press_takes_the_ring() {
        let dir = tempfile::tempdir().unwrap();
        let on_a_choice = || {
            let mut app = on_an_open_menu(&dir);
            app.press(&[Named::ArrowDown]);
            app
        };
        for other in [mouse::Button::Right, mouse::Button::Middle] {
            let events = [headless::key_press(Named::Tab), button(other)];
            for (mut app, at) in [(on_the_bars(&dir, 0), OUTSIDE), (on_a_choice(), HEADING)] {
                app.send_together(&events, at);
                assert!(app.has_keys(), "{other:?} with a Tab");
                app.send(button(other), at);
                assert!(app.has_keys(), "{other:?}");
            }
        }
    }

    #[test]
    fn a_held_enter_does_not_keep_the_next_key_away() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Modal::Settings(super::SettingsState::new());
        let mut app = on_a_dialog(&dir, settings, "Settings(ConfirmCacheDir)");
        let held = headless::key_event(Key::Named(Named::Enter), Modifiers::NONE, true);
        app.send_together(&[held, headless::key_press(Named::Escape)], None);
        assert!(app.state.modal.is_none());
    }

    #[test]
    fn a_click_does_not_overtake_the_key_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let click = button(mouse::Button::Left);
        let orders: [&[&[Event]]; 2] = [
            &[&[letter("3"), click.clone()]],
            &[&[letter("3")], std::slice::from_ref(&click)],
        ];
        for batches in orders {
            let mut app = on_the_bars(&dir, 0);
            for events in batches {
                app.turn(events, ON_B);
            }
            let ratings = [0, 1, 2].map(|idx| app.state.media.item(idx).rating);
            assert_eq!(ratings, [3, 0, 0]);
            assert_eq!(app.state.focused_index, Some(1));
        }

        for tabs in [0, 6] {
            let mut app = on_the_bars(&dir, tabs);
            app.send_together(&[click.clone(), letter("t")], ON_B);
            assert_eq!(app.state.selected, [1].into(), "after {tabs} Tabs");
        }
    }

    /// The first key acts on the control, and the click after it on the photograph
    /// or the field, which then has the next key.
    #[test]
    fn a_click_that_arrives_with_a_key_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let click = button(mouse::Button::Left);
        let keys = [Named::Tab, Named::Escape, Named::Enter].map(headless::key_press);
        for key in keys.into_iter().chain([letter("t")]) {
            for press in [vec![click.clone()], tap(ON_B.unwrap())] {
                let mut app = on_the_bars(&dir, 1);
                app.send_together(&[vec![key.clone()], press.clone()].concat(), ON_B);
                assert!(!app.has_keys(), "{key:?} left a ring");
                app.send(letter("3"), None);
                assert_eq!(app.state.media.item(1).rating, 3, "{key:?}, {press:?}");
            }

            let mut typing = on_the_bars(&dir, 1);
            typing.state.ingest_panel = Reveal::new(true, motion::PANEL);
            let field = typing.press_a_field();
            typing.send(click.clone(), OUTSIDE);
            typing.press(&[Named::Tab]);
            typing.send_together(&[key.clone(), click.clone()], Some(field));
            let typed = typing.send_together(&[letter("3")], None);
            assert!(!typed[0].starts_with("KeyPressed"), "{key:?}: {typed:?}");
        }
    }

    /// The keys the menu leaves alone reach the view beneath it after the press, so
    /// neither may act there.
    #[test]
    fn a_press_beside_a_menu_only_closes_it_whatever_key_came_first() {
        let dir = tempfile::tempdir().unwrap();
        let on_ingest = on_the_toolbar(
            || on_the_bars(&dir, 0),
            |app| app.state.ingest_panel.is_shown(),
        );
        let click = [button(mouse::Button::Left), release()];
        let keys = [Named::Enter, Named::Space, Named::ArrowDown, Named::Escape];
        for key in keys
            .map(headless::key_press)
            .into_iter()
            .chain([letter("3")])
        {
            for at in [on_ingest, ON_B.unwrap()] {
                let (click, tap) = (click.to_vec(), tap(at));
                let twice = [&click, &tap].map(|press| [press.clone(), press.clone()].concat());
                for press in [click, tap].into_iter().chain(twice) {
                    let mut app = on_an_open_menu(&dir);
                    let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
                    let events = [vec![key.clone(), moved], press].concat();
                    app.send_together(&events, Some(at));
                    assert_eq!(app.state.popover, None, "{events:?}");
                    assert!(!app.state.ingest_panel.is_shown(), "{events:?}");
                    assert_eq!(app.state.focused_index, Some(0), "{events:?}");
                    assert_eq!(app.state.media.item(0).rating, 0, "{events:?}");
                }
            }
        }
    }

    /// A press on a text field gives it the keys, and the button of the menu that a
    /// key opened with it gives them up.
    #[test]
    fn one_control_has_the_keys_after_a_menu_key_and_a_press_on_a_field() {
        let dir = tempfile::tempdir().unwrap();
        let on_view = || {
            let mut app = on_the_view_button(&dir);
            app.state.ingest_panel = Reveal::new(true, motion::PANEL);
            app
        };
        let field = on_view().press_a_field();
        let mut app = on_view();
        let click = button(mouse::Button::Left);
        app.send_together(&[headless::key_press(Named::Enter), click], Some(field));
        let typed = app.send_together(&[letter("3")], None);
        assert!(!typed[0].starts_with("KeyPressed"), "{typed:?}");
        let sent = app.send_together(&[headless::key_press(Named::Enter)], None);
        assert!(
            !sent.iter().any(|sent| sent.starts_with("Popover")),
            "{sent:?}"
        );
    }

    /// The panels leave the toolbar room for every filter, but the open Filter menu
    /// stays, and with it a way to close it.
    #[test]
    fn a_menu_stays_when_the_toolbar_has_room_for_what_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        let click = [button(mouse::Button::Left), release()];
        let dragged = || {
            let mut app = Driven::new(&dir, Size::new(1200.0, 768.0));
            app.state.focused_index = Some(0);
            let moved = |x| {
                let position = Point::new(x, 400.0);
                (
                    Event::Mouse(mouse::Event::CursorMoved { position }),
                    Some(position),
                )
            };
            app.send(click[0].clone(), Some(Point::new(260.0, 400.0)));
            app.send(moved(250.0).0, moved(250.0).1);
            app.press(&[Named::Tab; 6]);
            app.press(&[Named::Enter]);
            assert_eq!(app.state.popover, Some(Popover::Filter));
            app.send(moved(150.0).0, moved(150.0).1);
            app.send(release(), moved(150.0).1);
            app
        };
        let toggled = || {
            let start = || {
                let mut app = on_the_bars(&dir, 0);
                app.state.ingest_panel = Reveal::new(true, motion::PANEL);
                app
            };
            let on_filter = |app: &Driven| app.state.popover == Some(Popover::Filter);
            let at = on_the_toolbar(start, on_filter);
            let mut app = start();
            let hide = headless::key_event(Key::Character("g".into()), Modifiers::COMMAND, false);
            app.send_together(&[&[hide], click.as_slice()].concat(), Some(at));
            assert!(on_filter(&app) && !app.state.ingest_panel.is_shown());
            app
        };
        for mut app in [dragged(), toggled()] {
            app.send_together(&click, OUTSIDE);
            assert_eq!(app.state.popover, None);
            app.send_together(&click, ON_B);
            assert_eq!(app.state.focused_index, Some(1));
        }
    }

    /// The file types enter or leave the line beside the button of the open menu.
    #[test]
    fn a_menu_keeps_the_ring_when_the_file_types_change_place() {
        let dir = tempfile::tempdir().unwrap();
        for (width, tabs, dragged_to) in [(1000.0, 6, 350.0), (900.0, 2, 150.0)] {
            for key in [Named::Enter, Named::Escape] {
                let mut app = Driven::new(&dir, Size::new(width, 768.0));
                let edge = |x| Some(Point::new(x, 400.0));
                app.send(button(mouse::Button::Left), edge(260.0));
                app.press(&vec![Named::Tab; tabs]);
                app.press(&[Named::Enter]);
                assert_eq!(app.state.popover, Some(Popover::Filter));
                app.press(&[Named::ArrowUp]);
                let position = edge(dragged_to).unwrap();
                app.send(
                    Event::Mouse(mouse::Event::CursorMoved { position }),
                    Some(position),
                );

                let sent = app.send_together(&[headless::key_press(key)], None);
                if key == Named::Enter {
                    assert_eq!(sent, ["Filters(NewOnlyToggled)"], "at {width}");
                } else {
                    assert_eq!(app.state.popover, None);
                    app.press(&[Named::Enter]);
                    assert_eq!(app.state.popover, Some(Popover::Filter), "at {width}");
                }
            }
        }
    }

    #[test]
    fn a_click_does_nothing_beneath_what_a_key_has_just_opened() {
        let dir = tempfile::tempdir().unwrap();
        let settings = headless::key_event(Key::Character(",".into()), Modifiers::COMMAND, false);
        // The second click of the pair is the double click.
        for held in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND] {
            for key in [headless::key_press(Named::Space), settings.clone()] {
                let mut app = on_the_bars(&dir, 0);
                app.state.modifiers = held;
                let click = button(mouse::Button::Left);
                app.turn(&[key.clone(), click.clone(), click], ON_B);
                let opened = match &app.state.view_mode {
                    ViewMode::Preview(preview) => preview.index == 0,
                    _ => app.state.modal.is_some(),
                };
                assert!(opened, "{key:?} with {held:?}");
                assert_eq!(app.state.focused_index, Some(0), "{held:?}");
                assert!(app.state.selected.is_empty(), "{held:?}");
            }
        }
    }

    #[test]
    fn a_click_that_arrives_with_the_reject_of_its_photograph_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for held in [Modifiers::NONE, Modifiers::SHIFT] {
            let mut app = on_the_bars(&dir, 0);
            app.run(vec![Message::Filters(
                filters::Message::HideRejectedToggled,
            )]);
            app.state.focused_index = Some(1);
            app.state.modifiers = held;
            app.send_together(&[letter("x"), button(mouse::Button::Left)], ON_B);
            assert_eq!(app.state.focused_index, Some(2), "{held:?}");
            assert!(app.state.selected.is_empty(), "{held:?}");
            app.send(letter("3"), None);
            let ratings = [0, 1, 2].map(|idx| app.state.media.item(idx).rating);
            assert_eq!(ratings, [0, -1, 3], "{held:?}");
        }
    }

    #[test]
    fn only_the_first_of_three_keys_acts_on_the_controls() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Modal::Settings(super::SettingsState::new());
        let mut app = on_a_dialog(&dir, settings, "Settings(ConfirmCacheDir)");
        let sent = app.send_together(&together(&[Named::Tab, Named::Tab, Named::Enter]), None);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].starts_with("KeyPressed"), "{sent:?}");
    }

    #[test]
    fn a_key_after_any_press_on_a_menu_or_a_dialog_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let enter = headless::key_press(Named::Enter);
        let finger = Event::Touch(touch::Event::FingerPressed {
            id: touch::Finger(0),
            position: ON_B.unwrap(),
        });
        for press in [button(mouse::Button::Right), finger] {
            let mut menu = on_an_open_menu(&dir);
            menu.press(&[Named::ArrowDown]);
            let sent = menu.send_together(&[press.clone(), enter.clone()], OUTSIDE);
            assert_eq!(sent, ["PopoverShown(None)"], "{press:?}");

            let mut dialog = on_the_bars(&dir, 0);
            dialog.state.modal = Some(Modal::Shortcuts);
            dialog.send_together(&[press.clone(), enter.clone()], ON_B);
            assert!(
                matches!(dialog.state.view_mode, ViewMode::Grid),
                "{press:?}"
            );
        }
    }

    #[test]
    fn the_application_hears_of_every_modifier() {
        let dir = tempfile::tempdir().unwrap();
        let changed = |held| Event::Keyboard(iced::keyboard::Event::ModifiersChanged(held));
        let mut app = on_the_bars(&dir, 0);
        app.send(changed(Modifiers::SHIFT), None);
        assert_eq!(app.state.modifiers, Modifiers::SHIFT);
        // Not held back as a press after the first would be.
        app.send_together(&[shift_tab(), changed(Modifiers::NONE)], None);
        assert_eq!(app.state.modifiers, Modifiers::NONE);

        // The slider beneath a menu reads Shift from it.
        let mut menu = on_an_open_menu(&dir);
        let view = window::view(&menu.state);
        let (_, is_captured) = menu.window.event(view, changed(Modifiers::SHIFT), None);
        assert!(!is_captured);
    }

    /// Nothing is in play over the photographs, nor while the user types.
    #[test]
    fn keys_that_arrive_together_all_act_where_no_control_has_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = on_the_bars(&dir, 0);
        let right = headless::key_press(Named::ArrowRight);
        app.send_together(&[letter("t"), right.clone(), right], None);
        assert_eq!(app.state.selected, [0].into());
        assert_eq!(app.state.focused_index, Some(2));

        app.state.ingest_panel = Reveal::new(true, motion::PANEL);
        app.press_a_field();
        let sent = app.send_together(&[letter("t"), letter("3")], None);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(sent.iter().all(|sent| !sent.starts_with("KeyPressed")));
    }

    #[test]
    fn a_modifier_that_arrives_with_a_tab_is_no_press_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = on_the_bars(&dir, 6);
        let shift = headless::key_event(Key::Named(Named::Shift), Modifiers::SHIFT, false);
        app.send_together(&[shift, shift_tab()], None);
        assert_eq!(app.window.keys(window::view(&app.state)).focused, Some(4));
    }

    /// iced builds a view again before it hands out more events once a press has
    /// published a message or invalidated the view. The first alone would let the
    /// hold outlive a press that says nothing.
    #[test]
    fn the_hold_ends_even_after_a_press_that_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let held = headless::key_event(Key::Named(Named::Enter), Modifiers::NONE, true);
        let update = |app: &mut Driven, event: Event| {
            let view = window::view(&app.state);
            app.window.is_rebuilt_after(view, event, OUTSIDE)
        };
        for event in [headless::key_press(Named::Escape), held] {
            assert!(
                update(&mut on_the_bars(&dir, 6), event.clone()),
                "{event:?}"
            );
        }
        let mut dialog = on_the_bars(&dir, 0);
        dialog.state.modal = Some(Modal::Shortcuts);
        assert!(update(&mut dialog, button(mouse::Button::Left)));
        assert!(!update(&mut on_the_bars(&dir, 0), letter("t")));
    }
}
