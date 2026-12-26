use iced::{
    Element, Fill, Length,
    widget::{Space, button, center, column, container, opaque, row, scrollable, text},
};

use super::modal_scrim;
use crate::{messages::Message, styles, theme::spacing};

/// A key-cap pill carrying mono key text for the shortcut overlay.
fn keycap(label: &'static str) -> Element<'static, Message> {
    container(text(label).size(11).font(crate::fonts::MONO))
        .padding([1, 5])
        .style(styles::keycap)
        .into()
}

/// One shortcut line: a fixed-width run of key caps followed by its description.
fn shortcut_row(keys: &[&'static str], desc: &'static str) -> Element<'static, Message> {
    let palette = crate::theme::palette();
    let caps = row(keys.iter().map(|k| keycap(k))).spacing(spacing::XS);
    row![
        container(caps).width(Length::Fixed(120.0)),
        text(desc).size(12).color(palette.background.base.text),
    ]
    .spacing(spacing::SM)
    .align_y(iced::Alignment::Center)
    .into()
}

/// A titled group of shortcut lines for one column of the overlay.
fn shortcut_group(
    title: &'static str,
    rows: Vec<Element<'static, Message>>,
) -> Element<'static, Message> {
    let palette = crate::theme::palette();
    let mut items: Vec<Element<'static, Message>> = Vec::with_capacity(rows.len() + 1);
    items.push(
        text(title)
            .size(11)
            .color(palette.background.weak.text)
            .into(),
    );
    items.extend(rows);
    column(items).spacing(spacing::XS).into()
}

/// Keyboard-shortcut reference overlay (`?` / F1). Documents the real current
/// bindings — every key here is verified against the handlers in `keys`, and
/// the wheel rows against `handle_grid_wheel`/`handle_thumbnail_size_wheel`.
pub(super) fn shortcuts_overlay() -> Element<'static, Message> {
    let palette = crate::theme::palette();

    let navigate = shortcut_group(
        "NAVIGATE",
        vec![
            shortcut_row(
                &["\u{2190}", "\u{2192}", "\u{2191}", "\u{2193}"],
                "Move focus",
            ),
            shortcut_row(&["PgUp", "PgDn"], "Move focus a page"),
            shortcut_row(&["Home", "End"], "First / last item"),
            shortcut_row(&["Wheel"], "Scroll the grid"),
            shortcut_row(&["Ctrl", "Wheel"], "Thumbnail size"),
            shortcut_row(&["Space", "Enter"], "Open preview"),
        ],
    );

    let rate = shortcut_group(
        "RATE & LABEL",
        vec![
            shortcut_row(&["0", "\u{2013}", "5"], "Set star rating"),
            shortcut_row(&["X"], "Reject / un-reject"),
            shortcut_row(&["Ctrl", "0", "\u{2013}", "7"], "Set color label"),
            text(
                "digits rate — in Photo Mechanic they set color class; \
                 Ctrl+0–7 set color labels here",
            )
            .size(11)
            .color(palette.background.weak.text)
            .into(),
        ],
    );

    let tag = shortcut_group(
        "TAG",
        vec![
            shortcut_row(&["T"], "Toggle tag"),
            shortcut_row(&["+", "\u{2212}"], "Tag / untag"),
            shortcut_row(&["Shift", "Click"], "Range-tag to here"),
            shortcut_row(&["Shift", "\u{2190}\u{2192}\u{2191}\u{2193}"], "Extend tag"),
            shortcut_row(&["Ctrl", "A", "/", "D"], "Tag all / untag all"),
            shortcut_row(&["Ctrl", "Click"], "Toggle one tag"),
        ],
    );

    let bursts = shortcut_group(
        "BURSTS",
        vec![shortcut_row(&["B"], "Collapse / expand burst")],
    );

    let compare = shortcut_group(
        "COMPARE & PREVIEW",
        vec![
            shortcut_row(&["H", "V"], "Compare side-by-side / stacked"),
            shortcut_row(&["G"], "Promote candidate"),
            shortcut_row(&["O"], "Exit compare"),
            shortcut_row(&["L"], "Lock synced zoom/pan"),
            shortcut_row(&["Z"], "Reset zoom"),
            shortcut_row(&["I"], "Show / hide the info strip"),
            shortcut_row(&["Tab"], "Switch active pane"),
        ],
    );

    let general = shortcut_group(
        "GENERAL",
        vec![
            shortcut_row(&["Ctrl", "Z"], "Undo"),
            shortcut_row(&["Ctrl", "Shift", "Z"], "Redo"),
            shortcut_row(&["Ctrl", ","], "Settings"),
            shortcut_row(&["?", "F1"], "This help"),
            shortcut_row(&["Esc"], "Close / clear focus"),
        ],
    );

    let left = column![navigate, rate, tag].spacing(spacing::LG);
    let right = column![bursts, compare, general].spacing(spacing::LG);
    let columns =
        row![container(left).width(Fill), container(right).width(Fill),].spacing(spacing::LG);

    let close_btn = button(text("Close").size(12))
        .padding([6, 16])
        .style(styles::secondary_button)
        .on_press(Message::ToggleShortcuts);

    let interior = column![
        text("Keyboard Shortcuts")
            .size(16)
            .color(palette.background.base.text),
        scrollable(columns).height(Fill),
        row![Space::new().width(Fill), close_btn],
    ]
    .spacing(spacing::LG);

    let card = container(interior)
        .width(Length::Fixed(720.0))
        .height(Length::Fixed(560.0))
        .padding(spacing::LG)
        .style(styles::settings_card);

    modal_scrim(center(opaque(card)), Message::ToggleShortcuts)
}
