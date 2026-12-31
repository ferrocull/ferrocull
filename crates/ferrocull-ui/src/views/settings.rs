//! The settings card's content: appearance, motion, thumbnails and the cache.
//! The card around it is composed by `app::window`.

use ferrocull_core::ThemePreference;
use iced::{
    Alignment, Element, Fill,
    widget::{Space, column, row, text},
};

use crate::{
    app::SettingsState,
    kit,
    messages::settings::Message,
    theme::{Surface, spacing},
};

/// Selectable grid thumbnail resolutions (longest edge, in pixels).
const THUMBNAIL_RESOLUTIONS: [u32; 2] = [256, 512];

/// What a change of the caches has to wait for.
#[derive(Clone, Copy)]
pub(crate) struct Busy {
    pub(crate) scan: bool,
    pub(crate) cache_move: bool,
}

/// Every setting on one page. The two that rebuild or move files ask before they
/// do it, in place.
pub(crate) fn settings(
    state: &SettingsState,
    theme: ThemePreference,
    reduce_motion: bool,
    thumbnail_resolution: u32,
    cache_display: String,
    busy: Busy,
) -> Element<'static, Message> {
    let themes = kit::choices(ThemePreference::ALL.map(|preference| {
        kit::choice(
            text(preference.to_string()).size(kit::TEXT),
            preference == theme,
        )
        .on_press(Message::ThemeChanged(preference))
        .into()
    }));
    let motion = kit::on_off(
        text("Reduce motion").size(kit::TEXT),
        reduce_motion,
        Some(Message::ReduceMotionToggled),
    );

    let shown_resolution = state
        .pending_thumbnail_resolution
        .unwrap_or(thumbnail_resolution);
    let resolutions = kit::choices(THUMBNAIL_RESOLUTIONS.map(|resolution| {
        kit::choice(
            text(format!("{resolution} px")).size(kit::TEXT),
            resolution == shown_resolution,
        )
        .on_press(Message::ThumbnailResolutionSelected(resolution))
        .into()
    }));
    let appearance = column![
        control_row("Appearance", themes),
        kit::note("Auto follows your system's light or dark setting."),
        kit::flush(motion),
    ]
    .spacing(spacing::SM);
    let mut thumb_section = column![
        control_row("Thumbnail resolution", resolutions),
        kit::note("512 px is sharper at large thumbnail sizes, and takes more disk space."),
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
            busy.scan,
            "Waiting for the current scan to finish\u{2026}",
        ));
    }

    let location = kit::well(kit::body(cache_display).wrapping(text::Wrapping::WordOrGlyph))
        .padding([5.0, spacing::SM])
        .width(Fill);
    let browse = kit::button("Browse\u{2026}", Surface::Card).on_press(Message::BrowseCacheDir);

    let mut cache_section = column![
        kit::body("Cache location"),
        row![location, browse]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        kit::note("Holds thumbnails and previews. Changing it moves the files."),
    ]
    .spacing(spacing::SM);

    if let Some(pending) = &state.pending_cache_dir {
        let note = if busy.cache_move {
            "Moving cache\u{2026}"
        } else {
            "Waiting for the current scan to finish\u{2026}"
        };
        cache_section = cache_section.push(confirm_callout(
            format!("Move the cache to {}?", pending.display()),
            "Move",
            Message::ConfirmCacheDir,
            Message::CancelCacheDir,
            busy.scan || busy.cache_move,
            note,
        ));
    }

    // Wider than the space inside a group, so the gap alone parts them.
    column![appearance, thumb_section, cache_section]
        .spacing(1.5 * spacing::LG)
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
    let cancel = kit::quiet(text("Cancel").size(kit::TEXT)).on_press(cancel_msg);
    let note = disabled.then(|| kit::note(disabled_note));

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
