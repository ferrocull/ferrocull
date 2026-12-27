use iced::{
    Element,
    widget::{column, text},
};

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
            let label = text(code)
                .size(kit::TEXT)
                .wrapping(text::Wrapping::WordOrGlyph);
            kit::list_row(label, false, Surface::Sheet)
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

#[cfg(test)]
mod tests {
    use iced::{Size, advanced::layout::Node};

    use super::jobcode_panel;
    use crate::{
        headless::{lay_out, renderer},
        theme::height,
    };

    /// The deepest bottom edge of anything laid out inside `node`.
    fn content_bottom(node: &Node) -> f32 {
        node.children()
            .iter()
            .map(|child| child.bounds().y + child.bounds().height.max(content_bottom(child)))
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_long_recent_code_makes_its_row_taller() {
        let long = "SMITH-JONES-WEDDING-2026-CEREMONY-AND-RECEPTION-SECOND-CAMERA";
        let history = ["A-1".to_owned(), long.to_owned(), "B-2".to_owned()];
        let panel = lay_out(
            &renderer(),
            jobcode_panel("", &history),
            Size::new(160.0, 1000.0),
        );

        // The panel's second part is a title over the scrolled column of rows.
        let scrolled = &panel.children()[1].children()[1];
        let mut rows = scrolled;
        while rows.children().len() == 1 {
            rows = &rows.children()[0];
        }
        let heights: Vec<f32> = rows.children().iter().map(|r| r.size().height).collect();
        assert_eq!(heights.len(), 3);
        assert_eq!([heights[0], heights[2]], [height::ROW; 2]);
        assert!(heights[1] > height::ROW, "{heights:?}");
        for row in rows.children() {
            assert!(
                content_bottom(row) <= row.size().height,
                "text leaves its row"
            );
        }
    }
}
