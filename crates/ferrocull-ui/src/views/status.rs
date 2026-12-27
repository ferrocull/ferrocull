//! Shared status-mark vocabulary: which marks apply to a frame, and how they
//! draw. The grid, preview, and compare views all render from here so the same
//! glyph and colour mean the same thing everywhere.

use ferrocull_core::media::Item;
use iced::{
    Color, Element,
    widget::{Text, container, row, text},
};

use crate::{
    fonts, icons,
    media_view::TagState,
    styles,
    theme::{Tokens, colors, tokens},
};

/// A status mark applicable to a frame, in the order marks are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Mark {
    Rejected,
    Tagged,
    /// Only part of what the thumbnail stands for is tagged — a collapsed
    /// burst or a RAW whose hidden JPEG differs. Occupies the tagged slot.
    PartiallyTagged,
    Ingested,
}

/// The marks that apply to a frame, ordered rejected, tagged, ingested.
///
/// Tag state is passed separately because tagging lives in UI state, not on
/// the item. The three states are independent: ingest normally untags, but
/// this must not assume it.
#[must_use]
pub(crate) fn marks(item: &Item, tag: TagState) -> Vec<Mark> {
    let mut marks = Vec::with_capacity(3);
    if item.rating == -1 {
        marks.push(Mark::Rejected);
    }
    match tag {
        TagState::Untagged => {}
        TagState::Partial => marks.push(Mark::PartiallyTagged),
        TagState::Tagged => marks.push(Mark::Tagged),
    }
    if item.is_ingested {
        marks.push(Mark::Ingested);
    }
    marks
}

/// How a surface carrying a frame's marks is painted: a caption under a grid
/// photograph, or the file name chip of preview and compare.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Paint {
    pub fill: Option<Color>,
    pub ink: Color,
    /// Ink of the tag check, which stays amber where the fill is not.
    pub check: Color,
    pub outline: Option<Color>,
}

/// The paint for `marks`. `plain` is the ink of a surface no mark fills, which
/// depends on what lies behind it.
///
/// Rejection outranks tagging in the fill, and the tag check beside it still
/// says the frame is tagged. A group tagged only in part never takes the amber
/// fill, which would claim the whole of it.
pub(crate) fn paint(t: &Tokens, marks: &[Mark], plain: Color) -> Paint {
    let is_partial = marks.contains(&Mark::PartiallyTagged);
    if marks.contains(&Mark::Rejected) {
        Paint {
            fill: Some(colors::REJECTED),
            ink: colors::ON_REJECTED,
            check: colors::ON_REJECTED,
            outline: is_partial.then_some(colors::ACCENT),
        }
    } else if marks.contains(&Mark::Tagged) {
        Paint {
            fill: Some(colors::ACCENT),
            ink: colors::ON_ACCENT,
            check: colors::ON_ACCENT,
            outline: None,
        }
    } else {
        Paint {
            fill: None,
            ink: plain,
            check: t.amber_ink,
            outline: is_partial.then_some(t.amber_ink),
        }
    }
}

/// The glyph of `mark` in its ink. The caller sets the size.
pub(crate) fn icon(mark: Mark, paint: Paint) -> Text<'static> {
    match mark {
        Mark::Rejected => icons::reject().color(paint.ink),
        Mark::Tagged | Mark::PartiallyTagged => icons::tag_check().color(paint.check),
        Mark::Ingested => icons::ingested().color(paint.ink),
    }
}

/// The file name with its marks, for a view that shows one frame large. The name
/// is always there, so nothing around it moves when a state changes.
///
/// The tag state is the frame's own: these views judge the photograph in front of
/// you, never a hidden group, so no partial mark can appear. `plain` is the ink
/// of an unmarked name on whatever the chip lies on.
pub(crate) fn chip<Message: 'static>(
    item: &Item,
    is_tagged: bool,
    plain: Color,
) -> Element<'static, Message> {
    const TEXT: f32 = 12.0;
    const HEIGHT: f32 = 22.0;

    let marks = marks(item, TagState::of_frame(is_tagged));
    let paint = paint(tokens(), &marks, plain);
    let name = item
        .path
        .file_name()
        .expect("item path has no filename")
        .to_string_lossy()
        .into_owned();
    let icons = marks
        .into_iter()
        .map(|mark| icon(mark, paint).size(TEXT).into());
    let content = row(icons)
        .push(
            text(name)
                .size(TEXT)
                .font(fonts::MONO)
                .color(paint.ink)
                .wrapping(text::Wrapping::None),
        )
        .spacing(6)
        .align_y(iced::Alignment::Center);
    container(content)
        .padding([0.0, 6.0])
        .center_y(HEIGHT)
        .clip(true)
        .style(move |_| styles::state_fill(paint))
        .into()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use ferrocull_core::{
        FileCategory,
        media::{CaptureSettings, CaptureTime, Item},
    };
    use jiff::Timestamp;

    use super::{Mark, Paint, TagState, marks, paint};
    use crate::theme::{colors, themes};

    pub(crate) fn item(rating: i8, is_ingested: bool) -> Item {
        let second = "2024-01-01T12:00:00Z".parse::<Timestamp>().unwrap();
        Item {
            path: PathBuf::from("/cards/A/DSC_0001.NEF"),
            size: 0,
            media_type: FileCategory::Raw,
            capture_time: CaptureTime::new(second, 0),
            capture_settings: CaptureSettings::default(),
            is_ingested,
            jpeg_pair: None,
            paired: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating,
            color_label: None,
        }
    }

    #[test]
    fn clean_frame_has_no_marks() {
        assert_eq!(
            marks(&item(0, false), TagState::Untagged),
            Vec::<Mark>::new()
        );
    }

    #[test]
    fn tagged_frame_has_the_tagged_mark_alone() {
        assert_eq!(marks(&item(0, false), TagState::Tagged), vec![Mark::Tagged]);
    }

    #[test]
    fn rejected_frame_has_the_rejected_mark_alone() {
        assert_eq!(
            marks(&item(-1, false), TagState::Untagged),
            vec![Mark::Rejected]
        );
    }

    #[test]
    fn ingested_frame_has_the_ingested_mark_alone() {
        assert_eq!(
            marks(&item(0, true), TagState::Untagged),
            vec![Mark::Ingested]
        );
    }

    #[test]
    fn tagged_and_rejected_shows_both_rejected_first() {
        assert_eq!(
            marks(&item(-1, false), TagState::Tagged),
            vec![Mark::Rejected, Mark::Tagged]
        );
    }

    /// Ingest untags in practice, but the states are independent and the
    /// function must report both rather than assume the pairing is impossible.
    #[test]
    fn tagged_and_ingested_shows_both() {
        assert_eq!(
            marks(&item(0, true), TagState::Tagged),
            vec![Mark::Tagged, Mark::Ingested]
        );
    }

    #[test]
    fn partially_tagged_frame_takes_the_tagged_slot() {
        assert_eq!(
            marks(&item(0, false), TagState::Partial),
            vec![Mark::PartiallyTagged]
        );
        assert_eq!(
            marks(&item(-1, true), TagState::Partial),
            vec![Mark::Rejected, Mark::PartiallyTagged, Mark::Ingested],
            "the partial mark sits where the tagged mark would"
        );
    }

    #[test]
    fn all_three_states_show_in_documented_order() {
        assert_eq!(
            marks(&item(-1, true), TagState::Tagged),
            vec![Mark::Rejected, Mark::Tagged, Mark::Ingested]
        );
    }

    /// The rows of the design's caption table, in both themes.
    #[test]
    fn rejection_outranks_tagging_and_a_partial_tag_only_outlines() {
        for (theme, t) in themes() {
            let plain = t.ink_on_table;
            let painted =
                |rating: i8, tag: TagState| paint(t, &marks(&item(rating, false), tag), plain);
            let unfilled = Paint {
                fill: None,
                ink: plain,
                check: t.amber_ink,
                outline: None,
            };
            let rejected = Paint {
                fill: Some(colors::REJECTED),
                ink: colors::ON_REJECTED,
                check: colors::ON_REJECTED,
                outline: None,
            };
            let tagged = Paint {
                fill: Some(colors::ACCENT),
                ink: colors::ON_ACCENT,
                check: colors::ON_ACCENT,
                outline: None,
            };
            let outlined = |paint: Paint, outline| Paint {
                outline: Some(outline),
                ..paint
            };
            let table = [
                (0, TagState::Untagged, unfilled),
                (0, TagState::Tagged, tagged),
                (0, TagState::Partial, outlined(unfilled, t.amber_ink)),
                (-1, TagState::Untagged, rejected),
                (-1, TagState::Tagged, rejected),
                (-1, TagState::Partial, outlined(rejected, colors::ACCENT)),
            ];
            for (rating, tag, expected) in table {
                assert_eq!(painted(rating, tag), expected, "{theme}: {rating} {tag:?}");
            }
        }
    }
}
