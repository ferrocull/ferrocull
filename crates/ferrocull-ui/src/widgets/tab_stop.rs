//! A button the keyboard can reach and press.
//!
//! iced gives its buttons no keyboard focus, but its focus operations walk every
//! widget that reports itself as they do its text fields. This one reports the
//! button it wraps, in the order of the view, and answers the keys while the
//! button has them.
//!
//! Having the keys is called that here, because *focus* is the word for the
//! photograph under the cursor.

use iced::{
    Border, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{
            Operation,
            operation::Focusable,
            tree::{self, Tree},
        },
    },
    keyboard::{self, Key, Modifiers, key::Named},
    widget::Button,
};

use crate::styles::RING_WIDTH;

/// Where a stop stands, which decides what the keys it does not answer do to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// In a bar over the photographs, which keep the keyboard: any key but Tab
    /// takes the keys from the stop and goes on to them, Escape alone excepted.
    Bar,
    /// On a menu or a dialog, whose Escape and arrows the application answers.
    Surface,
    /// The button of the menu that is open. It has the keys again once the menu
    /// closes, and shows no ring until then, as the menu's own controls come
    /// first.
    OpenMenu,
}

pub(crate) struct TabStop<'a, Message> {
    button: Element<'a, Message>,
    /// `None` disables the button, and Tab passes it by.
    on_press: Option<Message>,
    place: Place,
    ring: Color,
    radius: f32,
}

impl<'a, Message: Clone + 'a> TabStop<'a, Message> {
    pub(crate) fn new(
        button: Button<'a, Message>,
        on_press: Option<Message>,
        place: Place,
        ring: Color,
        radius: f32,
    ) -> Self {
        Self {
            button: button.on_press_maybe(on_press.clone()).into(),
            on_press,
            place,
            ring,
            radius,
        }
    }

    /// Draw the ring in `color`, for a button on whose fill the usual one does
    /// not read.
    pub(crate) fn ring(self, color: Color) -> Self {
        Self {
            ring: color,
            ..self
        }
    }

    /// Follow a button whose corners have `radius`.
    pub(crate) fn radius(self, radius: f32) -> Self {
        Self { radius, ..self }
    }
}

#[derive(Debug, Default)]
struct State {
    has_keys: bool,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.has_keys
    }

    fn focus(&mut self) {
        self.has_keys = true;
    }

    fn unfocus(&mut self) {
        self.has_keys = false;
    }
}

/// A key that only changes what others do, or a lock.
pub(crate) fn is_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            Named::Alt
                | Named::AltGraph
                | Named::CapsLock
                | Named::Control
                | Named::Fn
                | Named::FnLock
                | Named::Hyper
                | Named::Meta
                | Named::NumLock
                | Named::ScrollLock
                | Named::Shift
                | Named::Super
                | Named::Symbol
                | Named::SymbolLock
        )
    )
}

impl<Message: Clone> TabStop<'_, Message> {
    fn answer(
        &self,
        state: &mut State,
        key: &Key,
        modifiers: Modifiers,
        repeat: bool,
        shell: &mut Shell<'_, Message>,
    ) {
        match key {
            Key::Named(Named::Enter | Named::Space) if modifiers.is_empty() => {
                if !repeat {
                    let message = self.on_press.clone();
                    shell.publish(message.expect("a disabled control has the keys"));
                }
                shell.capture_event();
            }
            _ if self.place != Place::Bar => {}
            Key::Named(Named::Tab) => {}
            // The press that closed a menu, still held, leaves the ring it gave back.
            Key::Named(Named::Escape) if repeat => {}
            key if is_modifier(key) => {}
            key => {
                state.has_keys = false;
                shell.request_redraw();
                if matches!(key, Key::Named(Named::Escape)) {
                    shell.capture_event();
                }
            }
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for TabStop<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.button)]
    }

    fn diff(&self, tree: &mut Tree) {
        if self.on_press.is_none() {
            tree.state.downcast_mut::<State>().has_keys = false;
        }
        tree.diff_children(std::slice::from_ref(&self.button));
    }

    fn size(&self) -> Size<Length> {
        self.button.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.button
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.on_press.is_some() {
            let state = tree.state.downcast_mut::<State>();
            operation.focusable(None, layout.bounds(), state);
        }
        self.button
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat,
            ..
        }) = event
        {
            let state = tree.state.downcast_mut::<State>();
            if state.has_keys && !shell.is_event_captured() {
                self.answer(state, key, *modifiers, *repeat, shell);
                // Tells `one_press` that a control had the keys.
                shell.invalidate_widgets();
            }
        }
        self.button.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.button.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.button.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let has_keys = tree.state.downcast_ref::<State>().has_keys;
        if has_keys && self.place != Place::OpenMenu {
            let ring = renderer::Quad {
                bounds: layout.bounds(),
                border: Border {
                    color: self.ring,
                    width: RING_WIDTH,
                    radius: self.radius.into(),
                },
                ..Default::default()
            };
            renderer.fill_quad(ring, Color::TRANSPARENT);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.button.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<TabStop<'a, Message>> for Element<'a, Message> {
    fn from(stop: TabStop<'a, Message>) -> Self {
        Self::new(stop)
    }
}

#[cfg(test)]
mod tests {
    use iced::{
        Color, Element, Event, Point, Size,
        advanced::widget::operation::focusable::{focus_next, focus_previous, unfocus},
        keyboard::{Key, Modifiers, key::Named},
        mouse,
        widget::{Space, column, container, opaque, stack, text_input},
    };

    use super::{Place, TabStop};
    use crate::{
        headless::{Window, key_event, key_press, lay_out, renderer},
        messages::Message,
        widgets::one_press,
    };

    const RING: Color = Color::from_rgb(1.0, 0.0, 0.0);

    fn stop(on_press: Option<u8>, place: Place) -> TabStop<'static, u8> {
        let button = iced::widget::button(Space::new().width(40).height(20)).padding(0);
        TabStop::new(button, on_press, place, RING, 0.0)
    }

    /// Three controls, of which the middle one is disabled.
    fn three(place: Place) -> Element<'static, u8> {
        column![
            stop(Some(1), place),
            stop(None, place),
            stop(Some(3), place)
        ]
        .into()
    }

    fn window() -> Window {
        Window::new(Size::new(200.0, 200.0))
    }

    #[test]
    fn tab_passes_a_disabled_control_by() {
        let mut window = window();
        let mut on = |forward: bool| {
            let view = || three(Place::Surface);
            if forward {
                window.operate(view(), Box::new(focus_next()));
            } else {
                window.operate(view(), Box::new(focus_previous()));
            }
            window.keys(view()).focused
        };
        assert_eq!([on(true), on(true), on(true)], [Some(0), Some(1), None]);
        assert_eq!([on(false), on(false), on(false)], [Some(1), Some(0), None]);
    }

    #[test]
    fn space_and_enter_press_once() {
        let mut window = window();
        let view = || three(Place::Surface);
        for key in [Named::Space, Named::Enter] {
            let nothing = window.event(view(), key_press(key), None);
            assert_eq!(nothing, (vec![], false), "nothing has the keys");
        }
        window.operate(view(), Box::new(focus_next()));
        for key in [Named::Space, Named::Enter] {
            assert_eq!(window.event(view(), key_press(key), None), (vec![1], true));
            let held = key_event(Key::Named(key), Modifiers::NONE, true);
            assert_eq!(window.event(view(), held, None), (vec![], true));
            let chord = key_event(Key::Named(key), Modifiers::COMMAND, false);
            assert_eq!(window.event(view(), chord, None), (vec![], false));
        }
    }

    /// What each key does to a control that has the keys: whether it keeps them,
    /// and whether the application hears of the press.
    #[test]
    fn the_place_decides_what_other_keys_do() {
        let named = Key::Named;
        for (place, key, keeps, captured) in [
            (Place::Bar, named(Named::ArrowRight), false, false),
            (Place::Bar, Key::Character("3".into()), false, false),
            (Place::Bar, named(Named::Escape), false, true),
            (Place::Bar, named(Named::Tab), true, false),
            (Place::Bar, named(Named::Shift), true, false),
            (Place::Surface, named(Named::ArrowRight), true, false),
            (Place::Surface, named(Named::Escape), true, false),
            (Place::OpenMenu, named(Named::ArrowRight), true, false),
            (Place::OpenMenu, named(Named::Escape), true, false),
        ] {
            let mut window = window();
            window.operate(three(place), Box::new(focus_next()));
            let event = key_event(key.clone(), Modifiers::NONE, false);
            let sent = window.event(three(place), event, None);
            assert_eq!(sent, (vec![], captured), "{place:?}, {key:?}");
            let kept = window.keys(three(place)).focused.is_some();
            assert_eq!(kept, keeps, "{place:?}, {key:?}");
        }
    }

    #[test]
    fn a_control_that_gets_disabled_loses_the_keys() {
        let mut window = window();
        let view = |on_press| stop(on_press, Place::Surface);
        window.operate(view(Some(1)), Box::new(focus_next()));
        assert_eq!(window.keys(view(Some(1))).focused, Some(0));
        window.keys(view(None));
        assert_eq!(window.keys(view(Some(1))).focused, None);
    }

    /// A press on the layer above, which keeps it from the control beneath, takes
    /// the keys from the control all the same. A text field pressed gets them.
    #[test]
    fn a_press_takes_the_keys_from_a_control_under_another_layer() {
        let view = || -> Element<'static, Message> {
            let button = iced::widget::button(Space::new().width(40).height(20)).padding(0);
            let control = TabStop::new(
                button,
                Some(Message::ToggleShortcuts),
                Place::Bar,
                RING,
                0.0,
            );
            let field = text_input("", "")
                .on_input(|_| Message::ToggleInfoStrip)
                .width(80);
            let panel = opaque(column![field, Space::new().height(40)]);
            let above = container(panel).padding(iced::padding::left(100));
            let layers = stack![control, above].width(200).height(200);
            one_press(layers, false, false, |_, _, _| false).into()
        };
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        for (at, has_keys) in [
            (Point::new(20.0, 150.0), None),
            (Point::new(120.0, 60.0), None),
            (Point::new(120.0, 10.0), Some(1)),
        ] {
            let mut window = window();
            window.operate(view(), Box::new(focus_next()));
            assert_eq!(window.keys(view()).focused, Some(0));
            let (sent, _) = window.event(view(), press.clone(), Some(at));
            assert!(sent.is_empty(), "{sent:?}");
            assert_eq!(window.keys(view()).focused, has_keys, "a press at {at:?}");
        }
    }

    #[test]
    fn the_ring_lies_inside_the_control() {
        let renderer = renderer();
        let size = Size::new(40.0, 20.0);
        let node = lay_out(
            &renderer,
            stop(Some(1), Place::Bar),
            Size::new(200.0, 200.0),
        );
        assert_eq!(node.size(), size);

        let mut window = Window::new(size);
        for (place, has_keys, columns) in [
            (Place::Bar, false, [false, false, false]),
            (Place::Bar, true, [true, true, false]),
            (Place::Surface, true, [true, true, false]),
            (Place::OpenMenu, true, [false, false, false]),
        ] {
            let view = || stop(Some(1), place);
            window.operate(view(), Box::new(unfocus()));
            if has_keys {
                window.operate(view(), Box::new(focus_next()));
            }
            let pixel = window.pixels(view().into(), Color::BLACK);
            for (column, shows) in columns.into_iter().enumerate() {
                let is_ring = pixel(column, 10) == RING.into_rgba8();
                assert_eq!(is_ring, shows, "{place:?}, {has_keys}, column {column}");
            }
        }
    }
}
