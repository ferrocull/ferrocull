//! Lays real views out without a window, for tests that check sizes.

use std::borrow::Cow;

use iced::{
    Element, Font, Pixels, Renderer, Size,
    advanced::{
        graphics::text::font_system,
        layout::{Limits, Node},
        renderer::Headless,
        widget::Tree,
    },
};

/// A software renderer that measures text with the fonts the app draws with.
pub(crate) fn renderer() -> Renderer {
    let mut fonts = font_system().write().expect("font system poisoned");
    for bytes in crate::fonts::ALL {
        fonts.load_font(Cow::Borrowed(bytes));
    }
    drop(fonts);

    iced::futures::executor::block_on(<Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(16.0),
        Some("tiny-skia"),
    ))
    .expect("no software renderer")
}

/// The layout `element` takes in at most `available`.
pub(crate) fn lay_out<Message>(
    renderer: &Renderer,
    element: impl Into<Element<'static, Message>>,
    available: Size,
) -> Node {
    let mut element = element.into();
    let mut tree = Tree::new(&element);
    element
        .as_widget_mut()
        .layout(&mut tree, renderer, &Limits::new(Size::ZERO, available))
}
