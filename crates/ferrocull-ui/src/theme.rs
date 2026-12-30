//! Theme system with Light/Dark mode and OS preference detection.

use std::cell::Cell;

use ferrocull_core::ThemePreference;
use iced::{Color, Theme, theme::Palette};

thread_local! {
    static PREFERENCE: Cell<ThemePreference> = const { Cell::new(ThemePreference::Auto) };
    static IS_DARK: Cell<bool> = const { Cell::new(true) };
}

/// Build an iced `Theme`. Called once per frame by iced's runtime. Pure: reads
/// the value `set_os_is_dark` resolved (called from the app's update arms).
#[must_use]
pub(crate) fn resolve_theme() -> Theme {
    if IS_DARK.with(Cell::get) {
        iced_theme("Ferrocull Dark", &DARK)
    } else {
        iced_theme("Ferrocull Light", &LIGHT)
    }
}

/// Detect the OS dark mode preference. Performs OS I/O — call from a `Task`
/// (`spawn_blocking`) or at boot, never from the render path.
#[must_use]
pub(crate) fn detect_os_is_dark() -> bool {
    // Unspecified/unreachable portal falls back to dark, not light.
    match dark_light::detect() {
        Ok(dark_light::Mode::Light) => false,
        Ok(dark_light::Mode::Dark | dark_light::Mode::Unspecified) | Err(_) => true,
    }
}

/// Set the resolved dark-mode value. Respects user preference: when the user
/// has explicitly picked Dark or Light, OS detection is ignored.
pub(crate) fn set_os_is_dark(os_is_dark: bool) {
    let is_dark = match PREFERENCE.with(Cell::get) {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::Auto => os_is_dark,
    };
    IS_DARK.with(|dark| dark.set(is_dark));
}

/// Set theme preference and re-resolve against current OS value.
pub(crate) fn set_preference(pref: ThemePreference) {
    PREFERENCE.with(|p| p.set(pref));
    set_os_is_dark(detect_os_is_dark());
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

/// Every colour role of one theme. Views and styles read colours from here, so
/// a role reads the same everywhere and both themes stay complete.
#[derive(Debug)]
pub(crate) struct Tokens {
    pub(crate) is_light: bool,
    /// The neutral ground behind sheets and photographs.
    pub(crate) table: Color,
    /// The board behind a grid photograph and its caption, a faint neutral step
    /// from the table that holds a portrait frame and its file name together.
    pub(crate) mount: Color,
    pub(crate) mount_hover: Color,
    /// The mount of the focused frame, inside its ring.
    pub(crate) mount_focus: Color,
    /// Panels and bars lying on the table.
    pub(crate) sheet: Color,
    /// Recessed track and inset areas.
    pub(crate) well: Color,
    /// Resting fill of a standard button.
    pub(crate) control: Color,
    pub(crate) hover: Color,
    pub(crate) pressed: Color,
    /// Fill of a selected choice, toggle or drop-down option.
    pub(crate) selected: Color,
    /// Fill of a selected control straight on a sheet, with no well around it
    /// to stand out from: a list row, an icon button.
    pub(crate) selected_row: Color,
    /// Menus, dialog cards and tooltips.
    pub(crate) floating: Color,
    /// The control under the pointer in a menu or on a card.
    pub(crate) floating_hover: Color,
    /// Field borders, slider rails and check box outlines.
    pub(crate) line: Color,
    /// Text fields and drop-downs.
    pub(crate) field: Color,
    pub(crate) ink: Color,
    pub(crate) ink_secondary: Color,
    pub(crate) ink_on_table: Color,
    pub(crate) ink_secondary_on_table: Color,
    /// The keyboard cursor: the focused frame, the active compare pane, the
    /// control that has the keys and the focused text field. Neutral, because
    /// blue is a color label.
    pub(crate) focus: Color,
    /// Amber as a mark on a sheet or the table: the partial tag, the tagged
    /// count.
    pub(crate) amber_ink: Color,
    /// The caption of a tagged frame: amber mixed down so that it does not
    /// outshine the photograph above it.
    pub(crate) tagged: Color,
    pub(crate) error: Color,
}

static DARK: Tokens = Tokens {
    is_light: false,
    table: rgb(0x16, 0x16, 0x16),
    mount: rgb(0x20, 0x20, 0x20),
    mount_hover: rgb(0x27, 0x27, 0x27),
    mount_focus: rgb(0x34, 0x34, 0x34),
    sheet: rgb(0x26, 0x26, 0x26),
    well: rgb(0x1A, 0x1A, 0x1A),
    control: rgb(0x37, 0x37, 0x37),
    hover: rgb(0x43, 0x43, 0x43),
    pressed: rgb(0x12, 0x12, 0x12),
    selected: rgb(0x52, 0x52, 0x52),
    selected_row: rgb(0x46, 0x46, 0x46),
    floating: rgb(0x30, 0x30, 0x30),
    floating_hover: rgb(0x4A, 0x4A, 0x4A),
    line: rgb(0x76, 0x76, 0x76),
    field: rgb(0x1A, 0x1A, 0x1A),
    ink: rgb(0xED, 0xED, 0xED),
    ink_secondary: rgb(0xB0, 0xB0, 0xB0),
    ink_on_table: rgb(0xD6, 0xD6, 0xD6),
    ink_secondary_on_table: rgb(0xB4, 0xB4, 0xB4),
    focus: rgb(0xF2, 0xF2, 0xF2),
    amber_ink: rgb(0xD9, 0x8E, 0x48),
    tagged: rgb(0x4B, 0x36, 0x21),
    error: rgb(0xF0, 0x80, 0x80),
};

static LIGHT: Tokens = Tokens {
    is_light: true,
    table: rgb(0xC8, 0xC8, 0xC8),
    mount: rgb(0xD6, 0xD6, 0xD6),
    mount_hover: rgb(0xDF, 0xDF, 0xDF),
    mount_focus: rgb(0xEF, 0xEF, 0xEF),
    sheet: rgb(0xF2, 0xF2, 0xF2),
    well: rgb(0xE2, 0xE2, 0xE2),
    control: rgb(0xDF, 0xDF, 0xDF),
    hover: rgb(0xD2, 0xD2, 0xD2),
    pressed: rgb(0xC2, 0xC2, 0xC2),
    selected: Color::WHITE,
    // White does not show on the sheet, so a row takes the hover step.
    selected_row: rgb(0xD2, 0xD2, 0xD2),
    floating: rgb(0xFA, 0xFA, 0xFA),
    floating_hover: rgb(0xDC, 0xDC, 0xDC),
    line: rgb(0x7E, 0x7E, 0x7E),
    field: Color::WHITE,
    ink: rgb(0x1D, 0x1D, 0x1D),
    ink_secondary: rgb(0x55, 0x55, 0x55),
    ink_on_table: rgb(0x26, 0x26, 0x26),
    ink_secondary_on_table: rgb(0x48, 0x48, 0x48),
    focus: rgb(0x1A, 0x1A, 0x1A),
    amber_ink: rgb(0x7D, 0x40, 0x08),
    tagged: rgb(0xED, 0xC7, 0x9B),
    error: rgb(0xA6, 0x2C, 0x2C),
};

/// What a control lies on. A dark dialog card is lighter than a sheet, so the
/// controls on it step up with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    Sheet,
    Card,
    /// An inset area.
    Well,
}

/// The dark roles for a control on a card.
static DARK_CARD: Tokens = Tokens {
    control: DARK.hover,
    hover: DARK.floating_hover,
    selected_row: DARK.selected,
    ..DARK
};

/// The light theme on an inset area, which is as dark as a control: controls
/// there are white, like the selected choice in its track.
static LIGHT_WELL: Tokens = Tokens {
    control: Color::WHITE,
    ..LIGHT
};

/// `from` moved `step` of the way to `to`.
pub(crate) fn mix(from: Color, to: Color, step: f32) -> Color {
    let channel = |start: f32, end: f32| start + (end - start) * step;
    Color::from_rgb(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
    )
}

impl Tokens {
    /// The selected fill under the pointer: a step from `selected` toward the
    /// ink.
    #[must_use]
    pub(crate) fn selected_hover(&self) -> Color {
        mix(self.selected, self.ink, 0.15)
    }
}

/// The current theme's colour roles. Read at draw time by the styles; a view
/// that bakes one into a widget is rebuilt when the theme changes, except
/// inside `lazy`, where the colour must come from a style function.
#[must_use]
pub(crate) fn tokens() -> &'static Tokens {
    tokens_on(Surface::Sheet)
}

/// The current theme's roles as they read for a control lying on `surface`.
#[must_use]
pub(crate) fn tokens_on(surface: Surface) -> &'static Tokens {
    match (IS_DARK.with(Cell::get), surface) {
        (true, Surface::Sheet | Surface::Well) => &DARK,
        (true, Surface::Card) => &DARK_CARD,
        (false, Surface::Sheet | Surface::Card) => &LIGHT,
        (false, Surface::Well) => &LIGHT_WELL,
    }
}

pub(crate) mod colors {
    use iced::Color;

    use super::rgb;

    pub(crate) const ACCENT: Color = rgb(0xD9, 0x8E, 0x48); // Warm amber
    pub(crate) const ACCENT_HOVER: Color = rgb(0xE5, 0x9E, 0x58);
    pub(crate) const ACCENT_PRESSED: Color = rgb(0xC6, 0x7F, 0x3D); // Pressed primary-button fill; keeps 4.5:1 with ON_ACCENT

    pub(crate) const ON_ACCENT: Color = rgb(0x2A, 0x26, 0x22); // Warm-black ink on amber button fills (both themes)

    // Indexed to match ColorLabel discriminants 1-7
    pub(crate) const COLOR_LABEL_1: Color = rgb(0xE8, 0x50, 0x5B); // Red, toward pink and away from orange
    pub(crate) const COLOR_LABEL_2: Color = rgb(0xF0, 0xCC, 0x3E); // Gold
    pub(crate) const COLOR_LABEL_3: Color = rgb(0x5C, 0xB8, 0x7A); // Sage green
    pub(crate) const COLOR_LABEL_4: Color = rgb(0x5A, 0x9B, 0xD9); // Sky blue
    pub(crate) const COLOR_LABEL_5: Color = rgb(0xA8, 0x7C, 0xD6); // Lavender
    pub(crate) const COLOR_LABEL_6: Color = rgb(0xEB, 0x64, 0x20); // Orange (hue ~20°, redder than gold/amber)
    pub(crate) const COLOR_LABEL_7: Color = rgb(0x9C, 0x9C, 0x9C); // Gray
}

/// Color label colors indexed by `ColorLabel` discriminant (1-7). Index 0 unused (transparent).
pub(crate) const COLOR_LABELS: [Color; 8] = [
    Color::TRANSPARENT, // 0: unused
    colors::COLOR_LABEL_1,
    colors::COLOR_LABEL_2,
    colors::COLOR_LABEL_3,
    colors::COLOR_LABEL_4,
    colors::COLOR_LABEL_5,
    colors::COLOR_LABEL_6,
    colors::COLOR_LABEL_7,
];

pub(crate) mod spacing {
    pub(crate) const XS: f32 = 4.0;
    pub(crate) const SM: f32 = 8.0;
    pub(crate) const MD: f32 = 12.0;
    pub(crate) const LG: f32 = 16.0;
}

pub(crate) mod radius {
    /// Panels, bars, popovers and dialog cards.
    pub(crate) const SHEET: f32 = 14.0;
    /// Mounts and compare panes.
    pub(crate) const MOUNT: f32 = 8.0;
    /// Buttons, fields, menus and tracks.
    pub(crate) const CONTROL: f32 = 7.0;
    /// Items inside a track and list rows: what leaves an even rim around
    /// them inside a control's corner.
    pub(crate) const INNER: f32 = 5.0;
    /// Check boxes, color label squares and other small marks.
    pub(crate) const MARK: f32 = 4.0;
}

/// Control heights, in logical pixels.
pub(crate) mod height {
    pub(crate) const BAR: f32 = 44.0;
    pub(crate) const CONTROL: f32 = 28.0;
    /// A choice inside its track.
    pub(crate) const CHOICE: f32 = 24.0;
    pub(crate) const ROW: f32 = 28.0;
}

/// What iced draws with where no style of ours reaches. Its primary is plain
/// ink: amber there would mark something that is not tagged.
fn iced_theme(name: &'static str, t: &Tokens) -> Theme {
    let palette = Palette {
        background: t.sheet,
        text: t.ink,
        primary: t.ink,
        success: t.ink,
        warning: t.ink,
        danger: t.error,
    };
    Theme::custom(name, palette)
}

/// Every set of roles by name, for tests that hold in each.
#[cfg(test)]
pub(crate) fn themes() -> [(&'static str, &'static Tokens); 4] {
    [
        ("dark", &DARK),
        ("dark card", &DARK_CARD),
        ("light", &LIGHT),
        ("light well", &LIGHT_WELL),
    ]
}

#[cfg(test)]
mod tests {
    use ferrocull_core::ColorLabel;
    use iced::Color;

    use super::{COLOR_LABELS, Tokens, colors, themes};

    /// HSV hue (degrees) and saturation of a color, for asserting a label's hue
    /// still matches its XMP name.
    #[expect(
        clippy::float_cmp,
        reason = "channel/max equality picks the dominant hue channel; values are exact copies, not computed"
    )]
    fn hue_sat(c: Color) -> (f32, f32) {
        let (r, g, b) = (c.r, c.g, c.b);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let sat = if max == 0.0 { 0.0 } else { delta / max };
        if delta == 0.0 {
            return (0.0, sat);
        }
        let mut hue = 60.0
            * if max == r {
                ((g - b) / delta).rem_euclid(6.0)
            } else if max == g {
                (b - r) / delta + 2.0
            } else {
                (r - g) / delta + 4.0
            };
        if hue < 0.0 {
            hue += 360.0;
        }
        (hue, sat)
    }

    fn assert_contrast(floor: f32, theme: &str, pairs: &[(&str, Color, Color)]) {
        for &(name, ink, ground) in pairs {
            let ratio = ink.relative_contrast(ground);
            assert!(
                ratio >= floor,
                "{theme}: {name} reads {ratio:.2}:1, under {floor}:1"
            );
        }
    }

    #[test]
    #[expect(
        clippy::unneeded_field_pattern,
        reason = "`..` would let a new role go unchecked"
    )]
    fn every_surface_and_ink_is_a_true_grey() {
        for (theme, t) in themes() {
            let &Tokens {
                is_light: _,
                table,
                mount,
                mount_hover,
                mount_focus,
                sheet,
                well,
                control,
                hover,
                pressed,
                selected,
                selected_row,
                floating,
                floating_hover,
                line,
                field,
                ink,
                ink_secondary,
                ink_on_table,
                ink_secondary_on_table,
                focus,
                amber_ink: _,
                tagged: _,
                error: _,
            } = t;
            for color in [
                table,
                mount,
                mount_hover,
                mount_focus,
                sheet,
                well,
                control,
                hover,
                pressed,
                selected,
                selected_row,
                floating,
                floating_hover,
                line,
                field,
                ink,
                ink_secondary,
                ink_on_table,
                ink_secondary_on_table,
                focus,
            ] {
                let [r, g, b, _] = color.into_rgba8();
                assert!(r == g && g == b, "{theme}: {color:?} is tinted");
            }
        }
    }

    /// Every ink on every ground it is drawn on.
    #[test]
    fn text_clears_the_contrast_floor() {
        for (theme, t) in themes() {
            assert_contrast(
                4.5,
                theme,
                &[
                    ("ink on sheet", t.ink, t.sheet),
                    ("ink on control", t.ink, t.control),
                    ("ink on hover", t.ink, t.hover),
                    ("ink on pressed", t.ink, t.pressed),
                    ("ink on selected", t.ink, t.selected),
                    ("ink on selected hover", t.ink, t.selected_hover()),
                    ("ink on well", t.ink, t.well),
                    ("ink on field", t.ink, t.field),
                    ("ink on a card", t.ink, t.floating),
                    ("ink on a menu's hover", t.ink, t.floating_hover),
                    ("secondary ink on sheet", t.ink_secondary, t.sheet),
                    ("secondary ink on well", t.ink_secondary, t.well),
                    ("secondary ink on a card", t.ink_secondary, t.floating),
                    ("ink on table", t.ink_on_table, t.table),
                    ("ink on mount", t.ink_on_table, t.mount),
                    ("secondary ink on table", t.ink_secondary_on_table, t.table),
                    ("amber ink on sheet", t.amber_ink, t.sheet),
                    ("error on sheet", t.error, t.sheet),
                    ("error on a card", t.error, t.floating),
                    ("error on well", t.error, t.well),
                    ("ink on a tagged caption", t.ink, t.tagged),
                    ("ink on a hovered mount", t.ink_on_table, t.mount_hover),
                    ("ink on a focused mount", t.ink_on_table, t.mount_focus),
                    (
                        "a rejected name on mount",
                        t.ink_secondary_on_table,
                        t.mount,
                    ),
                    (
                        "a rejected name on a hovered mount",
                        t.ink_secondary_on_table,
                        t.mount_hover,
                    ),
                    (
                        "a rejected name on a focused mount",
                        t.ink_secondary_on_table,
                        t.mount_focus,
                    ),
                ],
            );
        }
        assert_contrast(
            4.5,
            "both",
            &[
                ("ink on amber", colors::ON_ACCENT, colors::ACCENT),
                (
                    "ink on hovered amber",
                    colors::ON_ACCENT,
                    colors::ACCENT_HOVER,
                ),
                (
                    "ink on pressed amber",
                    colors::ON_ACCENT,
                    colors::ACCENT_PRESSED,
                ),
            ],
        );
    }

    #[test]
    fn marks_clear_the_contrast_floor() {
        for (theme, t) in themes() {
            assert_contrast(
                3.0,
                theme,
                &[
                    ("focus on table", t.focus, t.table),
                    ("focus on sheet", t.focus, t.sheet),
                    ("focus on field", t.focus, t.field),
                    ("focus on control", t.focus, t.control),
                    ("focus on hover", t.focus, t.hover),
                    ("focus on pressed", t.focus, t.pressed),
                    ("focus on selected", t.focus, t.selected),
                    ("focus on selected hover", t.focus, t.selected_hover()),
                    ("focus on well", t.focus, t.well),
                    ("focus on a card", t.focus, t.floating),
                    ("focus on a menu's hover", t.focus, t.floating_hover),
                    ("line on field", t.line, t.field),
                    ("line on sheet", t.line, t.sheet),
                    ("amber ink on table", t.amber_ink, t.table),
                    ("amber ink on mount", t.amber_ink, t.mount),
                    ("amber ink on a tagged caption", t.amber_ink, t.tagged),
                    ("error on mount", t.error, t.mount),
                    ("error on a focused mount", t.error, t.mount_focus),
                    ("error on a tagged caption", t.error, t.tagged),
                    ("error on hover", t.error, t.hover),
                    ("error on pressed", t.error, t.pressed),
                ],
            );
        }
    }

    /// Guards against the color-label palette drifting out of correspondence
    /// with the XMP names. Each chromatic label must land in a hue window; the
    /// achromatic Gray label is asserted by low saturation instead.
    #[test]
    fn dark_labels_match_their_xmp_names() {
        // Inclusive hue windows per XMP name; wide enough for aesthetic tuning,
        // narrow enough that a swapped hue (e.g. teal ~180°) fails.
        let windows: &[(ColorLabel, f32, f32)] = &[
            (ColorLabel::Red, 350.0, 15.0),   // wraps 0°
            (ColorLabel::Orange, 12.0, 34.0), // between red and gold
            (ColorLabel::Yellow, 35.0, 60.0), // "Gold" display hue
            (ColorLabel::Green, 100.0, 165.0),
            (ColorLabel::Blue, 190.0, 235.0),
            (ColorLabel::Purple, 255.0, 300.0),
        ];
        for &(label, lo, hi) in windows {
            let (hue, _) = hue_sat(COLOR_LABELS[u8::from(label) as usize]);
            let ok = if lo > hi {
                hue >= lo || hue <= hi
            } else {
                hue >= lo && hue <= hi
            };
            assert!(
                ok,
                "{}: hue {hue:.1}° outside [{lo}, {hi}]",
                label.xmp_str()
            );
        }

        // Gray is achromatic — it must read as a neutral, not a chromatic label.
        let (_, gray_sat) = hue_sat(COLOR_LABELS[u8::from(ColorLabel::Gray) as usize]);
        assert!(
            gray_sat < 0.2,
            "Gray saturation {gray_sat:.3} too high to read as a neutral"
        );
    }
}
