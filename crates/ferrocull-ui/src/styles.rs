//! Reusable, theme-aware widget styles.

use ferrocull_core::ColorLabel;
use iced::{
    Background, Border, Color, Shadow, Vector,
    border::{Radius, rounded},
    overlay::menu,
    widget::{button, container, pick_list, progress_bar, scrollable, slider, text, text_input},
};

use crate::{
    media_view::TagState,
    theme::{COLOR_LABELS, Tokens, colors, mix, radius},
    views::status::Paint,
    widgets::glass::Material,
};

/// Opacity of a disabled control's fill and ink.
const DISABLED: f32 = 0.5;

/// A surface with one fill and nothing else.
fn surface(fill: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(fill.into()),
        border: rounded(radius),
        ..container::Style::default()
    }
}

/// The shadow under what floats over the window for a moment.
fn floating_shadow(t: &Tokens) -> Shadow {
    // The same shadow that sinks into a dark table is a smear on a light one.
    let opacity = if t.is_light { 0.16 } else { 0.4 };
    Shadow {
        color: Color::BLACK.scale_alpha(opacity),
        offset: Vector::new(0.0, 6.0),
        blur_radius: 20.0,
    }
}

pub(crate) fn ink(color: Color) -> text::Style {
    text::Style { color: Some(color) }
}

/// The neutral ground everything lies on.
pub(crate) fn table(t: &Tokens) -> container::Style {
    surface(t.table, 0.0).color(t.ink_on_table)
}

/// The board a grid photograph and its caption lie on. It lifts under the
/// pointer, and further for the focused frame.
pub(crate) fn mount(t: &Tokens, is_hovered: bool, is_focused: bool) -> container::Style {
    let fill = match (is_focused, is_hovered) {
        (true, _) => t.mount_focus,
        (false, true) => t.mount_hover,
        (false, false) => t.mount,
    };
    surface(fill, radius::MOUNT)
}

/// A panel or bar on the table: told apart by its tone and the gap around it,
/// so it needs no border.
pub(crate) fn sheet(t: &Tokens) -> container::Style {
    surface(t.sheet, radius::SHEET).color(t.ink)
}

/// What floats over the window: a dialog, a menu, a bar over photographs. It
/// lets a little of their light and color through, as text on it still reads.
pub(crate) fn glass(t: &Tokens) -> Material {
    Material {
        tint: t.floating,
        cover: 0.8,
        limit: if t.is_light { 0.6 } else { 0.3 },
        is_light: t.is_light,
        radius: radius::SHEET,
        shadow: floating_shadow(t),
    }
}

/// A recessed area: the track of a choice group, an inset preview.
pub(crate) fn well(t: &Tokens) -> container::Style {
    surface(t.well, radius::CONTROL).color(t.ink)
}

pub(crate) fn tooltip(t: &Tokens) -> container::Style {
    container::Style {
        shadow: floating_shadow(t),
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

/// A mark a full-screen view sets with a labelled toggle, and its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Tag(TagState),
    /// Whether the frame is rejected.
    Reject(bool),
}

/// A toggle that marks a frame. Tagged takes the caption's amber; rejected stays
/// neutral, and its red cross says it. Its fill steps away from the ink, unlike
/// other controls, so the colored glyph gains contrast under the pointer. A group
/// tagged in part takes the caption's outline: the fill would claim all of it.
pub(crate) fn mark(t: &Tokens, mark: Mark, status: button::Status) -> button::Style {
    let mut style = standard(t, status);
    let fill = match mark {
        Mark::Tag(TagState::Untagged) | Mark::Reject(false) => return style,
        Mark::Tag(TagState::Partial) => {
            (style.border.width, style.border.color) = (1.0, t.amber_ink);
            return style;
        }
        Mark::Tag(TagState::Tagged) => t.tagged,
        Mark::Reject(true) => t.selected_row,
    };
    let step = match status {
        button::Status::Active => 0.0,
        button::Status::Hovered => 0.25,
        button::Status::Pressed => 0.5,
        button::Status::Disabled => return style,
    };
    style.background = Some(mix(fill, t.field, step).into());
    style
}

/// The glyph of a [`mark`] toggle, which shows the state.
pub(crate) fn mark_glyph(t: &Tokens, mark: Mark) -> Color {
    match mark {
        Mark::Tag(TagState::Untagged) | Mark::Reject(false) => t.ink_secondary,
        Mark::Tag(TagState::Partial | TagState::Tagged) => t.amber_ink,
        Mark::Reject(true) => t.error,
    }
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

/// The resting and hovered fill of a selected control that lies straight on a
/// sheet. The light theme's holds the hover step, so its own hover goes one
/// further.
fn selected_on_sheet(t: &Tokens) -> (Color, Color) {
    let hovered = if t.is_light {
        t.pressed
    } else {
        t.selected_hover()
    };
    (t.selected_row, hovered)
}

/// Icon buttons and buttons that support another action.
pub(crate) fn quiet(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    let selected = selected.then(|| selected_on_sheet(t));
    unfilled(t, selected, status, radius::CONTROL)
}

/// A quiet button whose text has a color of its own while nothing touches it.
pub(crate) fn quiet_in(t: &Tokens, rest: Color, status: button::Status) -> button::Style {
    let style = quiet(t, false, status);
    match status {
        button::Status::Active => button::Style {
            text_color: rest,
            ..style
        },
        _ => style,
    }
}

/// One choice in its recessed track. The selected one is raised: in the light
/// theme, where white on the well is a faint step, a small shadow lifts it.
pub(crate) fn choice(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    let raised = selected && t.is_light && status != button::Status::Pressed;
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

/// A row of a list. Its text is secondary until the pointer or the selection
/// reaches it; a row's own name sets the ink itself.
pub(crate) fn list_row(t: &Tokens, selected: bool, status: button::Status) -> button::Style {
    let selected = selected.then(|| selected_on_sheet(t));
    unfilled(t, selected, status, radius::INNER)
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
        shadow: floating_shadow(t),
    }
}

/// A text field. Its border turns to the focus color while it takes the keys.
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
        selection: t.focus.scale_alpha(0.25),
    }
}

/// What a progress bar measures. Only an ingest is amber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            shadow: floating_shadow(t),
            icon: t.ink,
        },
    }
}

/// What dims the window behind a dialog. Light, because the glass already sets the
/// dialog apart, and faded in with it by `shown`.
pub(crate) fn scrim(shown: f32) -> container::Style {
    container::Style {
        background: Some(Color::BLACK.scale_alpha(0.3 * shown).into()),
        ..Default::default()
    }
}

/// The surface behind a frame's file name and marks, as its state paints it.
pub(crate) fn state_fill(paint: Paint, radius: Radius) -> container::Style {
    container::Style {
        background: paint.fill.map(Into::into),
        border: Border {
            radius,
            width: if paint.outline.is_some() { 1.0 } else { 0.0 },
            color: paint.outline.unwrap_or(Color::TRANSPARENT),
        },
        ..Default::default()
    }
}

/// The burst control in a caption. The caption under it may have a fill or
/// not, so its states are steps of the caption's own ink. They are small
/// because each step toward the ink takes contrast from the label.
pub(crate) fn caption_button(ink: Color, status: button::Status) -> button::Style {
    let step = match status {
        button::Status::Active | button::Status::Disabled => None,
        button::Status::Hovered => Some(0.08),
        button::Status::Pressed => Some(0.14),
    };
    button::Style {
        background: step.map(|alpha| ink.scale_alpha(alpha).into()),
        text_color: ink,
        border: rounded(radius::MARK),
        ..Default::default()
    }
}

/// A color label among a frame's marks.
pub(crate) fn label_mark(label: ColorLabel, ring: Color) -> container::Style {
    let mut style = surface(COLOR_LABELS[u8::from(label) as usize], radius::MARK);
    (style.border.width, style.border.color) = (1.0, ring);
    style
}

/// The distance from the outside of a frame's ring to its mount, which keeps
/// the two corners concentric.
pub(crate) const RING_GAP: f32 = 4.0;
/// Width of the ring that shows the keyboard cursor.
pub(crate) const RING_WIDTH: f32 = 2.0;

/// An outline that keeps its room while it does not show.
fn ring(t: &Tokens, is_shown: bool, radius: f32) -> container::Style {
    container::Style {
        border: Border {
            radius: radius.into(),
            width: RING_WIDTH,
            color: if is_shown {
                t.focus
            } else {
                Color::TRANSPARENT
            },
        },
        ..Default::default()
    }
}

/// The keyboard cursor: a ring drawn in the inset around a card.
pub(crate) fn focus_ring(t: &Tokens, is_focused: bool) -> container::Style {
    ring(t, is_focused, radius::MOUNT + RING_GAP)
}

/// A compare pane, outlined while it is the active one.
pub(crate) fn pane(t: &Tokens, is_active: bool) -> container::Style {
    ring(t, is_active, radius::SHEET)
}

/// Where a photograph will be once it is decoded.
pub(crate) fn skeleton(t: &Tokens) -> container::Style {
    surface(t.mount_hover, radius::MARK)
}

/// A key cap in the keyboard shortcut overlay.
#[must_use]
pub(crate) fn keycap(t: &Tokens) -> container::Style {
    surface(t.floating_hover, radius::INNER).color(t.ink)
}

#[cfg(test)]
mod tests {
    use iced::{
        Background, Color,
        widget::{button::Status, text_input},
    };

    use super::{
        Mark, caption_button, choice, field, glass, list_row, mark, mark_glyph, on_off, primary,
        quiet, quiet_in, remove, standard,
    };
    use crate::{
        media_view::TagState,
        theme::{Tokens, colors, mix, radius, themes},
    };

    type ButtonStyle = fn(&Tokens, Status) -> iced::widget::button::Style;
    type SelectableStyle = fn(&Tokens, bool, Status) -> iced::widget::button::Style;

    const STATUSES: [Status; 4] = [
        Status::Active,
        Status::Hovered,
        Status::Pressed,
        Status::Disabled,
    ];

    /// The glyph of a toggle that is on says the state, so it shows in all of
    /// them.
    #[test]
    fn a_mark_that_is_on_keeps_its_glyph_readable() {
        for (theme, t) in themes() {
            for on in [
                Mark::Tag(TagState::Partial),
                Mark::Tag(TagState::Tagged),
                Mark::Reject(true),
            ] {
                for status in [Status::Active, Status::Hovered, Status::Pressed] {
                    let Some(Background::Color(fill)) = mark(t, on, status).background else {
                        panic!("{theme} {on:?} {status:?} has no fill");
                    };
                    let ratio = mark_glyph(t, on).relative_contrast(fill);
                    assert!(ratio >= 3.0, "{theme} {on:?} {status:?}: {ratio:.2}:1");
                }
            }
        }
    }

    /// The brightest and the darkest photograph both leave the text on glass
    /// readable, and so do the shades between.
    #[test]
    fn text_on_glass_is_readable_over_any_photograph() {
        for (theme, t) in themes() {
            let material = glass(t);
            for step in 0..=10_u8 {
                let photograph = f32::from(step) / 10.0;
                let behind = if material.is_light {
                    photograph.max(material.limit)
                } else {
                    photograph.min(material.limit)
                };
                let behind = Color::from_rgb(behind, behind, behind);
                let ground = mix(behind, material.tint, material.cover);
                for (name, ink) in [
                    ("ink", t.ink),
                    ("secondary ink", t.ink_secondary),
                    ("amber ink", t.amber_ink),
                    ("error", t.error),
                ] {
                    let ratio = ink.relative_contrast(ground);
                    assert!(
                        ratio >= 4.5,
                        "{theme}: {name} reads {ratio:.2}:1 over {photograph}"
                    );
                }
            }
        }
    }

    /// Every button looks different in each of its four states, selected or
    /// not: a control that ignores the pointer reads as broken.
    #[test]
    fn every_button_answers_every_state() {
        let buttons: [(&str, ButtonStyle); 13] = [
            ("standard", standard),
            ("primary", primary),
            ("tag on", |t, s| mark(t, Mark::Tag(TagState::Tagged), s)),
            ("tag in part", |t, s| {
                mark(t, Mark::Tag(TagState::Partial), s)
            }),
            ("reject on", |t, s| mark(t, Mark::Reject(true), s)),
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

    /// A label must stay readable while the pointer is on it, not only at rest.
    #[test]
    fn button_text_reads_on_every_fill() {
        let buttons: [(&str, ButtonStyle); 14] = [
            ("standard", standard),
            ("primary", primary),
            ("tag on", |t, s| mark(t, Mark::Tag(TagState::Tagged), s)),
            ("tag in part", |t, s| {
                mark(t, Mark::Tag(TagState::Partial), s)
            }),
            ("reject on", |t, s| mark(t, Mark::Reject(true), s)),
            ("quiet", |t, s| quiet(t, false, s)),
            ("selected quiet", |t, s| quiet(t, true, s)),
            ("failure link", |t, s| quiet_in(t, t.error, s)),
            ("pane label", |t, s| {
                quiet_in(t, t.ink_secondary_on_table, s)
            }),
            ("choice", |t, s| choice(t, false, s)),
            ("selected choice", |t, s| choice(t, true, s)),
            ("on/off", |t, s| on_off(t, false, s)),
            ("list row", |t, s| list_row(t, false, s)),
            ("selected list row", |t, s| list_row(t, true, s)),
        ];
        for (theme, t) in themes() {
            for (name, style) in buttons {
                for status in [Status::Active, Status::Hovered, Status::Pressed] {
                    let style = style(t, status);
                    let Some(Background::Color(fill)) = style.background else {
                        continue;
                    };
                    let ratio = style.text_color.relative_contrast(fill);
                    assert!(ratio >= 4.5, "{theme} {name}, {status:?}: {ratio:.2}:1");
                }
            }
        }
    }

    /// The burst control's fills are see-through, so what counts is their color
    /// over the caption.
    #[test]
    fn the_burst_count_reads_on_every_caption() {
        for (theme, t) in themes() {
            for (ink, caption) in [
                (t.ink, t.tagged),
                (t.ink_on_table, t.mount_hover),
                (t.ink_on_table, t.mount_focus),
                (t.ink_secondary_on_table, t.mount_hover),
                (t.ink_secondary_on_table, t.mount_focus),
            ] {
                for status in [Status::Hovered, Status::Pressed] {
                    let Some(Background::Color(step)) = caption_button(ink, status).background
                    else {
                        panic!("{status:?} shows nothing");
                    };
                    let ratio = ink.relative_contrast(mix(caption, step, step.a));
                    assert!(
                        ratio >= 4.5,
                        "{theme}, {status:?} on {caption:?}: {ratio:.2}:1"
                    );
                }
            }
        }
    }

    /// A burst tagged in part is told from a tagged one and from an untagged one.
    #[test]
    fn a_tag_toggle_shows_a_part_by_its_outline_alone() {
        for (theme, t) in themes() {
            let [untagged, partial, tagged] =
                [TagState::Untagged, TagState::Partial, TagState::Tagged]
                    .map(|state| mark(t, Mark::Tag(state), Status::Active));
            assert_eq!(partial.background, untagged.background, "{theme}");
            assert_ne!(partial.background, tagged.background, "{theme}");
            assert_eq!(partial.border.color, t.amber_ink, "{theme}");
            assert!(partial.border.width > 0.0, "{theme}");
            assert_eq!(untagged.border.width, 0.0, "{theme}");
        }
    }

    /// Both fills are grey, so only their lightness tells them apart.
    #[test]
    fn a_reject_toggle_that_is_on_stands_out_from_one_that_is_off() {
        for (theme, t) in themes() {
            let fill = |is_on| match mark(t, Mark::Reject(is_on), Status::Active).background {
                Some(Background::Color(fill)) => fill,
                _ => panic!("{theme} has no fill"),
            };
            let ratio = fill(true).relative_contrast(fill(false));
            assert!(ratio > 1.1, "{theme}: {ratio:.2}:1");
        }
    }

    #[test]
    fn a_selected_control_stands_out_at_rest() {
        let pairs: [(&str, SelectableStyle); 3] =
            [("quiet", quiet), ("choice", choice), ("list row", list_row)];
        let on_a_sheet: [(&str, SelectableStyle); 2] = [("quiet", quiet), ("list row", list_row)];
        for (theme, t) in themes() {
            for (name, style) in pairs {
                let background = style(t, true, Status::Active).background;
                assert_ne!(
                    background,
                    style(t, false, Status::Active).background,
                    "{theme} {name}"
                );
            }
            for (name, style) in on_a_sheet {
                let Some(Background::Color(fill)) = style(t, true, Status::Active).background
                else {
                    panic!("{theme} {name}: selected without a fill");
                };
                let ratio = fill.relative_contrast(t.sheet);
                assert!(
                    ratio > 1.2,
                    "{theme}: a selected {name} reads {ratio:.2}:1 on its sheet"
                );
            }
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
