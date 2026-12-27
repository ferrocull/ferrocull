//! Settings popup card: a category rail plus the per-category panes for app
//! preferences (appearance, storage). The scrim, centering, and click-outside
//! dismissal are composed by `app::settings_overlay`; this module owns only the
//! card's interior.

use ferrocull_core::ThemePreference;
use iced::{
    Alignment, Element, Fill,
    widget::{Space, column, row, text},
};

use crate::{
    app::SettingsState,
    kit,
    messages::settings::{Category, Message},
    theme::{Surface, spacing},
};

/// Selectable grid thumbnail resolutions (longest edge, in pixels).
const THUMBNAIL_RESOLUTIONS: [u32; 2] = [256, 512];

/// The left category rail.
pub(crate) fn rail(selected: Category) -> Element<'static, Message> {
    let items = Category::ALL.into_iter().map(|category| {
        kit::list_row(
            text(category.label()).size(12),
            category == selected,
            Surface::Card,
        )
        .on_press(Message::SelectCategory(category))
        .into()
    });
    column(items).spacing(2).width(150).into()
}

/// Appearance pane: theme preference.
pub(crate) fn appearance_pane(theme: ThemePreference) -> Element<'static, Message> {
    let picker = kit::drop_down(ThemePreference::ALL, theme, Message::ThemeChanged);

    column![
        kit::heading("Theme"),
        control_row("Appearance", picker),
        kit::note("Auto follows your system light or dark setting."),
    ]
    .spacing(spacing::SM)
    .into()
}

/// Storage pane: thumbnail resolution and cache location, each with an inline
/// confirmation before its destructive change commits.
pub(crate) fn storage_pane(
    state: &SettingsState,
    thumbnail_resolution: u32,
    cache_display: String,
    scan_in_flight: bool,
) -> Element<'static, Message> {
    let shown_resolution = state
        .pending_thumbnail_resolution
        .unwrap_or(thumbnail_resolution);
    let resolution_picker = kit::drop_down(
        THUMBNAIL_RESOLUTIONS,
        shown_resolution,
        Message::ThumbnailResolutionSelected,
    );

    let mut thumb_section = column![
        kit::heading("Thumbnail resolution"),
        control_row("Resolution (px)", resolution_picker),
        kit::note(
            "Higher resolution sharpens the grid on high-DPI displays and at the largest \
             thumbnail sizes, and uses more disk.",
        ),
    ]
    .spacing(spacing::SM);

    if let Some(pending) = state.pending_thumbnail_resolution {
        thumb_section = thumb_section.push(confirm_callout(
            format!(
                "Rebuild thumbnails at {pending} px? This clears the thumbnail cache and regenerates it."
            ),
            "Apply",
            Message::ConfirmThumbnailResolution,
            Message::CancelThumbnailResolution,
            scan_in_flight,
            "Waiting for the current scan to finish\u{2026}",
        ));
    }

    let location = kit::well(kit::body(cache_display).wrapping(text::Wrapping::WordOrGlyph))
        .padding([5.0, spacing::SM])
        .width(Fill);
    let browse = kit::button("Browse\u{2026}", Surface::Card).on_press(Message::BrowseCacheDir);

    let mut cache_section = column![
        kit::heading("Cache location"),
        row![location, browse]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        kit::note("Thumbnails and previews live here. Changing it moves the existing files."),
    ]
    .spacing(spacing::SM);

    if let Some(pending) = &state.pending_cache_dir {
        let busy = scan_in_flight || state.cache_move_in_flight;
        let note = if state.cache_move_in_flight {
            "Moving cache\u{2026}"
        } else {
            "Waiting for the current scan to finish\u{2026}"
        };
        cache_section = cache_section.push(confirm_callout(
            format!("Move the cache to {}?", pending.display()),
            "Move",
            Message::ConfirmCacheDir,
            Message::CancelCacheDir,
            busy,
            note,
        ));
    }

    // Twice the space inside a section, so the gap alone parts the two.
    column![thumb_section, cache_section]
        .spacing(2.0 * spacing::LG)
        .into()
}

/// A label on the left, its control pushed to the right.
fn control_row(
    label: &'static str,
    control: impl Into<Element<'static, Message>>,
) -> Element<'static, Message> {
    row![kit::body(label), Space::new().width(Fill), control.into()]
        .align_y(Alignment::Center)
        .spacing(spacing::MD)
        .into()
}

/// Asks before a destructive change. `disabled` greys the apply action and
/// shows `disabled_note` instead of committing.
fn confirm_callout(
    prompt: String,
    apply_label: &'static str,
    apply_msg: Message,
    cancel_msg: Message,
    disabled: bool,
    disabled_note: &'static str,
) -> Element<'static, Message> {
    let apply =
        kit::button(apply_label, Surface::Well).on_press_maybe((!disabled).then_some(apply_msg));
    let cancel = kit::quiet(text("Cancel").size(12)).on_press(cancel_msg);
    let note = disabled.then(|| kit::warning(disabled_note));

    kit::well(
        column![
            kit::body(prompt),
            row![apply, cancel].spacing(spacing::XS),
            note
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Fill)
    .into()
}
