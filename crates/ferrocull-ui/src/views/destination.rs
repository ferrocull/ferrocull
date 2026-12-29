use iced::{
    Element,
    widget::{column, row},
};

use crate::{
    kit,
    messages::destination::Message,
    theme::{Surface, spacing},
};

pub(crate) fn destination_panel(photos_dest: &str, videos_dest: &str) -> Element<'static, Message> {
    let photos_section = dest_section(
        "Photos",
        "~/Pictures",
        photos_dest,
        Message::PhotosDestChanged,
        Message::BrowsePhotosDest,
    );
    let videos_section = dest_section(
        "Videos",
        "~/Videos",
        videos_dest,
        Message::VideosDestChanged,
        Message::BrowseVideosDest,
    );

    kit::inset(column![photos_section, videos_section].spacing(spacing::SM)).into()
}

fn dest_section(
    label: &'static str,
    placeholder: &'static str,
    value: &str,
    on_change: fn(String) -> Message,
    on_browse: Message,
) -> Element<'static, Message> {
    column![
        kit::label(label),
        row![
            kit::field(placeholder, value).on_input(on_change),
            kit::button("Browse\u{2026}", Surface::Sheet).on_press(on_browse),
        ]
        .spacing(spacing::XS),
    ]
    .spacing(spacing::XS)
    .into()
}
