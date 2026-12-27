use ferrocull_core::{Pattern, RenderContext};
use iced::{
    Element, Fill,
    widget::{Space, column, row, text},
};
use jiff::{
    civil::{Date, Time},
    tz::TimeZone,
};

use crate::{
    fonts::MONO,
    kit,
    messages::destination::Message,
    theme::{height, spacing},
};

/// Built-in starter patterns offered in every field's preset picker.
const BUILTIN_PRESETS: &[&str] = &[
    "{YYYY}/{MM}/{DD}/{filename}.{ext}",
    "{YYYY}/{YYYY}-{MM}-{DD}/{filename}.{ext}",
    "{YYYY}-{MM}-{DD}/{filename}.{ext}",
    "{jobcode}/{YYYY}{MM}{DD}/{filename}.{ext}",
    "{YYYY}/{MM}/{filename}.{ext}",
    "{camera_model}/{YYYY}-{MM}-{DD}/{filename}.{ext}",
    "{YYYY}{MM}{DD}_{seq}.{ext}",
];

/// One-line reference of every token the pattern engine understands.
const TOKEN_REFERENCE: &str = "{YYYY} {MM} {DD} {HH} {MIN} {SS} {filename} {ext} {EXT} {seq} {camera_make} {camera_model} {jobcode} {iso} {aperture} {shutter} {focal}";

fn sample_context(today: Date) -> RenderContext {
    RenderContext {
        datetime: TimeZone::UTC
            .to_timestamp(today.to_datetime(Time::midnight()))
            .expect("midnight of today in timestamp range"),
        filename: String::from("IMG_1234"),
        extension: String::from("jpg"),
        camera_make: Some(String::from("Canon")),
        camera_model: Some(String::from("EOS R5")),
        sequence: 1,
        iso: Some(400),
        aperture: Some(2.8),
        shutter: Some(1.0 / 500.0),
        focal_length: Some(50.0),
        job_code: None,
    }
}

/// Preset options for a field: saved patterns first, then built-ins not already
/// saved (deduped).
fn preset_options(saved_patterns: &[String]) -> Vec<String> {
    let mut options: Vec<String> = saved_patterns.to_vec();
    options.extend(
        BUILTIN_PRESETS
            .iter()
            .filter(|&&preset| !saved_patterns.iter().any(|p| p == preset))
            .map(|&preset| preset.to_owned()),
    );
    options
}

fn pattern_field(
    label: &'static str,
    value: &str,
    parsed: &Result<Pattern, impl std::fmt::Display>,
    saved_patterns: &[String],
    on_input: fn(String) -> Message,
) -> Element<'static, Message> {
    // An empty or broken pattern isn't worth persisting: no save toggle, but
    // hold the slot so the header height doesn't jump when it appears.
    let save_toggle: Element<'static, Message> = if value.is_empty() || parsed.is_err() {
        Space::new().into()
    } else {
        let saved = saved_patterns.iter().any(|p| p == value);
        kit::quiet(text(if saved { "Forget" } else { "Save" }).size(kit::TEXT))
            .on_press(Message::PatternSaveToggled(value.to_owned()))
            .into()
    };

    let header = row![kit::label(label), Space::new().width(Fill), save_toggle]
        .height(height::CONTROL)
        .align_y(iced::Alignment::Center);
    let field = kit::field_with_menu(
        BUILTIN_PRESETS[0],
        value,
        preset_options(saved_patterns),
        on_input,
    );
    let error = parsed.as_ref().err().map(|e| kit::error(e.to_string()));

    column![header, field, error].spacing(2).into()
}

fn preview_row(
    label: &'static str,
    source: &'static str,
    parsed: Result<Pattern, impl std::fmt::Display>,
    ctx: &RenderContext,
) -> Element<'static, Message> {
    let rendered: Element<'static, Message> = match parsed {
        Ok(pattern) => kit::body(pattern.render(ctx)).size(11).font(MONO).into(),
        Err(e) => kit::error(e.to_string()).into(),
    };
    column![
        row![kit::note(label), kit::note(source).font(MONO)].spacing(spacing::XS),
        rendered,
    ]
    .spacing(2)
    .into()
}

pub(crate) fn rename_panel(
    photo_pattern: &str,
    video_pattern: &str,
    saved_patterns: &[String],
    today: Date,
) -> Element<'static, Message> {
    let photo_parsed = Pattern::parse(photo_pattern);
    let video_parsed = Pattern::parse(video_pattern);

    let photo_section = pattern_field(
        "Photo Pattern",
        photo_pattern,
        &photo_parsed,
        saved_patterns,
        Message::PhotoPatternChanged,
    );
    let video_section = pattern_field(
        "Video Pattern",
        video_pattern,
        &video_parsed,
        saved_patterns,
        Message::VideoPatternChanged,
    );

    // Read token by token while composing a pattern, not glanced at like a
    // label, so it carries the body size rather than the label size.
    let token_reference = kit::label(TOKEN_REFERENCE).font(MONO);

    let photo_ctx = sample_context(today);
    let mut video_ctx = sample_context(today);
    "MVI_0001".clone_into(&mut video_ctx.filename);
    "mov".clone_into(&mut video_ctx.extension);

    let preview_section = column![
        kit::label("Preview"),
        kit::well(
            column![
                preview_row("Photo", "IMG_1234.jpg", photo_parsed, &photo_ctx),
                preview_row("Video", "MVI_0001.mov", video_parsed, &video_ctx),
            ]
            .spacing(spacing::SM)
        )
        .width(Fill),
    ]
    .spacing(spacing::XS);

    kit::inset(
        column![
            photo_section,
            video_section,
            token_reference,
            preview_section
        ]
        .spacing(spacing::SM),
    )
    .into()
}
