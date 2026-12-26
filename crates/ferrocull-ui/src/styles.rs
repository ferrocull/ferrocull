//! Reusable, theme-aware widget styles.
//!
//! **Darkroom Editorial** aesthetic: refined shadows, warm tones, subtle depth.

use ferrocull_core::ColorLabel;
use iced::{
    Background, Border, Color, Shadow, Theme, Vector,
    border::Radius,
    overlay::menu,
    widget::{button, container, pick_list, progress_bar, scrollable, slider, text, text_input},
};

use crate::theme::{COLOR_LABELS, Tokens, colors, radius};

/// Opacity of a disabled control's fill and ink.
const DISABLED: f32 = 0.5;

fn rounded(radius: impl Into<Radius>) -> Border {
    Border {
        radius: radius.into(),
        ..Border::default()
    }
}

/// A surface with one fill and nothing else.
fn surface(fill: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(fill.into()),
        border: rounded(radius),
        ..container::Style::default()
    }
}

/// The shadow under what floats over the window for a moment.
fn floating_shadow() -> Shadow {
    Shadow {
        color: Color::BLACK.scale_alpha(0.4),
        offset: Vector::new(0.0, 6.0),
        blur_radius: 20.0,
    }
}

pub(crate) fn ink(color: Color) -> text::Style {
    text::Style { color: Some(color) }
}

/// A panel or bar on the table: told apart by its tone and the gap around it,
/// so it needs no border.
pub(crate) fn sheet(t: &Tokens) -> container::Style {
    surface(t.sheet, radius::SHEET).color(t.ink)
}

/// A dialog card over the scrim.
pub(crate) fn card(t: &Tokens) -> container::Style {
    container::Style {
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.45),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 32.0,
        },
        ..surface(t.floating, radius::SHEET).color(t.ink)
    }
}

/// A recessed area: the track of a choice group, an inset preview.
pub(crate) fn well(t: &Tokens) -> container::Style {
    surface(t.well, radius::CONTROL).color(t.ink)
}

pub(crate) fn tooltip(t: &Tokens) -> container::Style {
    container::Style {
        shadow: floating_shadow(),
        ..surface(t.floating, radius::CONTROL).color(t.ink)
    }
}

fn filled(fill: Color, ink: Color, radius: f32) -> button::Style {
    button::Style {
        background: Some(fill.into()),
        text_color: ink,
        border: rounded(radius),
        ..button::Style::default()
    }
}

fn bare(ink: Color, radius: f32) -> button::Style {
    button::Style {
        background: None,
        ..filled(Color::TRANSPARENT, ink, radius)
    }
}

/// A disabled button that has a fill at rest.
fn disabled(t: &Tokens) -> button::Style {
    filled(
        t.control.scale_alpha(DISABLED),
        t.ink_secondary.scale_alpha(DISABLED),
        radius::CONTROL,
    )
}

pub(crate) fn standard(t: &Tokens, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => filled(t.control, t.ink, radius::CONTROL),
        button::Status::Hovered => filled(t.hover, t.ink, radius::CONTROL),
        button::Status::Pressed => filled(t.pressed, t.ink, radius::CONTROL),
        button::Status::Disabled => disabled(t),
    }
}

pub(crate) fn primary(t: &Tokens, status: button::Status) -> button::Style {
    let fill = match status {
        button::Status::Active => colors::ACCENT,
        button::Status::Hovered => colors::ACCENT_HOVER,
        button::Status::Pressed => colors::ACCENT_PRESSED,
        button::Status::Disabled => return disabled(t),
    };
    filled(fill, colors::ON_ACCENT, radius::CONTROL)
}

pub(crate) fn danger(t: &Tokens, status: button::Status) -> button::Style {
    let fill = match status {
        button::Status::Active => colors::DANGER_REST,
        button::Status::Hovered => colors::DANGER_HOVER,
        button::Status::Pressed => colors::DANGER_PRESSED,
        button::Status::Disabled => return disabled(t),
    };
    filled(fill, Color::WHITE, radius::CONTROL)
}

/// The fill and ink every control without a fill at rest shares. `selected`
/// is the fill it holds while selected.
fn unfilled(
    t: &Tokens,
    selected: Option<(Color, Color)>,
    status: button::Status,
    radius: f32,
) -> button::Style {
    match (status, selected) {
        (button::Status::Disabled, _) => bare(t.ink_secondary.scale_alpha(DISABLED), radius),
        (button::Status::Pressed, None) => filled(t.pressed, t.ink, radius),
        (button::Status::Pressed, Some(_)) => filled(t.control, t.ink, radius),
        (button::Status::Hovered, None) => filled(t.hover, t.ink, radius),
        (button::Status::Hovered, Some((_, hovered))) => filled(hovered, t.ink, radius),
        (button::Status::Active, None) => bare(t.ink_secondary, radius),
        (button::Status::Active, Some((rest, _))) => filled(rest, t.ink, radius),
    }
}

/// Icon buttons and buttons that support another action.
pub(crate) fn quiet(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    let selected = selected.then(|| (t.selected, t.selected_hover()));
    unfilled(t, selected, status, radius::CONTROL)
}

/// One choice in its recessed track. The selected one is raised: in the light
/// theme, where white on the well is a faint step, a small shadow lifts it.
pub(crate) fn choice(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    let raised = selected && t.selected == Color::WHITE && status != button::Status::Pressed;
    let selected = selected.then(|| (t.selected, t.selected_hover()));
    let shadow = if raised {
        Shadow {
            color: t.ink.scale_alpha(0.25),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 2.0,
        }
    } else {
        Shadow::default()
    };
    button::Style {
        shadow,
        ..unfilled(t, selected, status, radius::INNER)
    }
}

/// The button around an on/off control. Its check box carries the state, so
/// being on only brings the label to full ink.
pub(crate) fn on_off(t: &Tokens, is_on: bool, status: button::Status) -> button::Style {
    let mut style = unfilled(t, None, status, radius::CONTROL);
    if is_on && status == button::Status::Active {
        style.text_color = t.ink;
    }
    style
}

pub(crate) fn check_box(t: &Tokens, is_on: bool, enabled: bool) -> container::Style {
    let alpha = if enabled { 1.0 } else { DISABLED };
    let (fill, line) = if is_on {
        (t.ink, t.ink)
    } else {
        (t.field, t.line)
    };
    let mut style = surface(fill.scale_alpha(alpha), radius::MARK);
    style.border.width = 1.0;
    style.border.color = line.scale_alpha(alpha);
    style
}

pub(crate) fn list_row(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    // On a light sheet the selected row holds the hover step, so its own
    // hover goes one step further.
    let hovered = if t.selected_row == t.selected {
        t.selected_hover()
    } else {
        t.pressed
    };
    let selected = selected.then_some((t.selected_row, hovered));
    let mut style = unfilled(t, selected, status, radius::INNER);
    if status == button::Status::Active {
        style.text_color = t.ink;
    }
    style
}

pub(crate) fn remove(t: &Tokens, status: button::Status) -> button::Style {
    let mut style = unfilled(t, None, status, radius::CONTROL);
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.text_color = t.error;
    }
    style
}

/// A color label to pick. The ring around the chosen one takes the ink, which
/// stands clear of all seven hues.
pub(crate) fn swatch(t: &Tokens, label: Option<ColorLabel>, selected: bool) -> container::Style {
    let fill = label.map_or(t.field, |label| COLOR_LABELS[u8::from(label) as usize]);
    let mut style = surface(fill, radius::MARK);
    (style.border.width, style.border.color) = match (selected, label) {
        (true, _) => (2.0, t.ink),
        (false, None) => (1.0, t.ink_secondary),
        (false, Some(_)) => (0.0, Color::TRANSPARENT),
    };
    style
}

pub(crate) fn drop_down(t: &Tokens, status: pick_list::Status) -> pick_list::Style {
    let (fill, line) = match status {
        pick_list::Status::Active => (t.field, t.line),
        pick_list::Status::Hovered => (t.hover, t.ink_secondary),
        pick_list::Status::Opened { .. } => (t.pressed, t.ink),
    };
    pick_list::Style {
        text_color: t.ink,
        placeholder_color: t.ink_secondary,
        handle_color: t.ink_secondary,
        background: fill.into(),
        border: Border {
            color: line,
            width: 1.0,
            radius: radius::CONTROL.into(),
        },
    }
}

/// The open menu of a drop-down.
pub(crate) fn menu(t: &Tokens) -> menu::Style {
    menu::Style {
        background: t.floating.into(),
        border: rounded(radius::CONTROL),
        text_color: t.ink,
        selected_text_color: t.ink,
        selected_background: t.floating_hover.into(),
        shadow: floating_shadow(),
    }
}

/// A text field. Its border turns to the focus blue while it takes the keys.
pub(crate) fn field(t: &Tokens, radius: Radius, status: text_input::Status) -> text_input::Style {
    let (line, alpha) = match status {
        text_input::Status::Active => (t.line, 1.0),
        text_input::Status::Hovered => (t.ink_secondary, 1.0),
        text_input::Status::Focused { .. } => (t.focus, 1.0),
        text_input::Status::Disabled => (t.line, DISABLED),
    };
    text_input::Style {
        background: t.field.scale_alpha(alpha).into(),
        border: Border {
            color: line.scale_alpha(alpha),
            width: 1.0,
            radius,
        },
        icon: t.ink_secondary,
        placeholder: t.ink_secondary.scale_alpha(alpha),
        value: t.ink.scale_alpha(alpha),
        selection: t.focus.scale_alpha(0.4),
    }
}

/// What a progress bar measures. Only an ingest is amber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(dead_code, reason = "named by the views as they move to the kit")]
pub(crate) enum Progress {
    Neutral,
    Ingest,
}

pub(crate) fn progress(t: &Tokens, kind: Progress) -> progress_bar::Style {
    progress_bar::Style {
        background: t.hover.into(),
        bar: match kind {
            Progress::Neutral => t.ink_secondary,
            Progress::Ingest => colors::ACCENT,
        }
        .into(),
        border: rounded(1.5),
    }
}

pub(crate) fn slide(t: &Tokens, status: slider::Status) -> slider::Style {
    let handle = match status {
        slider::Status::Active => t.ink_secondary,
        slider::Status::Hovered | slider::Status::Dragged => t.ink,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (t.line.into(), t.line.into()),
            width: 3.0,
            border: rounded(1.5),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 6.0 },
            background: handle.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

/// A thin scroller without a rail.
pub(crate) fn scrollbar(t: &Tokens, status: scrollable::Status) -> scrollable::Style {
    let held = matches!(
        status,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } | scrollable::Status::Dragged {
            is_vertical_scrollbar_dragged: true,
            ..
        }
    );
    // A mid grey, because the grid scrolls on the neutral table.
    let scroller = Color::from_rgb(0.5, 0.5, 0.5).scale_alpha(if held { 0.8 } else { 0.5 });
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: scroller.into(),
            border: rounded(3.0),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(t.floating),
            border: rounded(f32::MAX),
            shadow: floating_shadow(),
            icon: t.ink,
        },
    }
}

/// Sidebar panel with subtle border.
#[must_use]
pub(crate) fn panel(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weakest.color.into()),
        border: Border {
            color: palette.background.weaker.color,
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

/// Disabled fill for primary/danger buttons: weak-step background with the
/// base text at reduced alpha — muted but still legible in both themes.
fn disabled_tonal(palette: &iced::theme::palette::Extended) -> (Color, Color, f32) {
    (
        palette.background.weak.color,
        palette.background.base.text.scale_alpha(0.75),
        0.0,
    )
}

/// Amber accent button for primary actions.
#[must_use]
pub(crate) fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let (bg, text, shadow_alpha) = match status {
        button::Status::Active => (colors::ACCENT, colors::ON_ACCENT, 0.15),
        button::Status::Hovered => (colors::ACCENT_HOVER, colors::ON_ACCENT, 0.2),
        button::Status::Pressed => (colors::ACCENT_PRESSED, colors::ON_ACCENT, 0.1),
        button::Status::Disabled => disabled_tonal(palette),
    };

    button::Style {
        background: Some(bg.into()),
        text_color: text,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::SM.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, shadow_alpha),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 2.0,
        },
        ..Default::default()
    }
}

/// Secondary button with subtle background and border.
#[must_use]
pub(crate) fn secondary_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let (bg, border_color) = match status {
        button::Status::Active => (
            palette.background.weak.color,
            palette.background.strong.color,
        ),
        button::Status::Hovered => (
            palette.background.neutral.color,
            palette.background.stronger.color,
        ),
        button::Status::Pressed => (
            palette.background.weakest.color,
            palette.background.strong.color,
        ),
        button::Status::Disabled => (
            palette.background.weakest.color,
            palette.background.weaker.color,
        ),
    };

    let text_color = match status {
        button::Status::Disabled => palette.background.strong.text,
        _ => palette.background.base.text,
    };

    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

/// Compact toggle for filter pills (tighter padding, smaller radius).
pub(crate) fn filter_pill(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status: button::Status| {
        if selected {
            button::Style {
                background: Some(colors::ACCENT_MUTED.into()),
                text_color: Color::WHITE,
                border: Border {
                    color: colors::ACCENT,
                    width: 1.0,
                    radius: radius::LG.into(),
                },
                ..Default::default()
            }
        } else {
            let palette = theme.extended_palette();
            let (bg, border) = match status {
                button::Status::Hovered => (
                    palette.background.neutral.color,
                    palette.background.strong.color,
                ),
                _ => (Color::TRANSPARENT, palette.background.weaker.color),
            };

            button::Style {
                background: Some(bg.into()),
                text_color: palette.background.weak.text,
                border: Border {
                    color: border,
                    width: 1.0,
                    radius: radius::LG.into(),
                },
                ..Default::default()
            }
        }
    }
}

/// Right half of the merged pattern control: a text input whose left corners
/// are squared so the preset picker sits flush against it.
#[must_use]
pub(crate) fn pattern_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.border.radius = Radius {
        top_left: 0.0,
        bottom_left: 0.0,
        ..Radius::from(radius::XS)
    };
    style
}

/// Left half of the merged pattern control: a chevron-only pick list whose
/// right corners are squared to continue the input's outline.
#[must_use]
pub(crate) fn pattern_picker(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let palette = theme.extended_palette();
    let mut style = pick_list::default(theme, status);
    style.background = palette.background.base.color.into();
    style.border.radius = Radius {
        top_right: 0.0,
        bottom_right: 0.0,
        ..Radius::from(radius::XS)
    };
    style
}

/// Amber progress bar for storage and ingest indicators.
#[must_use]
pub(crate) fn storage_progress(theme: &Theme) -> progress_bar::Style {
    let palette = theme.extended_palette();
    progress_bar::Style {
        background: palette.background.strong.color.into(),
        bar: colors::ACCENT.into(),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::XS.into(),
        },
    }
}

/// Danger button for destructive actions (e.g., reject).
#[must_use]
pub(crate) fn danger_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let (bg, text) = match status {
        button::Status::Active => (colors::DANGER_REST, Color::WHITE),
        button::Status::Hovered => (colors::DANGER_HOVER, Color::WHITE),
        button::Status::Pressed => (colors::DANGER_PRESSED, Color::WHITE),
        button::Status::Disabled => {
            let (bg, text, _) = disabled_tonal(palette);
            (bg, text)
        }
    };

    button::Style {
        background: Some(bg.into()),
        text_color: text,
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

/// Dark background for fullscreen preview overlay.
#[must_use]
pub(crate) fn preview_background(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.base.color.into()),
        ..Default::default()
    }
}

/// Semi-transparent bar for preview top/bottom controls.
#[must_use]
pub(crate) fn preview_bar(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    let base = palette.background.base.color;
    container::Style {
        background: Some(Color::from_rgba(base.r, base.g, base.b, 0.85).into()),
        ..Default::default()
    }
}

/// Grid content area - slightly deeper than panel for photo focus.
#[must_use]
pub(crate) fn grid_background(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.base.color.into()),
        ..Default::default()
    }
}

/// Date group header in thumbnail grid.
#[must_use]
pub(crate) fn date_header(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    let elevated = palette.background.weak.color;
    container::Style {
        background: Some(Color::from_rgba(elevated.r, elevated.g, elevated.b, 0.6).into()),
        border: Border {
            radius: radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Status bar with elevated appearance.
#[must_use]
pub(crate) fn status_bar(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weakest.color.into()),
        border: Border::default(),
        shadow: Shadow {
            color: if palette.is_dark {
                Color::from_rgba(0.0, 0.0, 0.0, 0.3)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.1)
            },
            offset: Vector::new(0.0, -2.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

/// Full-screen dimming scrim behind the Settings popup. A warm near-black at
/// partial opacity so the grid reads as pushed back, not hidden.
#[must_use]
pub(crate) fn scrim(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::from_rgba(0.06, 0.05, 0.05, 0.62).into()),
        ..Default::default()
    }
}

/// Elevated Settings card floating above the scrim.
#[must_use]
pub(crate) fn settings_card(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weakest.color.into()),
        border: Border {
            color: palette.background.weaker.color,
            width: 1.0,
            radius: radius::LG.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 32.0,
        },
        ..Default::default()
    }
}

/// Category rail item — amber "selected frame" cue when active, subtle hover
/// otherwise. Mirrors the date-tree selection so the rail reads as native.
pub(crate) fn settings_rail_item(
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status: button::Status| {
        let palette = theme.extended_palette();

        let bg = match (selected, status) {
            (true, button::Status::Hovered) => colors::ACCENT_MUTED.scale_alpha(0.38),
            (true, _) => colors::ACCENT_MUTED.scale_alpha(0.28),
            (false, button::Status::Hovered) => palette.background.neutral.color,
            (false, _) => Color::TRANSPARENT,
        };

        let text_color = if selected {
            selected_amber_text(palette, status)
        } else {
            palette.background.base.text
        };

        button::Style {
            background: Some(bg.into()),
            text_color,
            border: Border {
                radius: radius::SM.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Text on the amber selection tint (date tree, settings rail). Dark theme
/// keeps the amber voice — brightened on hover where the tint deepens; light
/// theme needs a dark amber ink to stay legible on the tint.
fn selected_amber_text(palette: &iced::theme::palette::Extended, status: button::Status) -> Color {
    match (palette.is_dark, status) {
        (true, button::Status::Hovered) => colors::ACCENT_HOVER,
        (true, _) => colors::ACCENT,
        (false, _) => colors::ACCENT_DEEP,
    }
}

/// Collapsible section header with distinct background.
pub(crate) fn section_toggle(expanded: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status: button::Status| {
        let palette = theme.extended_palette();

        let bg = match status {
            button::Status::Hovered => palette.background.neutral.color,
            button::Status::Pressed => palette.background.weakest.color,
            _ => palette.background.weak.color,
        };

        let text_color = if expanded {
            palette.background.base.text
        } else {
            palette.background.weak.text
        };

        button::Style {
            background: Some(bg.into()),
            text_color,
            border: Border {
                radius: radius::SM.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Collapsed panel edge handle (expand button).
pub(crate) fn panel_handle_collapsed(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();

    let (bg, text_color) = match status {
        button::Status::Hovered => (
            palette.background.neutral.color,
            palette.background.weak.text,
        ),
        button::Status::Pressed => (
            palette.background.strong.color,
            palette.background.strong.text,
        ),
        button::Status::Active | button::Status::Disabled => {
            (palette.background.weak.color, palette.background.weak.text)
        }
    };

    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border::default(),
        ..Default::default()
    }
}

/// Expanded panel-edge splitter handle. A container has no hover state — the
/// resize cursor supplies the affordance.
#[must_use]
pub(crate) fn panel_handle_expanded(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weaker.color.into()),
        text_color: Some(palette.background.strong.text),
        ..Default::default()
    }
}

/// Date tree item — transparent by default, subtle bg on hover, accent-tinted when selected.
pub(crate) fn date_tree_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status: button::Status| {
        let palette = theme.extended_palette();

        let bg = match (selected, status) {
            (true, button::Status::Hovered) => colors::ACCENT_MUTED.scale_alpha(0.38),
            (true, _) => colors::ACCENT_MUTED.scale_alpha(0.28),
            (false, button::Status::Hovered) => palette.background.neutral.color,
            (false, _) => Color::TRANSPARENT,
        };

        let text_color = if selected {
            selected_amber_text(palette, status)
        } else {
            palette.background.base.text
        };

        button::Style {
            background: Some(bg.into()),
            text_color,
            border: Border {
                radius: radius::XS.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Thumbnail card background with optional border (focused/selected state).
pub(crate) fn thumbnail_card(bg: Color, border: Border) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        border,
        ..Default::default()
    }
}

/// Semi-transparent overlay badge (info bar, pair badge, rated badge).
#[must_use]
pub(crate) fn overlay_badge(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(colors::OVERLAY_BADGE.into()),
        // Fixed dark fill: badge ink is explicit, never the theme text color.
        text_color: Some(colors::BADGE_TEXT),
        border: Border {
            radius: radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Overlay badge ringed in `outline` — the hollow counterpart of
/// [`overlay_badge`], for a mark that qualifies rather than asserts (partial
/// tagging). Keeps the same warm-black fill so the glyph stays legible over
/// any photograph; only the ring distinguishes it.
pub(crate) fn outlined_badge(outline: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(colors::OVERLAY_BADGE.into()),
        text_color: Some(colors::BADGE_TEXT),
        border: Border {
            radius: radius::SM.into(),
            width: 1.5,
            color: outline,
        },
        ..Default::default()
    }
}

/// Rounded badge with custom dark background (rejected, preview icon). Text
/// is the explicit badge ink — the fills stay dark in both themes.
pub(crate) fn rounded_badge(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        text_color: Some(colors::BADGE_TEXT),
        border: Border {
            radius: radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Burst count badge button: deep warm-taupe pill that lightens on hover/press.
pub(crate) fn burst_badge(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => colors::BADGE_BURST_HOVER,
        _ => colors::BADGE_BURST,
    };

    button::Style {
        background: Some(bg.into()),
        text_color: colors::BADGE_TEXT,
        border: Border {
            radius: radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Quiet skeleton tile for a thumbnail that hasn't decoded yet: a flat step
/// off the card background, no border, no glyph — pending, not an error.
#[must_use]
pub(crate) fn skeleton_tile(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weakest.color.into()),
        border: Border {
            radius: radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Solid fill container (color overlay, color label bar).
pub(crate) fn solid_fill(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(color.into()),
        ..Default::default()
    }
}

/// Invisible button for clickable areas (icons, badges).
#[must_use]
pub(crate) fn ghost_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let bg = match status {
        button::Status::Hovered => palette.background.neutral.color,
        button::Status::Pressed => palette.background.weakest.color,
        _ => Color::TRANSPARENT,
    };

    button::Style {
        background: Some(bg.into()),
        text_color: palette.background.base.text,
        border: Border::default(),
        ..Default::default()
    }
}

/// Key-cap pill for the keyboard-shortcut overlay: a small tonal chip carrying
/// mono key text. A weak-step fill with a 1px weaker border reads as a physical
/// cap without competing with the shortcut descriptions.
#[must_use]
pub(crate) fn keycap(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        text_color: Some(palette.background.base.text),
        border: Border {
            color: palette.background.weaker.color,
            width: 1.0,
            radius: radius::XS.into(),
        },
        ..Default::default()
    }
}

/// Thumbnail size slider: neutral chrome that only warms under the pointer.
/// The rail is a setting's track, not a state, so both halves stay neutral;
/// amber appears on the handle while it is hovered or dragged.
pub(crate) fn thumbnail_size_slider(theme: &Theme, status: slider::Status) -> slider::Style {
    let palette = theme.extended_palette();
    let handle_color = match status {
        slider::Status::Active => palette.background.strong.color,
        slider::Status::Hovered => colors::ACCENT_HOVER,
        slider::Status::Dragged => colors::ACCENT,
    };

    slider::Style {
        rail: slider::Rail {
            backgrounds: (
                palette.background.strong.color.into(),
                palette.background.weaker.color.into(),
            ),
            width: 4.0,
            border: Border {
                radius: 2.0.into(),
                ..Border::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 6.0 },
            background: handle_color.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

/// Borderless icon button: no background box in any state. The glyph reads
/// muted at rest and tints amber on hover/press — the color is the affordance.
pub(crate) fn icon_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let text_color = match status {
        button::Status::Hovered => colors::ACCENT_HOVER,
        button::Status::Pressed => colors::ACCENT,
        _ => palette.background.weak.text,
    };

    button::Style {
        background: None,
        text_color,
        border: Border::default(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use iced::{
        Background, Color,
        widget::{button::Status, text_input},
    };

    use super::{choice, danger, field, list_row, on_off, primary, quiet, remove, standard};
    use crate::theme::{Tokens, colors, radius, themes};

    type ButtonStyle = fn(&Tokens, Status) -> iced::widget::button::Style;
    type SelectableStyle = fn(&Tokens, bool, Status) -> iced::widget::button::Style;

    const STATUSES: [Status; 4] = [
        Status::Active,
        Status::Hovered,
        Status::Pressed,
        Status::Disabled,
    ];

    /// Every button looks different in each of its four states, selected or
    /// not: a control that ignores the pointer reads as broken.
    #[test]
    fn every_button_answers_every_state() {
        let buttons: [(&str, ButtonStyle); 11] = [
            ("standard", standard),
            ("primary", primary),
            ("danger", danger),
            ("remove", remove),
            ("quiet", |t, s| quiet(t, false, s)),
            ("selected quiet", |t, s| quiet(t, true, s)),
            ("choice", |t, s| choice(t, false, s)),
            ("selected choice", |t, s| choice(t, true, s)),
            ("on/off", |t, s| on_off(t, true, s)),
            ("list row", |t, s| list_row(t, false, s)),
            ("selected list row", |t, s| list_row(t, true, s)),
        ];
        for (theme, t) in themes() {
            for (name, style) in buttons {
                for (i, a) in STATUSES.into_iter().enumerate() {
                    for b in STATUSES.into_iter().skip(i + 1) {
                        assert_ne!(style(t, a), style(t, b), "{theme} {name}: {a:?} and {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_selected_control_stands_out_at_rest() {
        let pairs: [(&str, SelectableStyle); 3] =
            [("quiet", quiet), ("choice", choice), ("list row", list_row)];
        for (theme, t) in themes() {
            for (name, style) in pairs {
                let background = style(t, true, Status::Active).background;
                assert_ne!(
                    background,
                    style(t, false, Status::Active).background,
                    "{theme} {name}"
                );
            }
            assert_ne!(
                list_row(t, true, Status::Active).background,
                Some(Background::Color(t.sheet)),
                "{theme}: a selected row vanishes on its sheet"
            );
        }
    }

    /// Amber means tagged or ingesting, so only the primary button has it.
    #[test]
    fn only_the_primary_button_is_amber() {
        let amber: [Color; 3] = [colors::ACCENT, colors::ACCENT_HOVER, colors::ACCENT_PRESSED];
        let is_amber = |style: iced::widget::button::Style| {
            amber
                .iter()
                .any(|&amber| style.background == Some(amber.into()) || style.text_color == amber)
        };
        for (theme, t) in themes() {
            for status in STATUSES {
                assert!(!is_amber(standard(t, status)), "{theme} standard");
                for selected in [false, true] {
                    assert!(!is_amber(quiet(t, selected, status)), "{theme} quiet");
                    assert!(!is_amber(choice(t, selected, status)), "{theme} choice");
                    assert!(!is_amber(list_row(t, selected, status)), "{theme} row");
                    assert!(!is_amber(on_off(t, selected, status)), "{theme} on/off");
                }
            }
            assert!(is_amber(primary(t, Status::Active)), "{theme} primary");
        }
    }

    #[test]
    fn a_focused_field_shows_the_keyboard_cursor() {
        for (theme, t) in themes() {
            for is_hovered in [false, true] {
                let focused = field(
                    t,
                    radius::CONTROL.into(),
                    text_input::Status::Focused { is_hovered },
                );
                assert_eq!(focused.border.color, t.focus, "{theme}");
            }
            let resting = field(t, radius::CONTROL.into(), text_input::Status::Active);
            assert_eq!(resting.border.color, t.line, "{theme}");
        }
    }
}
