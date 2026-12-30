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
    Color, Element, Fill, Padding,
    widget::{center, container, image, text, tooltip},
};
use iced_aw::Spinner;
pub(crate) use section::collapsible_section;
pub(crate) use thumbnails::{GRID_SCROLLABLE_ID, thumbnail_grid};

use crate::{
    icons, kit,
    theme::spacing,
    widgets::{self, ViewState, Viewer},
    zoom::Lost,
};

/// Where the shown frame stands among the frames in view. The frame itself may
/// not be in view, for one just rejected with Hide on, and then has no position.
fn position<'a, Message: 'a>(position: Option<usize>, total: usize) -> Element<'a, Message> {
    let position = position.map_or_else(|| "\u{2013}".to_owned(), |p| (p + 1).to_string());
    let label = kit::label(format!("{position} / {total}"));
    container(label).padding([0.0, spacing::XS]).into()
}

/// What to say of a zoomed photo that is not on a face, or nothing. The key that
/// goes to another face acts on the active pane.
const fn note_text(lost: Option<Lost>, is_active: bool) -> &'static str {
    match lost {
        None => "",
        Some(Lost::NoFace) => "No face found",
        Some(Lost::NotFound) if is_active => "Person not found, K picks a face",
        Some(Lost::NotFound) => "Person not found, Tab then K",
        Some(Lost::DetectionFailed) => "Face detection failed",
    }
}

/// The place of [`note_text`]. It is in the tree without a note too, so that a
/// drag that is going on in a sibling is not lost when one comes.
fn note<'a, Message: 'a>(lost: Option<Lost>, is_active: bool, ink: Color) -> Element<'a, Message> {
    let gap = if lost.is_some() { spacing::XS } else { 0.0 };
    container(
        text(note_text(lost, is_active))
            .size(kit::TEXT)
            .color(ink)
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::default().right(gap))
    .clip(true)
    .into()
}

fn previous<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    let button = kit::icon(icons::nav_previous(), false).on_press(on_press);
    kit::tip(button, "Previous", tooltip::Position::Top).into()
}

fn next<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    let button = kit::icon(icons::nav_next(), false).on_press(on_press);
    kit::tip(button, "Next", tooltip::Position::Top).into()
}

/// A photograph to zoom and pan, or a spinner until it can be shown. Fitted, it
/// lies inside `safe`; it cannot get smaller than that.
fn photograph<Message: 'static>(
    preview: Option<(&image::Handle, ViewState)>,
    safe: Padding,
    on_change: impl Fn(widgets::Event) -> Message + 'static,
) -> Element<'static, Message> {
    preview.map_or_else(
        || center(Spinner::new().width(40.0).height(40.0).circle_radius(3.0)).into(),
        |(handle, view_state)| {
            Viewer::new(handle.clone(), view_state, on_change)
                .safe_area(safe)
                .width(Fill)
                .height(Fill)
                .into()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::note_text;
    use crate::zoom::Lost;

    #[test]
    fn a_note_says_why_the_view_is_not_on_a_face() {
        for (lost, active, inactive) in [
            (None, "", ""),
            (Some(Lost::NoFace), "No face found", "No face found"),
            (
                Some(Lost::NotFound),
                "Person not found, K picks a face",
                "Person not found, Tab then K",
            ),
            (
                Some(Lost::DetectionFailed),
                "Face detection failed",
                "Face detection failed",
            ),
        ] {
            assert_eq!(note_text(lost, true), active);
            assert_eq!(note_text(lost, false), inactive);
        }
    }
}
