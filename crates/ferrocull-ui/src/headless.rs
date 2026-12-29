//! Lays real views out without a window, for tests that check sizes.

use std::{borrow::Cow, time::Instant};

use iced::{
    Color, Element, Event, Pixels, Point, Rectangle, Renderer, Size, Vector,
    advanced::{
        Layout, Shell, clipboard,
        graphics::text::font_system,
        layout::{Limits, Node},
        renderer::{Headless, Renderer as _, Style},
        widget::Tree,
    },
    event, mouse, window,
};
use iced_runtime::{UserInterface, user_interface::Cache};

/// A software renderer that measures text with the fonts the app draws with,
/// its default one included, so a size never depends on the system's fonts.
pub(crate) fn renderer() -> Renderer {
    let mut fonts = font_system().write().expect("font system poisoned");
    for bytes in crate::fonts::ALL {
        fonts.load_font(Cow::Borrowed(bytes));
    }
    drop(fonts);

    iced::futures::executor::block_on(<Renderer as Headless>::new(
        crate::fonts::SANS,
        Pixels(16.0),
        Some("tiny-skia"),
    ))
    .expect("no software renderer")
}

/// The layout `element` takes in at most `available`.
pub(crate) fn lay_out<'a, Message: 'a>(
    renderer: &Renderer,
    element: impl Into<Element<'a, Message>>,
    available: Size,
) -> Node {
    let mut element = element.into();
    let mut tree = Tree::new(&element);
    element
        .as_widget_mut()
        .layout(&mut tree, renderer, &Limits::new(Size::ZERO, available))
}

/// Draws `element` over `background` and returns a reader of the picture, which
/// gives the pixel at a column and a row as RGBA.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "tests draw small areas of whole pixels"
)]
pub(crate) fn pixels<Message>(
    renderer: &mut Renderer,
    element: impl Into<Element<'static, Message>>,
    size: Size,
    background: Color,
) -> impl Fn(usize, usize) -> [u8; 4] {
    let mut element = element.into();
    let mut tree = Tree::new(&element);
    let node = element
        .as_widget_mut()
        .layout(&mut tree, renderer, &Limits::new(Size::ZERO, size));
    let bounds = Rectangle::with_size(size);
    // A button draws as disabled until its first redraw event.
    element.as_widget_mut().update(
        &mut tree,
        &Event::Window(window::Event::RedrawRequested(Instant::now())),
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut Vec::new()),
        &bounds,
    );
    renderer.reset(bounds);
    element.as_widget().draw(
        &tree,
        renderer,
        &iced::Theme::Dark,
        &Style::default(),
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &bounds,
    );
    let physical = Size::new(size.width as u32, size.height as u32);
    let picture = renderer.screenshot(physical, 1.0, background);
    move |column, row| {
        let start = (row * physical.width as usize + column) * 4;
        picture[start..start + 4]
            .try_into()
            .expect("a pixel has four channels")
    }
}

/// The messages `element` publishes for one click of the left button at `at`.
pub(crate) fn press<'a, Message: 'a>(
    renderer: &Renderer,
    element: impl Into<Element<'a, Message>>,
    available: Size,
    at: Point,
) -> Vec<Message> {
    let mut element = element.into();
    let mut tree = Tree::new(&element);
    let node =
        element
            .as_widget_mut()
            .layout(&mut tree, renderer, &Limits::new(Size::ZERO, available));
    let mut messages = Vec::new();
    for event in [
        mouse::Event::CursorMoved { position: at },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        let event = Event::Mouse(event);
        let mut shell = Shell::new(&mut messages);
        let mut cursor = mouse::Cursor::Available(at);
        let window = Rectangle::with_size(available);
        // What is open over the element hears of it first, as in a window.
        if let Some(mut overlay) = element.as_widget_mut().overlay(
            &mut tree,
            Layout::new(&node),
            renderer,
            &window,
            Vector::ZERO,
        ) {
            let overlay = overlay.as_overlay_mut();
            let floating = overlay.layout(renderer, available);
            let layout = Layout::new(&floating);
            overlay.update(
                &event,
                layout,
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut shell,
            );
            if overlay.mouse_interaction(layout, cursor, renderer) != mouse::Interaction::None {
                cursor = mouse::Cursor::Unavailable;
            }
        }
        if shell.is_event_captured() {
            continue;
        }
        element.as_widget_mut().update(
            &mut tree,
            &event,
            Layout::new(&node),
            cursor,
            renderer,
            &mut clipboard::Null,
            &mut shell,
            &window,
        );
    }
    messages
}

/// The messages of every control `element` draws along the column `x`, from
/// top to bottom, once each. They stay as drawn, however the state changes.
pub(crate) fn press_down<Message: std::fmt::Debug + 'static>(
    renderer: &Renderer,
    element: impl Fn() -> Element<'static, Message>,
    available: Size,
    x: f32,
) -> Vec<Message> {
    let mut messages: Vec<Message> = std::iter::successors(Some(0.0), |y| {
        Some(y + 4.0).filter(|y| *y < available.height)
    })
    .flat_map(|y| press(renderer, element(), available, Point::new(x, y)))
    .collect();
    messages.dedup_by_key(|message| format!("{message:?}"));
    messages
}

/// A window that keeps the state of its widgets from one view to the next.
pub(crate) struct Window {
    renderer: Renderer,
    size: Size,
    cache: Cache,
}

impl Window {
    pub(crate) fn new(size: Size) -> Self {
        Self {
            renderer: renderer(),
            size,
            cache: Cache::new(),
        }
    }

    /// The messages `view` publishes for `events` with the pointer at `at`, and
    /// whether it kept each event from the application.
    pub(crate) fn events<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        events: &[Event],
        at: Option<Point>,
    ) -> (Vec<Message>, Vec<bool>) {
        let cursor = at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        let cache = std::mem::take(&mut self.cache);
        let mut shown = UserInterface::build(view, self.size, cache, &mut self.renderer);
        let mut messages = Vec::new();
        let (_, statuses) = shown.update(
            events,
            cursor,
            &mut self.renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        self.cache = shown.into_cache();
        let is_captured = |status| status == event::Status::Captured;
        (messages, statuses.into_iter().map(is_captured).collect())
    }
}
