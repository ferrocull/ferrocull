use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    ops::RangeInclusive,
    path::PathBuf,
};

use ferrocull_core::{
    ColorLabel,
    media::{Item, SortKey, SortOrder},
};
use iced::{
    Color, ContentFit, Element, Fill, Point, Shrink, Size,
    widget::{
        Space, Stack, center, column, container, grid, image, mouse_area, responsive, row,
        scrollable, sensor, text,
    },
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use super::rating::{StarEvent, star_rating_row};
use crate::{
    app::file_count,
    fonts,
    media_view::{BurstStatus, TagState},
    styles,
    theme::{COLOR_LABELS, colors, spacing, tokens},
    views::{burst, status},
    widgets::{hover_tracker, wheel_area},
};

/// What happened inside a thumbnail card (no idx, no path — parent enriches).
#[derive(Clone)]
#[expect(
    variant_size_differences,
    reason = "BurstToggle carries a Timestamp; boxing would add an alloc per UI event"
)]
enum CellEvent {
    Clicked,
    DoubleClicked,
    RatingToggled(i8),
    StarHover(Option<i8>),
    BurstToggle(Timestamp),
}

/// What happened in the grid (enriched with idx/path by the cell builder closure).
#[derive(Clone)]
pub(crate) enum Event {
    CellClicked(PathBuf),
    CellDoubleClicked(usize),
    /// Item the cursor sits over, or `None` when it is over no card.
    Hover(Option<usize>),
    RatingToggled(PathBuf, i8),
    StarHover(Option<i8>),
    BurstToggle(Timestamp),
    /// Wheel scrolled over the grid — the parent snaps row-by-row.
    Wheel(iced::mouse::ScrollDelta),
    /// Viewport report from the scrollable: absolute y offset plus the
    /// viewport/content heights (fires on scrolls, window resizes, and item
    /// loads). The heights let the parent tell a user scroll from an offset
    /// clamp caused by a geometry change.
    Scrolled {
        offset: f32,
        viewport_height: f32,
        content_height: f32,
    },
    /// The grid's laid-out content width, exactly the width the `responsive`
    /// closure lays the columns out against. A zero-height sensor carries it,
    /// so it arrives on the first layout and then only when the width itself
    /// moved.
    Resized(f32),
}

/// Smallest nominal thumbnail size, in logical pixels. It bounds the chosen
/// size, and through it the densest grid the controls reach: [`column_range`]
/// ends at the column count this size produces.
///
/// A card draws its info bar, star row, and badges at fixed text sizes, and the
/// floor keeps all three readable on the smallest cards the controls produce.
/// Those are narrower than the chosen size: [`grid_metrics`] fits a whole number
/// of columns, so a rendered cell runs up to one column-share below it. Nothing
/// hides at any size.
pub(crate) const THUMBNAIL_SIZE_MIN: u32 = 150;
/// Largest nominal thumbnail size, in logical pixels. It bounds the chosen size,
/// and through it the sparsest grid the controls reach: [`column_range`] starts
/// at the column count this size produces.
pub(crate) const THUMBNAIL_SIZE_MAX: u32 = 448;
/// Widget ID for the thumbnail scrollable — used by `snap_to` to scroll to items.
pub(crate) const GRID_SCROLLABLE_ID: &str = "thumbnail-grid";
/// Width of the scrollbar rail, and of the strip kept free for it at the right
/// edge of the grid. The strip is there even while the content fits and no rail
/// shows, so the grid's width never depends on its height.
pub(crate) const SCROLLBAR_GUTTER: f32 = 10.0;

/// Gap between two cells, across and down alike, before it is floored to the
/// physical pixel grid. Small, because each cell also keeps an inset of its own.
const CELL_GAP: f32 = 4.0;
/// Space between a cell's edge and its content. Holds the focus ring.
const CELL_INSET: f32 = 4.0;
/// Space between a photograph and its caption.
const CAPTION_GAP: f32 = 3.0;
const CAPTION_HEIGHT: f32 = 22.0;

/// Rendered geometry of one grid cell: its size and the gap to the next cell,
/// across and down alike. All three are whole physical pixels at the window
/// scale, so every column and row stride lands on the device pixel grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CellGeometry {
    pub width: f32,
    pub height: f32,
    pub gap: f32,
}

impl CellGeometry {
    /// Distance from one card's left edge to the next.
    fn col_pitch(self) -> f32 {
        self.width + self.gap
    }

    /// Distance from one card's top edge to the one below.
    fn row_pitch(self) -> f32 {
        self.height + self.gap
    }

    /// Width of `count` cells side by side, including the gaps between them.
    fn col_span(self, count: usize) -> f32 {
        span(self.width, self.gap, count)
    }

    /// Height of `count` cells under each other, including the gaps between
    /// them.
    fn row_span(self, count: usize) -> f32 {
        span(self.height, self.gap, count)
    }
}

/// Extent of `count` lengths with a `gap` between each two.
#[expect(
    clippy::cast_precision_loss,
    reason = "cell counts are far below f32's 2^23 exact-integer range"
)]
fn span(length: f32, gap: f32, count: usize) -> f32 {
    length * count as f32 + gap * count.saturating_sub(1) as f32
}

/// What a cell is made of, top to bottom: an inset, the 3:2 area the photograph
/// is fitted in, a space, the caption and an inset again. Whole physical pixels
/// like the [`CellGeometry`] they add up to.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CellParts {
    inset: f32,
    image: Size,
    caption_gap: f32,
    caption_height: f32,
}

/// Column count and cell geometry for a given available content width and
/// `nominal` cell width (the chosen thumbnail size).
pub(crate) fn grid_metrics(available: f32, nominal: u32, scale: f32) -> (usize, CellGeometry) {
    let (cols, cell, _) = grid_layout(available, nominal, scale);
    (cols, cell)
}

/// [`grid_metrics`] with the parts of the cell, for the card that renders them.
///
/// Mirrors iced's fluid column count (`ceil`) but floors every length to whole
/// *physical* pixels (logical × `scale`) so every card edge lands on the device
/// pixel grid. iced's `crisp` snapping rounds each quad independently in
/// physical pixels at draw time; a fractional cell width rounds the card and its
/// centered, `Contain`-fit image to different edges, and a fractional gap
/// carries that error into every column origin through the stride, so photos
/// appear to drift ~1px at specific window widths and scale factors.
/// Whole-physical-pixel lengths make the snapping a no-op. The height is summed
/// in physical pixels and divided once, so it is exactly what its parts add up
/// to.
///
/// The column count and the cell width both divide the row by the raw
/// [`CELL_GAP`]. That is the formula [`nominal_for_columns`] inverts.
/// Quantizing only ever narrows the gap, so the row still fits. What the two
/// floors give up (under one physical pixel per column, under one per gutter)
/// becomes a trailing margin.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "available is non-negative, so the column count is a small positive integer"
)]
#[expect(
    clippy::cast_precision_loss,
    reason = "column counts and thumbnail sizes are far below f32's 2^23 exact-integer range"
)]
fn grid_layout(available: f32, nominal: u32, scale: f32) -> (usize, CellGeometry, CellParts) {
    let cols = (((available + CELL_GAP) / (nominal as f32 + CELL_GAP)).ceil() as usize).max(1);
    let exact = (available - CELL_GAP * (cols - 1) as f32) / cols as f32;

    // Physical pixels from here to the division by the scale.
    let floored = |logical: f32| (logical * scale).floor();
    let width = floored(exact);
    let inset = floored(CELL_INSET);
    let image_width = (width - 2.0 * inset).max(0.0);
    let image_height = (image_width * 2.0 / 3.0).floor();
    let caption_gap = floored(CAPTION_GAP);
    let caption_height = floored(CAPTION_HEIGHT);
    let height = 2.0 * inset + image_height + caption_gap + caption_height;

    let cell = CellGeometry {
        width: width / scale,
        height: height / scale,
        gap: floored(CELL_GAP) / scale,
    };
    let parts = CellParts {
        inset: inset / scale,
        image: Size::new(image_width / scale, image_height / scale),
        caption_gap: caption_gap / scale,
        caption_height: caption_height / scale,
    };
    (cols, cell, parts)
}

/// Column count `nominal` lays a grid of `width` out in.
pub(crate) fn columns_for(width: f32, nominal: u32, scale: f32) -> usize {
    grid_metrics(width, nominal, scale).0
}

/// The column counts a grid of `width` can show, fewest first: the count at
/// [`THUMBNAIL_SIZE_MAX`] through the count at [`THUMBNAIL_SIZE_MIN`]. Never
/// empty: the two limits give the same count on a narrow grid.
pub(crate) fn column_range(width: f32, scale: f32) -> RangeInclusive<usize> {
    let fewest = columns_for(width, THUMBNAIL_SIZE_MAX, scale);
    let most = columns_for(width, THUMBNAIL_SIZE_MIN, scale);
    fewest..=most
}

/// The nominal size that lays a grid of `width` out in `cols` columns: the
/// first whole logical pixel strictly above the cell width that count renders
/// at, so the ceil-fit in [`grid_metrics`] cannot read it as one column more.
/// Strictly above, so that a cell width that is itself a whole number does not
/// leave the size on that boundary, where the smallest widening of the grid
/// would add a column.
///
/// The clamp only bites at the ends of [`column_range`], where the limit itself
/// is the size that selects the count, so the result always selects `cols`.
#[expect(
    clippy::cast_precision_loss,
    reason = "column count is far below f32's 2^23 exact-integer range"
)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a reachable column count leaves a positive cell width, well within u32"
)]
pub(crate) fn nominal_for_columns(width: f32, cols: usize) -> u32 {
    let exact = (width - CELL_GAP * (cols - 1) as f32) / cols as f32;
    clamp_thumbnail_size(exact.floor() as u32 + 1)
}

/// The nominal size `notches` column counts away from `current` on a grid of
/// `width`: a positive `notches` takes columns off the row, growing the cards,
/// a negative one adds columns. The target count is clamped to
/// [`column_range`].
///
/// `None` when the target is the count `current` already selects, which is
/// what the ends of the range produce: the grid there has nowhere to move. A
/// persisted `current` is any size in the preference range, not the canonical
/// nominal for the count it selects, so at an end the nominal may differ while
/// the grid does not; the count decides.
pub(crate) fn step_columns(width: f32, scale: f32, current: u32, notches: i32) -> Option<u32> {
    let range = column_range(width, scale);
    let cols = columns_for(width, current, scale);
    let steps = notches.unsigned_abs() as usize;
    let target = if notches > 0 {
        cols.saturating_sub(steps)
    } else {
        cols.saturating_add(steps)
    }
    .clamp(*range.start(), *range.end());
    (target != cols).then(|| nominal_for_columns(width, target))
}

/// Bring a thumbnail size into the nominal range the preference allows.
/// Applied where a persisted preference enters the app, so a hand-edited value
/// cannot produce a grid of one enormous column or of unreadable cards.
pub(crate) fn clamp_thumbnail_size(size: u32) -> u32 {
    size.clamp(THUMBNAIL_SIZE_MIN, THUMBNAIL_SIZE_MAX)
}

/// Total pinned width of the `cols` cells produced by [`grid_metrics`],
/// including the inter-cell gaps.
fn grid_width(cols: usize, cell: CellGeometry) -> f32 {
    cell.col_span(cols)
}

/// Fixed height of a date section header, so the update-side row model does not
/// depend on text metrics. Applied via `.height(...)` on the header container.
pub(crate) const DATE_HEADER_HEIGHT: f32 = 26.0;

/// Vertical space a date header takes above its section grid: the header itself
/// plus the `XS` gap the section column puts under it. Zero when not grouping,
/// which makes an ungrouped view one headerless section rather than a separate
/// layout path.
pub(crate) fn header_block(grouped: bool) -> f32 {
    if grouped {
        DATE_HEADER_HEIGHT + spacing::XS
    } else {
        0.0
    }
}

/// Extra content kept rendered above and below the viewport. A fast scroll then
/// reveals already-built cells, and the update side preloads their thumbnails
/// before they enter view. Replaces the old per-cell `sensor(...).anticipate`.
pub(crate) const GRID_OVERSCAN: f32 = 1000.0;

/// Half-a-pixel-plus tolerance so an already-aligned offset counts as sitting
/// exactly on a row boundary despite `f32` round-trips.
const ROW_EPS: f32 = 1.0;

/// One grid row: the offset that lands it at the viewport top, the
/// content-space top edge of its cards, and the display-order index of its
/// first card.
///
/// The anchor sits above the cards, by a gap that depends on what precedes
/// them. Plain rows keep one [`CellGeometry::gap`], exactly the inter-row
/// spacing, so the previous row ends at the viewport edge without its card
/// bottoms bleeding in.
/// Section-first rows anchor their header instead, an `MD` gap above it; the
/// `LG` section spacing above absorbs that without bleed, and `top` then sits
/// the `MD` gap plus a whole header block below the anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RowStart {
    pub offset: f32,
    pub top: f32,
    pub ordinal: usize,
}

/// Scroll anchors for every grid row, in display order.
///
/// `sections` is the `(start, count)` run per section from [`sections`], and
/// `header_block` the space each section's header takes above its grid. The
/// first row of each section anchors to the section top so its header stays
/// visible; later rows anchor to the row itself. Rows step by one
/// [`CellGeometry::row_pitch`].
#[expect(
    clippy::cast_precision_loss,
    reason = "row and column counts are far below f32's exact-integer range"
)]
pub(crate) fn row_starts(
    sections: &[(usize, usize)],
    cols: usize,
    cell: CellGeometry,
    header_block: f32,
) -> Vec<RowStart> {
    let pitch = cell.row_pitch();
    let mut rows = Vec::new();
    // Content-y cursor; starts at the scrollable content's MD top padding.
    let mut y = spacing::MD;
    for &(start, count) in sections {
        let num_rows = count.div_ceil(cols);
        let header_top = y;
        let grid_top = header_top + header_block;
        for r in 0..num_rows {
            let row_top = grid_top + r as f32 * pitch;
            let offset = if r == 0 {
                header_top - spacing::MD
            } else {
                row_top - cell.gap
            };
            rows.push(RowStart {
                offset,
                top: row_top,
                ordinal: start + r * cols,
            });
        }
        y = grid_top + cell.row_span(num_rows) + spacing::LG;
    }
    rows
}

/// Content-space span of row `row`, from its anchor to the anchor of the row
/// below. Row anchors are monotonic and sit within a gap of each row's cards, so
/// the next row's anchor doubles as this row's bottom. The last row has no
/// successor and ends at the bottom of the content: its cards plus the `MD`
/// padding the scrollable keeps under them, which is the same padding
/// [`row_starts`] opens its cursor with at the top.
pub(crate) fn row_bounds(rows: &[RowStart], row: usize, cell: CellGeometry) -> (f32, f32) {
    let bottom = rows
        .get(row + 1)
        .map_or(rows[row].top + cell.height + spacing::MD, |next| {
            next.offset
        });
    (rows[row].offset, bottom)
}

/// Display-order item under `point`, or `None` where the cursor sits in a gap
/// between cards or in a section header band.
///
/// `point` is relative to the section column, whose left edge is the left edge
/// of the first card and whose top edge is the `MD` content padding
/// [`row_starts`] opens its y cursor with, so content space is `point.y` plus
/// that padding. `cell` is the geometry `rows` was built with, and
/// `order` the display-order item indices that geometry lays out.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a point inside the section column has a non-negative x within its width"
)]
pub(crate) fn item_at(
    point: Point,
    rows: &[RowStart],
    cell: CellGeometry,
    order: &[usize],
) -> Option<usize> {
    let content_y = point.y + spacing::MD;

    // A row's cards span `cell.height` below its top; the rest of the span up
    // to the next row is inter-row spacing, a section gap or a header block.
    let row = rows
        .partition_point(|r| r.top <= content_y)
        .checked_sub(1)?;
    if content_y - rows[row].top >= cell.height {
        return None;
    }

    let pitch = cell.col_pitch();
    if point.x % pitch >= cell.width {
        return None;
    }

    // The row end trims a partial last row to the cards it holds, and bounds a
    // column past the last one, whose ordinal lands on the row below.
    let ordinal = rows[row].ordinal + (point.x / pitch) as usize;
    (ordinal < row_end(rows, row, order.len())).then(|| order[ordinal])
}

/// Height of the scrollable's content under the geometry `rows` was built for:
/// the bottom of the last row, which is its cards plus the `MD` padding the
/// content keeps under them. Zero for an empty grid.
pub(crate) fn content_height(rows: &[RowStart], cell: CellGeometry) -> f32 {
    rows.len()
        .checked_sub(1)
        .map_or(0.0, |last| row_bounds(rows, last, cell).1)
}

/// Largest scroll offset a grid of `rows` can reach: the content height minus
/// the viewport, floored at zero when the content is shorter than the viewport.
///
/// A `viewport_height` of `0.0` marks the viewport as not yet reported. The
/// scrollable reports one the first time its content overflows, so until then
/// the content fits and the grid cannot scroll at all.
pub(crate) fn max_offset(rows: &[RowStart], cell: CellGeometry, viewport_height: f32) -> f32 {
    if viewport_height <= 0.0 {
        return 0.0;
    }
    (content_height(rows, cell) - viewport_height).max(0.0)
}

/// Whether any part of row `row` shows in the viewport at `scroll_y`.
pub(crate) fn row_in_view(
    rows: &[RowStart],
    row: usize,
    scroll_y: f32,
    viewport_height: f32,
    cell: CellGeometry,
) -> bool {
    let (top, bottom) = row_bounds(rows, row, cell);
    top < scroll_y + viewport_height && bottom > scroll_y
}

/// `y` moved by the smallest amount that brings the row spanning
/// `row_top..row_bottom` into a viewport of `viewport_height`, or `None` when
/// the row already shows whole. A row above the viewport aligns to its top, one
/// below aligns to its bottom, and a row taller than the viewport aligns to its
/// top rather than pushing its start off screen.
pub(crate) fn keep_row_in_view(
    y: f32,
    row_top: f32,
    row_bottom: f32,
    viewport_height: f32,
) -> Option<f32> {
    if row_top < y {
        Some(row_top)
    } else if row_bottom > y + viewport_height {
        Some((row_bottom - viewport_height).min(row_top))
    } else {
        None
    }
}

/// The row to sit at the viewport top so that row `target` shows whole, moving
/// the fewest rows from `anchor`: [`keep_row_in_view`] rounded up to the first
/// row starting at or after the offset it picks. Rounding down would clip the
/// target's bottom again when the offset falls mid-row.
///
/// The counterpart to [`keep_row_in_view`] for a position that has to survive a
/// later re-anchor: the result is a row, so re-anchoring to it reproduces the
/// same offset, where a pixel-precise scroll target would be lost.
pub(crate) fn anchor_row_showing(
    rows: &[RowStart],
    anchor: usize,
    target: usize,
    viewport_height: f32,
    cell: CellGeometry,
) -> usize {
    let (top, bottom) = row_bounds(rows, target, cell);
    keep_row_in_view(rows[anchor].offset, top, bottom, viewport_height)
        .map_or(anchor, |y| rows.partition_point(|r| r.offset < y - ROW_EPS))
}

/// Whole wheel notches in `delta` plus whatever `carry` already held, leaving
/// the fraction in `carry` for the next event.
///
/// A direction reversal discards the fractional carry: hi-res wheels would
/// otherwise swallow the first notch of the new direction paying off the old
/// remainder.
#[expect(
    clippy::cast_possible_truncation,
    reason = "wheel notch accumulation stays far within i32"
)]
#[expect(
    clippy::cast_precision_loss,
    reason = "the carried remainder is a small whole notch count"
)]
pub(crate) fn take_whole_notches(carry: &mut f32, delta: f32) -> i32 {
    if *carry * delta < 0.0 {
        *carry = 0.0;
    }
    *carry += delta;
    let notches = carry.trunc() as i32;
    *carry -= notches as f32;
    notches
}

/// Display-order `(start, count)` runs: one per date section under Time sort,
/// a single section under any other sort. `start` is a position in display
/// order, not an index into `items`. Both the render and the scroll-anchor row
/// model build from this one call, so they cannot drift apart.
pub(crate) fn sections(
    items: &[Item],
    sorted_view: &BTreeMap<SortKey, usize>,
    ascending: bool,
    grouped: bool,
) -> Vec<(usize, usize)> {
    if !grouped {
        return if sorted_view.is_empty() {
            Vec::new()
        } else {
            vec![(0, sorted_view.len())]
        };
    }
    if ascending {
        date_sections(items, sorted_view.values().copied())
    } else {
        date_sections(items, sorted_view.values().rev().copied())
    }
}

/// Row index `steps` rows from `offset` (positive down, negative up). When
/// `offset` sits between rows, stepping re-aligns to the nearest boundary in the
/// direction of travel; clamps within the list, and returns `None` when there is
/// no row boundary in the direction of travel (already at the first/last).
pub(crate) fn step_row(rows: &[RowStart], offset: f32, steps: i32) -> Option<usize> {
    match steps.cmp(&0) {
        std::cmp::Ordering::Greater => {
            let first = rows.iter().position(|r| r.offset > offset + ROW_EPS)?;
            Some((first + (steps.unsigned_abs() as usize - 1)).min(rows.len() - 1))
        }
        std::cmp::Ordering::Less => {
            let last = rows.iter().rposition(|r| r.offset < offset - ROW_EPS)?;
            Some(last.saturating_sub(steps.unsigned_abs() as usize - 1))
        }
        std::cmp::Ordering::Equal => None,
    }
}

/// Row one viewport page from `row` (down or up): the farthest row whose offset
/// stays within `viewport_height` of the current row's offset, but always at
/// least one row of travel so paging makes progress on short viewports. Clamps
/// to the row list; `None` when `row` is already at the edge of travel.
pub(crate) fn page_row(
    rows: &[RowStart],
    row: usize,
    viewport_height: f32,
    down: bool,
) -> Option<usize> {
    if down {
        if row + 1 >= rows.len() {
            return None;
        }
        let limit = rows[row].offset + viewport_height;
        let candidate = rows
            .partition_point(|r| r.offset <= limit + ROW_EPS)
            .saturating_sub(1);
        Some(candidate.clamp(row + 1, rows.len() - 1))
    } else {
        if row == 0 {
            return None;
        }
        let limit = rows[row].offset - viewport_height;
        let candidate = rows.partition_point(|r| r.offset < limit - ROW_EPS);
        Some(candidate.min(row - 1))
    }
}

/// Row currently at the viewport top: the last anchor at or before `offset`.
pub(crate) fn anchor_row(rows: &[RowStart], offset: f32) -> Option<usize> {
    rows.iter().rposition(|r| r.offset <= offset + ROW_EPS)
}

/// Inclusive `[first, last]` row range whose rows intersect the viewport
/// (`scroll_y ..= scroll_y + viewport_height`) grown by `overscan` on each side.
/// Row anchors are monotonic and sit within a gap of each row's content top, so
/// they double as the intersection key. `viewport_height <= 0.0` marks the
/// viewport size as not yet reported — the whole grid is then in-window. Returns
/// `None` only for an empty row list.
pub(crate) fn visible_row_window(
    rows: &[RowStart],
    scroll_y: f32,
    viewport_height: f32,
    overscan: f32,
) -> Option<(usize, usize)> {
    if rows.is_empty() {
        return None;
    }
    if viewport_height <= 0.0 {
        return Some((0, rows.len() - 1));
    }
    let lo = scroll_y - overscan;
    let hi = scroll_y + viewport_height + overscan;
    // The row before the first anchor past `lo` straddles the top edge.
    let first = rows.partition_point(|r| r.offset <= lo).saturating_sub(1);
    // The last anchor at or before `hi` is the last visible row.
    let last = rows
        .partition_point(|r| r.offset <= hi)
        .saturating_sub(1)
        .max(first);
    Some((first, last))
}

/// Top and bottom spacer heights that sandwich the visible rows `first..=last`
/// of a `num_rows`-tall grid so the rendered sub-grid sits exactly where those
/// rows sit in the full grid. The pair plus the visible sub-grid's own height
/// sum to the full grid height, so the scrollable's content height never
/// changes.
#[expect(
    clippy::cast_precision_loss,
    reason = "row counts are far below f32's exact-integer range"
)]
pub(crate) fn row_run_spacers(
    num_rows: usize,
    cell: CellGeometry,
    first: usize,
    last: usize,
) -> (f32, f32) {
    let pitch = cell.row_pitch();
    let grid_height = cell.row_span(num_rows);
    let top = first as f32 * pitch;
    let visible = cell.row_span(last - first + 1);
    (top, grid_height - top - visible)
}

/// Grid scroll geometry from one viewport report, retained to interpret the
/// next one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GridGeometry {
    pub viewport_height: f32,
    pub content_height: f32,
    pub scroll_y: f32,
}

/// What a viewport report means for the pinned anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollReaction {
    /// The geometry reflowed or iced clamped the offset — re-pin the stored
    /// anchor card to the viewport top under the new geometry.
    Reanchor,
    /// A genuine user scroll at unchanged geometry — adopt the reported offset
    /// as the new anchor.
    AdoptOffset,
    /// Nothing that moves the anchor happened.
    Idle,
}

/// Below this, a geometry delta is float noise, not a real change.
const GEOM_EPS: f32 = 0.5;

/// Classify a viewport report against the previous one.
///
/// iced reports scrolls, window resizes, and content growth through the same
/// channel, and on any reflow it clamps the absolute offset against the new
/// content *before* reporting — so a bare offset move is ambiguous. The height
/// deltas disambiguate:
///
/// - **Offset moved while a height changed** — a clamp from a vertical resize
///   or content reflow, never a user scroll (scrolling does not resize the
///   viewport or the content). Re-pin; do not read the clamped offset as
///   intent.
/// - **Offset moved with the heights unchanged** — the only true user scroll
///   (drag, touchpad, keyboard). Adopt it.
///
/// Width changes never reach here: [`Event::Resized`] carries them, and the
/// parent re-anchors there. Against the zero geometry the grid starts from, the
/// first report is idle: the heights appear while the offset stays at 0.
pub(crate) fn scroll_reaction(
    prev: GridGeometry,
    offset: f32,
    viewport_height: f32,
    content_height: f32,
) -> ScrollReaction {
    let moved = (offset - prev.scroll_y).abs() > GEOM_EPS;
    let heights_changed = (viewport_height - prev.viewport_height).abs() > GEOM_EPS
        || (content_height - prev.content_height).abs() > GEOM_EPS;
    if moved && heights_changed {
        ScrollReaction::Reanchor
    } else if moved {
        ScrollReaction::AdoptOffset
    } else {
        ScrollReaction::Idle
    }
}

/// Whether a viewport report of `viewport_height` shortens the viewport `prev`
/// recorded. Only a shorter viewport can lose a row that showed: a taller one
/// keeps the offset or clamps it toward the start, and either way the rows that
/// showed still do.
pub(crate) fn viewport_shrank(prev: GridGeometry, viewport_height: f32) -> bool {
    prev.viewport_height - viewport_height > GEOM_EPS
}

/// Row containing card `ordinal`: the last row whose first card is at or before
/// it. Used to re-anchor the same card after a column-count reflow.
pub(crate) fn row_for_ordinal(rows: &[RowStart], ordinal: usize) -> Option<usize> {
    rows.iter().rposition(|r| r.ordinal <= ordinal)
}

/// Exclusive display-order ordinal that ends `row`: the first ordinal of the
/// row below, or `total` for the last row.
pub(crate) fn row_end(rows: &[RowStart], row: usize, total: usize) -> usize {
    rows.get(row + 1).map_or(total, |next| next.ordinal)
}

/// The Local capture date a card is grouped under.
pub(crate) fn capture_date(item: &Item) -> Date {
    TimeZone::system()
        .to_datetime(item.capture_time.second)
        .date()
}

/// Formats a date for display as a section header.
/// "Today", "Yesterday", weekday name for this week, or "Jan 5" for older.
fn format_date_header(date: Date, today: Date) -> Cow<'static, str> {
    if date == today {
        "Today".into()
    } else if date == today.yesterday().expect("today is Date::MIN") {
        "Yesterday".into()
    } else {
        let days_ago = (today - date).get_days();
        if days_ago > 0 && days_ago < 7 {
            date.strftime("%A").to_string().into()
        } else {
            date.strftime("%b %-d").to_string().into()
        }
    }
}

/// Visual interaction state for a thumbnail cell.
#[derive(Clone, Copy)]
struct CellState {
    tag: TagState,
    is_hovered: bool,
    is_focused: bool,
}

/// Renders a virtualized thumbnail grid: only the rows intersecting the viewport
/// (plus [`GRID_OVERSCAN`]) are built as widgets; the rest is collapsed into
/// fixed-height spacers so the scrollable's content height and every row offset
/// stay exactly what the un-virtualized grid produced (see [`row_starts`]).
///
/// `sorted_view` holds pre-filtered, pre-sorted indices; cells borrow straight
/// from `items` so no per-render clone of the item store is needed. `tag_state`
/// and `burst_status` answer what a cell's tag mark and burst badge should say:
/// the caller owns burst grouping and pair hiding, so this view never re-derives
/// them, and both queries run for visible cells only. Click always emits
/// `Event::CellClicked(path)`; the caller decides focus vs. selection based on
/// modifier state. `thumbnail_size` is the nominal cell width the columns are
/// laid out against, and `window_scale` pins cell widths to whole physical
/// pixels (see [`grid_metrics`]). `scroll_y`/`viewport_height` are the tracked scroll
/// window; `viewport_height` is `0.0` until the first scroll report, which
/// means "unknown" — the grid then renders every row.
#[expect(
    clippy::too_many_arguments,
    reason = "grid render state has no domain grouping; a param bag would just relocate it"
)]
pub(crate) fn thumbnail_grid<'a>(
    items: &'a [Item],
    sorted_view: &'a BTreeMap<SortKey, usize>,
    tag_state: impl Fn(usize) -> TagState + 'a,
    burst_status: impl Fn(usize) -> Option<BurstStatus> + 'a,
    loaded_thumbs: &'a HashMap<PathBuf, image::Handle>,
    today: Date,
    thumbnail_size: u32,
    window_scale: f32,
    sort_order: SortOrder,
    ascending: bool,
    group_raw_jpeg: bool,
    hovered_thumbnail: Option<usize>,
    hovered_star: Option<i8>,
    focused_index: Option<usize>,
    scroll_y: f32,
    viewport_height: f32,
) -> Element<'a, Event> {
    // Empty state needs none of the grid/scrollable machinery.
    if sorted_view.is_empty() {
        return center(
            text(
                "Insert a memory card — sources appear automatically.\n\
                 Or add a folder with \u{201c}Add Directory\u{2026}\u{201d} in the Sources panel.",
            )
            .size(14)
            .align_x(iced::Alignment::Center),
        )
        .width(Fill)
        .height(Fill)
        .into();
    }

    let group_by_date = sort_order == SortOrder::Time;

    // `responsive` runs at layout time, so `size.width` is the true grid area:
    // iced has already subtracted the container's padding, which includes the
    // scrollbar's gutter.
    let grid = responsive(move |size| {
        let (cols, cell, parts) = grid_layout(size.width, thumbnail_size, window_scale);

        // Center the grid by splitting the leftover into a side margin floored
        // to the physical-pixel grid — a fractional offset would shift every
        // card off the pixel grid and reintroduce sub-pixel drift.
        let side_margin = (((size.width - grid_width(cols, cell)) / 2.0) * window_scale)
            .floor()
            .max(0.0)
            / window_scale;

        // Cells borrow from `items`; the map closure owns a cloned path so the
        // element is `'static` (no borrow escapes the cell). Only visible cells
        // are ever built, so this clone is O(visible), not O(items).
        let build_cell = |idx: usize| -> Element<'a, Event> {
            let item = &items[idx];
            let is_hovered = hovered_thumbnail == Some(idx);
            let cell_hovered_star = if is_hovered { hovered_star } else { None };
            let state = CellState {
                tag: tag_state(idx),
                is_hovered,
                is_focused: focused_index == Some(idx),
            };
            let show_pair = group_raw_jpeg && item.jpeg_pair.is_some();
            let burst = burst_status(idx);

            let path = item.path.clone();
            let card = thumbnail_card(
                cell.height,
                parts,
                loaded_thumbs.get(&item.path),
                item,
                state,
                show_pair,
                burst,
                cell_hovered_star,
            );

            card.map(move |e| match e {
                CellEvent::Clicked => Event::CellClicked(path.clone()),
                CellEvent::DoubleClicked => Event::CellDoubleClicked(idx),
                CellEvent::RatingToggled(r) => Event::RatingToggled(path.clone(), r),
                CellEvent::StarHover(s) => Event::StarHover(s),
                CellEvent::BurstToggle(key) => Event::BurstToggle(key),
            })
        };

        // Display-order item indices; borrowed, no item clone.
        let order: Vec<usize> = if ascending {
            sorted_view.values().copied().collect()
        } else {
            sorted_view.values().rev().copied().collect()
        };

        let sections = sections(items, sorted_view, ascending, group_by_date);

        // The same row model and window function the update side uses to decide
        // which thumbnails to load (`window_item_indices`), so the rendered
        // rows and the loaded thumbnails cannot drift apart.
        let rows = row_starts(&sections, cols, cell, header_block(group_by_date));
        let row_window = visible_row_window(&rows, scroll_y, viewport_height, GRID_OVERSCAN)
            .expect("a non-empty sorted view yields rows");

        let cells = build_sections(
            items,
            &order,
            &sections,
            cols,
            cell,
            group_by_date,
            today,
            row_window,
            &build_cell,
        );

        // Hover is derived from the cursor geometry: the virtualized row
        // window reassigns widget state between cells on every scroll, so a
        // position-based hit test is what stays correct. The tracker reports a
        // change of card alone, so moving the cursor within one card costs no
        // message and no rebuild.
        container(hover_tracker(
            cells,
            hovered_thumbnail,
            move |point| point.and_then(|p| item_at(p, &rows, cell, &order)),
            Event::Hover,
        ))
        .padding(iced::padding::horizontal(side_margin))
        .width(Fill)
        .into()
    })
    .height(Shrink);

    // The container's right padding reserves `SCROLLBAR_GUTTER`, and the rail
    // floats over that strip. iced's embedded rail
    // (`Scrollbar::spacing`) insets the content only while it overflows, which
    // never settles here: cells scale with the width, so near an exact fit the
    // wide cells overflow, the rail's inset shrinks them until they fit, and
    // the rail leaves again, on every frame.
    //
    // The wheel area wrapping the scrollable owns every wheel over the panel,
    // rail included, so row snapping and `Ctrl+Wheel` sizing are the only
    // responses to a notch and do not depend on the scrollable's own wheel
    // handling. Scrollbar drag and keyboard scrolling still reach the
    // scrollable and report back through `on_scroll`.
    //
    // The `sensor` carries the grid width, measured from a zero-height sibling
    // that shares the grid's unspaced, unpadded column: its bounds track the
    // width the `responsive` lays the columns out against, to the pixel,
    // without moving when only the content height grows. `on_resize` without
    // an `on_show` has no visibility gate, so it reports from every layout,
    // including the ones the scrollable stays silent through because the
    // content fits its viewport.
    wheel_area(
        scrollable(
            container(
                column![
                    // The space's zero height comes from its default `Shrink`,
                    // which resolves to zero at layout time. `column!` drops a
                    // child with a `Fixed(0.0)` dimension as void, and a
                    // dropped sensor reports nothing.
                    sensor(Space::new().width(Fill)).on_resize(|size| Event::Resized(size.width)),
                    grid,
                ]
                .width(Fill),
            )
            .padding(iced::padding::vertical(spacing::MD).right(SCROLLBAR_GUTTER))
            .width(Fill),
        )
        .id(GRID_SCROLLABLE_ID)
        .on_scroll(|vp| Event::Scrolled {
            offset: vp.absolute_offset().y,
            viewport_height: vp.bounds().height,
            content_height: vp.content_bounds().height,
        })
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(SCROLLBAR_GUTTER)
                .scroller_width(SCROLLBAR_GUTTER),
        ))
        .width(Fill)
        .height(Fill),
        Event::Wheel,
    )
    .into()
}

/// Split display order into contiguous `(start, count)` runs sharing a capture
/// date. `order` yields item indices in display order; `start` is a position
/// within that sequence, not an index into `items`.
fn date_sections(items: &[Item], order: impl IntoIterator<Item = usize>) -> Vec<(usize, usize)> {
    let mut sections: Vec<(usize, usize)> = Vec::new();
    let mut current = None;
    for (position, index) in order.into_iter().enumerate() {
        let date = capture_date(&items[index]);
        if current == Some(date) {
            sections
                .last_mut()
                .expect("no open section for the current date")
                .1 += 1;
        } else {
            sections.push((position, 1));
            current = Some(date);
        }
    }
    sections
}

/// Build the section column, rendering only rows within `row_window` (global
/// row indices from [`visible_row_window`], in [`row_starts`] numbering) and
/// collapsing everything else into spacers so the total height is unchanged.
#[expect(
    clippy::too_many_arguments,
    reason = "layout inputs that a param bag would only relocate"
)]
fn build_sections<'a>(
    items: &'a [Item],
    order: &[usize],
    sections: &[(usize, usize)],
    cols: usize,
    cell: CellGeometry,
    grouped: bool,
    today: Date,
    row_window: (usize, usize),
    build_cell: &dyn Fn(usize) -> Element<'a, Event>,
) -> Element<'a, Event> {
    let header_block = header_block(grouped);

    let mut section_els: Vec<Element<'a, Event>> = Vec::with_capacity(sections.len());
    // Global index of the current section's first row, in `row_starts` numbering.
    let mut row_base = 0usize;

    for &(start, count) in sections {
        let num_rows = count.div_ceil(cols);
        let section_height = header_block + cell.row_span(num_rows);
        let base = row_base;
        row_base += num_rows;

        // This section's rows intersected with the window, in section-local
        // row indices. An empty intersection collapses the whole section.
        let sec_first = row_window.0.max(base);
        let sec_last = row_window.1.min(base + num_rows - 1);
        if sec_first > sec_last {
            section_els.push(Space::new().height(section_height).into());
            continue;
        }
        let (first_row, last_row) = (sec_first - base, sec_last - base);
        let (top_sp, bottom_sp) = row_run_spacers(num_rows, cell, first_row, last_row);
        let slice_start = start + first_row * cols;
        let slice_end = (start + (last_row + 1) * cols).min(start + count);
        let cells = grid(
            order[slice_start..slice_end]
                .iter()
                .map(|&idx| build_cell(idx)),
        )
        .spacing(cell.gap)
        .columns(cols)
        .width(grid_width(cols, cell))
        // Without this the grid gives each row a height of its own: square.
        .height(Shrink);
        let body = column![
            Space::new().height(top_sp),
            cells,
            Space::new().height(bottom_sp),
        ];

        if grouped {
            let date = capture_date(&items[order[start]]);
            let header = container(
                row![
                    text(format_date_header(date, today))
                        .size(13)
                        .font(fonts::SANS_SEMIBOLD)
                        .color(tokens().ink_on_table),
                    text(file_count(count))
                        .size(12)
                        .color(tokens().ink_secondary_on_table),
                ]
                .spacing(spacing::SM)
                .align_y(iced::Alignment::Center),
            )
            .padding(iced::padding::horizontal(CELL_INSET))
            .center_y(DATE_HEADER_HEIGHT);
            section_els.push(column![header, body].spacing(spacing::XS).into());
        } else {
            section_els.push(body.into());
        }
    }

    column(section_els).spacing(spacing::LG).into()
}

/// Renders a thumbnail card: the photograph over its caption band, with the
/// focus ring in the inset around both.
#[expect(
    clippy::too_many_arguments,
    reason = "card render state has no domain grouping"
)]
fn thumbnail_card(
    height: f32,
    parts: CellParts,
    thumb: Option<&image::Handle>,
    item: &Item,
    state: CellState,
    show_pair: bool,
    burst: Option<BurstStatus>,
    hovered_star: Option<i8>,
) -> Element<'static, CellEvent> {
    let photograph: Element<'static, CellEvent> = thumb.map_or_else(placeholder, |handle| {
        image(handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Fill)
            .height(Fill)
            .into()
    });
    let photograph = cell_overlays(photograph, item, state, show_pair, burst, hovered_star);

    let content = column![
        container(photograph)
            .width(parts.image.width)
            .height(parts.image.height),
        Space::new().height(parts.caption_gap + parts.caption_height),
    ];
    let card = container(content)
        .padding(parts.inset)
        .width(Fill)
        .height(height)
        .style(move |_| styles::focus_ring(tokens(), state.is_focused));

    mouse_area(card)
        .on_press(CellEvent::Clicked)
        .on_double_click(CellEvent::DoubleClicked)
        .into()
}

/// Build status overlays, badges, and hover info for a thumbnail cell.
fn cell_overlays(
    base: Element<'static, CellEvent>,
    item: &Item,
    state: CellState,
    show_pair: bool,
    burst: Option<BurstStatus>,
    hovered_star: Option<i8>,
) -> Stack<'static, CellEvent> {
    let mut stack = Stack::new().width(Fill).height(Fill).push(base);

    if item.rating != -1 && item.is_ingested {
        stack = stack.push(color_overlay(colors::OVERLAY_INGESTED));
    }

    // Top-left status badges: rejected, tagged, and ingested share one row so
    // every applicable state stays visible. The ingested dim above is the
    // fast-scan cue; this pill is the guaranteed mark over any photo.
    if let Some(badges) = status::badge_row(item, state.tag, 10.0, spacing::XS) {
        stack = stack.push(badges);
    }

    if show_pair {
        stack = stack.push(pair_badge());
    }

    if let Some(status) = burst {
        stack = stack.push(burst_badge(status));
    }

    if let Some(label) = item.color_label {
        stack = stack.push(color_label_bar(label));
    }

    if !state.is_hovered && item.rating > 0 {
        stack = stack.push(rated_badge(item.rating));
    }

    if state.is_hovered {
        let filename = item
            .path
            .file_name()
            .expect("item path has no filename")
            .to_string_lossy()
            .into_owned();

        stack = stack.push(bottom_info_overlay(item.rating, hovered_star, filename));

        stack = stack.push(preview_icon());
    }

    stack
}

/// Bottom overlay with stars and filename on semi-transparent background.
fn bottom_info_overlay(
    rating: i8,
    hovered_star: Option<i8>,
    filename: String,
) -> Element<'static, CellEvent> {
    // On the fixed dark info bar every glyph uses the explicit badge ink —
    // theme text would go dark-on-dark in the light theme.
    let stars = star_rating_row(rating, hovered_star, 12.0, colors::BADGE_TEXT).map(|e| match e {
        StarEvent::Toggled(r) => CellEvent::RatingToggled(r),
        StarEvent::Hover(s) => CellEvent::StarHover(s),
    });
    let name = text(filename).size(11).color(colors::BADGE_TEXT);

    let info_column = column![stars, name]
        .spacing(1)
        .align_x(iced::Alignment::Center);

    let info_bar = container(info_column)
        .width(Fill)
        .padding(4)
        .style(styles::solid_fill(colors::OVERLAY_BADGE));

    container(info_bar)
        .width(Fill)
        .height(Fill)
        .align_y(iced::alignment::Vertical::Bottom)
        .into()
}

/// Quiet skeleton for a thumbnail still decoding — a flat tonal tile, no
/// glyph. Undecodable files never reach a distinct state here: extraction
/// failures degrade to a cache miss upstream, so "pending" is the only case.
fn placeholder<Message: 'static>() -> Element<'static, Message> {
    container(Space::new())
        .width(Fill)
        .height(Fill)
        .style(|_| styles::skeleton(tokens()))
        .into()
}

/// "R+J" badge positioned in bottom-right corner for RAW+JPEG pairs.
fn pair_badge<Message: 'static>() -> Element<'static, Message> {
    let badge = container(text("R+J").size(11))
        .padding([2, 4])
        .style(styles::overlay_badge);

    container(badge)
        .width(Fill)
        .height(Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(spacing::XS)
        .into()
}

/// A full-cell wash. Transparent to input, so presses reach the card's
/// `mouse_area` and a washed frame still focuses and opens in preview.
fn color_overlay<Message: 'static>(color: Color) -> Element<'static, Message> {
    container("")
        .width(Fill)
        .height(Fill)
        .style(styles::solid_fill(color))
        .into()
}

/// Rating indicator badge positioned in bottom-left corner (shown when not hovered).
fn rated_badge<Message: 'static>(rating: i8) -> Element<'static, Message> {
    let badge = container(
        row![
            crate::icons::star_filled()
                .size(9)
                .color(colors::RATING_STAR),
            text(rating.to_string()).size(11).color(colors::RATING_STAR),
        ]
        .spacing(2)
        .align_y(iced::Alignment::Center),
    )
    .padding([2, 4])
    .style(styles::overlay_badge);

    container(badge)
        .width(Fill)
        .height(Fill)
        .align_x(iced::alignment::Horizontal::Left)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(spacing::XS)
        .into()
}

/// Burst badge positioned in top-right corner.
fn burst_badge(status: BurstStatus) -> Element<'static, CellEvent> {
    let clickable_badge = burst::badge(
        burst::cell_label(status),
        burst::Size::Cell,
        CellEvent::BurstToggle(status.key()),
    );

    container(clickable_badge)
        .width(Fill)
        .height(Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Top)
        .padding(spacing::XS)
        .into()
}

/// Color label bar at the bottom of the thumbnail card.
fn color_label_bar<Message: 'static>(label: ColorLabel) -> Element<'static, Message> {
    // Light theme uses darkened variants so the bar reads as a mark on
    // warm-white; hue identity (user XMP data) is preserved.
    let labels = if crate::theme::palette().is_dark {
        &COLOR_LABELS
    } else {
        &crate::theme::COLOR_LABELS_LIGHT
    };
    let color = labels[u8::from(label) as usize];

    let bar = container("")
        .width(Fill)
        .height(4.0)
        .style(styles::solid_fill(color));

    container(bar)
        .width(Fill)
        .height(Fill)
        .align_y(iced::alignment::Vertical::Bottom)
        .into()
}

/// Preview affordance (zoom-in glyph) positioned in bottom-right corner on
/// hover.
fn preview_icon() -> Element<'static, CellEvent> {
    let icon = container(crate::icons::zoom().size(14))
        .padding([4, 6])
        .style(styles::rounded_badge(
            colors::OVERLAY_BADGE.scale_alpha(0.7),
        ));

    container(mouse_area(icon).on_press(CellEvent::DoubleClicked))
        .width(Fill)
        .height(Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(spacing::XS)
        .into()
}

#[cfg(test)]
mod tests {
    use super::{
        CELL_GAP, CellGeometry, DATE_HEADER_HEIGHT, Element, Event, Point, RowStart, Size,
        THUMBNAIL_SIZE_MAX, THUMBNAIL_SIZE_MIN, anchor_row, anchor_row_showing, column_range,
        columns_for, content_height, grid_layout, grid_metrics, grid_width, header_block, item_at,
        keep_row_in_view, nominal_for_columns, row_bounds, row_for_ordinal, row_in_view,
        row_run_spacers, row_starts, step_columns, step_row, take_whole_notches, thumbnail_grid,
        visible_row_window,
    };
    use std::{
        collections::{BTreeMap, HashMap},
        path::PathBuf,
    };

    use ferrocull_core::{
        FileCategory,
        media::{CaptureSettings, CaptureTime, Item, SortKey, SortOrder},
    };
    use iced::{
        Renderer,
        advanced::{layout, widget::Tree},
    };
    use jiff::{Timestamp, civil::Date};

    use crate::{headless, media_view::TagState, theme::spacing};

    /// Logical grid widths and scale factors the column tests sweep. `w` is a
    /// physical width, so the logical widths handed to the layout are
    /// fractional at every scale above 1.0, exactly what a real window
    /// reports. Scale 1.3 has no exact f32 value, so even a physical width it
    /// divides evenly lands a hair off the whole logical width. That is the
    /// remainder a real window reports; the other scales are exact and never
    /// produce it.
    #[expect(
        clippy::cast_precision_loss,
        reason = "sweep bounds are far below f32's exact-integer range"
    )]
    fn width_sweep() -> impl Iterator<Item = (f32, f32)> {
        [1.0_f32, 1.25, 1.3, 1.5, 2.0]
            .into_iter()
            .flat_map(|scale| {
                (300..=3000)
                    .step_by(7)
                    .map(move |w| (w as f32 / scale, scale))
            })
    }

    // Round numbers keep the expected offsets easy to read, and a height unlike
    // the width makes a test fail where the code reads one for the other.
    const CW: f32 = 100.0;
    const CH: f32 = 80.0;
    const CELL: CellGeometry = CellGeometry {
        width: CW,
        height: CH,
        gap: 4.0,
    };
    const COL_PITCH: f32 = 104.0;
    const PITCH: f32 = 84.0;

    fn offsets(rows: &[RowStart]) -> Vec<f32> {
        rows.iter().map(|r| r.offset).collect()
    }

    fn tops(rows: &[RowStart]) -> Vec<f32> {
        rows.iter().map(|r| r.top).collect()
    }

    fn ordinals(rows: &[RowStart]) -> Vec<usize> {
        rows.iter().map(|r| r.ordinal).collect()
    }

    /// Gap kept above a snapped plain row: the row sits one cell gap below the
    /// viewport top, and the anchor math cancels all but the rest of the `MD`
    /// top padding.
    const GAP: f32 = spacing::MD - CELL.gap; // 8

    #[test]
    fn ungrouped_row_offsets_step_by_pitch() {
        // 7 cards, 3 columns → 3 rows. First row anchors to the top (offset 0);
        // later rows keep one cell gap so the previous row ends at the viewport
        // edge instead of bleeding its card bottoms in.
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        assert_eq!(offsets(&rows), vec![0.0, PITCH + GAP, 2.0 * PITCH + GAP]);
        // Card tops sit a pitch apart below the content's MD top padding.
        assert_eq!(
            tops(&rows),
            vec![spacing::MD, spacing::MD + PITCH, spacing::MD + 2.0 * PITCH]
        );
        assert_eq!(offsets(&rows), vec![0.0, 92.0, 176.0]);
        assert_eq!(tops(&rows), vec![12.0, 96.0, 180.0]);
        assert_eq!(content_height(&rows, CELL), 272.0);
        assert_eq!(ordinals(&rows), vec![0, 3, 6]);
    }

    #[test]
    fn grouped_sections_add_header_and_section_gaps() {
        // Section 0: 4 cards / 3 cols = 2 rows. Section 1: 5 cards / 3 cols = 2 rows.
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        let header_block = DATE_HEADER_HEIGHT + spacing::XS; // 30

        // Section 0, row 0 snaps to the header top (offset 0).
        // Section 0, row 1: header_block + pitch below the content top, minus
        // the gap kept above a snapped plain row.
        let s0_r1 = header_block + PITCH + GAP;
        // Section 1 header top, in content-y: MD + header_block + grid0 + LG.
        let grid0_height = 2.0 * CH + CELL.gap; // 164
        let s1_header_content_y = spacing::MD + header_block + grid0_height + spacing::LG;
        let s1_r0 = s1_header_content_y - spacing::MD; // header snap keeps the MD gap
        let s1_r1 = s1_r0 + header_block + PITCH + GAP;

        assert_eq!(offsets(&rows), vec![0.0, s0_r1, s1_r0, s1_r1]);
        // Cards start a whole header block below each section's header top.
        let s0_top = spacing::MD + header_block;
        let s1_top = s1_header_content_y + header_block;
        assert_eq!(
            tops(&rows),
            vec![s0_top, s0_top + PITCH, s1_top, s1_top + PITCH]
        );
        // First card ordinal per row across both sections.
        assert_eq!(ordinals(&rows), vec![0, 3, 4, 7]);
    }

    #[test]
    fn step_row_moves_one_row_per_step_from_aligned_offset() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let o = offsets(&rows);
        assert_eq!(step_row(&rows, o[0], 1), Some(1));
        assert_eq!(step_row(&rows, o[0], 2), Some(2));
        assert_eq!(step_row(&rows, o[1], -1), Some(0));
        assert_eq!(step_row(&rows, o[2], -1), Some(1));
        assert_eq!(step_row(&rows, o[0], 0), None);
    }

    #[test]
    fn step_row_realigns_from_unaligned_offset() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0); // offsets 0, 92, 176
        // Mid-way between row 0 and row 1 after a free drag.
        assert_eq!(step_row(&rows, 50.0, 1), Some(1));
        assert_eq!(step_row(&rows, 50.0, -1), Some(0));
        // Between row 1 and row 2.
        assert_eq!(step_row(&rows, 170.0, 1), Some(2));
        assert_eq!(step_row(&rows, 170.0, -1), Some(1));
    }

    #[test]
    fn step_row_clamps_within_rows_and_noops_past_the_ends() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0); // 3 rows
        let o = offsets(&rows);
        // A next/previous boundary exists: overshooting steps clamp to it.
        assert_eq!(step_row(&rows, o[1], 5), Some(2));
        assert_eq!(step_row(&rows, o[1], -5), Some(0));
        // No boundary in the direction of travel: stay put, never reverse.
        assert_eq!(step_row(&rows, o[2], 1), None);
        assert_eq!(step_row(&rows, o[2] + 40.0, 1), None);
        assert_eq!(step_row(&rows, o[0], -1), None);
    }

    #[test]
    fn page_row_travels_a_viewport_and_clamps_at_the_ends() {
        use super::page_row;
        let rows = rows_every(20, 100.0); // offsets 0..=1900

        // A 350-tall viewport from row 2 (200): the last row within 200+350=550
        // is row 5; going up from row 10 (1000): first row at/after 650 is 7.
        assert_eq!(page_row(&rows, 2, 350.0, true), Some(5));
        assert_eq!(page_row(&rows, 10, 350.0, false), Some(7));

        // Near the ends the page clamps to the first/last row.
        assert_eq!(page_row(&rows, 18, 350.0, true), Some(19));
        assert_eq!(page_row(&rows, 1, 350.0, false), Some(0));

        // At the edges there is nowhere to go.
        assert_eq!(page_row(&rows, 19, 350.0, true), None);
        assert_eq!(page_row(&rows, 0, 350.0, false), None);

        // A tiny (or unreported, 0.0) viewport still makes one row of progress.
        assert_eq!(page_row(&rows, 5, 0.0, true), Some(6));
        assert_eq!(page_row(&rows, 5, 0.0, false), Some(4));
    }

    #[test]
    fn anchor_row_finds_row_containing_offset() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let o = offsets(&rows);
        assert_eq!(anchor_row(&rows, o[0]), Some(0));
        assert_eq!(anchor_row(&rows, 50.0), Some(0));
        assert_eq!(anchor_row(&rows, o[1]), Some(1));
        assert_eq!(anchor_row(&rows, 170.0), Some(1));
        assert_eq!(anchor_row(&rows, o[2]), Some(2));
    }

    #[test]
    fn row_for_ordinal_maps_card_to_its_row() {
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true)); // ordinals 0, 3, 4, 7
        assert_eq!(row_for_ordinal(&rows, 0), Some(0));
        assert_eq!(row_for_ordinal(&rows, 3), Some(1));
        assert_eq!(row_for_ordinal(&rows, 4), Some(2));
        assert_eq!(row_for_ordinal(&rows, 5), Some(2)); // card 5 shares row with 4
        assert_eq!(row_for_ordinal(&rows, 7), Some(3));
    }

    /// Point handed to `item_at` for a position given in card space: `x` from
    /// the left edge of the first column, `y` in scrollable-content space.
    fn hit_point(x: f32, content_y: f32) -> Point {
        Point::new(x, content_y - spacing::MD)
    }

    /// Display order of a fixture holding `count` cards, unsorted.
    fn straight_order(count: usize) -> Vec<usize> {
        (0..count).collect()
    }

    #[test]
    fn item_at_hits_the_card_under_the_cursor() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0); // tops 12, 96, 180
        let order = straight_order(7);
        // Center of row 1, column 2: ordinal 3 + 2.
        let point = hit_point(2.0 * COL_PITCH + CW / 2.0, rows[1].top + CH / 2.0);
        assert_eq!(item_at(point, &rows, CELL, &order), Some(5));
    }

    /// The caption is part of the card, so the hit area ends at the card's
    /// bottom edge and not at the photograph's.
    #[test]
    fn item_at_covers_the_whole_card_and_no_more() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let order = straight_order(7);
        let at = |x: f32, y: f32| item_at(hit_point(x, rows[0].top + y), &rows, CELL, &order);
        assert_eq!(at(50.0, 79.0), Some(0));
        assert_eq!(at(50.0, 80.0), None);
        assert_eq!(at(99.0, 40.0), Some(0));
        assert_eq!(at(100.0, 40.0), None);
        assert_eq!(at(104.0, 40.0), Some(1));
    }

    #[test]
    fn item_at_misses_the_gap_between_columns() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let order = straight_order(7);
        let point = hit_point(CW + CELL.gap / 2.0, rows[0].top + CH / 2.0);
        assert_eq!(item_at(point, &rows, CELL, &order), None);
    }

    #[test]
    fn item_at_misses_the_gap_between_rows() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let order = straight_order(7);
        let point = hit_point(CW / 2.0, rows[0].top + CH + CELL.gap / 2.0);
        assert_eq!(item_at(point, &rows, CELL, &order), None);
    }

    #[test]
    fn item_at_misses_a_date_header_band() {
        // Two sections of 4 and 5 cards: tops 42, 126, 252, 336.
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        let order = straight_order(9);
        let band = |row: usize| {
            hit_point(
                CW / 2.0,
                rows[row].top - spacing::XS - DATE_HEADER_HEIGHT / 2.0,
            )
        };
        assert_eq!(item_at(band(2), &rows, CELL, &order), None);
        // The leading section's own header sits above the first row.
        assert_eq!(item_at(band(0), &rows, CELL, &order), None);
    }

    #[test]
    fn item_at_misses_an_empty_slot_in_a_partial_last_row() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0); // last row holds card 6 alone
        let order = straight_order(7);
        let point = hit_point(COL_PITCH + CW / 2.0, rows[2].top + CH / 2.0);
        assert_eq!(item_at(point, &rows, CELL, &order), None);
    }

    #[test]
    fn item_at_reads_the_display_order() {
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let order: Vec<usize> = (0..7).rev().collect();
        let point = hit_point(COL_PITCH + CW / 2.0, rows[0].top + CH / 2.0);
        assert_eq!(item_at(point, &rows, CELL, &order), Some(5));
    }

    #[test]
    fn reanchor_is_a_noop_at_unchanged_geometry() {
        // The resize-pinning invariant: anchoring an exact row offset and
        // re-resolving it under identical geometry returns the same offset.
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        for row in &rows {
            let anchor = anchor_row(&rows, row.offset).expect("row exists");
            let ordinal = rows[anchor].ordinal;
            let target = row_for_ordinal(&rows, ordinal).expect("ordinal maps to a row");
            assert!(
                (rows[target].offset - row.offset).abs() < 1e-3,
                "offset {} did not round-trip",
                row.offset
            );
        }
    }

    #[test]
    fn reanchor_keeps_top_card_visible_across_column_change() {
        // Grouped [4, 5]. At 3 columns the last row starts at card 7; after a
        // reflow to 2 columns that card must still sit in the row placed at top.
        let old = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        let new = row_starts(&[(0, 4), (4, 5)], 2, CELL, header_block(true));

        // Anchored at the section-1 second row (offset for card 7) under 3 cols.
        let old_idx = 3;
        let anchored_ordinal = old[old_idx].ordinal; // 7
        let target = row_for_ordinal(&new, anchored_ordinal).expect("card maps to a row");

        // Card 7 must fall within [ordinal, next_ordinal) of the target row.
        let start = new[target].ordinal;
        let end = new.get(target + 1).map_or(usize::MAX, |r| r.ordinal);
        assert!(
            start <= anchored_ordinal && anchored_ordinal < end,
            "card {anchored_ordinal} not contained in target row [{start}, {end})"
        );
    }

    #[test]
    fn persisted_anchor_does_not_drift_across_chained_reflows() {
        // A resize drag reflows through many column counts. Re-anchoring must
        // use the PERSISTED card ordinal each time — re-deriving it from the
        // target row's first card would walk the anchor backwards (12 → 10 at
        // 5 cols → 9 at 3 cols → 8 at 2 cols), drifting toward the grid start.
        let anchor = 12;
        for cols in [5, 4, 3, 2, 3, 4, 5] {
            let rows = row_starts(&[(0, 72)], cols, CELL, 0.0);
            let target = row_for_ordinal(&rows, anchor).expect("card maps to a row");
            let start = rows[target].ordinal;
            assert!(
                start <= anchor && anchor < start + cols,
                "{cols} cols: anchor {anchor} not in top row starting at {start}"
            );
        }
        // Returning to the original geometry restores the original top card.
        let rows = row_starts(&[(0, 72)], 2, CELL, 0.0);
        let target = row_for_ordinal(&rows, anchor).expect("card maps to a row");
        assert_eq!(rows[target].ordinal, 12);
    }

    use super::{GridGeometry, ScrollReaction, scroll_reaction, viewport_shrank};

    fn geom(vh: f32, ch: f32, scroll_y: f32) -> GridGeometry {
        GridGeometry {
            viewport_height: vh,
            content_height: ch,
            scroll_y,
        }
    }

    #[test]
    fn first_report_from_zero_geometry_is_idle() {
        // The grid starts from a zero geometry: the first report brings the
        // heights in at an offset still parked on 0.
        assert_eq!(
            scroll_reaction(geom(0.0, 0.0, 0.0), 0.0, 600.0, 3000.0),
            ScrollReaction::Idle
        );
    }

    #[test]
    fn content_growth_while_parked_is_idle() {
        // Thumbnails stream in: offset pinned at the top, content_height
        // climbing. Must not touch the anchor.
        let prev = geom(600.0, 3000.0, 0.0);
        assert_eq!(
            scroll_reaction(prev, 0.0, 600.0, 3450.0),
            ScrollReaction::Idle
        );
    }

    #[test]
    fn pure_offset_move_is_a_user_scroll() {
        let prev = geom(600.0, 3000.0, 500.0);
        assert_eq!(
            scroll_reaction(prev, 620.0, 600.0, 3000.0),
            ScrollReaction::AdoptOffset
        );
    }

    #[test]
    fn vertical_resize_clamp_reanchors_not_adopts() {
        // Growing the viewport height near the bottom makes iced clamp the
        // offset toward the start. By offset alone that looks exactly like a
        // user scroll, but the coincident height change marks it a clamp —
        // re-pin, don't adopt.
        let prev = geom(600.0, 3000.0, 2400.0);
        assert_eq!(
            scroll_reaction(prev, 2100.0, 900.0, 3000.0),
            ScrollReaction::Reanchor
        );
    }

    #[test]
    fn content_shrink_clamp_reanchors() {
        // A filter change shortens the content; iced clamps the offset. Height
        // (content) changed alongside the offset move → clamp, not scroll.
        let prev = geom(600.0, 3000.0, 2400.0);
        assert_eq!(
            scroll_reaction(prev, 1500.0, 600.0, 2100.0),
            ScrollReaction::Reanchor
        );
    }

    #[test]
    fn viewport_shrank_only_for_a_real_height_loss() {
        let prev = geom(600.0, 3000.0, 500.0);
        assert!(viewport_shrank(prev, 400.0));
        assert!(!viewport_shrank(prev, 900.0));
        assert!(!viewport_shrank(prev, 599.8));
        // The first report grows the viewport out of the zero geometry.
        assert!(!viewport_shrank(geom(0.0, 0.0, 0.0), 600.0));
    }

    #[test]
    fn float_noise_is_idle() {
        let prev = geom(600.0, 3000.0, 500.0);
        assert_eq!(
            scroll_reaction(prev, 500.2, 600.1, 3000.2),
            ScrollReaction::Idle
        );
    }

    /// Evenly-spaced anchors keep the window arithmetic easy to read; the real
    /// `row_starts` offsets are monotonic too, which is all the window needs.
    #[expect(
        clippy::cast_precision_loss,
        reason = "small loop indices are exact in f32"
    )]
    fn rows_every(n: usize, step: f32) -> Vec<RowStart> {
        (0..n)
            .map(|i| RowStart {
                offset: i as f32 * step,
                top: i as f32 * step + CELL.gap,
                ordinal: i * 3,
            })
            .collect()
    }

    #[test]
    fn window_unknown_viewport_renders_every_row() {
        let rows = rows_every(20, 100.0);
        assert_eq!(visible_row_window(&rows, 0.0, 0.0, 1000.0), Some((0, 19)));
    }

    #[test]
    fn window_of_empty_rows_is_none() {
        assert_eq!(visible_row_window(&[], 500.0, 600.0, 1000.0), None);
    }

    #[test]
    fn window_covers_viewport_plus_overscan() {
        let rows = rows_every(20, 100.0); // offsets 0..=1900
        // Viewport [500, 800] grown by 150 → [350, 950]: row 3 (300) straddles
        // the top, row 9 (900) is the last anchor within the bottom.
        assert_eq!(visible_row_window(&rows, 500.0, 300.0, 150.0), Some((3, 9)));
    }

    #[test]
    fn window_clamps_against_the_top() {
        let rows = rows_every(20, 100.0);
        // scroll 0, viewport 300, overscan 150 → [-150, 450].
        assert_eq!(visible_row_window(&rows, 0.0, 300.0, 150.0), Some((0, 4)));
    }

    #[test]
    fn window_never_returns_last_below_first() {
        let rows = rows_every(5, 100.0); // offsets 0..=400
        // Window entirely below the content (scrolled past the end).
        let (first, last) = visible_row_window(&rows, 10_000.0, 300.0, 150.0).expect("rows exist");
        assert!(first <= last);
        assert_eq!((first, last), (4, 4));
    }

    #[test]
    fn row_run_spacers_sum_to_full_grid_height() {
        let grid_height = 10.0 * CH + 9.0 * CELL.gap; // 10 rows
        let (top, bottom) = row_run_spacers(10, CELL, 3, 6);
        let visible = 4.0 * CH + 3.0 * CELL.gap; // rows 3..=6
        assert!(
            (top - 3.0 * PITCH).abs() < 1e-3,
            "top spacer offsets to row 3"
        );
        assert!(
            (top + visible + bottom - grid_height).abs() < 1e-3,
            "spacers + visible rows fill the full grid height"
        );
        assert!(bottom >= 0.0);
    }

    #[test]
    fn row_run_spacers_full_range_has_no_padding() {
        let (top, bottom) = row_run_spacers(5, CELL, 0, 4);
        assert!(top.abs() < 1e-3 && bottom.abs() < 1e-3);
    }

    #[test]
    fn row_run_spacers_last_row_visible_has_zero_bottom() {
        let (_, bottom) = row_run_spacers(8, CELL, 5, 7);
        assert!(
            bottom.abs() < 1e-3,
            "no bottom spacer when the last row shows"
        );
    }

    #[test]
    fn date_sections_split_into_contiguous_same_day_runs() {
        use jiff::{civil, tz::TimeZone};

        // 24h apart at the same UTC time-of-day → distinct Local dates in any
        // zone; equal instants share a date. So the runs hold timezone-agnostic.
        let item_on_day = |day: i8| Item {
            path: format!("/x/{day}").into(),
            size: 0,
            media_type: FileCategory::Raw,
            capture_time: CaptureTime::new(
                TimeZone::UTC
                    .to_timestamp(civil::datetime(2024, 1, day, 12, 0, 0, 0))
                    .unwrap(),
                0,
            ),
            capture_settings: CaptureSettings::default(),
            is_ingested: false,
            jpeg_pair: None,
            paired: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating: 0,
            color_label: None,
        };
        let items = vec![
            item_on_day(1),
            item_on_day(1),
            item_on_day(2),
            item_on_day(3),
            item_on_day(3),
        ];
        let order: Vec<usize> = (0..items.len()).collect();
        assert_eq!(
            super::date_sections(&items, order.iter().copied()),
            vec![(0, 2), (2, 1), (3, 2)]
        );
    }

    /// Every card edge must land on a whole *physical* pixel, otherwise iced's
    /// `crisp` snapping — which rounds each quad in physical pixels after
    /// applying the window scale factor — rounds the card and its centered
    /// image to different edges and the photos drift ~1px at specific widths.
    /// Sweep realistic physical window widths at common monitor scale factors
    /// and assert the physical-pixel grid invariants hold at each.
    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "sweep bounds and column counts are far below f32's exact-integer range"
    )]
    fn grid_cells_are_pixel_aligned() {
        for nominal in [THUMBNAIL_SIZE_MIN, 224, THUMBNAIL_SIZE_MAX] {
            for scale in [1.0_f32, 1.1, 1.2, 1.25, 1.3, 1.5, 1.75, 2.0] {
                for w in 200..=6000 {
                    let available = w as f32 / scale;
                    let (cols, cell) = grid_metrics(available, nominal, scale);
                    let CellGeometry { width, height, gap } = cell;

                    assert!(cols >= 1, "width {available} ×{scale}: at least one column");

                    // The cell width and the inter-cell gap must both be whole
                    // physical pixels: column edges are `k * (width + gap)`, so
                    // this puts every card edge on the pixel grid. Tolerance
                    // covers f32 round-trips through the logical representation;
                    // the GPU sees the same values.
                    let cell_phys = width * scale;
                    assert!(
                        (cell_phys - cell_phys.round()).abs() < 1e-3,
                        "width {available} ×{scale}: cell {width} is {cell_phys} physical px"
                    );
                    let height_phys = height * scale;
                    assert!(
                        (height_phys - height_phys.round()).abs() < 1e-3,
                        "width {available} ×{scale}: height {height} is {height_phys} physical px"
                    );
                    let gap_phys = gap * scale;
                    assert!(
                        (gap_phys - gap_phys.round()).abs() < 1e-3,
                        "width {available} ×{scale}: gap {gap} is {gap_phys} physical px"
                    );
                    for stride in [cell.col_pitch(), cell.row_pitch()] {
                        let stride_phys = stride * scale;
                        assert!(
                            (stride_phys - stride_phys.round()).abs() < 1e-3,
                            "width {available} ×{scale}: stride is {stride_phys} physical px"
                        );
                    }
                    // Column origins accumulate the stride, so they must land on
                    // the pixel grid too: a stride whole to the tolerance still
                    // drifts once summed across a wide row.
                    for k in 0..cols {
                        let origin = k as f32 * (width + gap) * scale;
                        assert!(
                            (origin - origin.round()).abs() < 1e-2,
                            "width {available} ×{scale}: column {k} origin {origin} off the grid"
                        );
                    }

                    let total = grid_width(cols, cell);
                    assert!(
                        total <= available + 1e-3,
                        "width {available} ×{scale}: grid {total} must fit"
                    );
                    // Each floor gives up under one physical pixel: one per
                    // column from the width, one per gutter from the gap.
                    let slack = cols as f32 / scale + (cols - 1) as f32 * (CELL_GAP - gap);
                    assert!(
                        available - total < slack + 1e-3,
                        "width {available} ×{scale}: leftover {} too large",
                        available - total
                    );
                    // Cells never exceed the intended maximum card width.
                    assert!(
                        width <= nominal as f32,
                        "width {available} ×{scale}: cell {width} exceeds max {nominal}"
                    );
                }
            }
        }
    }

    /// The parts at four scales, worked out by hand, in physical pixels: cell
    /// width and height, gap, inset, image width and height, space, caption.
    #[test]
    fn cell_parts_are_a_three_by_two_image_over_a_caption() {
        let worked = [
            (
                1.0_f32,
                200.0,
                [200.0, 161.0, 4.0, 4.0, 192.0, 128.0, 3.0, 22.0],
            ),
            (
                1.25,
                200.0,
                [250.0, 200.0, 5.0, 5.0, 240.0, 160.0, 3.0, 27.0],
            ),
            (
                1.3,
                259.5 / 1.3,
                [259.0, 207.0, 5.0, 5.0, 249.0, 166.0, 3.0, 28.0],
            ),
            (
                2.0,
                200.0,
                [400.0, 322.0, 8.0, 8.0, 384.0, 256.0, 6.0, 44.0],
            ),
        ];
        for (scale, available, expected) in worked {
            let (cols, cell, parts) = grid_layout(available, 200, scale);
            assert_eq!(cols, 1, "×{scale}");
            let physical = [
                cell.width,
                cell.height,
                cell.gap,
                parts.inset,
                parts.image.width,
                parts.image.height,
                parts.caption_gap,
                parts.caption_height,
            ]
            .map(|length| length * scale);
            for (got, want) in physical.into_iter().zip(expected) {
                assert!((got - want).abs() < 1e-3, "×{scale}: {physical:?}");
            }
        }
    }

    #[test]
    fn cells_narrower_than_the_smallest_size_keep_their_shape() {
        let sizes = [
            (140.0, 1, 140.0, 121.0),
            (432.0, 3, 141.0, 121.0),
            (151.0, 2, 73.0, 76.0),
        ];
        for (available, columns, width, height) in sizes {
            let (cols, cell) = grid_metrics(available, THUMBNAIL_SIZE_MIN, 1.0);
            assert_eq!((cols, cell.width, cell.height), (columns, width, height));
        }
    }

    /// The contract the controls rest on: every column count the grid can show
    /// has a nominal size that selects it, so one notch of the slider or the
    /// wheel lands on exactly the next count.
    #[test]
    fn every_reachable_column_count_has_a_nominal() {
        for (width, scale) in width_sweep() {
            for cols in column_range(width, scale) {
                let nominal = nominal_for_columns(width, cols);
                assert_eq!(
                    columns_for(width, nominal, scale),
                    cols,
                    "width {width} ×{scale}: nominal {nominal} does not select {cols} columns"
                );
                assert!(
                    (THUMBNAIL_SIZE_MIN..=THUMBNAIL_SIZE_MAX).contains(&nominal),
                    "width {width} ×{scale}: nominal {nominal} outside the preference range"
                );
            }
        }
    }

    #[test]
    fn column_range_ends_are_the_counts_the_size_limits_produce() {
        for (width, scale) in width_sweep() {
            let range = column_range(width, scale);
            assert!(
                range.start() <= range.end(),
                "width {width} ×{scale}: empty column range"
            );
            assert_eq!(
                *range.start(),
                columns_for(width, THUMBNAIL_SIZE_MAX, scale)
            );
            assert_eq!(*range.end(), columns_for(width, THUMBNAIL_SIZE_MIN, scale));
        }
    }

    #[test]
    fn step_columns_moves_one_column_in_each_direction() {
        for (width, scale) in width_sweep() {
            let range = column_range(width, scale);
            for size in (THUMBNAIL_SIZE_MIN..=THUMBNAIL_SIZE_MAX).step_by(13) {
                let cols = columns_for(width, size, scale);
                if cols > *range.start() {
                    let larger =
                        step_columns(width, scale, size, 1).expect("no size one column fewer");
                    assert_eq!(
                        columns_for(width, larger, scale),
                        cols - 1,
                        "width {width} ×{scale}: growing from {size} ({cols} columns)"
                    );
                }
                if cols < *range.end() {
                    let smaller =
                        step_columns(width, scale, size, -1).expect("no size one column more");
                    assert_eq!(
                        columns_for(width, smaller, scale),
                        cols + 1,
                        "width {width} ×{scale}: shrinking from {size} ({cols} columns)"
                    );
                }
            }
        }
    }

    /// At the ends of the range a step has nowhere to go and reports no change.
    /// Both kinds of starting size are swept: the canonical nominal for a count,
    /// and the persisted sizes that select the same count without being it.
    #[test]
    fn step_columns_holds_at_both_ends() {
        for (width, scale) in width_sweep() {
            let range = column_range(width, scale);
            let canonical = [
                nominal_for_columns(width, *range.start()),
                nominal_for_columns(width, *range.end()),
            ];
            let persisted = (THUMBNAIL_SIZE_MIN..=THUMBNAIL_SIZE_MAX).step_by(13);
            for size in canonical.into_iter().chain(persisted) {
                let cols = columns_for(width, size, scale);
                if cols == *range.start() {
                    assert_eq!(
                        step_columns(width, scale, size, 1),
                        None,
                        "width {width} ×{scale}: grew past the fewest columns from {size}"
                    );
                }
                if cols == *range.end() {
                    assert_eq!(
                        step_columns(width, scale, size, -1),
                        None,
                        "width {width} ×{scale}: shrank past the most columns from {size}"
                    );
                }
            }
        }
    }

    /// A fast wheel hands several notches over at once. Taking them together
    /// must land where taking them one at a time does, clamping included.
    #[test]
    fn several_notches_land_where_repeated_single_ones_do() {
        for (width, scale) in width_sweep() {
            for size in (THUMBNAIL_SIZE_MIN..=THUMBNAIL_SIZE_MAX).step_by(29) {
                for notches in [-5_i32, -2, 2, 5] {
                    let repeated = (0..notches.unsigned_abs()).fold(size, |current, _| {
                        step_columns(width, scale, current, notches.signum()).unwrap_or(current)
                    });
                    let at_once = step_columns(width, scale, size, notches).unwrap_or(size);
                    assert_eq!(
                        columns_for(width, at_once, scale),
                        columns_for(width, repeated, scale),
                        "width {width} ×{scale}: {notches} notches from {size}"
                    );
                }
            }
        }
    }

    #[test]
    fn row_bounds_span_to_the_next_row() {
        let rows = rows_every(3, PITCH);
        assert_eq!(row_bounds(&rows, 0, CELL), (0.0, PITCH));
        assert_eq!(row_bounds(&rows, 1, CELL), (PITCH, 2.0 * PITCH));
    }

    #[test]
    fn row_bounds_of_the_last_row_end_at_the_content_bottom() {
        let rows = rows_every(3, PITCH);
        assert_eq!(
            row_bounds(&rows, 2, CELL),
            (2.0 * PITCH, rows[2].top + CH + spacing::MD)
        );
    }

    #[test]
    fn content_height_of_an_empty_grid_is_zero() {
        assert_eq!(content_height(&[], CELL), 0.0);
    }

    #[test]
    fn content_height_spans_the_padding_at_both_ends() {
        // 7 cards, 3 columns → 3 rows, no headers.
        let rows = row_starts(&[(0, 7)], 3, CELL, 0.0);
        let expected = spacing::MD + 3.0 * CH + 2.0 * CELL.gap + spacing::MD;
        assert_eq!(content_height(&rows, CELL), expected);
    }

    #[test]
    fn content_height_counts_every_section_header_and_gap() {
        // Section 0: 4 cards / 3 cols = 2 rows. Section 1: 5 cards = 2 rows.
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        let hb = header_block(true);
        let section = 2.0 * CH + CELL.gap;
        let expected = spacing::MD + hb + section + spacing::LG + hb + section + spacing::MD;
        assert_eq!(content_height(&rows, CELL), expected);
    }

    #[test]
    fn row_bounds_of_a_section_first_last_row_clear_its_header() {
        // Section 0: 4 cards / 3 cols = 2 rows. Section 1: 2 cards = 1 row, so
        // the last row is the one carrying section 1's header.
        let rows = row_starts(&[(0, 4), (4, 2)], 3, CELL, header_block(true));
        let last = rows.len() - 1;
        assert_eq!(
            rows[last].top,
            rows[last].offset + spacing::MD + header_block(true)
        );

        let (_, bottom) = row_bounds(&rows, last, CELL);
        assert_eq!(bottom, rows[last].top + CH + spacing::MD);
        // Measuring from the anchor would stop short by the header it clears.
        assert!(bottom > rows[last].offset + CH + CELL.gap);
    }

    #[test]
    fn row_in_view_covers_any_overlap_with_the_viewport() {
        let rows = rows_every(3, PITCH);
        // A viewport holding row 0 whole and clipping into row 1.
        let (scroll_y, viewport) = (0.0, PITCH + 1.0);
        assert!(row_in_view(&rows, 0, scroll_y, viewport, CELL));
        assert!(row_in_view(&rows, 1, scroll_y, viewport, CELL));
        assert!(!row_in_view(&rows, 2, scroll_y, viewport, CELL));
        // Scrolled past row 0 entirely.
        assert!(!row_in_view(&rows, 0, 2.0 * PITCH, PITCH, CELL));
    }

    #[test]
    fn keep_row_in_view_pulls_the_offset_to_the_nearer_edge() {
        // Above the viewport: align the row's top.
        assert_eq!(keep_row_in_view(500.0, 100.0, 208.0, 300.0), Some(100.0));
        // Below: align the row's bottom, so the offset lands a viewport above it.
        assert_eq!(keep_row_in_view(0.0, 400.0, 508.0, 300.0), Some(208.0));
        // Already inside: nothing to scroll.
        assert_eq!(keep_row_in_view(100.0, 150.0, 258.0, 300.0), None);
    }

    #[test]
    fn keep_row_in_view_never_scrolls_a_tall_row_past_its_top() {
        // A row taller than the viewport aligns to its top rather than its
        // bottom, which would push the row's start off screen.
        assert_eq!(keep_row_in_view(0.0, 400.0, 900.0, 300.0), Some(400.0));
    }

    #[test]
    fn anchor_row_showing_keeps_an_anchor_that_already_shows_the_target() {
        let rows = rows_every(20, 100.0);
        // Rows are 100 apart and a viewport of 350 shows rows 5..=7 whole from
        // anchor 5; nothing needs to move for any of them.
        for target in 5..=7 {
            assert_eq!(anchor_row_showing(&rows, 5, target, 350.0, CELL), 5);
        }
        // Row 8 ends at 900, one row past the viewport, so the anchor steps one
        // row down.
        assert_eq!(anchor_row_showing(&rows, 5, 8, 350.0, CELL), 6);
    }

    #[test]
    fn anchor_row_showing_aligns_a_target_above_the_anchor() {
        let rows = rows_every(20, 100.0);
        assert_eq!(anchor_row_showing(&rows, 8, 3, 350.0, CELL), 3);
    }

    #[test]
    fn anchor_row_showing_moves_down_the_fewest_rows() {
        let rows = rows_every(20, 100.0);
        let (viewport, anchor, target) = (350.0, 2, 9);
        let landed = anchor_row_showing(&rows, anchor, target, viewport, CELL);
        let (_, bottom) = row_bounds(&rows, target, CELL);
        assert!(bottom <= rows[landed].offset + viewport);
        // The row above it cannot show the target: that is what makes this the
        // fewest rows of travel.
        assert!(bottom > rows[landed - 1].offset + viewport);
    }

    /// A section's first row starts above its cards by the header block, so
    /// the snap from the reveal offset has to land on that row, not the one
    /// after it.
    #[test]
    fn anchor_row_showing_lands_on_a_section_first_row() {
        let rows = row_starts(&[(0, 4), (4, 5)], 3, CELL, header_block(true));
        assert_eq!(anchor_row_showing(&rows, 3, 2, 150.0, CELL), 2);
        assert_eq!(anchor_row_showing(&rows, 0, 2, 150.0, CELL), 2);
    }

    #[test]
    fn anchor_row_showing_never_scrolls_a_tall_target_past_its_top() {
        // A viewport shorter than one row: aligning the target's bottom would
        // push its top off screen, so the anchor stops at the target.
        let rows = rows_every(20, 100.0);
        assert_eq!(anchor_row_showing(&rows, 0, 6, 50.0, CELL), 6);
    }

    #[test]
    fn whole_notches_accumulate_from_fractions() {
        let mut carry = 0.0_f32;
        assert_eq!(take_whole_notches(&mut carry, 0.4), 0);
        assert_eq!(take_whole_notches(&mut carry, 0.4), 0);
        assert_eq!(take_whole_notches(&mut carry, 0.4), 1);
        assert!((carry - 0.2_f32).abs() < 1e-5, "remainder carried: {carry}");
    }

    #[test]
    fn whole_notches_count_down_on_negative_deltas() {
        let mut carry = 0.0_f32;
        assert_eq!(take_whole_notches(&mut carry, -1.5), -1);
        assert!((carry + 0.5_f32).abs() < 1e-5, "remainder carried: {carry}");
    }

    #[test]
    fn whole_notches_discard_the_carry_on_a_reversal() {
        let mut carry = 0.0_f32;
        assert_eq!(take_whole_notches(&mut carry, 0.6), 0);
        // The first notch of the new direction must not pay off the old carry.
        assert_eq!(take_whole_notches(&mut carry, -1.0), -1);
        assert!(carry.abs() < 1e-5, "carry discarded: {carry}");
    }

    /// `count` frames of one capture date, in the display order the grid takes.
    fn frames(count: usize) -> (Vec<Item>, BTreeMap<SortKey, usize>) {
        let second = "2024-01-01T12:00:00Z"
            .parse::<Timestamp>()
            .expect("bad timestamp");
        let items: Vec<Item> = (0..count)
            .map(|n| Item {
                path: PathBuf::from(format!("/cards/A/DSC_{n:04}.JPG")),
                size: 0,
                media_type: FileCategory::Photo,
                capture_time: CaptureTime::new(second, 0),
                capture_settings: CaptureSettings::default(),
                is_ingested: false,
                jpeg_pair: None,
                paired: Vec::new(),
                sidecars: Vec::new(),
                xmp_sidecar: None,
                rating: 0,
                color_label: None,
            })
            .collect();
        let view = items
            .iter()
            .enumerate()
            .map(|(idx, item)| (SortKey::from_item(item, SortOrder::Time), idx))
            .collect();
        (items, view)
    }

    /// The real grid over `frames`, nothing tagged, hovered or focused.
    fn grid_of<'a>(
        (items, view): &'a (Vec<Item>, BTreeMap<SortKey, usize>),
        thumbs: &'a HashMap<PathBuf, iced::widget::image::Handle>,
        nominal: u32,
        scale: f32,
        viewport_height: f32,
    ) -> Element<'a, Event> {
        thumbnail_grid(
            items,
            view,
            |_| TagState::Untagged,
            |_| None,
            thumbs,
            Date::constant(2024, 1, 2),
            nominal,
            scale,
            SortOrder::Time,
            true,
            false,
            None,
            None,
            None,
            0.0,
            viewport_height,
        )
    }

    /// The row model every scroll and hit test reads against what iced lays
    /// out, on a grid whose last row is not full.
    #[test]
    fn the_laid_out_grid_matches_the_row_model() {
        let renderer = headless::renderer();
        let shoot = frames(7);
        let thumbs = HashMap::new();
        for scale in [1.0_f32, 1.25, 1.3, 2.0] {
            let panel = Size::new(620.0, 1.0e5);
            let (cols, cell) = grid_metrics(panel.width - super::SCROLLBAR_GUTTER, 224, scale);
            assert_eq!(cols, 3);
            let mut grid = grid_of(&shoot, &thumbs, 224, scale, panel.height);
            let mut tree = Tree::new(&grid);
            let node = grid.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, panel),
            );

            let content = &node.children()[0];
            let rows = row_starts(&[(0, 7)], cols, cell, header_block(true));
            assert!(
                (content.size().height - content_height(&rows, cell)).abs() < 1e-2,
                "×{scale}: content is {} high",
                content.size().height
            );

            let mut cards = Vec::new();
            cards_in(content, cell.height, iced::Vector::ZERO, &mut cards);
            assert_eq!(cards.len(), 7, "×{scale}");
            for (n, card) in cards.iter().enumerate() {
                assert!((card.width - cell.width).abs() < 1e-2, "×{scale}: {card:?}");
                let row = row_for_ordinal(&rows, n).expect("no row for the card");
                let top = rows[row].top;
                assert!(
                    (card.y - top).abs() < 1e-2,
                    "×{scale}: card {n} at {}",
                    card.y
                );
            }
        }
    }

    /// Bounds of the cards under `node`: the outermost nodes `height` high.
    fn cards_in(
        node: &layout::Node,
        height: f32,
        offset: iced::Vector,
        cards: &mut Vec<iced::Rectangle>,
    ) {
        let bounds = node.bounds() + offset;
        if (bounds.height - height).abs() < 1e-2 {
            cards.push(bounds);
            return;
        }
        for child in node.children() {
            let origin = iced::Vector::new(bounds.x, bounds.y);
            cards_in(child, height, origin, cards);
        }
    }

    /// Lays the real grid out in each of `panels` in turn, one frame per entry,
    /// and returns the width and content height every frame ended up with. The
    /// widget tree lives through all of them, as it does in the app, so state
    /// the scrollable carries from one frame to the next is in play.
    fn laid_out(
        renderer: &Renderer,
        shoot: &(Vec<Item>, BTreeMap<SortKey, usize>),
        nominal: u32,
        scale: f32,
        panels: &[Size],
    ) -> Vec<Size> {
        let thumbs = HashMap::new();
        let mut tree = Tree::empty();
        panels
            .iter()
            .map(|&panel| {
                let mut grid = grid_of(shoot, &thumbs, nominal, scale, panel.height);
                tree.diff(&grid);
                let node = grid.as_widget_mut().layout(
                    &mut tree,
                    renderer,
                    &layout::Limits::new(Size::ZERO, panel),
                );
                // Scrollable, padded container, then the column holding the
                // width sensor and the grid.
                let content = &node.children()[0];
                let sensor = &content.children()[0].children()[0];
                Size::new(sensor.size().width, content.size().height)
            })
            .collect()
    }

    /// The layout is a function of the panel alone: however tall the panel was
    /// before, and however many frames pass, one panel size gives one geometry.
    /// A width that depends on whether the content overflows breaks this at the
    /// heights where the wider cells overflow and the narrower ones fit, so the
    /// sweep takes the heights around the one the content exactly fills.
    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "sweep bounds are far below f32's exact-integer range"
    )]
    fn one_panel_size_settles_on_one_grid_geometry() {
        let renderer = headless::renderer();
        let burst = frames(3);

        for scale in [1.0_f32, 1.25, 1.3, 1.5, 2.0] {
            for nominal in [THUMBNAIL_SIZE_MIN, 224, THUMBNAIL_SIZE_MAX] {
                for physical_width in (260..=1100).step_by(60) {
                    let width = physical_width as f32 / scale;
                    let tall = Size::new(width, 1.0e5);
                    let flat = Size::new(width, 1.0);
                    let exact_fit = laid_out(&renderer, &burst, nominal, scale, &[tall])[0].height;
                    for offset in (-12..=12).step_by(3) {
                        let panel = Size::new(width, exact_fit + offset as f32);
                        let geometry = laid_out(
                            &renderer,
                            &burst,
                            nominal,
                            scale,
                            &[tall, panel, panel, flat, panel, panel],
                        );
                        let settled = [geometry[1], geometry[2], geometry[4], geometry[5]];
                        assert!(
                            settled.iter().all(|g| *g == settled[0]),
                            "panel {panel:?} ×{scale}, nominal {nominal}: {settled:?}"
                        );
                    }
                }
            }
        }
    }
}
