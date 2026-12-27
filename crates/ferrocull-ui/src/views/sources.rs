//! Source panel with storage indicators.

use std::{collections::BTreeSet, path::PathBuf};

use ferrocull_devices::{Filesystem, Source};
use iced::{
    Center, Element, Fill,
    widget::{Space, column, row, text},
};

use crate::{
    icons, kit,
    messages::sources::Message,
    styles,
    theme::{Surface, spacing},
};

pub(crate) fn sources_panel(
    sources: &[Source],
    selected: &BTreeSet<PathBuf>,
) -> Element<'static, Message> {
    let source_list: Element<'static, Message> = if sources.is_empty() {
        kit::inset(kit::note("No sources detected"))
            .padding([spacing::SM, spacing::SM])
            .into()
    } else {
        column(sources.iter().map(|source| {
            let path = source.path();
            let (toggle_msg, action) = match source {
                Source::Storage(s) if s.filesystem == Filesystem::Unmounted => (
                    None,
                    Some(Action {
                        label: "Mount",
                        message: Message::MountStorage(s.device_path.clone()),
                    }),
                ),
                // Media the OS cannot read offers nothing to scan and cannot be
                // mounted, so unmounting it is the only action left.
                Source::Storage(s) if s.filesystem == Filesystem::Unreadable => (
                    None,
                    Some(Action {
                        label: "Unmount",
                        message: Message::UnmountStorage(s.device_path.clone()),
                    }),
                ),
                Source::Storage(s) => (
                    Some(Message::SourceToggled(path.to_path_buf())),
                    Some(Action {
                        label: "Unmount",
                        message: Message::UnmountStorage(s.device_path.clone()),
                    }),
                ),
                _ => (Some(Message::SourceToggled(path.to_path_buf())), None),
            };
            let is_selected = toggle_msg.is_some() && selected.contains(path);
            source_row(source, is_selected, toggle_msg, action)
        }))
        .spacing(spacing::SM)
        .into()
    };

    let actions = row![
        kit::button("Add Directory\u{2026}", Surface::Sheet).on_press(Message::AddDirectoryClicked),
        Space::new().width(Fill),
        kit::quiet(text("Refresh").size(kit::TEXT)).on_press(Message::RefreshSources),
    ];

    column![source_list, kit::inset(actions)]
        .spacing(spacing::MD)
        .into()
}

struct Action {
    label: &'static str,
    message: Message,
}

fn source_row(
    source: &Source,
    is_selected: bool,
    on_toggle: Option<Message>,
    action: Option<Action>,
) -> Element<'static, Message> {
    let (icon, name, subtitle, storage) = match source {
        Source::Storage(s) => (
            icons::storage_source(),
            s.name.clone(),
            s.mount_point().map_or_else(
                || s.device_path.display().to_string(),
                |mp| mp.display().to_string(),
            ),
            s.total_bytes.zip(s.used_bytes),
        ),
        Source::Camera(c) => (icons::camera_source(), c.name.clone(), c.port.clone(), None),
        Source::Directory(p) => (
            icons::directory_source(),
            p.file_name().map_or_else(
                || "Directory".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            ),
            p.display().to_string(),
            None,
        ),
    };

    let label = row![
        icon.size(14),
        text(name).size(kit::TEXT).wrapping(text::Wrapping::None)
    ]
    .spacing(spacing::SM)
    .align_y(Center);
    // The check box of an on/off control starts where the panel's text does.
    // A source with nothing to scan keeps its name there instead.
    let title: Element<'static, Message> = match on_toggle {
        Some(on_toggle) => kit::on_off(label, is_selected, Some(on_toggle))
            .width(Fill)
            .clip(true)
            .into(),
        None => kit::inset(label).width(Fill).clip(true).into(),
    };
    let action =
        action.map(|action| kit::button(action.label, Surface::Sheet).on_press(action.message));
    let header = row![title, action]
        .align_y(Center)
        .padding(iced::padding::right(spacing::SM));

    // Details sit outside the header row so they span the panel's full width
    // instead of being boxed into the column right of the check box and icon.
    let (size, meter) = storage.map_or((None, None), |(total, used)| {
        (
            Some(kit::note(format_storage(used, total)).wrapping(text::Wrapping::None)),
            Some(kit::progress(
                storage_ratio(used, total),
                styles::Progress::Neutral,
            )),
        )
    });
    let path = row![
        kit::note(subtitle)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
        size,
    ]
    .spacing(spacing::SM)
    .align_y(Center);

    column![
        header,
        kit::inset(column![path, meter].spacing(spacing::XS))
    ]
    .spacing(2)
    .into()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "display-only ratio, precision irrelevant"
)]
fn storage_ratio(used: u64, total: u64) -> f32 {
    if total > 0 {
        (used as f32) / (total as f32)
    } else {
        0.0
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "display-only formatting, precision irrelevant"
)]
fn format_storage(used: u64, total: u64) -> String {
    fn fmt_bytes(bytes: u64) -> String {
        const GB: u64 = 1024 * 1024 * 1024;
        const MB: u64 = 1024 * 1024;
        if bytes >= GB {
            format!("{:.1} GB", bytes as f64 / GB as f64)
        } else {
            format!("{:.0} MB", bytes as f64 / MB as f64)
        }
    }
    format!("{} / {}", fmt_bytes(used), fmt_bytes(total))
}
