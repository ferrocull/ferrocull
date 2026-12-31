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

use std::borrow::Cow;

use ferrocull_core::sharpness::Score;
use iced::{
    Color, Element, Fill, Padding,
    widget::{center, container, image, text, tooltip},
};
use iced_aw::Spinner;
pub(crate) use section::collapsible_section;
pub(crate) use thumbnails::{GRID_SCROLLABLE_ID, thumbnail_grid};

use crate::{
    icons, kit,
    sharpness::Verdict,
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

/// What is said of the photo shown, in one short note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remark {
    /// It is zoomed, but not on a face.
    Lost(Lost),
    /// It is the sharpest of its burst, or that much less sharp.
    Sharpness(Score),
    Blurred,
    /// A photo can be both the sharpest of its burst and blurred.
    BlurredSharpness(Score),
}

impl Remark {
    /// A photo that is not on a face needs that said first: it explains what the
    /// photographer is looking at.
    pub(crate) fn of(lost: Option<Lost>, verdict: Verdict) -> Option<Self> {
        let of_sharpness = match (verdict.score, verdict.is_blurred) {
            (None, false) => None,
            (None, true) => Some(Self::Blurred),
            (Some(score), false) => Some(Self::Sharpness(score)),
            (Some(score), true) => Some(Self::BlurredSharpness(score)),
        };
        lost.map(Self::Lost).or(of_sharpness)
    }

    /// The key that goes to another face acts on the active pane.
    fn text(self, is_active: bool) -> Cow<'static, str> {
        match self {
            Self::Lost(Lost::NoFace) => "No face found".into(),
            Self::Lost(Lost::NotFound) if is_active => "Person not found, K picks a face".into(),
            Self::Lost(Lost::NotFound) => "Person not found, Tab then K".into(),
            Self::Lost(Lost::DetectionFailed) => "Face detection failed".into(),
            Self::Sharpness(score) => format!("Sharpness {}%", score.percent()).into(),
            Self::Blurred => "Blurred".into(),
            Self::BlurredSharpness(score) => {
                format!("Sharpness {}%, blurred", score.percent()).into()
            }
        }
    }
}

/// `remark` in `ink`, or an empty element in its place.
fn note<'a, Message: 'a>(
    remark: Option<Remark>,
    is_active: bool,
    ink: Color,
) -> Element<'a, Message> {
    let gap = if remark.is_some() { spacing::XS } else { 0.0 };
    let content = remark.map_or_else(Cow::default, |remark| remark.text(is_active));
    container(
        text(content)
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
pub(crate) mod tests {
    use super::Remark;
    use crate::{
        sharpness::{
            Verdict,
            tests::{blurred, sharp, verdicts},
        },
        zoom::Lost,
    };

    /// Every remark, with the longest percentage.
    pub(crate) fn remarks() -> Vec<Remark> {
        let of_burst = |burst| Remark::of(None, verdicts(burst)[0]).unwrap();
        let of_lone = Remark::of(None, verdicts([blurred()])[0]).unwrap();
        vec![
            Remark::Lost(Lost::NoFace),
            Remark::Lost(Lost::NotFound),
            Remark::Lost(Lost::DetectionFailed),
            of_burst([sharp(0.5), sharp(0.5), sharp(0.5)]),
            of_lone,
            of_burst([blurred(), blurred(), blurred()]),
        ]
    }

    #[test]
    fn a_note_says_why_the_view_is_not_on_a_face_or_how_sharp_it_is() {
        let expected = [
            ("No face found", "No face found"),
            (
                "Person not found, K picks a face",
                "Person not found, Tab then K",
            ),
            ("Face detection failed", "Face detection failed"),
            ("Sharpness 100%", "Sharpness 100%"),
            ("Blurred", "Blurred"),
            ("Sharpness 100%, blurred", "Sharpness 100%, blurred"),
        ];
        for (remark, (active, inactive)) in remarks().into_iter().zip(expected) {
            assert_eq!(remark.text(true), active);
            assert_eq!(remark.text(false), inactive);
        }
    }

    #[test]
    fn a_sharp_lone_photo_gets_no_remark_and_a_lost_face_goes_first() {
        let [sharp_alone] = verdicts([sharp(0.5)]);
        assert_eq!(sharp_alone, Verdict::default());
        assert_eq!(Remark::of(None, sharp_alone), None);

        let [is_blurred] = verdicts([blurred()]);
        let lost = Remark::of(Some(Lost::NoFace), is_blurred);
        assert_eq!(lost, Some(Remark::Lost(Lost::NoFace)));
    }
}
