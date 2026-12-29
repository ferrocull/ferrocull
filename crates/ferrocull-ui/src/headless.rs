//! Runs real views without a window, for tests of sizes, pixels, events and
//! which control has the keys.

use std::{borrow::Cow, time::Instant};

use iced::{
    Color, Element, Event, Pixels, Point, Rectangle, Renderer, Size,
    advanced::{
        Layout, Shell, clipboard,
        graphics::text::font_system,
        layout::{Limits, Node},
        renderer::{Headless, Renderer as _, Style},
        widget::{
            Id, Operation, Tree,
            operation::{Outcome, black_box, focusable, scope},
        },
    },
    event,
    keyboard::{self, Key, Location, Modifiers, key},
    mouse, window,
};
use iced_runtime::user_interface::{Cache, State, UserInterface};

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
    screenshot(renderer, size, background)
}

/// A reader of what `renderer` has drawn, which gives the pixel at a column and
/// a row as RGBA.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "tests draw small areas of whole pixels"
)]
fn screenshot(
    renderer: &mut Renderer,
    size: Size,
    background: Color,
) -> impl Fn(usize, usize) -> [u8; 4] + use<> {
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
    element: impl Into<Element<'a, Message>>,
    available: Size,
    at: Point,
) -> Vec<Message> {
    let click = [
        mouse::Event::CursorMoved { position: at },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ];
    Window::new(available).show(element, |shown, renderer| {
        let mut messages = Vec::new();
        // Whether iced would build the view again, which one click needs not.
        drop(shown.update(
            &click.map(Event::Mouse),
            mouse::Cursor::Available(at),
            renderer,
            &mut clipboard::Null,
            &mut messages,
        ));
        messages
    })
}

/// A window that keeps the state of its widgets from one view to the next, and
/// hands events to them in the order iced does.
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

    fn show<'a, Message: 'a, T>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        act: impl FnOnce(&mut UserInterface<'a, Message, iced::Theme, Renderer>, &mut Renderer) -> T,
    ) -> T {
        let cache = std::mem::take(&mut self.cache);
        let mut shown = UserInterface::build(view, self.size, cache, &mut self.renderer);
        let result = act(&mut shown, &mut self.renderer);
        self.cache = shown.into_cache();
        result
    }

    /// The messages `view` publishes for `event` with the pointer at `at`, and
    /// whether it kept the event from the application.
    pub(crate) fn event<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        event: Event,
        at: Option<Point>,
    ) -> (Vec<Message>, bool) {
        let (messages, captured) = self.events(view, &[event], at);
        (messages, captured == [true])
    }

    /// As [`Self::event`], for events that arrive together: iced hands them all out
    /// before it builds the view again.
    pub(crate) fn events<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        events: &[Event],
        at: Option<Point>,
    ) -> (Vec<Message>, Vec<bool>) {
        let cursor = at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        self.show(view, |shown, renderer| {
            let mut messages = Vec::new();
            let (_, statuses) = shown.update(
                events,
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            let is_captured = |status| status == event::Status::Captured;
            (messages, statuses.into_iter().map(is_captured).collect())
        })
    }

    /// Whether `event` has iced build `view` again though it published nothing.
    pub(crate) fn is_rebuilt_after<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        event: Event,
        at: Option<Point>,
    ) -> bool {
        let cursor = at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        self.show(view, |shown, renderer| {
            let mut messages = Vec::new();
            let clipboard = &mut clipboard::Null;
            let (state, _) = shown.update(&[event], cursor, renderer, clipboard, &mut messages);
            messages.is_empty() && matches!(state, State::Outdated)
        })
    }

    /// Runs `operation` and those that follow from it.
    pub(crate) fn operate<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
        operation: Box<dyn Operation>,
    ) {
        self.show(view, |shown, renderer| {
            let mut current = operation;
            shown.operate(renderer, current.as_mut());
            while let Outcome::Chain(next) = current.finish() {
                current = next;
                shown.operate(renderer, current.as_mut());
            }
        });
    }

    /// Draws `view` over `background` and returns a reader of the picture, as
    /// [`pixels`] does.
    pub(crate) fn pixels<Message>(
        &mut self,
        view: Element<'_, Message>,
        background: Color,
    ) -> impl Fn(usize, usize) -> [u8; 4] + use<Message> {
        let size = self.size;
        self.show(view, |shown, renderer| {
            shown.draw(
                renderer,
                &iced::Theme::Dark,
                &Style::default(),
                mouse::Cursor::Unavailable,
            );
            screenshot(renderer, size, background)
        })
    }

    /// Which of the controls and text fields of `view` has the keys, and how
    /// many there are.
    pub(crate) fn keys<'a, Message: 'a>(
        &mut self,
        view: impl Into<Element<'a, Message>>,
    ) -> focusable::Count {
        let mut count = focusable::count();
        self.show(view, |shown, renderer| {
            shown.operate(renderer, &mut black_box(&mut count));
        });
        match count.finish() {
            Outcome::Some(count) => count,
            _ => unreachable!("a count has a result"),
        }
    }

    /// What Enter does on each control inside `container` of `view`, in the
    /// order Tab reaches them.
    pub(crate) fn walk<'a, Message: std::fmt::Debug + 'a>(
        &mut self,
        view: impl Fn() -> Element<'a, Message>,
        container: &'static str,
    ) -> Vec<String> {
        let mut pressed = Vec::new();
        loop {
            let next = scope(Id::new(container), focusable::focus_next());
            self.operate(view(), Box::new(next));
            if self.keys(view()).focused.is_none() {
                return pressed;
            }
            let (messages, _) = self.event(view(), key_press(key::Named::Enter), None);
            pressed.extend(messages.iter().map(|message| format!("{message:?}")));
        }
    }
}

/// A press of `key` with nothing held.
pub(crate) fn key_press(key: key::Named) -> Event {
    key_event(Key::Named(key), Modifiers::NONE, false)
}

pub(crate) fn key_event(key: Key, modifiers: Modifiers, repeat: bool) -> Event {
    // A text field takes a letter by the text it types.
    let text = match &key {
        Key::Character(typed) => Some(typed.clone()),
        _ => None,
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers,
        text,
        repeat,
    })
}

/// The messages of every control `element` draws along the column `x`, from
/// top to bottom, once each. They stay as drawn, however the state changes.
pub(crate) fn press_down<Message: std::fmt::Debug + 'static>(
    element: impl Fn() -> Element<'static, Message>,
    available: Size,
    x: f32,
) -> Vec<Message> {
    let mut messages: Vec<Message> = std::iter::successors(Some(0.0), |y| {
        Some(y + 4.0).filter(|y| *y < available.height)
    })
    .flat_map(|y| press(element(), available, Point::new(x, y)))
    .collect();
    messages.dedup_by_key(|message| format!("{message:?}"));
    messages
}
