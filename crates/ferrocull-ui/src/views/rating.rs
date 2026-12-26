use ferrocull_core::ColorLabel;
use iced::{
    Alignment, Color, Element, Fill,
    widget::{Space, button, container, mouse_area, row, text},
};

use crate::{
    styles,
    theme::{COLOR_LABELS, colors, spacing},
};

/// Events emitted by star rating interactions.
#[derive(Debug, Clone)]
pub(crate) enum StarEvent {
    Toggled(i8),
    Hover(Option<i8>),
}

pub(crate) fn color_label_row(
    current_label: Option<ColorLabel>,
    swatch_size: f32,
) -> Element<'static, ColorLabel> {
    let swatch_spacing = if swatch_size > 14.0 { 4.0 } else { 2.0 };

    let swatches = row(ColorLabel::ALL.iter().map(|&label| {
        let color = COLOR_LABELS[u8::from(label) as usize];
        let is_selected = current_label == Some(label);

        let radius = (swatch_size / 4.0).into();
        let border = if is_selected {
            iced::Border {
                radius,
                width: 2.0,
                color: Color::WHITE,
            }
        } else {
            iced::Border {
                radius,
                ..Default::default()
            }
        };

        let swatch = container("")
            .width(swatch_size)
            .height(swatch_size)
            .style(move |_theme| container::Style {
                background: Some(color.into()),
                border,
                ..Default::default()
            });

        mouse_area(swatch).on_press(label).into()
    }))
    .spacing(swatch_spacing);

    container(swatches).center_x(Fill).into()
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

    let star_spacing = if font_size > 14.0 { 4.0 } else { 2.0 };

    let stars = row((1..=5i8).map(|i| {
        let (symbol, color) = if i <= display_rating {
            (crate::icons::star_filled(), filled_color)
        } else {
            (crate::icons::star_outline(), empty_color)
        };

        let star_text = symbol.size(font_size).color(color);
        mouse_area(star_text)
            .on_press(StarEvent::Toggled(i))
            .on_enter(StarEvent::Hover(Some(i)))
            .into()
    }))
    .spacing(star_spacing);

    mouse_area(stars).on_exit(StarEvent::Hover(None)).into()
}

/// Events emitted by item editing controls (rating, color label, reject).
#[derive(Debug, Clone, Copy)]
pub(crate) enum ItemEvent {
    RatingToggled(i8),
    ColorLabelToggled(ColorLabel),
    RejectToggled,
    StarHover(Option<i8>),
}

/// Reusable item editing controls: star rating, color label swatches, reject button.
/// Returns a row element. The parent adds the item's path via `.map()`.
pub(crate) fn item_controls(
    rating: i8,
    color_label: Option<ColorLabel>,
    hovered_star: Option<i8>,
    group_rejected: bool,
) -> Element<'static, ItemEvent> {
    let palette = crate::theme::palette();

    let rating_widget = star_rating_row(
        rating,
        hovered_star,
        18.0,
        colors::RATING_STAR,
        palette.background.weak.text,
    )
    .map(|e| match e {
        StarEvent::Toggled(r) => ItemEvent::RatingToggled(r),
        StarEvent::Hover(s) => ItemEvent::StarHover(s),
    });

    let color_widget = color_label_row(color_label, 14.0).map(ItemEvent::ColorLabelToggled);

    let reject_style: fn(&iced::Theme, button::Status) -> button::Style = if group_rejected {
        styles::danger_button
    } else {
        styles::secondary_button
    };
    // No explicit ink: each style supplies its own readable text_color (white on
    // the danger fill when the whole group is rejected, base text on the
    // secondary fill otherwise).
    let reject_btn = button(
        text(if group_rejected {
            "Unmark"
        } else {
            "Reject (X)"
        })
        .size(11),
    )
    .padding([6, 12])
    .style(reject_style)
    .on_press(ItemEvent::RejectToggled);

    row![
        container(rating_widget).center_x(Fill),
        Space::new().width(spacing::XS),
        color_widget,
        Space::new().width(spacing::MD),
        reject_btn,
    ]
    .align_y(Alignment::Center)
    .into()
}
