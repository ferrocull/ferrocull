//! Shared status-mark vocabulary: which marks apply to a frame, and how they
//! draw. The grid, preview, and compare views all render from here so the same
//! glyph, colour, and corner mean the same thing everywhere.

use ferrocull_core::media::Item;
use iced::{
    Color, Element, Fill,
    widget::{Stack, Text, container},
};

use crate::{
    icons,
    media_view::TagState,
    styles,
    theme::{Tokens, colors, spacing},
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

/// Badge row for a frame's status marks, anchored top-left of whatever it is
/// stacked over. `None` when no mark applies, so a clean frame draws no chrome
/// at all.
///
/// `size` is the glyph size; pill padding scales with it. The grid draws at
/// 10, the full-screen views at 12 — a mark sized for a 200px tile is lost on
/// a screen. `inset` is the gap to the corner, which each view sets to line
/// the row up with its own chrome.
#[must_use]
pub(crate) fn badge_row<Message: 'static>(
    item: &Item,
    tag: TagState,
    size: f32,
    inset: impl Into<iced::Padding>,
) -> Option<Element<'static, Message>> {
    let marks = marks(item, tag);
    if marks.is_empty() {
        return None;
    }

    let row = marks.into_iter().fold(
        iced::widget::Row::new().spacing(spacing::XS),
        |row, mark| row.push(pill(mark, size)),
    );

    Some(
        container(row)
            .width(Fill)
            .height(Fill)
            .align_x(iced::alignment::Horizontal::Left)
            .align_y(iced::alignment::Vertical::Top)
            .padding(inset)
            .into(),
    )
}

/// Glyph size for the full-screen views. A mark sized for a 200px grid tile
/// is lost on a whole screen — this reads at a glance from a normal viewing
/// distance without competing with the photograph.
const FULLSCREEN_SIZE: f32 = 18.0;

/// `content` with the frame's status marks stacked over it, for the
/// full-screen views. Overlaying here rather than inside the zoom/pan viewer
/// anchors the marks to the viewport, so they stay put under zoom and pan;
/// stacking over whatever `content` is means they draw over the loading
/// spinner too, and state is legible before the pixels arrive.
///
/// The tag state is the frame's own — a full-screen view judges the photo in
/// front of you, never a hidden group — so no partial mark can appear here.
#[must_use]
pub(crate) fn marked<Message: 'static>(
    content: Element<'static, Message>,
    item: &Item,
    is_tagged: bool,
    inset: impl Into<iced::Padding>,
) -> Element<'static, Message> {
    match badge_row(item, TagState::of_frame(is_tagged), FULLSCREEN_SIZE, inset) {
        Some(badges) => Stack::new()
            .width(Fill)
            .height(Fill)
            .push(content)
            .push(badges)
            .into(),
        None => content,
    }
}

/// One mark as a pill. Rejected is a filled red badge; tagged and ingested are
/// ink on the shared warm-black badge fill, differing only in hue.
fn pill<Message: 'static>(mark: Mark, size: f32) -> Element<'static, Message> {
    let pad_y = size * 0.2;
    match mark {
        // The same reject mark the "Hide" filter toggle carries.
        Mark::Rejected => container(icons::reject().size(size))
            .padding([pad_y, size * 0.6])
            .style(styles::rounded_badge(colors::BADGE_REJECTED))
            .into(),
        Mark::Tagged => container(icons::tag_check().size(size).color(colors::ACCENT))
            .padding([pad_y, size * 0.5])
            .style(styles::overlay_badge)
            .into(),
        // Same check, outlined instead of solid: the amber ring says "some of
        // this is tagged" without the solid badge's claim over the whole group.
        // The card also withholds the tagged wash, which is the cue that reads
        // first at thumbnail size.
        Mark::PartiallyTagged => container(icons::tag_check().size(size).color(colors::ACCENT))
            .padding([pad_y, size * 0.5])
            .style(styles::outlined_badge(colors::ACCENT))
            .into(),
        Mark::Ingested => container(icons::ingested().size(size).color(colors::BADGE_INGESTED))
            .padding([pad_y, size * 0.5])
            .style(styles::overlay_badge)
            .into(),
    }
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ferrocull_core::{
        FileCategory,
        media::{CaptureSettings, CaptureTime, Item},
    };
    use jiff::Timestamp;

    use super::{Mark, Paint, TagState, marks, paint};
    use crate::theme::{colors, themes};

    fn item(rating: i8, is_ingested: bool) -> Item {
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
