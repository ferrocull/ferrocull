use iced::{
    Element, Fill, Length,
    widget::{column, container, row, text},
};

use super::window::{dialog, dialog_header};
use crate::{
    kit,
    messages::Message,
    styles,
    theme::{spacing, tokens},
};

/// A key cap carrying mono key text for the shortcut overlay.
fn keycap(label: &'static str) -> Element<'static, Message> {
    container(text(label).size(11).font(crate::fonts::MONO))
        .padding([1, 5])
        .style(|_| styles::keycap(tokens()))
        .into()
}

/// One shortcut line: a fixed-width run of key caps followed by its description.
fn shortcut_row(keys: &[&'static str], desc: &'static str) -> Element<'static, Message> {
    let caps = row(keys.iter().map(|k| keycap(k))).spacing(spacing::XS);
    row![
        container(caps).width(Length::Fixed(120.0)),
        text(desc).size(kit::TEXT),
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
    let mut items: Vec<Element<'static, Message>> = Vec::with_capacity(rows.len() + 1);
    items.push(kit::heading(title).into());
    items.extend(rows);
    column(items).spacing(spacing::XS).into()
}

/// Keyboard-shortcut reference overlay (`?` / F1). Documents the real current
/// bindings — every key here is verified against the handlers in `keys`, and
/// the wheel rows against `handle_grid_wheel`/`handle_thumbnail_size_wheel`.
pub(super) fn shortcuts_overlay(shown: f32) -> Element<'static, Message> {
    let navigate = shortcut_group(
        "Navigate",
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
        "Rate & label",
        vec![
            shortcut_row(&["0", "\u{2013}", "5"], "Set star rating"),
            shortcut_row(&["X"], "Reject / un-reject"),
            shortcut_row(&["Ctrl", "0", "\u{2013}", "7"], "Set color label"),
            kit::note(
                "In Photo Mechanic digits set the color class. \
                 Here they rate, and Ctrl+0 to 7 set the color label.",
            )
            .into(),
        ],
    );

    let tag = shortcut_group(
        "Tag",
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
        "Bursts",
        vec![shortcut_row(&["B"], "Collapse / expand burst")],
    );

    let compare = shortcut_group(
        "Compare & preview",
        vec![
            shortcut_row(&["H", "V"], "Compare side-by-side / stacked"),
            shortcut_row(&["G"], "Promote candidate"),
            shortcut_row(&["O"], "Exit compare"),
            shortcut_row(&["L"], "Lock scrolling"),
            shortcut_row(&["Z"], "Reset zoom"),
            shortcut_row(&["I"], "Show / hide the info strip"),
            shortcut_row(&["Tab"], "Switch active pane"),
        ],
    );

    let controls = shortcut_group(
        "Controls",
        vec![
            shortcut_row(&["Tab"], "Next button in the bars"),
            shortcut_row(&["Shift", "Tab"], "Previous button"),
            shortcut_row(&["Space", "Enter"], "Press it"),
            shortcut_row(
                &["\u{2190}", "\u{2192}", "\u{2191}", "\u{2193}"],
                "Move in a menu or a dialog",
            ),
        ],
    );

    let general = shortcut_group(
        "General",
        vec![
            shortcut_row(&["Ctrl", "Z"], "Undo"),
            shortcut_row(&["Ctrl", "Shift", "Z"], "Redo"),
            shortcut_row(&["Ctrl", "G"], "Show / hide ingest"),
            shortcut_row(&["Ctrl", ","], "Settings"),
            shortcut_row(&["?", "F1"], "This help"),
            shortcut_row(&["Esc"], "Close / clear focus"),
        ],
    );

    let left = column![navigate, rate, tag, bursts].spacing(spacing::LG);
    let right = column![compare, controls, general].spacing(spacing::LG);
    let columns =
        row![container(left).width(Fill), container(right).width(Fill),].spacing(spacing::LG);

    let close = Message::ToggleShortcuts;
    let card = column![
        dialog_header("Keyboard Shortcuts", close.clone()),
        kit::scroll(columns).spacing(spacing::XS),
    ]
    .spacing(spacing::MD)
    .width(Length::Fixed(720.0));

    dialog(card, close, shown)
}
