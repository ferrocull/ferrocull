use ferrocull_core::ColorLabel;
use iced::{
    Alignment, Color, Element,
    widget::{mouse_area, row, tooltip},
};

use crate::{
    icons, kit,
    media_view::TagState,
    styles::Mark,
    theme::{Surface, spacing, tokens},
};

/// Events emitted by star rating interactions.
#[derive(Debug, Clone)]
pub(crate) enum StarEvent {
    Toggled(i8),
    Hover(Option<i8>),
}

/// Space between two stars of a [`star_rating_row`].
pub(crate) const fn star_spacing(font_size: f32) -> f32 {
    if font_size > 14.0 { 4.0 } else { 2.0 }
}

/// Five stars to press, filled up to the rating or up to the star under the
/// pointer. Both inks come from the caller, who knows what lies behind them.
pub(crate) fn star_rating_row(
    current_rating: i8,
    hovered_star: Option<i8>,
    font_size: f32,
    filled_color: Color,
    empty_color: Color,
) -> Element<'static, StarEvent> {
    let display_rating = hovered_star.unwrap_or(current_rating);
    let filled_color = if hovered_star.is_some() {
        filled_color.scale_alpha(0.6)
    } else {
        filled_color
    };

    let stars = row((1..=5i8).map(|i| {
        let (symbol, color) = if i <= display_rating {
            (icons::star_filled(), filled_color)
        } else {
            (icons::star_outline(), empty_color)
        };

        let star_text = symbol.size(font_size).color(color);
        mouse_area(star_text)
            .on_press(StarEvent::Toggled(i))
            .on_enter(StarEvent::Hover(Some(i)))
            .into()
    }))
    .spacing(star_spacing(font_size));

    mouse_area(stars).on_exit(StarEvent::Hover(None)).into()
}

/// Events emitted by item editing controls (rating, color label, reject).
#[derive(Debug, Clone, Copy)]
pub(crate) enum ItemEvent {
    RatingToggled(i8),
    ColorLabelToggled(ColorLabel),
    TagToggled,
    RejectToggled,
    StarHover(Option<i8>),
}

/// The marks of the frame a full-screen view shows, to set by pointer: tag,
/// stars, color label and reject. Each toggle keeps its width in both states, so
/// nothing beside it moves.
pub(crate) fn item_controls(
    rating: i8,
    color_label: Option<ColorLabel>,
    tag: TagState,
    hovered_star: Option<i8>,
    group_rejected: bool,
    surface: Surface,
) -> Element<'static, ItemEvent> {
    let t = tokens();
    let stars =
        star_rating_row(rating, hovered_star, 18.0, t.ink, t.ink_secondary).map(|e| match e {
            StarEvent::Toggled(r) => ItemEvent::RatingToggled(r),
            StarEvent::Hover(s) => ItemEvent::StarHover(s),
        });
    let labels = row(ColorLabel::ALL.map(|label| {
        kit::swatch(Some(label), color_label == Some(label))
            .on_press(ItemEvent::ColorLabelToggled(label))
            .into()
    }));
    let tag_hint = match tag {
        TagState::Untagged => "Tag (T)",
        TagState::Partial => "Tag all (T)",
        TagState::Tagged => "Untag (T)",
    };
    let tag = kit::tip(
        kit::mark(icons::tag_check(), "Tag", Mark::Tag(tag), surface)
            .on_press(ItemEvent::TagToggled),
        tag_hint,
        tooltip::Position::Top,
    );
    let reject = kit::tip(
        kit::mark(
            icons::reject(),
            "Reject",
            Mark::Reject(group_rejected),
            surface,
        )
        .on_press(ItemEvent::RejectToggled),
        if group_rejected {
            "Un-reject (X)"
        } else {
            "Reject (X)"
        },
        tooltip::Position::Top,
    );

    row![tag, stars, labels, reject]
        .spacing(spacing::LG)
        .align_y(Alignment::Center)
        .into()
}
