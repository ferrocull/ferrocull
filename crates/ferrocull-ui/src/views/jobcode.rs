use iced::{Element, widget::column};

use crate::{
    kit,
    messages::destination::Message,
    theme::{Surface, spacing},
};

pub(crate) fn jobcode_panel<'a>(current_code: &str, history: &'a [String]) -> Element<'a, Message> {
    let input = column![
        kit::heading("Job Code"),
        kit::field("e.g. CLIENT-001", current_code).on_input(Message::JobCodeChanged),
    ]
    .spacing(spacing::XS);

    let recent = (!history.is_empty()).then(|| {
        let codes = column(history.iter().map(|code| {
            kit::list_row(kit::body(code), false, Surface::Sheet)
                .on_press(Message::JobCodeSelected(code.clone()))
                .into()
        }));
        column![
            kit::inset(kit::label("Recent")),
            kit::capped_scroll(codes, 150.0),
        ]
        .spacing(2)
    });

    column![kit::inset(input), recent]
        .spacing(spacing::SM)
        .into()
}
