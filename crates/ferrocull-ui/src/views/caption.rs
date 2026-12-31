//! The line under each grid photograph: the frame's marks and its file name.
//!
//! The marks live here and not on the photograph, so nothing covers the picture
//! being judged. A narrow cell cannot hold them all, so [`fit`] decides what
//! shows before anything is laid out.

use ferrocull_core::{ColorLabel, media::Item};
use iced::{
    Color, Element, Fill,
    border::Radius,
    widget::{Row, Space, Text, container, row, text},
};
use jiff::Timestamp;

use super::{
    burst,
    rating::{StarEvent, star_rating_row, star_spacing},
    status::{self, Mark},
    thumbnails::CellState,
};
use crate::{
    fonts, icons, kit,
    media_view::{BlurState, BurstStatus},
    styles,
    theme::{radius, tokens},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    variant_size_differences,
    reason = "BurstToggle carries a Timestamp; boxing would add an alloc per UI event"
)]
pub(crate) enum Event {
    RatingToggled(i8),
    StarHover(Option<i8>),
    BurstToggle(Timestamp),
}

/// Space between the caption's edge and its content.
pub(super) const PADDING: f32 = 6.0;
const GAP: f32 = 6.0;
/// Text and glyph size of everything in a caption.
const TEXT: f32 = 11.0;
const BURST_HEIGHT: f32 = 18.0;
const SWATCH: f32 = 10.0;

/// Space between a glyph and the text it belongs to.
const GLYPH_GAP: f32 = 2.0;
/// Width of any one character. All caption text is IBM Plex Mono, whose every
/// character is 0.6 em wide, which is what lets [`fit`] know a text's width
/// without measuring it.
const CHARACTER: f32 = TEXT * 0.6;

/// Widths in tenths of a logical pixel, so sums and comparisons are exact.
/// Each comes from the size its part is drawn with.
mod width {
    use super::{kit, star_spacing};

    pub(super) const GAP: u32 = tenths(super::GAP);
    pub(super) const ICON: u32 = tenths(super::TEXT);
    pub(super) const GLYPH_GAP: u32 = tenths(super::GLYPH_GAP);
    pub(super) const CHARACTER: u32 = tenths(super::CHARACTER);
    /// The label comes on top.
    pub(super) const BURST: u32 = 2 * tenths(kit::CAPTION_BUTTON_PADDING) + ICON + GLYPH_GAP;
    pub(super) const PAIR: u32 = 3 * CHARACTER;
    pub(super) const LABEL: u32 = tenths(super::SWATCH);
    pub(super) const RATING: u32 = ICON + GLYPH_GAP + CHARACTER;
    pub(super) const STARS: u32 = 5 * ICON + 4 * tenths(star_spacing(super::TEXT));

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the sizes above are small and positive"
    )]
    const fn tenths(px: f32) -> u32 {
        (px * 10.0).round() as u32
    }

    pub(super) fn text(content: &str) -> u32 {
        CHARACTER.saturating_mul(u32::try_from(content.chars().count()).unwrap_or(u32::MAX))
    }
}

#[derive(Clone, Copy)]
struct Content<'a> {
    marks: &'a [Mark],
    blur: BlurState,
    burst: Option<BurstStatus>,
    rating: i8,
    label: Option<ColorLabel>,
    is_pair: bool,
    file_name: &'a str,
    is_hovered: bool,
}

/// One element of a caption. Declared in the order they lie from left to right,
/// which is the order they sort in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Mark(Mark),
    /// With the number of blurred photos where they are only some of a burst.
    Blurred(Option<usize>),
    FileName(String),
    Burst {
        key: Timestamp,
        label: String,
    },
    Pair,
    Label(ColorLabel),
    Rating(i8),
    /// Five stars to press, in the rating's place.
    Stars,
}

/// What is left of a caption's width while [`fit`] hands it out.
struct Room {
    left: u32,
    is_empty: bool,
}

impl Room {
    /// Takes `width`, and the gap before it, if both still fit.
    fn admit(&mut self, width: u32) -> bool {
        let gap = if self.is_empty { 0 } else { width::GAP };
        let cost = width.saturating_add(gap);
        let fits = cost <= self.left;
        if fits {
            self.left -= cost;
            self.is_empty = false;
        }
        fits
    }

    /// How many characters of text still fit.
    #[expect(
        clippy::integer_division,
        reason = "a character that fits only in part does not fit"
    )]
    fn characters(&self) -> u32 {
        let gap = if self.is_empty { 0 } else { width::GAP };
        self.left.saturating_sub(gap) / width::CHARACTER
    }
}

/// Picks what a caption `inner` tenths of a pixel wide shows.
///
/// Parts are offered the room one after the other, the ones a cull depends on
/// first, and one that does not fit is skipped whole. On hover the stars go
/// first and take the rating's place; where they do not fit, the caption stays
/// as it is at rest.
fn fit(content: Content<'_>, inner: u32) -> Vec<Part> {
    let mut room = Room {
        left: inner,
        is_empty: true,
    };
    let has_stars = content.is_hovered && room.admit(width::STARS);

    let state = |&mark: &Mark| (Part::Mark(mark), width::ICON);
    let is_ingested = |mark: &&Mark| **mark == Mark::Ingested;
    let culling = content.marks.iter().filter(|mark| !is_ingested(mark));
    let ingested = content.marks.iter().find(is_ingested).map(state);
    let blurred = match content.blur {
        BlurState::Clear => None,
        BlurState::All => Some((Part::Blurred(None), width::ICON)),
        BlurState::Partial(count) => {
            let width = width::ICON + width::GLYPH_GAP + width::text(&count.to_string());
            Some((Part::Blurred(Some(count)), width))
        }
    };
    let burst = content.burst.map(|status| {
        let label = burst::cell_label(status);
        let width = width::BURST + width::text(&label);
        let key = status.key();
        (Part::Burst { key, label }, width)
    });
    let rating =
        (!has_stars && content.rating > 0).then_some((Part::Rating(content.rating), width::RATING));
    let label = content
        .label
        .map(|label| (Part::Label(label), width::LABEL));
    // The way into a burst outranks a state while the pointer is there to use
    // it.
    let (third, fourth) = if has_stars {
        (burst, ingested)
    } else {
        (ingested, burst)
    };

    let mut shown: Vec<Part> = has_stars.then_some(Part::Stars).into_iter().collect();
    for (part, width) in culling
        .map(state)
        .chain(blurred)
        .chain(third)
        .chain(fourth)
        .chain(rating)
        .chain(label)
    {
        if room.admit(width) {
            shown.push(part);
        }
    }
    if let Some(name) = shorten(content.file_name, room.characters()) {
        room.admit(width::text(&name));
        shown.push(Part::FileName(name));
    }
    if content.is_pair && room.admit(width::PAIR) {
        shown.push(Part::Pair);
    }

    shown.sort_unstable();
    shown
}

/// `file_name` in at most `most` characters: whole, else without its extension,
/// else its last characters behind an ellipsis, down to four. The end is what
/// tells two frames of one card apart.
pub(super) fn shorten(file_name: &str, most: u32) -> Option<String> {
    const SHORTEST_TAIL: usize = 4;

    let most = usize::try_from(most).unwrap_or(usize::MAX);
    if file_name.chars().count() <= most {
        return Some(file_name.to_owned());
    }
    let stem = match file_name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file_name,
    };
    let length = stem.chars().count();
    if length <= most {
        return Some(stem.to_owned());
    }
    let kept = most.checked_sub(1).filter(|&kept| kept >= SHORTEST_TAIL)?;
    let tail: String = stem.chars().skip(length - kept).collect();
    Some(format!("\u{2026}{tail}"))
}

/// The caption of `item` in `caption_width`.
pub(super) fn caption(
    item: &Item,
    state: CellState,
    burst: Option<BurstStatus>,
    is_pair: bool,
    hovered_star: Option<i8>,
    caption_width: f32,
) -> Element<'static, Event> {
    let CellState {
        tag,
        blur,
        is_hovered,
        ..
    } = state;
    let file_name = item
        .path
        .file_name()
        .expect("item path has no filename")
        .to_string_lossy();
    let marks = status::marks(item, tag);
    let parts = fit(
        Content {
            marks: &marks,
            blur,
            burst,
            rating: item.rating,
            label: item.color_label,
            is_pair,
            file_name: &file_name,
            is_hovered,
        },
        inner_width(caption_width),
    );

    let paint = status::paint(tokens(), &marks, tokens().ink_on_table);
    let ink = paint.ink;

    let mut left = line();
    let mut right = line();
    for part in parts {
        match part {
            Part::Mark(mark) => left = left.push(status::icon(mark, paint).size(TEXT)),
            Part::Blurred(count) => left = left.push(blurred_mark(count, ink)),
            Part::FileName(name) => left = left.push(file_name_text(name, ink)),
            Part::Burst { key, label } => {
                right = right.push(burst_control(label, ink, Event::BurstToggle(key)));
            }
            Part::Pair => right = right.push(mono("R+J").color(ink)),
            Part::Label(label) => right = right.push(label_square(label, ink)),
            Part::Rating(rating) => right = right.push(rating_mark(rating, ink)),
            Part::Stars => right = right.push(stars(item.rating, hovered_star, ink)),
        }
    }

    // `fit` counted a gap wherever two elements meet, the left group and the
    // right one included, so the space between them is never less than one.
    container(row![left, Space::new().width(Fill), right].align_y(iced::Alignment::Center))
        .padding([0.0, PADDING])
        .width(Fill)
        .center_y(Fill)
        .clip(true)
        .style(move |_| styles::state_fill(paint, Radius::default().bottom(radius::MOUNT)))
        .into()
}

/// The room for content in a caption `caption_width` wide, in tenths of a pixel.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a caption is a few hundred pixels wide, and the width is floored at zero"
)]
fn inner_width(caption_width: f32) -> u32 {
    ((caption_width - 2.0 * PADDING).max(0.0) * 10.0) as u32
}

fn line() -> Row<'static, Event> {
    Row::new().spacing(GAP).align_y(iced::Alignment::Center)
}

fn mono<'a>(content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(TEXT)
        .font(fonts::MONO)
        .wrapping(text::Wrapping::None)
}

/// The file name in exactly the width [`fit`] gave it. A character Plex Mono
/// lacks comes from another font and may be wider, so the text is clipped there
/// rather than let into the marks beside it.
#[expect(
    clippy::cast_precision_loss,
    reason = "a file name is far shorter than f32's 2^23 exact-integer range"
)]
fn file_name_text(name: String, ink: Color) -> Element<'static, Event> {
    let width = name.chars().count() as f32 * CHARACTER;
    container(mono(name).color(ink))
        .width(width)
        .clip(true)
        .into()
}

fn burst_control(label: String, ink: Color, on_press: Event) -> Element<'static, Event> {
    let content = row![icons::burst().size(TEXT), mono(label)]
        .spacing(GLYPH_GAP)
        .align_y(iced::Alignment::Center);
    kit::caption_button(content, ink)
        .height(BURST_HEIGHT)
        .on_press(on_press)
        .into()
}

fn blurred_mark(count: Option<usize>, ink: Color) -> Element<'static, Event> {
    let Some(count) = count else {
        return icons::blurred().size(TEXT).color(ink).into();
    };
    counted(icons::blurred(), count.to_string(), ink)
}

fn rating_mark(rating: i8, ink: Color) -> Element<'static, Event> {
    counted(icons::star_filled(), rating.to_string(), ink)
}

fn counted(glyph: Text<'static>, count: String, ink: Color) -> Element<'static, Event> {
    row![glyph.size(TEXT).color(ink), mono(count).color(ink)]
        .spacing(GLYPH_GAP)
        .align_y(iced::Alignment::Center)
        .into()
}

fn stars(rating: i8, hovered_star: Option<i8>, ink: Color) -> Element<'static, Event> {
    star_rating_row(rating, hovered_star, TEXT, ink, ink).map(|event| match event {
        StarEvent::Toggled(star) => Event::RatingToggled(star),
        StarEvent::Hover(star) => Event::StarHover(star),
    })
}

/// The label's hue in a ring of the caption's ink, because some hues alone do
/// not stand out from the light table or from an amber caption.
fn label_square(label: ColorLabel, ink: Color) -> Element<'static, Event> {
    container(Space::new().width(SWATCH).height(SWATCH))
        .style(move |_| styles::label_mark(label, ink))
        .into()
}

#[cfg(test)]
mod tests {
    use ferrocull_core::{ColorLabel, media::Item};
    use iced::{Point, Rectangle, Size, advanced::layout::Node};
    use jiff::Timestamp;

    use super::{
        BlurState, BurstStatus, CellState, Content, Event, GAP, Mark, PADDING,
        Part::{self, Label, Pair, Rating, Stars},
        caption, fit,
    };
    use crate::{headless, media_view::TagState, theme::tokens, views::status::tests::item};

    const REJECTED: Part = Part::Mark(Mark::Rejected);
    const TAGGED: Part = Part::Mark(Mark::Tagged);
    const INGESTED: Part = Part::Mark(Mark::Ingested);

    const BURST: BurstStatus = BurstStatus::Collapsed {
        key: Timestamp::UNIX_EPOCH,
        count: 12,
    };
    const YELLOW: Part = Label(ColorLabel::Yellow);

    fn burst() -> Part {
        Part::Burst {
            key: Timestamp::UNIX_EPOCH,
            label: "12".to_owned(),
        }
    }

    fn name(form: &str) -> Part {
        Part::FileName(form.to_owned())
    }

    const CLEAN: Content<'static> = Content {
        marks: &[],
        blur: BlurState::Clear,
        burst: None,
        rating: 0,
        label: None,
        is_pair: false,
        file_name: "DSC_0123.NEF",
        is_hovered: false,
    };
    /// Every mark a rejected frame can carry. Rejection is a rating value, so
    /// no frame shows it beside a star rating.
    const EVERY_REJECTED: Content<'static> = Content {
        marks: &[Mark::Rejected, Mark::Tagged, Mark::Ingested],
        burst: Some(BURST),
        rating: -1,
        label: Some(ColorLabel::Yellow),
        is_pair: true,
        ..CLEAN
    };
    const EVERY_RATED: Content<'static> = Content {
        marks: &[Mark::Tagged, Mark::Ingested],
        rating: 5,
        ..EVERY_REJECTED
    };

    fn hovered(content: Content<'static>) -> Content<'static> {
        Content {
            is_hovered: true,
            ..content
        }
    }

    #[test]
    fn a_full_caption_drops_the_pair_mark_first() {
        assert_eq!(
            fit(EVERY_REJECTED, 1800),
            [
                REJECTED,
                TAGGED,
                INGESTED,
                name("DSC_0123"),
                burst(),
                YELLOW
            ]
        );
        assert_eq!(
            fit(EVERY_RATED, 1800),
            [
                TAGGED,
                INGESTED,
                name("DSC_0123"),
                burst(),
                YELLOW,
                Rating(5)
            ]
        );
    }

    #[test]
    fn a_wide_caption_shows_everything() {
        assert_eq!(
            fit(EVERY_RATED, 4280),
            [
                TAGGED,
                INGESTED,
                name("DSC_0123.NEF"),
                burst(),
                Pair,
                YELLOW,
                Rating(5)
            ]
        );
    }

    #[test]
    fn blur_gives_way_to_the_cull_and_goes_before_the_rest() {
        let blurred = |content| Content {
            blur: BlurState::All,
            ..content
        };
        let mark = Part::Blurred(None);
        // Room for the marks and three glyphs, but not for the count of a burst.
        assert_eq!(
            fit(blurred(EVERY_RATED), 550),
            [TAGGED, INGESTED, mark.clone()]
        );
        assert_eq!(fit(blurred(EVERY_REJECTED), 300), [REJECTED, TAGGED]);

        let some = Content {
            blur: BlurState::Partial(3),
            burst: Some(BURST),
            ..CLEAN
        };
        assert_eq!(fit(some, 200), [Part::Blurred(Some(3))]);
        assert_eq!(fit(blurred(CLEAN), 110), [mark]);
    }

    #[test]
    fn hovering_puts_the_stars_in_the_ratings_place() {
        assert_eq!(
            fit(hovered(EVERY_RATED), 1800),
            [TAGGED, INGESTED, burst(), Pair, YELLOW, Stars]
        );
        let rated = Content { rating: 3, ..CLEAN };
        assert_eq!(fit(rated, 1210), [name("DSC_0123.NEF"), Rating(3)]);
        assert_eq!(fit(hovered(rated), 1210), [name("\u{2026}C_0123"), Stars]);
    }

    #[test]
    fn a_caption_too_narrow_for_stars_stays_as_it_is_at_rest() {
        let content = Content {
            marks: &[Mark::Tagged],
            burst: Some(BURST),
            rating: 3,
            ..CLEAN
        };
        assert_eq!(fit(content, 530), [TAGGED, burst()]);
        assert_eq!(fit(hovered(content), 530), [TAGGED, burst()]);
    }

    #[test]
    fn a_caption_with_no_room_is_empty() {
        for inner in [0, 100] {
            let tagged = Content {
                marks: &[Mark::Tagged],
                ..CLEAN
            };
            assert_eq!(fit(tagged, inner), [], "{inner}");
        }
    }

    #[test]
    fn a_file_name_shortens_from_the_front_and_never_mid_character() {
        let shown =
            |file_name: &'static str, inner: u32| fit(Content { file_name, ..CLEAN }, inner);
        assert_eq!(shown("a.jpg", 200), [name("a")]);
        assert_eq!(shown("abc.jpg", 150), []);
        // Eight characters at 6.6 px each, to the tenth.
        assert_eq!(shown("DSC_0123.NEF", 528), [name("DSC_0123")]);
        assert_eq!(shown("DSC_0123.NEF", 527), [name("\u{2026}C_0123")]);
        assert_eq!(shown("DSC_0123.NEF", 330), [name("\u{2026}0123")]);
        assert_eq!(shown("DSC_0123.NEF", 329), []);
        assert_eq!(shown(".hidden", 462), [name(".hidden")]);
        assert_eq!(shown("été_00012.NEF", 400), [name("\u{2026}00012")]);
    }

    fn frame(rating: i8) -> Item {
        Item {
            color_label: Some(ColorLabel::Yellow),
            ..item(rating, true)
        }
    }

    /// Bounds of every part of a laid-out caption, from its left edge.
    fn part_bounds(caption: &Node) -> Vec<Rectangle> {
        let line = &caption.children()[0];
        let offset = line.bounds().position() - Point::ORIGIN;
        let groups = [&line.children()[0], &line.children()[2]];
        groups
            .into_iter()
            .flat_map(|group| {
                let offset = offset + (group.bounds().position() - Point::ORIGIN);
                group
                    .children()
                    .iter()
                    .map(move |part| part.bounds() + offset)
            })
            .collect()
    }

    /// Every mark at once, laid out with the app's own fonts at the widths
    /// [`fit`] assumed: the parts keep their gap and none passes the edge.
    #[test]
    fn the_laid_out_parts_stay_apart_and_inside() {
        let renderer = headless::renderer();
        let states = [(-1, false), (-1, true), (5, false), (5, true)];
        for (rating, is_hovered) in states {
            for inner in [53.0_f32, 121.0, 180.0, 428.0] {
                let size = Size::new(inner + 2.0 * PADDING, 22.0);
                let element = caption(
                    &frame(rating),
                    CellState {
                        tag: TagState::Tagged,
                        blur: BlurState::Partial(8),
                        is_hovered,
                        is_focused: false,
                    },
                    Some(BURST),
                    true,
                    None,
                    size.width,
                );
                let parts = part_bounds(&headless::lay_out(&renderer, element, size));
                let case = format!("rating {rating}, hovered {is_hovered}, {inner}: {parts:?}");
                assert!(parts.len() >= 2, "{case}");
                for pair in parts.windows(2) {
                    let space = pair[1].x - (pair[0].x + pair[0].width);
                    assert!(space >= GAP - 0.1, "{case}");
                }
                assert!(
                    parts
                        .iter()
                        .all(|part| part.x + part.width <= PADDING + inner + 0.1),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn pressing_the_burst_control_only_toggles_the_burst() {
        let renderer = headless::renderer();
        let size = Size::new(192.0, 22.0);
        let element = || {
            caption(
                &frame(0),
                CellState {
                    tag: TagState::Partial,
                    blur: BlurState::Clear,
                    is_hovered: true,
                    is_focused: false,
                },
                Some(BURST),
                false,
                None,
                size.width,
            )
        };
        let node = headless::lay_out(&renderer, element(), size);
        let burst_control = part_bounds(&node)[2];
        let card = || iced::widget::mouse_area(element().map(Some)).on_press(None);
        let events = headless::press(&renderer, card(), size, burst_control.center());
        assert_eq!(events, [Some(Event::BurstToggle(Timestamp::UNIX_EPOCH))]);

        let name = Point::new(12.0, 11.0);
        assert_eq!(headless::press(&renderer, card(), size, name), [None]);
    }

    #[test]
    fn pressing_a_star_only_rates_the_frame() {
        let renderer = headless::renderer();
        let size = Size::new(192.0, 22.0);
        let element = || {
            caption(
                &frame(0),
                CellState {
                    tag: TagState::Tagged,
                    blur: BlurState::Clear,
                    is_hovered: true,
                    is_focused: false,
                },
                None,
                false,
                None,
                size.width,
            )
        };
        let node = headless::lay_out(&renderer, element(), size);
        let stars = *part_bounds(&node).last().expect("an empty caption");
        let card = iced::widget::mouse_area(element().map(Some)).on_press(None);
        let mut events = headless::press(&renderer, card, size, stars.center());
        events.retain(|event| !matches!(event, Some(Event::StarHover(_))));
        assert_eq!(events, [Some(Event::RatingToggled(3))]);
    }

    /// The fill is how a card says tagged or rejected, so it is read off the
    /// drawn caption: at its left edge, where a partial tag shows its outline.
    #[test]
    fn the_drawn_caption_takes_the_paint_of_its_marks() {
        let mut renderer = headless::renderer();
        let size = Size::new(192.0, 22.0);
        let t = tokens();
        let table = [
            (0, TagState::Untagged, t.mount, t.mount),
            (0, TagState::Tagged, t.tagged, t.tagged),
            (0, TagState::Partial, t.amber_ink, t.mount),
            (-1, TagState::Untagged, t.mount, t.mount),
            (-1, TagState::Tagged, t.tagged, t.tagged),
        ];
        for (rating, tag, edge, inside) in table {
            let element = caption(
                &frame(rating),
                CellState {
                    tag,
                    blur: BlurState::Clear,
                    is_hovered: false,
                    is_focused: false,
                },
                None,
                false,
                None,
                size.width,
            );
            let pixels = headless::pixels(&mut renderer, element, size, t.mount);
            let case = format!("rating {rating}, {tag:?}");
            assert_eq!(pixels(0, 11), edge.into_rgba8(), "edge, {case}");
            assert_eq!(pixels(3, 11), inside.into_rgba8(), "inside, {case}");
        }
    }
}
