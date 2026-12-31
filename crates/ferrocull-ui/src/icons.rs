//! Icon vocabulary: Bootstrap Icons glyphs behind intent-named constructors.
//!
//! Each function returns a text widget already carrying the icon font; size
//! and color stay with the caller, so per-state tinting works exactly like
//! any other text. Names describe the role in this UI, not the glyph, so a
//! set swap touches only this file.

use iced::widget::Text;
use iced_fonts::bootstrap;

/// Disclosure indicator on an expanded node.
pub(crate) fn chevron_expanded<'a>() -> Text<'a> {
    bootstrap::chevron_down()
}

/// The strip that marks a control as opening a menu. It stands for the menu
/// itself, not for whether the menu is open, so it never changes with state.
pub(crate) fn dropdown_handle<'a>() -> Text<'a> {
    bootstrap::chevron_down()
}

/// Disclosure indicator on a collapsed node.
pub(crate) fn chevron_collapsed<'a>() -> Text<'a> {
    bootstrap::chevron_right()
}

/// Step to the previous frame in preview and compare.
pub(crate) fn nav_previous<'a>() -> Text<'a> {
    bootstrap::chevron_left()
}

/// Step to the next frame in preview and compare.
pub(crate) fn nav_next<'a>() -> Text<'a> {
    bootstrap::chevron_right()
}

pub(crate) fn sort_ascending<'a>() -> Text<'a> {
    bootstrap::arrow_up()
}

pub(crate) fn sort_descending<'a>() -> Text<'a> {
    bootstrap::arrow_down()
}

pub(crate) fn star_filled<'a>() -> Text<'a> {
    bootstrap::star_fill()
}

pub(crate) fn star_outline<'a>() -> Text<'a> {
    bootstrap::star()
}

/// The zero-rating mark on the rating filter.
pub(crate) fn unrated<'a>() -> Text<'a> {
    bootstrap::slash_circle()
}

/// Shows and hides the sources panel, at the window's left edge.
pub(crate) fn sources_panel<'a>() -> Text<'a> {
    bootstrap::layout_sidebar()
}

/// Shows and hides the ingest panel, at the window's right edge.
pub(crate) fn ingest_panel<'a>() -> Text<'a> {
    bootstrap::layout_sidebar_reverse()
}

/// Adds an entry to a list.
pub(crate) fn add<'a>() -> Text<'a> {
    bootstrap::plus_lg()
}

/// Looks for sources again.
pub(crate) fn refresh<'a>() -> Text<'a> {
    bootstrap::arrow_clockwise()
}

/// The empty grid, waiting for photographs.
pub(crate) fn photographs<'a>() -> Text<'a> {
    bootstrap::images()
}

/// Compare's two frames beside each other.
pub(crate) fn side_by_side<'a>() -> Text<'a> {
    bootstrap::layout_split()
}

/// Compare's two frames one above the other.
pub(crate) fn stacked<'a>() -> Text<'a> {
    bootstrap::hr()
}

/// The mark inside a ticked check box.
pub(crate) fn toggle_on<'a>() -> Text<'a> {
    bootstrap::check_lg()
}

/// Takes an entry off a list.
pub(crate) fn remove<'a>() -> Text<'a> {
    bootstrap::x_lg()
}

/// Close affordance on full-screen views.
pub(crate) fn close<'a>() -> Text<'a> {
    bootstrap::x_lg()
}

pub(crate) fn reject<'a>() -> Text<'a> {
    bootstrap::x_lg()
}

pub(crate) fn tag_check<'a>() -> Text<'a> {
    bootstrap::check_lg()
}

/// The already-ingested mark: captions, and the file name chip.
pub(crate) fn ingested<'a>() -> Text<'a> {
    bootstrap::download()
}

/// The blurred mark: the drop that blur tools carry.
pub(crate) fn blurred<'a>() -> Text<'a> {
    bootstrap::droplet_fill()
}

pub(crate) fn settings<'a>() -> Text<'a> {
    bootstrap::gear()
}

pub(crate) fn undo<'a>() -> Text<'a> {
    bootstrap::arrow_counterclockwise()
}

/// The burst control's stacked-frames cue.
pub(crate) fn burst<'a>() -> Text<'a> {
    bootstrap::stack()
}

pub(crate) fn storage_source<'a>() -> Text<'a> {
    bootstrap::sd_card()
}

pub(crate) fn camera_source<'a>() -> Text<'a> {
    bootstrap::camera()
}

pub(crate) fn directory_source<'a>() -> Text<'a> {
    bootstrap::folder()
}

/// The small end of the thumbnail size slider: many small cells.
pub(crate) fn thumbnails_small<'a>() -> Text<'a> {
    bootstrap::grid_threexthree_gap()
}

/// The large end of the thumbnail size slider: few big cells.
pub(crate) fn thumbnails_large<'a>() -> Text<'a> {
    bootstrap::grid()
}
