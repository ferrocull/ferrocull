use std::{collections::HashSet, path::Path, rc::Rc};

use ferrocull_core::{
    ColorLabel,
    media::{Item, SortOrder},
};
use iced::{Task, widget::scrollable::AbsoluteOffset};
use jiff::Timestamp;

use super::{ArrivalsWindow, Ferrocull, PreviewState, ViewMode};
use crate::{
    media_view::TagState,
    messages::{Message, grid},
    undo,
    views::{self, GRID_SCROLLABLE_ID},
};

/// Status-echo wording for a rating value.
fn rating_desc(rating: i8) -> String {
    match rating {
        -1 => "Rejected".to_owned(),
        0 => "Unrated".to_owned(),
        1 => "1 star".to_owned(),
        n => format!("{n} stars"),
    }
}

/// Status-echo wording for a color label value.
fn label_desc(label: Option<ColorLabel>) -> String {
    label.map_or_else(
        || "Label cleared".to_owned(),
        |l| format!("Label {}", l.xmp_str()),
    )
}

/// The `(from, to)` value transition to echo for the target item of an
/// undo/redo. Undo reverses the forward move (`after → before`); redo replays it
/// (`before → after`).
fn target_transition<T: Copy>(
    changes: &[(usize, T, T)],
    target: usize,
    dir: undo::Direction,
) -> (T, T) {
    let &(_, before, after) = changes
        .iter()
        .find(|&&(member, _, _)| member == target)
        .expect("undo entry target missing from its recorded group");
    (dir.pick(after, before), dir.pick(before, after))
}

/// Status-echo suffix naming the burst/pair members an action fanned out to.
fn group_suffix(group_len: usize) -> String {
    if group_len > 1 {
        format!(" (+{} grouped)", group_len - 1)
    } else {
        String::new()
    }
}

/// Bulk tag echo: "Tagged/Untagged N file(s)".
fn count_echo(tag: bool, n: usize) -> String {
    format!(
        "{} {n} file{}",
        if tag { "Tagged" } else { "Untagged" },
        super::plural(n)
    )
}

pub(super) fn update(state: &mut Ferrocull, msg: grid::Message) -> Task<Message> {
    match msg {
        // A click that reached the card along with the key that opened a view or a
        // menu over it.
        grid::Message::OnCard(..) if state.is_grid_covered() || state.popover.is_some() => {}
        grid::Message::OnCard(idx, message) => {
            // iced builds a click from the grid it drew last and handles it
            // after the messages already waiting, which can hide the card.
            if state.media.is_visible(idx) {
                return update(state, *message);
            }
        }
        grid::Message::FileFocused(path) => {
            let idx = state
                .media
                .index_of(&path)
                .expect("a rendered grid path must resolve to a media item");
            state.focused_index = Some(idx);
        }
        grid::Message::FileTagToggled(path) => state.toggle_tag(&path),
        grid::Message::FileTagged(path) => state.handle_file_tagged(&path),
        grid::Message::FileUntagged(path) => state.handle_file_untagged(&path),
        grid::Message::RangeTagTo(path) => {
            let idx = state
                .media
                .index_of(&path)
                .expect("a rendered grid path must resolve to a media item");
            // Without an anchor a range has no start: behave like a plain click.
            match state.focused_index {
                Some(anchor) => return state.range_tag(anchor, idx),
                None => state.focused_index = Some(idx),
            }
        }
        grid::Message::FileRated(path, rating) => state.update_rating(&path, rating),
        grid::Message::RatingToggled(path, rating) => state.toggle_rating(&path, rating),
        grid::Message::ColorLabelToggled(path, label) => state.toggle_color_label(&path, label),
        grid::Message::FileColorLabelSet(path, color_label) => {
            state.update_color_label(&path, color_label);
        }
        grid::Message::TagAll => {
            let members: Vec<usize> = state
                .media
                .sorted_view()
                .values()
                .flat_map(|&idx| state.group_of(idx))
                .collect();
            state.tag_members(&members, true, state.focused_index, |n| count_echo(true, n));
            // Frames still streaming in from an active scan are part of the
            // set being tagged wholesale; they arrive tagged.
            state.arrivals_window = ArrivalsWindow::Tag.only_during_scan(state.scan_in_flight());
        }
        grid::Message::UntagAll => {
            let members: Vec<usize> = state.selected.iter().copied().collect();
            state.tag_members(&members, false, state.focused_index, |n| {
                count_echo(false, n)
            });
            // Frames still streaming in from an active scan belong to the set
            // being cleared; their stored tags must not outlive it.
            state.arrivals_window = ArrivalsWindow::Untag.only_during_scan(state.scan_in_flight());
        }
        grid::Message::RejectFile(path) => state.toggle_rating(&path, -1),
        grid::Message::BurstToggled(idx, key) => {
            // The card can still be shown after it left the burst it was drawn
            // in, and the badge that was clicked is gone then.
            if state.media.burst_of().get(&idx) == Some(&key) {
                let target = state.media.burst_map()[&key][0];
                return state.toggle_burst(key, target);
            }
        }
        grid::Message::ThumbnailHover(idx) => {
            if idx != state.hovered_thumbnail {
                state.hovered_thumbnail = idx;
                // The star row lives in the hovered cell's caption alone: when
                // the hover moves to another cell the old row goes away
                // without ever reporting that the cursor left it.
                state.hovered_star = None;
            }
        }
        grid::Message::StarHover(star) => state.hovered_star = star,
        grid::Message::FocusNext => {
            let idx = state.focused_index.map_or_else(
                || state.first_index(),
                |current| state.adjacent_index(current, true).or(Some(current)),
            );
            return state.reveal_focus(idx);
        }
        grid::Message::FocusPrev => {
            let idx = state.focused_index.map_or_else(
                || state.last_index(),
                |current| state.adjacent_index(current, false).or(Some(current)),
            );
            return state.reveal_focus(idx);
        }
        grid::Message::FocusDown => return state.move_focus_by_row(true),
        grid::Message::FocusUp => return state.move_focus_by_row(false),
        grid::Message::ExtendFocus(direction) => return state.extend_focus(direction),
        grid::Message::FocusPageDown => return state.move_focus_by_page(true),
        grid::Message::FocusPageUp => return state.move_focus_by_page(false),
        grid::Message::FocusHome => {
            let idx = state.first_index();
            return state.reveal_focus(idx);
        }
        grid::Message::FocusEnd => {
            let idx = state.last_index();
            return state.reveal_focus(idx);
        }
        grid::Message::FocusOn(idx) => {
            state.focused_index = Some(idx);
        }
        grid::Message::ToggleFocusedBurst => return state.toggle_focused_burst(),
        grid::Message::Undo => return state.handle_undo(),
        grid::Message::Redo => return state.handle_redo(),
        grid::Message::OpenPreview(idx) => {
            state.preview_generation = state.preview_generation.wrapping_add(1);
            state.view_mode = ViewMode::Preview(PreviewState {
                index: idx,
                opened_at: idx,
                view_state: crate::widgets::ViewState::new(),
            });
            return state.load_preview_for_index(idx);
        }
        grid::Message::Scrolled {
            offset,
            viewport_height,
            content_height,
        } => {
            return state.handle_grid_scrolled(offset, viewport_height, content_height);
        }
        grid::Message::Resized(width) => return state.handle_grid_resized(width),
        grid::Message::Wheel(delta) => {
            return if state.modifiers.command() {
                state.handle_thumbnail_size_wheel(delta)
            } else {
                state.handle_grid_wheel(delta)
            };
        }
    }
    Task::none()
}

impl Ferrocull {
    /// Snap the grid one or more rows per wheel notch (line deltas), or scroll
    /// smoothly for touchpad pixel deltas. No-op until the grid width is known.
    fn handle_grid_wheel(&mut self, delta: iced::mouse::ScrollDelta) -> Task<Message> {
        let Some(width) = self.grid_area_width else {
            return Task::none();
        };
        match delta {
            iced::mouse::ScrollDelta::Pixels { y, .. } => iced::widget::operation::scroll_by(
                GRID_SCROLLABLE_ID,
                AbsoluteOffset { x: 0.0, y: -y },
            ),
            iced::mouse::ScrollDelta::Lines { y: dy, .. } => {
                // Wheel down scrolls toward later rows.
                let steps = views::thumbnails::take_whole_notches(&mut self.grid_wheel_lines, -dy);
                if steps == 0 {
                    return Task::none();
                }
                let rows = self.grid_rows(width);
                let Some(target) = views::thumbnails::step_row(&rows, self.grid_scroll_y, steps)
                else {
                    return Task::none();
                };
                // A grid whose content fits its viewport cannot scroll, so the
                // clamp holds the step at 0. Either way the pinned anchor is the
                // row that actually reaches the viewport top.
                self.scroll_grid_to(width, rows[target].offset)
            }
        }
    }

    /// Step the thumbnail size one column count per wheel notch, resizing the
    /// grid around the card the photographer is looking at. Touchpads report
    /// pixel deltas rather than lines, so `PIXELS_PER_NOTCH` turns a two-finger
    /// swipe into a few steps instead of dozens. No-op until the grid width is
    /// known: without it there are no column counts to step through, and the
    /// notch is not carried toward a later step.
    pub(super) fn handle_thumbnail_size_wheel(
        &mut self,
        delta: iced::mouse::ScrollDelta,
    ) -> Task<Message> {
        /// Pixel delta one wheel notch is worth on a touchpad.
        const PIXELS_PER_NOTCH: f32 = 40.0;

        let Some(width) = self.grid_area_width else {
            return Task::none();
        };
        let notches = match delta {
            iced::mouse::ScrollDelta::Lines { y, .. } => y,
            iced::mouse::ScrollDelta::Pixels { y, .. } => y / PIXELS_PER_NOTCH,
        };
        let steps =
            views::thumbnails::take_whole_notches(&mut self.thumbnail_size_wheel_lines, notches);
        if steps == 0 {
            return Task::none();
        }

        self.step_thumbnail_columns(width, steps)
    }

    /// Move the thumbnail size `notches` column counts and keep the
    /// photographer's place. A positive `notches` grows the cards, matching a
    /// wheel pushed up.
    ///
    /// A step with nowhere to go leaves the size unchanged: the grid would
    /// redraw the same columns, so the settle window does not restart.
    fn step_thumbnail_columns(&mut self, width: f32, notches: i32) -> Task<Message> {
        let current = self.config.view.thumbnail_size;
        let Some(stepped) =
            views::thumbnails::step_columns(width, self.window_scale, current, notches)
        else {
            return Task::none();
        };
        self.set_thumbnail_size(stepped)
    }

    /// Interpret the scrollable's viewport report and keep the anchor card
    /// pinned to the viewport top.
    ///
    /// iced funnels scrolls, window resizes, and content growth through this one
    /// channel and clamps the offset against reflowed content before reporting,
    /// so the offset alone is ambiguous. [`views::thumbnails::scroll_reaction`]
    /// disambiguates from the height deltas: a clamp re-pins the stored anchor;
    /// only a pure offset move at unchanged heights is a user scroll that moves
    /// the anchor.
    ///
    /// A report that shortens the viewport keeps a focused card in view the way
    /// a width resize does. A follow pending from a width resize is applied
    /// here, judged against the post-resize viewport height, unless the focus
    /// has moved to another card since. Without one, a shorter viewport follows
    /// the focused card when it showed under the geometry before this report:
    /// the width sensor reports no height change, so this report is the only
    /// sign of it. A user scroll drops any pending follow: a follow left over
    /// from a resize that drew no report would otherwise pull the grid back to
    /// a card the photographer scrolled away from.
    ///
    /// On a report that leaves the offset alone, the grid scrolls only when the
    /// follow moves the anchor, so a card that still shows keeps the offset the
    /// photographer left it at.
    fn handle_grid_scrolled(
        &mut self,
        offset: f32,
        viewport_height: f32,
        content_height: f32,
    ) -> Task<Message> {
        let width = self
            .grid_area_width
            .expect("grid viewport reported before its width");
        let prev = views::thumbnails::GridGeometry {
            viewport_height: self.grid_viewport_height,
            content_height: self.grid_content_height,
            scroll_y: self.grid_scroll_y,
        };
        let reaction =
            views::thumbnails::scroll_reaction(prev, offset, viewport_height, content_height);

        let pending = self
            .grid_pending_follow
            .take()
            .filter(|&idx| self.focused_index == Some(idx))
            .map(|idx| {
                self.ordinal_position(idx)
                    .expect("no ordinal for focused index")
            });
        // Whether the card shows is judged against the stored geometry, which
        // is the layout on screen before this report.
        let follow = match pending {
            Some(ordinal) => Some(ordinal),
            None if views::thumbnails::viewport_shrank(prev, viewport_height) => {
                self.focused_ordinal_in_view(width)
            }
            None => None,
        };

        self.grid_viewport_height = viewport_height;
        self.grid_content_height = content_height;

        match (reaction, follow) {
            (views::thumbnails::ScrollReaction::Reanchor, follow) => {
                self.reflow_grid(width, follow)
            }
            (views::thumbnails::ScrollReaction::AdoptOffset, _) => {
                let rows = self.grid_rows(width);
                self.pin_anchor(&rows, offset);
                self.grid_scroll_y = offset;
                Task::none()
            }
            (views::thumbnails::ScrollReaction::Idle, Some(ordinal)) => {
                self.grid_scroll_y = offset;
                if self.move_anchor_to_show(width, ordinal) {
                    self.reanchor_grid(width)
                } else {
                    Task::none()
                }
            }
            (views::thumbnails::ScrollReaction::Idle, None) => {
                self.grid_scroll_y = offset;
                Task::none()
            }
        }
    }

    /// Adopt the width the grid just laid its columns out against and keep the
    /// photographer's place across the reflow it implies: the anchor row stays
    /// at the viewport top, and a focused card the reflow would push off screen
    /// is brought back into view by the fewest rows. A focused card that was
    /// already scrolled away stays away. The first report only records the
    /// width: there is no earlier layout to have moved away from.
    ///
    /// The sensor sits inside the scrollable content, so this report arrives
    /// before the viewport report that carries the post-resize heights. The
    /// follow runs now against the old viewport height and is held for
    /// [`Self::handle_grid_scrolled`] to re-apply once the new height is known.
    fn handle_grid_resized(&mut self, width: f32) -> Task<Message> {
        let Some(previous) = self.grid_area_width else {
            self.grid_area_width = Some(width);
            return Task::none();
        };
        // Whether the card shows is judged against the layout on screen, which
        // the previous width lays out.
        let follow = self.focused_ordinal_in_view(previous);
        self.grid_area_width = Some(width);
        self.grid_pending_follow = follow.and(self.focused_index);
        self.reflow_grid(width, follow)
    }

    /// Store `size` and scroll the reflowed grid so the photographer keeps their
    /// place: the anchor row stays at the viewport top, and a focused card the
    /// reflow would push off screen is brought back into view by the fewest
    /// rows. A focused card that was already scrolled away stays away.
    pub(super) fn reflow_thumbnail_size(&mut self, size: u32) -> Task<Message> {
        let Some(width) = self.grid_area_width else {
            self.config.view.thumbnail_size = size;
            return Task::none();
        };

        let follow = self.focused_ordinal_in_view(width);

        self.config.view.thumbnail_size = size;
        self.grid_wheel_lines = 0.0;
        self.grid_pending_follow = None;

        self.reflow_grid(width, follow)
    }

    /// The focused card's display ordinal, when its row shows under the
    /// geometry `width` gives at the current scroll offset. Callers read this
    /// before a reflow: whether the card shows is judged against the layout the
    /// photographer is looking at, and one that was already scrolled away has
    /// no claim on where the grid lands.
    fn focused_ordinal_in_view(&mut self, width: f32) -> Option<usize> {
        let idx = self.focused_index?;
        let cell = self.grid_cell(width);
        let rows = self.grid_rows(width);
        let (row, ordinal) = self.focused_row(&rows, idx);
        views::thumbnails::row_in_view(
            &rows,
            row,
            self.grid_scroll_y,
            self.grid_viewport_height,
            cell,
        )
        .then_some(ordinal)
    }

    /// Scroll the reflowed grid so the anchor row tops the viewport under the
    /// geometry `width` gives. When that would push the row holding ordinal
    /// `follow` off screen, the anchor first moves down or up by the fewest
    /// rows that show the row whole. A row that still shows in part is left
    /// alone, so a drag that only stretches the cells does not step the grid.
    ///
    /// The follow moves the pinned anchor rather than the offset: every reflow
    /// draws a viewport report that re-anchors, and a re-anchor can only
    /// reproduce a row top, so an offset between two rows would be lost on the
    /// next report.
    fn reflow_grid(&mut self, width: f32, follow: Option<usize>) -> Task<Message> {
        if let Some(ordinal) = follow {
            self.move_anchor_to_show(width, ordinal);
        }
        self.reanchor_grid(width)
    }

    /// Move the anchor by the fewest rows that show the row holding `ordinal`
    /// whole, when that row shows nowhere with the anchor row at the viewport
    /// top under the geometry `width` gives. Returns whether the anchor moved;
    /// scrolling to it is left to the caller.
    fn move_anchor_to_show(&mut self, width: f32, ordinal: usize) -> bool {
        let cell = self.grid_cell(width);
        let rows = self.grid_rows(width);
        let anchor = views::thumbnails::row_for_ordinal(&rows, self.grid_anchor)
            .expect("grid anchor maps to no row");
        let target =
            views::thumbnails::row_for_ordinal(&rows, ordinal).expect("no row for focused ordinal");
        let lost = !views::thumbnails::row_in_view(
            &rows,
            target,
            rows[anchor].offset,
            self.grid_viewport_height,
            cell,
        );
        if lost {
            let landed = views::thumbnails::anchor_row_showing(
                &rows,
                anchor,
                target,
                self.grid_viewport_height,
                cell,
            );
            self.grid_anchor = rows[landed].ordinal;
        }
        lost
    }

    /// Scroll the grid to `y`, clamped to the range the content allows, and pin
    /// the anchor to the row that lands at the viewport top. Matching the
    /// scrollable's own clamp here keeps the follow-up viewport report from
    /// reading it as a user scroll.
    fn scroll_grid_to(&mut self, width: f32, y: f32) -> Task<Message> {
        let cell = self.grid_cell(width);
        let rows = self.grid_rows(width);
        let y = y.clamp(
            0.0,
            views::thumbnails::max_offset(&rows, cell, self.grid_viewport_height),
        );
        self.grid_scroll_y = y;
        self.pin_anchor(&rows, y);
        self.grid_pending_follow = None;
        iced::widget::operation::scroll_to(GRID_SCROLLABLE_ID, AbsoluteOffset { x: 0.0, y })
    }

    /// Scroll so the row holding the anchor card sits at the viewport top under
    /// the current geometry for `grid_width`. The stored anchor is left
    /// untouched, so chained reflows keep pinning the same card. The target is
    /// clamped to the scrollable's own range: when the anchor sits in the final
    /// screenful its row cannot reach the very top, and matching iced's clamp
    /// here keeps the follow-up report from reading the clamp as a user scroll.
    pub(super) fn reanchor_grid(&mut self, grid_width: f32) -> Task<Message> {
        let Some(y) = self.anchor_offset(grid_width) else {
            return Task::none();
        };
        let cell = self.grid_cell(grid_width);
        let rows = self.grid_rows(grid_width);
        let y = y.min(views::thumbnails::max_offset(
            &rows,
            cell,
            self.grid_viewport_height,
        ));
        self.grid_scroll_y = y;
        iced::widget::operation::scroll_to(GRID_SCROLLABLE_ID, AbsoluteOffset { x: 0.0, y })
    }

    /// Content-space top of the row holding the anchor card, under the geometry
    /// `grid_width` gives. `None` when the view has no rows.
    fn anchor_offset(&mut self, grid_width: f32) -> Option<f32> {
        let rows = self.grid_rows(grid_width);
        if rows.is_empty() {
            return None;
        }
        let target = views::thumbnails::row_for_ordinal(&rows, self.grid_anchor)
            .expect("grid anchor maps to no row");
        Some(rows[target].offset)
    }

    /// Pin the grid's anchor to `idx`'s row and bring that row to the viewport
    /// top.
    ///
    /// The counterpart to [`Self::scroll_focus_into_view`] for a rebuild that
    /// changes how tall the content is. That one nudges the offset by the
    /// smallest amount that reveals the row; this one pins an ordinal, so every
    /// later reflow re-anchors the same card.
    pub(super) fn anchor_grid_to(&mut self, idx: usize) -> Task<Message> {
        let Some(width) = self.grid_area_width else {
            return Task::none();
        };
        self.grid_anchor = self
            .ordinal_position(idx)
            .expect("no ordinal for focused index");
        self.grid_wheel_lines = 0.0;
        self.grid_pending_follow = None;
        self.reanchor_grid(width)
    }

    /// Reset the grid to the top and drop the pinned anchor and any pending
    /// follow. Called whenever the view model changes (sort, filter, grouping,
    /// ascending, ...): the anchor is a display ordinal into the *old* order, so
    /// re-pinning it after the reflow would scroll to an arbitrary row in the
    /// new order, and a follow judged against the old layout has no claim on
    /// where the new one lands.
    pub(super) fn reset_grid_scroll(&mut self) -> Task<Message> {
        self.grid_anchor = 0;
        self.grid_pending_follow = None;
        self.grid_scroll_y = 0.0;
        self.grid_wheel_lines = 0.0;
        iced::widget::operation::scroll_to(GRID_SCROLLABLE_ID, AbsoluteOffset { x: 0.0, y: 0.0 })
    }

    /// The row card `idx` sits in, and its display ordinal. Focus only ever
    /// lands on a visible card, so both lookups resolve.
    fn focused_row(&self, rows: &[views::thumbnails::RowStart], idx: usize) -> (usize, usize) {
        let ordinal = self
            .ordinal_position(idx)
            .expect("no ordinal for focused index");
        let row =
            views::thumbnails::row_for_ordinal(rows, ordinal).expect("no row for focused ordinal");
        (row, ordinal)
    }

    /// Pin the anchor to the row occupying the viewport top at `offset`.
    fn pin_anchor(&mut self, rows: &[views::thumbnails::RowStart], offset: f32) {
        if let Some(row) = views::thumbnails::anchor_row(rows, offset) {
            self.grid_anchor = rows[row].ordinal;
        }
    }

    /// Column count and cell geometry the grid lays out at, for the chosen
    /// thumbnail size.
    fn grid_metrics(&self, grid_width: f32) -> (usize, views::thumbnails::CellGeometry) {
        views::thumbnails::grid_metrics(
            grid_width,
            self.config.view.thumbnail_size,
            self.window_scale,
        )
    }

    /// Geometry of one grid cell when the grid lays out at `grid_width`.
    fn grid_cell(&self, grid_width: f32) -> views::thumbnails::CellGeometry {
        self.grid_metrics(grid_width).1
    }

    /// Scroll anchors for every grid row under the current view and the
    /// geometry derived from `grid_width`. Empty when no items are visible.
    ///
    /// Memoized on [`super::GridRowsKey`]: `on_scroll` calls this on every frame, but
    /// the row model only changes with the media view, sort/grouping, or column
    /// geometry — so a plain scroll hands out a cheap `Rc` clone instead of
    /// re-walking every item in `sections`.
    fn grid_rows(&mut self, grid_width: f32) -> Rc<[views::thumbnails::RowStart]> {
        let grouped = self.config.view.sort_order == SortOrder::Time;
        let key = super::GridRowsKey {
            media_version: self.media.version(),
            ascending: self.config.view.ascending,
            grouped,
            width_bits: grid_width.to_bits(),
            scale_bits: self.window_scale.to_bits(),
            thumbnail_size: self.config.view.thumbnail_size,
        };
        if let Some((cached_key, rows)) = &self.grid_rows_cache
            && *cached_key == key
        {
            return Rc::clone(rows);
        }
        let sections = views::thumbnails::sections(
            self.media.items(),
            self.media.sorted_view(),
            self.config.view.ascending,
            grouped,
        );
        let (cols, cell) = self.grid_metrics(grid_width);
        let rows: Rc<[views::thumbnails::RowStart]> = views::thumbnails::row_starts(
            &sections,
            cols,
            cell,
            views::thumbnails::header_block(grouped),
        )
        .into();
        self.grid_rows_cache = Some((key, Rc::clone(&rows)));
        rows
    }

    /// Item indices whose rows fall in the current thumbnail load window
    /// (viewport plus [`GRID_OVERSCAN`](views::thumbnails::GRID_OVERSCAN)).
    fn window_item_indices(&mut self, grid_width: f32) -> HashSet<usize> {
        let rows = self.grid_rows(grid_width);
        let Some((first, last)) = views::thumbnails::visible_row_window(
            &rows,
            self.grid_scroll_y,
            self.grid_viewport_height,
            views::thumbnails::GRID_OVERSCAN,
        ) else {
            return HashSet::new();
        };
        let start = rows[first].ordinal;
        let end = views::thumbnails::row_end(&rows, last, self.media.visible_len());
        self.media
            .indices_in_ordinal_range(start, end - start, self.config.view.ascending)
            .into_iter()
            .collect()
    }

    /// Reconcile which thumbnails are loaded with the current scroll window:
    /// evict thumbnails whose cells left the window and spawn loads for cells
    /// that just entered it. When a scan batch reported freshly-cached
    /// thumbnails ([`Ferrocull::thumb_generation_dirty`]), also retry every
    /// in-window cell that is still unloaded, so a thumbnail that finished
    /// generating while its cell sat in view gets picked up.
    ///
    /// Replaces the per-cell `sensor` `on_show`/`on_hide` the virtualized grid
    /// can no longer host (offscreen cells are not built). Called after every
    /// `update`; cheap when the window did not move.
    pub(super) fn reconcile_thumbnail_window(&mut self) -> Task<Message> {
        // A size change reflows the grid faster than the loads it would spawn
        // can finish, so the window waits for the slider's release or, for the
        // inputs that report none, for the quiet window.
        if self.thumbnail_size_pending.is_some() {
            return Task::none();
        }

        let new_window = match self.grid_area_width {
            Some(width) => self.window_item_indices(width),
            // No layout yet: the frame that first draws these items has not been
            // painted, or the grid is empty. The set is bounded either way, so
            // load all of it.
            None => self.media.sorted_view().values().copied().collect(),
        };

        // Evict thumbnails whose items left the window (bounds memory).
        let leaving: Vec<std::path::PathBuf> = self
            .loaded_thumbs
            .keys()
            .filter(|path| {
                self.media
                    .index_of(path)
                    .is_none_or(|idx| !new_window.contains(&idx))
            })
            .cloned()
            .collect();
        for path in leaving {
            self.loaded_thumbs.remove(&path);
        }

        let retry_all = std::mem::take(&mut self.thumb_generation_dirty);
        let loads: Vec<Task<Message>> = new_window
            .iter()
            .filter(|&&idx| {
                let entered = !self.thumb_window.contains(&idx);
                (entered || retry_all)
                    && !self.loaded_thumbs.contains_key(&self.media.item(idx).path)
            })
            .map(|&idx| self.load_thumbnail(idx))
            .collect();

        self.thumb_window = new_window;
        Task::batch(loads)
    }

    /// Move focus to `idx` (if any) and scroll the grid the minimum needed to
    /// keep the newly focused card on screen.
    fn reveal_focus(&mut self, idx: Option<usize>) -> Task<Message> {
        self.focused_index = idx;
        idx.map_or_else(Task::none, |i| self.scroll_focus_into_view(i))
    }

    /// Scroll so the row holding card `idx` is fully visible, aligning to
    /// whichever viewport edge it fell past; a no-op when the card is already
    /// visible. Uses the same anchor bookkeeping as the wheel handler so the
    /// next viewport report does not read the move as a user scroll.
    pub(super) fn scroll_focus_into_view(&mut self, idx: usize) -> Task<Message> {
        let Some(width) = self.grid_area_width else {
            return Task::none();
        };
        let cell = self.grid_cell(width);
        let rows = self.grid_rows(width);
        let (target, _) = self.focused_row(&rows, idx);
        let (row_top, row_bottom) = views::thumbnails::row_bounds(&rows, target, cell);
        let Some(y) = views::thumbnails::keep_row_in_view(
            self.grid_scroll_y,
            row_top,
            row_bottom,
            self.grid_viewport_height,
        ) else {
            return Task::none();
        };
        self.scroll_grid_to(width, y)
    }

    /// Move focus one grid row up or down, staying in the same column, then
    /// reveal it. Clamps into a shorter partial target row and stays put at
    /// the top/bottom edge.
    fn move_focus_by_row(&mut self, down: bool) -> Task<Message> {
        let Some(current) = self.focused_index else {
            let idx = if down {
                self.first_index()
            } else {
                self.last_index()
            };
            return self.reveal_focus(idx);
        };
        self.row_step_target(current, down)
            .map_or_else(Task::none, |target| self.reveal_focus(Some(target)))
    }

    /// Move focus one viewport's worth of rows up or down, staying in the same
    /// column, then reveal it.
    fn move_focus_by_page(&mut self, down: bool) -> Task<Message> {
        let Some(current) = self.focused_index else {
            let idx = if down {
                self.first_index()
            } else {
                self.last_index()
            };
            return self.reveal_focus(idx);
        };
        self.page_step_target(current, down)
            .map_or_else(Task::none, |target| self.reveal_focus(Some(target)))
    }

    /// Item one grid row up/down from `current`, same column; `None` at the
    /// top/bottom edge or before the first layout.
    fn row_step_target(&mut self, current: usize, down: bool) -> Option<usize> {
        self.focus_row_target(current, |rows, row| {
            if down {
                (row + 1 < rows.len()).then_some(row + 1)
            } else {
                row.checked_sub(1)
            }
        })
    }

    /// Item one viewport page up/down from `current`, same column; `None` at
    /// the edges or before the first layout.
    fn page_step_target(&mut self, current: usize, down: bool) -> Option<usize> {
        let viewport = self.grid_viewport_height;
        self.focus_row_target(current, |rows, row| {
            views::thumbnails::page_row(rows, row, viewport, down)
        })
    }

    /// Resolve a row-based focus move: find `current`'s row and column, pick a
    /// target row via `target_row`, and clamp the column into it (a shorter
    /// partial row clamps to its last card). Reuses the section-aware row model
    /// so the column stays aligned across date-section breaks.
    fn focus_row_target(
        &mut self,
        current: usize,
        target_row: impl FnOnce(&[views::thumbnails::RowStart], usize) -> Option<usize>,
    ) -> Option<usize> {
        let width = self.grid_area_width?;
        let rows = self.grid_rows(width);
        if rows.is_empty() {
            return None;
        }
        let (row, ordinal) = self.focused_row(&rows, current);
        let target = target_row(&rows, row)?;
        let col = ordinal - rows[row].ordinal;
        let row_end = views::thumbnails::row_end(&rows, target, self.media.visible_len());
        let target_ordinal = (rows[target].ordinal + col).min(row_end - 1);
        Some(
            self.media
                .index_at_ordinal(target_ordinal, self.config.view.ascending)
                .expect("no visible item at target ordinal"),
        )
    }

    /// Shift+Arrow: move focus like the plain arrow and tag every item between
    /// the old and new focus, inclusive. At an edge the range collapses to the
    /// current item, which is still tagged.
    fn extend_focus(&mut self, direction: grid::Direction) -> Task<Message> {
        let Some(current) = self.focused_index else {
            // No anchor: land like the plain arrow and tag the landed item.
            let idx = match direction {
                grid::Direction::Right | grid::Direction::Down => self.first_index(),
                grid::Direction::Left | grid::Direction::Up => self.last_index(),
            };
            return idx.map_or_else(Task::none, |i| self.range_tag(i, i));
        };
        let target = match direction {
            grid::Direction::Right => self.adjacent_index(current, true),
            grid::Direction::Left => self.adjacent_index(current, false),
            grid::Direction::Down => self.row_step_target(current, true),
            grid::Direction::Up => self.row_step_target(current, false),
        }
        .unwrap_or(current);
        self.range_tag(current, target)
    }

    /// Tag the contiguous display-order range from `anchor` to `target`
    /// (inclusive, group-propagated) as one undo unit, then move focus to
    /// `target` and reveal it.
    fn range_tag(&mut self, anchor: usize, target: usize) -> Task<Message> {
        let range = self
            .media
            .indices_between(anchor, target, self.config.view.ascending);
        let members: Vec<usize> = range.iter().flat_map(|&idx| self.group_of(idx)).collect();
        self.tag_members(&members, true, Some(target), |n| count_echo(true, n));
        self.reveal_focus(Some(target))
    }

    /// `B` key: toggle collapse/expand of the focused item's burst. No-op when
    /// nothing is focused or the focused item is not in a burst.
    fn toggle_focused_burst(&mut self) -> Task<Message> {
        let Some(idx) = self.focused_index else {
            return Task::none();
        };
        let Some(&key) = self.media.burst_of().get(&idx) else {
            return Task::none();
        };
        self.toggle_burst(key, idx)
    }

    /// Collapse/expand burst `key` as one undoable view-state entry, repairing
    /// focus onto the burst's visible representative when a collapse hides the
    /// focused member. Shared by the `B` key and the caption-click path, in the
    /// grid and in the preview alike, so every route is undoable and repairs
    /// identically. `key` must name a live burst; `target` is the acted-on item,
    /// used for the status echo.
    pub(super) fn toggle_burst(&mut self, key: Timestamp, target: usize) -> Task<Message> {
        let focus_before = self.focused_index;
        let expanded_before = self.media.is_burst_expanded(key);
        self.media
            .toggle_burst_expansion(key, &self.config.params());
        let expanded_after = self.media.is_burst_expanded(key);
        // A collapse can hide the focused member (only this burst's members
        // change visibility); keep the cursor on the burst's representative.
        if self
            .focused_index
            .is_some_and(|idx| !self.media.is_visible(idx))
        {
            self.focused_index = Some(self.media.burst_map()[&key][0]);
        }
        let preview_repair = self.snap_preview_to_representative(key);
        self.reconcile_focus();
        let focus_after = self.focused_index;
        self.undo_stack.record(undo::Entry {
            target,
            action: undo::Action::Burst {
                key,
                expanded_before,
                expanded_after,
                focus_before,
                focus_after,
            },
        });
        // Reveal the toggled burst, not the focused card: a caption click does
        // not move focus, so the stored focus can sit far off-screen and
        // revealing it would yank the viewport there.
        let reveal = self.scroll_focus_into_view(self.media.burst_map()[&key][0]);
        Task::batch([preview_repair, reveal])
    }

    /// Snap the previewed frame onto burst `key`'s representative when folding
    /// that burst has just hidden it. The preview's counterpart to the grid's
    /// focus repair, applied wherever a burst folds. A no-op outside preview
    /// mode, and whenever the media view says the cursor stays put.
    fn snap_preview_to_representative(&mut self, key: Timestamp) -> Task<Message> {
        let ViewMode::Preview(ref mut preview) = self.view_mode else {
            return Task::none();
        };
        let Some(representative) = self.media.burst_repair_target(preview.index, key) else {
            return Task::none();
        };
        preview.index = representative;
        preview.view_state = crate::widgets::ViewState::new();
        self.load_preview_for_index(representative)
    }

    /// Ctrl+Z: revert the most recent recorded mutation, moving it onto the redo
    /// stack.
    fn handle_undo(&mut self) -> Task<Message> {
        let Some(entry) = self.undo_stack.take_undo() else {
            self.echo("Nothing to undo".to_owned());
            return Task::none();
        };
        let task = self.apply_entry(&entry, undo::Direction::Undo);
        self.undo_stack.push_redo(entry);
        task
    }

    /// Ctrl+Shift+Z / Ctrl+Y: re-apply the most recently undone mutation, moving
    /// it back onto the undo stack.
    fn handle_redo(&mut self) -> Task<Message> {
        let Some(entry) = self.undo_stack.take_redo() else {
            self.echo("Nothing to redo".to_owned());
            return Task::none();
        };
        let task = self.apply_entry(&entry, undo::Direction::Redo);
        self.undo_stack.push_undo(entry);
        task
    }

    /// Apply a recorded entry in `dir`: undo restores each item's `before`
    /// value, redo restores `after`. Runs through the same mutation/persistence
    /// paths the original action used, then returns focus to the acted-on card.
    fn apply_entry(&mut self, entry: &undo::Entry, dir: undo::Direction) -> Task<Message> {
        let name = self.display_name(entry.target);
        match &entry.action {
            undo::Action::Rating {
                changes,
                selection_removed,
            } => {
                let assignments: Vec<(usize, i8)> = changes
                    .iter()
                    .map(|&(m, b, a)| (m, dir.pick(b, a)))
                    .collect();
                self.set_rating_values(&assignments);
                // The forward action untagged these; undo re-tags, redo untags.
                self.apply_tags(selection_removed, matches!(dir, undo::Direction::Undo));
                let (from, to) = target_transition(changes, entry.target, dir);
                self.echo(format!(
                    "{}: {} → {} — {name}",
                    dir.verb(),
                    rating_desc(from),
                    rating_desc(to)
                ));
            }
            undo::Action::ColorLabel { changes } => {
                let assignments: Vec<(usize, Option<ColorLabel>)> = changes
                    .iter()
                    .map(|&(m, b, a)| (m, dir.pick(b, a)))
                    .collect();
                self.set_color_label_values(&assignments);
                let (from, to) = target_transition(changes, entry.target, dir);
                self.echo(format!(
                    "{}: {} → {} — {name}",
                    dir.verb(),
                    label_desc(from),
                    label_desc(to)
                ));
            }
            undo::Action::Tag { members, tagged } => {
                self.apply_tags(members, dir.pick(!*tagged, *tagged));
                let n = members.len();
                self.echo(format!(
                    "{}: tag change — {n} file{}",
                    dir.verb(),
                    super::plural(n)
                ));
            }
            undo::Action::Burst {
                key,
                expanded_before,
                expanded_after,
                focus_before,
                focus_after,
            } => {
                // Set the recorded state absolutely, not by re-toggling: a
                // rebuild (filter/sort/grouping change, scan batch) can reset a
                // burst's expansion or dissolve it entirely without touching the
                // undo stack, so a blind toggle would flip the wrong way.
                let expanded = dir.pick(*expanded_before, *expanded_after);
                if !self
                    .media
                    .set_burst_expansion(*key, expanded, &self.config.params())
                {
                    // The burst no longer exists; nothing to restore.
                    self.echo(format!("{}: burst no longer available", dir.verb()));
                    return Task::none();
                }
                self.focused_index = dir.pick(*focus_before, *focus_after);
                self.echo(format!("{}: burst — {name}", dir.verb()));
            }
        }
        self.reconcile_focus();

        // A replayed collapse can hide the previewed frame just as a live toggle
        // can, so the same repair applies.
        let preview_repair = match &entry.action {
            undo::Action::Burst { key, .. } => self.snap_preview_to_representative(*key),
            _ => Task::none(),
        };

        // Metadata/tag actions return to the acted-on card; a burst restored its
        // own focus above.
        let focus = match &entry.action {
            undo::Action::Burst { .. } => self.focused_index,
            _ => Some(entry.target),
        };
        let reveal = match focus {
            Some(target) if self.media.is_visible(target) => {
                self.focused_index = Some(target);
                self.scroll_focus_into_view(target)
            }
            _ => Task::none(),
        };
        Task::batch([preview_repair, reveal])
    }

    /// Tag an item and its burst/pair members, or untag them when they are all
    /// tagged already.
    fn toggle_tag(&mut self, path: &Path) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");
        let held = self.tag_state(idx) == TagState::Tagged;
        self.set_tag_for_file(idx, !held);
    }

    fn handle_file_tagged(&mut self, path: &Path) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");
        self.set_tag_for_file(idx, true);
    }

    fn handle_file_untagged(&mut self, path: &Path) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");
        self.set_tag_for_file(idx, false);
    }

    /// Tag or untag a file and its whole logical group (burst members and
    /// RAW+JPEG siblings), recording one undo unit and echoing to the status
    /// bar when anything changed.
    fn set_tag_for_file(&mut self, idx: usize, tag: bool) {
        let group = self.group_of(idx);
        let msg = format!(
            "{} → {}{}",
            if tag { "Tagged" } else { "Untagged" },
            self.display_name(idx),
            group_suffix(group.len())
        );
        self.tag_members(&group, tag, Some(idx), |_| msg);
    }

    /// Set the tag state of `members` as one undo unit and echo `message(n)`,
    /// where `n` is how many members actually changed. Undo returns focus to
    /// `target` (falling back to the first changed member). A no-op when no
    /// member changed state.
    fn tag_members(
        &mut self,
        members: &[usize],
        tag: bool,
        target: Option<usize>,
        message: impl FnOnce(usize) -> String,
    ) {
        let changed = self.set_tags(members, tag);
        if changed.is_empty() {
            return;
        }
        let n = changed.len();
        let target = target.unwrap_or(changed[0]);
        self.undo_stack.record(undo::Entry {
            target,
            action: undo::Action::Tag {
                members: changed,
                tagged: tag,
            },
        });
        self.echo(message(n));
    }

    /// Set the tag state of every member and persist it, returning the members
    /// whose state actually changed (the undo payload).
    fn set_tags(&mut self, members: &[usize], tag: bool) -> Vec<usize> {
        // `insert`/`remove` report whether the state changed, which also drops
        // the duplicate members a burst-spanning range hands in.
        let changed: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&member| {
                if tag {
                    self.selected.insert(member)
                } else {
                    self.selected.remove(&member)
                }
            })
            .collect();
        self.persist_tags(&changed, tag);
        changed
    }

    /// Set every member's tag state to `tag` and persist it, recording no undo
    /// entry: undo/redo replay already holds the state each member lands on,
    /// and an ingested frame leaves the working set for good.
    pub(super) fn apply_tags(&mut self, members: &[usize], tag: bool) {
        for &member in members {
            if tag {
                self.selected.insert(member);
            } else {
                self.selected.remove(&member);
            }
        }
        self.persist_tags(members, tag);
    }

    /// Persist the tag state of `members`. A no-op for an empty slice, so a
    /// replay that touched no tags costs no database commit.
    fn persist_tags(&mut self, members: &[usize], tag: bool) {
        if members.is_empty() {
            return;
        }
        let fingerprints = self.fingerprints_of(members.iter().copied());
        self.metadata.set_tagged(&fingerprints, tag);
    }

    /// The ingest fingerprints of `members`, the key their culling state is
    /// stored under.
    fn fingerprints_of(&self, members: impl Iterator<Item = usize>) -> Vec<String> {
        members
            .map(|member| self.media.item(member).fingerprint())
            .collect()
    }

    /// Give an item and its burst/pair members `rating`, or clear them when
    /// they all have it already.
    fn toggle_rating(&mut self, path: &Path, rating: i8) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");
        let held = self.group_has_rating(idx, rating);
        self.update_rating(path, if held { 0 } else { rating });
    }

    /// Give an item and its burst/pair members `label`, or clear them when
    /// they all have it already.
    fn toggle_color_label(&mut self, path: &Path, label: ColorLabel) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");
        let held = self.group_has_color_label(idx, Some(label));
        self.update_color_label(path, (!held).then_some(label));
    }

    /// Update rating for an item and its burst/pair members.
    fn update_rating(&mut self, path: &Path, rating: i8) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");

        if self.group_has_rating(idx, rating) {
            return;
        }

        let group = self.group_of(idx);
        let changes: Vec<(usize, i8, i8)> = group
            .iter()
            .map(|&member| (member, self.media.item(member).rating, rating))
            .collect();
        let assignments: Vec<(usize, i8)> = group.iter().map(|&member| (member, rating)).collect();
        self.set_rating_values(&assignments);
        // Rejecting takes a file out of the working set; un-rejecting does not put it back.
        let selection_removed: Vec<usize> = if rating == -1 {
            self.set_tags(&group, false)
        } else {
            Vec::new()
        };
        self.undo_stack.record(undo::Entry {
            target: idx,
            action: undo::Action::Rating {
                changes,
                selection_removed,
            },
        });
        let msg = format!(
            "{} → {}{} \u{b7} saved",
            rating_desc(rating),
            self.display_name(idx),
            group_suffix(group.len())
        );
        self.echo(msg);
        // Reconcile focus in case the rating change hid an item.
        self.reconcile_focus();
    }

    /// Update color label for an item and its burst/pair members.
    fn update_color_label(&mut self, path: &Path, color_label: Option<ColorLabel>) {
        let idx = self
            .media
            .index_of(path)
            .expect("a rendered grid path must resolve to a media item");

        if self.group_has_color_label(idx, color_label) {
            return;
        }

        let group = self.group_of(idx);
        let changes: Vec<(usize, Option<ColorLabel>, Option<ColorLabel>)> = group
            .iter()
            .map(|&member| (member, self.media.item(member).color_label, color_label))
            .collect();
        let assignments: Vec<(usize, Option<ColorLabel>)> =
            group.iter().map(|&member| (member, color_label)).collect();
        self.set_color_label_values(&assignments);
        self.undo_stack.record(undo::Entry {
            target: idx,
            action: undo::Action::ColorLabel { changes },
        });
        let msg = format!(
            "{} → {}{} \u{b7} saved",
            label_desc(color_label),
            self.display_name(idx),
            group_suffix(group.len())
        );
        self.echo(msg);
        self.reconcile_focus();
    }

    /// Apply each `(member, rating)` assignment: mutate the member's group and
    /// synchronously persist the new rating to metadata. Shared by the forward
    /// rating handler and undo/redo replay so both run identical mutate+persist
    /// code, and so persistence always completes before the caller's "· saved"
    /// echo (metadata writes are synchronous and crash on failure).
    fn set_rating_values(&mut self, assignments: &[(usize, i8)]) {
        for &(member, rating) in assignments {
            for fingerprint in self.apply_to_group(&[member], |item| item.rating = rating) {
                self.metadata.set_rating(&fingerprint, rating);
            }
        }
    }

    /// Apply each `(member, label)` assignment: mutate the member's group and
    /// synchronously persist the new color label to metadata. Shared by the
    /// forward label handler and undo/redo replay.
    fn set_color_label_values(&mut self, assignments: &[(usize, Option<ColorLabel>)]) {
        for &(member, label) in assignments {
            for fingerprint in self.apply_to_group(&[member], |item| item.color_label = label) {
                self.metadata.set_color_label(&fingerprint, label);
            }
        }
    }

    /// Apply `mutate` to every member of `group`, reconciling the view per
    /// item. Returns the mutated frames' fingerprints, for persistence.
    fn apply_to_group<F>(&mut self, group: &[usize], mut mutate: F) -> Vec<String>
    where
        F: FnMut(&mut Item),
    {
        let params = self.config.params();
        group
            .iter()
            .map(|&idx| {
                self.media.mutate_item(idx, &params, &mut mutate);
                self.media.item(idx).fingerprint()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ferrocull_core::{
        ColorLabel,
        media::{CaptureTime, CullingState, Item},
    };

    use super::{
        super::{
            Ferrocull, ViewMode, dispatch,
            tests::{app, arrive},
            window::grid_message,
        },
        rating_desc, update,
    };
    use crate::{
        messages::{Message, filters, grid},
        views::thumbnails::Event,
    };

    const REPRESENTATIVE: usize = 2;

    const PLAIN: CullingState = CullingState {
        rating: 0,
        color_label: None,
        tagged: false,
    };

    const CULLED: CullingState = CullingState {
        rating: 2,
        color_label: Some(ColorLabel::Red),
        tagged: true,
    };

    const MIXED: [CullingState; 3] = [CULLED, PLAIN, PLAIN];

    /// An app whose frame `c` was culled before `d` and `e` joined it in a
    /// collapsed burst, so the burst's frames hold different values.
    fn app_with_burst(dir: &tempfile::TempDir) -> Ferrocull {
        let mut state = app(dir);
        let first = state.media.item(REPRESENTATIVE).clone();
        cull(&mut state, &first.path);
        for name in ["d", "e"] {
            let mut item = first.clone();
            item.path.set_file_name(name);
            state.media.insert(item, &state.config.params());
        }
        assert_culling(&state, MIXED, "before the change");
        state
    }

    fn send(state: &mut Ferrocull, message: grid::Message) {
        // The returned task is at most a scroll of the grid widget, and there is
        // no widget here to run it.
        drop(update(state, message));
    }

    /// Gives the frame at `path` the values of [`CULLED`].
    fn cull(state: &mut Ferrocull, path: &Path) {
        for message in [
            grid::Message::FileRated(path.to_owned(), CULLED.rating),
            grid::Message::FileColorLabelSet(path.to_owned(), CULLED.color_label),
            grid::Message::FileTagged(path.to_owned()),
        ] {
            send(state, message);
        }
    }

    #[track_caller]
    fn assert_culling(state: &Ferrocull, burst: [CullingState; 3], when: &str) {
        let [c, d, e] = burst;
        let expected = [PLAIN, PLAIN, c, d, e];
        let items = state.media.items();
        let shown: Vec<CullingState> = items
            .iter()
            .enumerate()
            .map(|(idx, item)| CullingState {
                rating: item.rating,
                color_label: item.color_label,
                tagged: state.selected.contains(&idx),
            })
            .collect();
        let stored: Vec<CullingState> = items
            .iter()
            .map(|item| state.metadata.load(&item.fingerprint(), None))
            .collect();
        assert_eq!(shown, expected, "app state {when}");
        assert_eq!(stored, expected, "database {when}");
    }

    #[track_caller]
    fn assert_round_trip(
        state: &mut Ferrocull,
        message: grid::Message,
        before: [CullingState; 3],
        after: [CullingState; 3],
    ) {
        send(state, message);
        assert_culling(state, after, "after the change");
        send(state, grid::Message::Undo);
        assert_culling(state, before, "after undo");
        send(state, grid::Message::Redo);
        assert_culling(state, after, "after redo");
        send(state, grid::Message::Undo);
        assert_culling(state, before, "after the second undo");
    }

    #[test]
    fn rating_a_burst_round_trips_each_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        assert_round_trip(
            &mut state,
            grid::Message::FileRated(path, 5),
            MIXED,
            MIXED.map(|frame| CullingState { rating: 5, ..frame }),
        );
    }

    #[test]
    fn labelling_a_burst_round_trips_each_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        let color_label = Some(ColorLabel::Green);
        assert_round_trip(
            &mut state,
            grid::Message::FileColorLabelSet(path, color_label),
            MIXED,
            MIXED.map(|frame| CullingState {
                color_label,
                ..frame
            }),
        );
    }

    #[test]
    fn rating_a_mixed_burst_with_its_representatives_rating_covers_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        let rating = CULLED.rating;
        assert_round_trip(
            &mut state,
            grid::Message::FileRated(path, rating),
            MIXED,
            MIXED.map(|frame| CullingState { rating, ..frame }),
        );
    }

    #[test]
    fn labelling_a_mixed_burst_with_its_representatives_label_covers_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        let color_label = CULLED.color_label;
        assert_round_trip(
            &mut state,
            grid::Message::FileColorLabelSet(path, color_label),
            MIXED,
            MIXED.map(|frame| CullingState {
                color_label,
                ..frame
            }),
        );
    }

    /// A recorded no-op would take the undo that should restore the burst.
    #[test]
    fn repeating_a_value_the_whole_burst_holds_records_no_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        for message in [
            grid::Message::FileRated(path.clone(), 5),
            grid::Message::FileColorLabelSet(path, Some(ColorLabel::Green)),
        ] {
            send(&mut state, message.clone());
            send(&mut state, message);
            send(&mut state, grid::Message::Undo);
            assert_culling(&state, MIXED, "after one undo");
        }
    }

    /// The burst starts partly tagged, so each direction must put back only
    /// the frames it changed.
    #[test]
    fn tagging_a_burst_round_trips_only_the_frames_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        for (message, tagged) in [
            (grid::Message::FileTagged(path.clone()), true),
            (grid::Message::FileUntagged(path), false),
        ] {
            assert_round_trip(
                &mut state,
                message,
                MIXED,
                MIXED.map(|frame| CullingState { tagged, ..frame }),
            );
        }
    }

    #[test]
    fn rejecting_a_burst_untags_it_until_undone() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        let rated = |rating| {
            MIXED.map(|frame| CullingState {
                rating,
                tagged: false,
                ..frame
            })
        };
        let reject = grid::Message::RejectFile(path);
        assert_round_trip(&mut state, reject.clone(), MIXED, rated(-1));

        // Un-rejecting clears the rating but does not tag the frames again.
        send(&mut state, reject.clone());
        assert_round_trip(&mut state, reject, rated(-1), rated(0));
    }

    #[test]
    fn a_toggle_covers_a_mixed_burst_then_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let path = state.media.item(REPRESENTATIVE).path.clone();
        let label = CULLED.color_label.unwrap();
        let rated = |rating| MIXED.map(|frame| CullingState { rating, ..frame });
        let labelled = |color_label| {
            MIXED.map(|frame| CullingState {
                color_label,
                ..frame
            })
        };
        for (toggle, covered, cleared) in [
            (
                grid::Message::RatingToggled(path.clone(), CULLED.rating),
                rated(CULLED.rating),
                rated(0),
            ),
            (
                grid::Message::ColorLabelToggled(path, label),
                labelled(Some(label)),
                labelled(None),
            ),
        ] {
            assert_round_trip(&mut state, toggle.clone(), MIXED, covered);
            send(&mut state, toggle.clone());
            assert_round_trip(&mut state, toggle, covered, cleared);
            send(&mut state, grid::Message::Undo);
            assert_culling(&state, MIXED, "after undoing both toggles");
        }
    }

    /// Tagging only the hidden frame `d` leaves the shown frame `c` untagged.
    #[test]
    fn a_tag_toggle_covers_a_mixed_burst_whichever_frame_is_tagged() {
        for tagged_frame in ["c", "d"] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            for name in ["d", "e"] {
                add_frame(&mut state, name, 120);
            }
            // Tagged through an expanded burst, so only this frame holds the tag.
            send(&mut state, grid::Message::FileFocused(path("c")));
            send(&mut state, grid::Message::ToggleFocusedBurst);
            send(&mut state, grid::Message::FileTagged(path(tagged_frame)));
            send(&mut state, grid::Message::ToggleFocusedBurst);

            assert_tag_toggle(&mut state, "c", &[tagged_frame], &["c", "d", "e"]);
        }
    }

    #[test]
    fn a_tag_toggle_covers_a_mixed_raw_and_jpeg_pair() {
        for tagged_frame in ["d.raw", "d.jpg"] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            for name in ["d.raw", "d.jpg"] {
                add_frame(&mut state, name, 180);
            }
            // Tagged before the two are paired, so only this frame holds the tag.
            send(&mut state, grid::Message::FileTagged(path(tagged_frame)));
            let params = state.config.params();
            let paired = Some(path("d.jpg"));
            state
                .media
                .mutate_item(3, &params, |raw| raw.jpeg_pair = paired);

            assert_tag_toggle(&mut state, "d.raw", &[tagged_frame], &["d.raw", "d.jpg"]);
        }
    }

    #[test]
    fn rejecting_a_burst_with_a_rejected_representative_rejects_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let first = state.media.item(REPRESENTATIVE).clone();
        send(&mut state, grid::Message::RejectFile(first.path.clone()));
        for name in ["d", "e"] {
            let mut item = first.clone();
            item.path.set_file_name(name);
            state.media.insert(item, &state.config.params());
        }
        let rejected = CullingState {
            rating: -1,
            ..PLAIN
        };
        // Tagged through an expanded burst, so only this frame holds the tag.
        send(&mut state, grid::Message::FileFocused(path("d")));
        send(&mut state, grid::Message::ToggleFocusedBurst);
        send(&mut state, grid::Message::FileTagged(path("d")));
        send(&mut state, grid::Message::ToggleFocusedBurst);
        let tagged = CullingState {
            tagged: true,
            ..PLAIN
        };
        let mixed = [rejected, tagged, PLAIN];
        assert_culling(&state, mixed, "before the change");

        let reject = grid::Message::RejectFile(first.path);
        assert_round_trip(&mut state, reject.clone(), mixed, [rejected; 3]);
        send(&mut state, reject.clone());
        assert_round_trip(&mut state, reject, [rejected; 3], [PLAIN; 3]);
    }

    #[test]
    fn rejecting_a_mixed_raw_and_jpeg_pair_covers_both() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_frame(&mut state, "d.raw", 180);
        send(&mut state, grid::Message::RejectFile(path("d.raw")));
        add_frame(&mut state, "d.jpg", 180);
        let params = state.config.params();
        let paired = Some(path("d.jpg"));
        state
            .media
            .mutate_item(3, &params, |raw| raw.jpeg_pair = paired);
        let ratings = |app: &Ferrocull| [3, 4].map(|idx: usize| app.media.item(idx).rating);
        assert_eq!(ratings(&state), [-1, 0], "before the change");

        for (message, expected) in [
            (grid::Message::RejectFile(path("d.raw")), [-1, -1]),
            (grid::Message::RejectFile(path("d.raw")), [0, 0]),
            (grid::Message::Undo, [-1, -1]),
            (grid::Message::Undo, [-1, 0]),
        ] {
            let when = format!("after {message:?}");
            send(&mut state, message);
            assert_eq!(ratings(&state), expected, "{when}");
        }
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from("/src").join(name)
    }

    fn add_frame(state: &mut Ferrocull, name: &str, second: i64) {
        let item = Item {
            path: path(name),
            capture_time: CaptureTime::new(jiff::Timestamp::from_second(second).unwrap(), 0),
            ..state.media.item(0).clone()
        };
        state.media.insert(item, &state.config.params());
    }

    fn hide_rejected(state: &mut Ferrocull) {
        drop(dispatch(
            state,
            Message::Filters(filters::Message::HideRejectedToggled),
        ));
    }

    #[track_caller]
    fn assert_tagged(state: &Ferrocull, expected: &[&str], when: &str) {
        let names = |is_tagged: &dyn Fn(usize) -> bool| -> Vec<String> {
            (0..state.media.len())
                .filter(|&idx| is_tagged(idx))
                .map(|idx| state.display_name(idx))
                .collect()
        };
        let stored = |idx| {
            let fingerprint = state.media.item(idx).fingerprint();
            state.metadata.load(&fingerprint, None).tagged
        };
        assert_eq!(
            names(&|idx| state.selected.contains(&idx)),
            expected,
            "app state {when}"
        );
        assert_eq!(names(&stored), expected, "database {when}");
    }

    /// Toggles the tag of a partly tagged group twice, then undoes both.
    #[track_caller]
    fn assert_tag_toggle(state: &mut Ferrocull, shown: &str, mixed: &[&str], group: &[&str]) {
        assert_tagged(state, mixed, "before the change");
        let toggle = grid::Message::FileTagToggled(path(shown));
        for (message, expected) in [
            (toggle.clone(), group),
            (toggle, &[]),
            (grid::Message::Undo, group),
            (grid::Message::Undo, mixed),
        ] {
            let when = format!("after {message:?}, starting from {mixed:?}");
            send(state, message);
            assert_tagged(state, expected, &when);
        }
    }

    #[track_caller]
    fn assert_focus(state: &Ferrocull, expected: Option<&str>, when: &str) {
        let focused = state.focused_index.map(|idx| state.display_name(idx));
        assert_eq!(focused.as_deref(), expected, "focus {when}");
    }

    /// The range holds a collapsed burst whose first frame is already tagged,
    /// and has a frame outside it on either side.
    #[test]
    fn a_range_tag_covers_both_ends_and_whole_bursts_in_either_direction() {
        for (anchor, target) in [("b", "f"), ("f", "b")] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_burst(&dir);
            add_frame(&mut state, "f", 180);
            add_frame(&mut state, "g", 240);
            let when = |step| format!("{step}, from {anchor} to {target}");

            send(&mut state, grid::Message::FileFocused(path(anchor)));
            send(&mut state, grid::Message::RangeTagTo(path(target)));
            let tagged = ["b", "c", "d", "e", "f"];
            assert_tagged(&state, &tagged, &when("after the range tag"));
            assert_focus(&state, Some(target), &when("after the range tag"));

            send(&mut state, grid::Message::FileFocused(path("a")));
            send(&mut state, grid::Message::Undo);
            assert_tagged(&state, &["c"], &when("after undo"));
            assert_focus(&state, Some(target), &when("after undo"));

            send(&mut state, grid::Message::FileFocused(path("a")));
            send(&mut state, grid::Message::Redo);
            assert_tagged(&state, &tagged, &when("after redo"));
            assert_focus(&state, Some(target), &when("after redo"));
        }
    }

    #[test]
    fn a_range_tag_without_focus_only_moves_focus() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        send(&mut state, grid::Message::RangeTagTo(path("b")));
        assert_tagged(&state, &[], "after the click");
        assert_focus(&state, Some("b"), "after the click");
    }

    /// The grid is two columns wide: `a b`, `c d`, `e`.
    #[test]
    fn extending_tags_from_the_old_focus_to_the_new_one() {
        use grid::Direction::{Down, Left, Right, Up};

        let cases: [(Option<&str>, grid::Direction, &[&str], &str); 9] = [
            (Some("b"), Right, &["b", "c"], "c"),
            (Some("c"), Left, &["b", "c"], "b"),
            (Some("b"), Down, &["b", "c", "d"], "d"),
            (Some("d"), Up, &["b", "c", "d"], "b"),
            (Some("e"), Right, &["e"], "e"),
            (None, Right, &["a"], "a"),
            (None, Down, &["a"], "a"),
            (None, Left, &["e"], "e"),
            (None, Up, &["e"], "e"),
        ];
        for (from, direction, tagged, lands_on) in cases {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            add_frame(&mut state, "d", 180);
            add_frame(&mut state, "e", 240);
            send(&mut state, grid::Message::Resized(400.0));
            if let Some(name) = from {
                send(&mut state, grid::Message::FileFocused(path(name)));
            }
            let when = format!("after {direction:?} from {from:?}");
            send(&mut state, grid::Message::ExtendFocus(direction));
            assert_tagged(&state, tagged, &when);
            assert_focus(&state, Some(lands_on), &when);
        }
    }

    #[test]
    fn tag_all_tags_whole_bursts_until_undone() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        send(&mut state, grid::Message::FileFocused(path("c")));

        send(&mut state, grid::Message::TagAll);
        assert_tagged(&state, &["a", "b", "c", "d", "e"], "after Tag all");

        send(&mut state, grid::Message::FileFocused(path("a")));
        send(&mut state, grid::Message::Undo);
        assert_tagged(&state, &["c"], "after undo");
        assert_focus(&state, Some("c"), "after undo");
    }

    #[test]
    fn tag_all_skips_frames_a_filter_hides() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        send(&mut state, grid::Message::RejectFile(path("b")));
        hide_rejected(&mut state);

        send(&mut state, grid::Message::TagAll);
        assert_tagged(&state, &["a", "c"], "after Tag all");
    }

    #[test]
    fn untag_all_clears_frames_a_filter_hides() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        send(&mut state, grid::Message::RejectFile(path("b")));
        send(&mut state, grid::Message::FileTagged(path("b")));
        hide_rejected(&mut state);
        send(&mut state, grid::Message::FileFocused(path("c")));

        send(&mut state, grid::Message::UntagAll);
        assert_tagged(&state, &[], "after Untag all");

        send(&mut state, grid::Message::FileFocused(path("a")));
        send(&mut state, grid::Message::Undo);
        assert_tagged(&state, &["b", "c"], "after undo");
        assert_focus(&state, Some("c"), "after undo");
    }

    /// The arriving frame is stored with the opposite tag, so only the command
    /// can account for the one it ends up with. Stored as rejected, it arrives
    /// hidden by the filter.
    #[test]
    fn an_all_command_covers_frames_the_scan_still_adds() {
        let commands: [(grid::Message, bool, &[&str]); 2] = [
            (grid::Message::TagAll, false, &["a", "b", "c", "d"]),
            (grid::Message::UntagAll, true, &[]),
        ];
        for ((command, stored, tagged), rating) in commands
            .into_iter()
            .flat_map(|case| [(case.clone(), 0), (case, -1)])
        {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            hide_rejected(&mut state);
            state.thumbnail_jobs_in_flight = 1;
            let first = state.media.item(0).clone();
            let arriving = Item {
                path: path("d"),
                ..first
            };
            let fingerprint = arriving.fingerprint();
            state.metadata.set_rating(&fingerprint, rating);
            state.metadata.set_tagged(&[fingerprint], stored);

            let when = format!("after {command:?}, arriving rated {rating}");
            send(&mut state, command);
            arrive(&mut state, arriving, None);
            assert_eq!(state.media.is_visible(3), rating == 0, "shown {when}");
            assert_tagged(&state, tagged, &when);
        }
    }

    #[test]
    fn culling_a_raw_covers_the_jpeg_it_hides() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_frame(&mut state, "d.jpg", 180);
        let raw = Item {
            path: path("d.raw"),
            jpeg_pair: Some(path("d.jpg")),
            ..state.media.item(3).clone()
        };
        state.media.insert(raw, &state.config.params());

        cull(&mut state, &path("d.raw"));

        assert_tagged(&state, &["d.jpg", "d.raw"], "after culling the RAW");
        for item in &state.media.items()[3..] {
            let stored = state.metadata.load(&item.fingerprint(), None);
            let name = item.path.display();
            assert_eq!(item.rating, CULLED.rating, "app state of {name}");
            assert_eq!(item.color_label, CULLED.color_label, "app state of {name}");
            assert_eq!(stored, CULLED, "database for {name}");
        }
    }

    #[test]
    fn undo_and_redo_never_leave_focus_on_a_hidden_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        hide_rejected(&mut state);
        send(&mut state, grid::Message::RejectFile(path("b")));
        send(&mut state, grid::Message::FileFocused(path("a")));

        send(&mut state, grid::Message::Undo);
        assert_focus(&state, Some("b"), "after undo shows the frame again");
        send(&mut state, grid::Message::Redo);
        assert_focus(&state, None, "after redo hides the frame");
    }

    #[test]
    fn undoing_a_burst_fold_puts_focus_back_on_the_hidden_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        send(&mut state, grid::Message::FileFocused(path("c")));
        send(&mut state, grid::Message::ToggleFocusedBurst);
        send(&mut state, grid::Message::FileFocused(path("d")));

        send(&mut state, grid::Message::ToggleFocusedBurst);
        assert_focus(&state, Some("c"), "after the fold");
        send(&mut state, grid::Message::Undo);
        assert_focus(&state, Some("d"), "after undo");
        send(&mut state, grid::Message::Redo);
        assert_focus(&state, Some("c"), "after redo");
    }

    #[test]
    fn a_range_tag_and_its_undo_scroll_to_the_target() {
        const WIDTH: f32 = 200.0;

        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        send(&mut state, grid::Message::Resized(WIDTH));
        send(
            &mut state,
            grid::Message::Scrolled {
                offset: 0.0,
                viewport_height: WIDTH,
                content_height: 3.0 * WIDTH,
            },
        );

        for message in [grid::Message::RangeTagTo(path("c")), grid::Message::Undo] {
            send(&mut state, grid::Message::FocusHome);
            let when = format!("after {message:?}");
            let scroll = update(&mut state, message);
            assert_eq!(scroll.units(), 1, "scrolls asked of the widget {when}");
            assert_focus(&state, Some("c"), &when);
            assert_eq!(state.focused_ordinal_in_view(WIDTH), Some(2), "{when}");
        }
    }

    #[test]
    fn a_narrower_then_shorter_grid_keeps_the_focused_card_in_view() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let report = |viewport_height| grid::Message::Scrolled {
            offset: 0.0,
            viewport_height,
            content_height: 600.0,
        };
        send(&mut state, grid::Message::Resized(220.0));
        send(&mut state, report(400.0));
        send(&mut state, grid::Message::FileFocused(path("b")));
        assert_eq!(state.focused_ordinal_in_view(220.0), Some(1), "at first");

        send(&mut state, grid::Message::Resized(200.0));
        send(&mut state, report(150.0));
        assert!(state.grid_scroll_y > 0.0, "the first row still fills it");
        assert_eq!(state.focused_ordinal_in_view(200.0), Some(1), "after");
    }

    fn on_grid(state: &mut Ferrocull, event: Event, shift: bool, command: bool) {
        send(state, grid_message(event, shift, command));
    }

    /// Every click a card takes, with the modifiers held for it. The double click
    /// opens a preview, which loads on the runtime of a `tokio::test`.
    fn card_clicks(state: &Ferrocull, idx: usize) -> [(&'static str, Event, bool, bool); 5] {
        let path = || state.media.item(idx).path.clone();
        [
            ("click", Event::CellClicked(idx, path()), false, false),
            ("Shift+click", Event::CellClicked(idx, path()), true, false),
            ("Ctrl+click", Event::CellClicked(idx, path()), false, true),
            ("double click", Event::CellDoubleClicked(idx), false, false),
            ("star", Event::RatingToggled(idx, path(), 3), false, false),
        ]
    }

    /// Clicks on the card of `gone`, which `hide` has just taken out of the
    /// grid, and moves on with the keyboard.
    #[track_caller]
    fn assert_clicks_do_nothing(gone: usize, focus: Option<usize>, hide: impl Fn(&mut Ferrocull)) {
        for click in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_burst(&dir);
            send(&mut state, grid::Message::Resized(200.0));
            hide(&mut state);
            state.focused_index = focus;
            assert!(!state.media.is_visible(gone), "the card is still shown");
            let rating = state.media.item(gone).rating;

            let (name, event, shift, command) = card_clicks(&state, gone)[click].clone();
            on_grid(&mut state, event, shift, command);
            assert_eq!(state.focused_index, focus, "focus after a {name}");
            assert_tagged(&state, &["c"], &format!("after a {name}"));
            assert_eq!(state.media.item(gone).rating, rating, "after a {name}");
            assert!(
                matches!(state.view_mode, ViewMode::Grid),
                "a {name} opened a view"
            );
            send(&mut state, grid::Message::FocusDown);
        }
    }

    #[tokio::test]
    async fn a_click_on_a_card_just_rejected_out_of_the_grid_does_nothing() {
        for focus in [Some(1), None] {
            assert_clicks_do_nothing(0, focus, |state| {
                hide_rejected(state);
                send(state, grid::Message::RejectFile(path("a")));
            });
        }
    }

    #[tokio::test]
    async fn a_click_on_a_card_just_folded_into_its_burst_does_nothing() {
        let member = REPRESENTATIVE + 1;
        assert_clicks_do_nothing(member, Some(REPRESENTATIVE), |state| {
            state.focused_index = Some(REPRESENTATIVE);
            send(state, grid::Message::ToggleFocusedBurst);
            assert!(state.media.is_visible(member), "the burst did not open");
            send(state, grid::Message::ToggleFocusedBurst);
        });
    }

    /// The clicked card stays in the grid while its burst goes: an earlier frame
    /// arrives and gives the burst another key, or the rest of it is rejected.
    #[test]
    fn a_click_on_a_burst_badge_that_has_just_gone_does_nothing() {
        let rekey: fn(&mut Ferrocull) = |state| add_frame(state, "earlier", 119);
        let break_up: fn(&mut Ferrocull) = |state| {
            hide_rejected(state);
            for name in ["d", "e"] {
                send(state, grid::Message::RejectFile(path(name)));
            }
        };
        for (when, change) in [("rekeyed", rekey), ("broken up", break_up)] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_burst(&dir);
            state.focused_index = Some(REPRESENTATIVE);
            send(&mut state, grid::Message::ToggleFocusedBurst);
            let key = state.media.burst_of()[&REPRESENTATIVE];
            change(&mut state);
            assert!(!state.media.burst_map().contains_key(&key), "not {when}");
            assert!(state.media.is_visible(REPRESENTATIVE), "{when}");
            let shown = state.media.visible_len();

            let badge = Event::BurstToggle(REPRESENTATIVE, key);
            on_grid(&mut state, badge, false, false);
            assert_eq!(state.media.visible_len(), shown, "{when}");
            assert_focus(&state, Some("c"), when);
        }
    }

    #[test]
    fn the_badge_of_a_burst_member_folds_it_once_and_cannot_reopen_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        let key = state.media.burst_of()[&REPRESENTATIVE];
        let badge = |idx| Event::BurstToggle(idx, key);
        let member = REPRESENTATIVE + 1;

        on_grid(&mut state, badge(REPRESENTATIVE), false, false);
        assert!(state.media.is_burst_expanded(key), "opened from its cover");
        on_grid(&mut state, badge(member), false, false);
        assert!(!state.media.is_burst_expanded(key), "folded from a member");
        // Built from the same drawn grid, where the member still had a card.
        on_grid(&mut state, badge(member), false, false);
        assert!(!state.media.is_burst_expanded(key), "the member has gone");
    }

    /// Rejecting `s` splits the burst: `p`, `q` and `r` keep its key, and `t` is
    /// left on its own.
    #[test]
    fn a_click_on_the_badge_of_a_card_just_split_off_leaves_the_burst_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for (name, second) in [("p", 200), ("q", 201), ("r", 202), ("s", 203), ("t", 204)] {
            add_frame(&mut state, name, second);
        }
        hide_rejected(&mut state);
        state.focused_index = state.media.index_of(&path("p"));
        send(&mut state, grid::Message::ToggleFocusedBurst);
        let split_off = state.media.index_of(&path("t")).unwrap();
        let key = state.media.burst_of()[&split_off];

        send(&mut state, grid::Message::RejectFile(path("s")));
        assert!(state.media.is_visible(split_off));
        assert_eq!(state.media.burst_map()[&key].len(), 3);
        let badge = Event::BurstToggle(split_off, key);
        on_grid(&mut state, badge, false, false);
        assert!(state.media.is_burst_expanded(key));
    }

    #[test]
    fn a_click_on_the_badge_of_a_card_just_rejected_leaves_its_burst_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_burst(&dir);
        add_frame(&mut state, "f", 120);
        hide_rejected(&mut state);
        let key = state.media.burst_of()[&REPRESENTATIVE];
        let badge = |idx| Event::BurstToggle(idx, key);

        on_grid(&mut state, badge(REPRESENTATIVE), false, false);
        assert!(state.media.is_burst_expanded(key), "a badge still shown");

        let rejected = REPRESENTATIVE + 1;
        send(&mut state, grid::Message::RejectFile(path("d")));
        assert!(!state.media.is_visible(rejected));
        on_grid(&mut state, badge(rejected), false, false);
        assert!(state.media.is_burst_expanded(key), "a badge that has gone");
    }

    #[tokio::test]
    async fn a_click_on_a_card_still_shown_acts_on_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for (name, event, shift, command) in card_clicks(&state, 1) {
            state.view_mode = ViewMode::Grid;
            state.focused_index = Some(0);
            on_grid(&mut state, event, shift, command);
            let focus = state.focused_index;
            let when = format!("after a {name}");
            match name {
                "Shift+click" => assert_tagged(&state, &["a", "b"], &when),
                "click" => {
                    assert_eq!(focus, Some(1), "{when}");
                    assert_tagged(&state, &[], &when);
                }
                // The tag the Shift+click left comes off again.
                "Ctrl+click" => assert_tagged(&state, &["a"], &when),
                "double click" => assert!(matches!(state.view_mode, ViewMode::Preview(_))),
                "star" => assert_eq!(state.media.item(1).rating, 3),
                _ => unreachable!("no expectation for a {name}"),
            }
        }
    }

    #[test]
    fn rating_desc_words_every_rating_state() {
        assert_eq!(rating_desc(-1), "Rejected");
        assert_eq!(rating_desc(0), "Unrated");
        assert_eq!(rating_desc(1), "1 star");
        assert_eq!(rating_desc(3), "3 stars");
        assert_eq!(rating_desc(5), "5 stars");
    }

    /// Status echoes are one plain string rendered in the UI font, so a rating
    /// is spelled out: an icon-font glyph cannot ride in a format string, and a
    /// Unicode star would fall back to whatever the system serves.
    #[test]
    fn rating_desc_carries_no_glyph() {
        for rating in -1..=5 {
            let desc = rating_desc(rating);
            assert!(desc.is_ascii(), "{rating} echoes non-ASCII: {desc}");
        }
    }
}
