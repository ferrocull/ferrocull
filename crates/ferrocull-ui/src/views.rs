pub(crate) mod backup;
pub(crate) mod burst;
pub(crate) mod caption;
pub(crate) mod compare;
pub(crate) mod date_tree;
pub(crate) mod delete;
pub(crate) mod destination;
pub(crate) mod hooks;
pub(crate) mod info;
pub(crate) mod jobcode;
pub(crate) mod preview;
pub(crate) mod profiles;
pub(crate) mod rating;
pub(crate) mod rename;
mod section;
pub(crate) mod settings;
pub(crate) mod sources;
pub(crate) mod status;
pub(crate) mod thumbnail_size;
pub(crate) mod thumbnails;
pub(crate) mod toolbar;

use iced::{
    Element, Fill, Padding,
    widget::{center, container, image, tooltip},
};
use iced_aw::Spinner;
pub(crate) use section::collapsible_section;
pub(crate) use thumbnails::{GRID_SCROLLABLE_ID, thumbnail_grid};

use crate::{
    icons, kit,
    theme::spacing,
    widgets::{self, ViewState, Viewer},
};

/// Where the shown frame stands among the frames in view. The frame itself may
/// not be in view, for one just rejected with Hide on, and then has no position.
fn position<'a, Message: 'a>(position: Option<usize>, total: usize) -> Element<'a, Message> {
    let position = position.map_or_else(|| "\u{2013}".to_owned(), |p| (p + 1).to_string());
    let label = kit::label(format!("{position} / {total}"));
    container(label).padding([0.0, spacing::XS]).into()
}

/// Steps to the frame before.
fn previous<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    let button = kit::icon(icons::nav_previous(), false).on_press(on_press);
    kit::tip(button, "Previous", tooltip::Position::Top).into()
}

/// Steps to the frame after.
fn next<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    let button = kit::icon(icons::nav_next(), false).on_press(on_press);
    kit::tip(button, "Next", tooltip::Position::Top).into()
}

/// A photograph to zoom and pan, or a spinner until it is decoded. Fitted, it lies
/// inside `safe`; it cannot get smaller than that.
fn photograph<Message: 'static>(
    preview: Option<&image::Handle>,
    view_state: ViewState,
    safe: Padding,
    on_change: impl Fn(widgets::Event) -> Message + 'static,
) -> Element<'static, Message> {
    preview.map_or_else(
        || center(Spinner::new().width(40.0).height(40.0).circle_radius(3.0)).into(),
        |handle| {
            Viewer::new(handle.clone(), view_state, on_change)
                .safe_area(safe)
                .min_scale(1.0)
                .max_scale(8.0)
                .scale_step(0.25)
                .width(Fill)
                .height(Fill)
                .into()
        },
    )
}
