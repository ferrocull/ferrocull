//! Content-wrapping widget that decides, event by event, what its child sees.
//!
//! A gate closure reads each incoming event and returns a [`Verdict`]: pass it
//! to the wrapped widget, drop it (the child never sees it, and it stays
//! uncaptured), publish a message and
//! capture it, notify with a message and let the event travel on untouched, take
//! the keyboard from what the child holds before the child sees the event, offer a
//! message for what the child leaves alone, or rule on the event as one of the presses
//! on the view.
//! A message, but the one of a late press, answers only an uncaptured event, so two
//! gates over the same spot never both answer one notch; a dropped event is held
//! back whether or not something else has already captured it. A notification
//! reports the state the event leaves behind rather than acting on it, which is
//! why it neither captures the event nor keeps it from the child.

use iced::{
    Element, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, operation::focusable, tree},
    },
    keyboard::{self, Key, Modifiers, key::Named},
    touch,
};

use crate::{app::key_message, messages::Message};

/// What an [`EventGate`] does with an event.
pub(crate) enum Verdict<Message> {
    /// Forward the event to the wrapped widget.
    Pass,
    /// Swallow the event: the wrapped widget never sees it, and it stays
    /// uncaptured.
    Drop,
    /// Publish `Message`, capture the event, and keep it from the wrapped
    /// widget.
    Publish(Message),
    /// Publish `Message` and forward the event to the wrapped widget, leaving
    /// it uncaptured.
    Notify(Message),
    /// Take the keys from every control and text field inside the wrapped widget,
    /// then forward the event to it. A message would come after the event and
    /// also take them from the field the event gives them to.
    ReleaseKeys,
    /// Forward the event, then publish `Message` and capture it if the wrapped
    /// widget has left it alone.
    Offer(Message),
    /// Forward the press, a left press or a touch after taking the keys from what is
    /// inside. The view has answered one if `in_play`, or if a control that had the
    /// keys saw it. A press after that takes no keys. If it `waits` it is captured
    /// and kept from the wrapped widget, otherwise it is forwarded and publishes
    /// `late`.
    OnePress {
        in_play: bool,
        waits: bool,
        late: Option<Message>,
    },
}

/// Whether `event` gives a text field it lands on the keys. No other press does.
fn is_main_press(event: &iced::Event) -> bool {
    matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | iced::Event::Touch(touch::Event::FingerPressed { .. })
    )
}

/// The rule an [`EventGate`] applies to every event it sees.
type Gate<'a, Message> = dyn Fn(&iced::Event, mouse::Cursor, Rectangle) -> Verdict<Message> + 'a;

/// A transparent wrapper that gates the events reaching the widget it wraps.
pub(crate) struct EventGate<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    gate: Box<Gate<'a, Message>>,
    /// Whether a press has acted while the controls were in play. That invalidates
    /// the view, which iced then builds again, with a new gate, before it hands out
    /// more events, whether or not the press led to a message.
    answered: bool,
}

impl<'a, Message, Theme, Renderer> EventGate<'a, Message, Theme, Renderer> {
    /// Wrap `content`, ruling on every event with `gate`, which reads the
    /// event, the cursor, and the bounds of the wrapped area.
    pub(crate) fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        gate: impl Fn(&iced::Event, mouse::Cursor, Rectangle) -> Verdict<Message> + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            gate: Box::new(gate),
            answered: false,
        }
    }
}

/// Route every wheel notch over `content` to the application, scrollbar rail
/// included, and keep it from the wrapped widget.
///
/// Wrapping a `scrollable` therefore leaves the application in sole charge of
/// what a notch does, independent of the scrollable's own wheel handling and
/// its scroll-transaction state. Every other event passes through untouched, so
/// scrollbar drags and keyboard scrolling still reach the child.
pub(crate) fn wheel_area<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    on_scroll: impl Fn(mouse::ScrollDelta) -> Message + 'a,
) -> EventGate<'a, Message> {
    EventGate::new(content, move |event, cursor, bounds| match event {
        iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
            Verdict::Publish(on_scroll(*delta))
        }
        _ => Verdict::Pass,
    })
}

/// Keep key presses and releases away from `content`.
///
/// The wrapped widget never sees them, so the application's own shortcuts stay
/// in sole charge of the keyboard; the events pass on uncaptured, so
/// [`offer_keys`] still sends them. `ModifiersChanged` goes through
/// untouched, as widgets track the modifier state from it: a slider reads Shift
/// from that state for its fine step.
pub(crate) fn keyboard_shield<'a, Message>(
    content: impl Into<Element<'a, Message>>,
) -> EventGate<'a, Message> {
    EventGate::new(content, |event, _cursor, _bounds| match event {
        iced::Event::Keyboard(
            keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. },
        ) => Verdict::Drop,
        _ => Verdict::Pass,
    })
}

/// Let a left press or a touch take the keys from every control and text field in
/// `content`, whatever it lands on, and hold back the keys that arrive with a press
/// the controls answered: any where a menu or a dialog `is_open`, elsewhere a key
/// that finds one of them with the keys, or one that `is_step`, which gives one the
/// keys. Where the `pointer_waits`, a press of it is held back too. After such a key
/// a press takes no keys itself: `ControlsReleased` does it, but not on an open menu.
///
/// The controls cannot let go themselves: a layer that captures the press keeps it
/// from those beneath. iced hands out the events that arrive together before it
/// handles the first, so a key after it would act on a control or a menu that is about
/// to change.
pub(crate) fn one_press<'a>(
    content: impl Into<Element<'a, Message>>,
    is_open: bool,
    pointer_waits: bool,
    is_step: impl Fn(&Key, &Key, Modifiers) -> bool + 'a,
) -> EventGate<'a, Message> {
    EventGate::new(content, move |event, _cursor, _bounds| match event {
        iced::Event::Keyboard(
            press @ keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            },
        ) if key_message(press.clone()).is_some() => Verdict::OnePress {
            in_play: is_open || is_step(key, modified_key, *modifiers),
            waits: true,
            late: None,
        },
        iced::Event::Mouse(mouse::Event::ButtonPressed(_))
        | iced::Event::Touch(touch::Event::FingerPressed { .. }) => Verdict::OnePress {
            in_play: is_open,
            waits: pointer_waits,
            late: (!is_open && is_main_press(event)).then_some(Message::ControlsReleased),
        },
        _ => Verdict::Pass,
    })
}

/// Send the application every key that `content` leaves alone, but Enter and Space
/// while a menu `is_open`: those are for its button, beneath it.
///
/// A subscription would bring them a turn later than what a press of the pointer
/// publishes, so a click made after a key would act before it. For the same reason a
/// menu sends its own: iced hands it every event before the view beneath sees one.
pub(crate) fn offer_keys<'a>(
    content: impl Into<Element<'a, Message>>,
    is_open: bool,
) -> EventGate<'a, Message> {
    EventGate::new(content, move |event, _cursor, _bounds| match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Enter | Named::Space),
            ..
        }) if is_open => Verdict::Pass,
        // Widgets beneath a menu keep track of it too.
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(held)) => {
            Verdict::Notify(Message::ModifiersChanged(*held))
        }
        iced::Event::Keyboard(event) => {
            key_message(event.clone()).map_or(Verdict::Pass, Verdict::Offer)
        }
        _ => Verdict::Pass,
    })
}

/// Let Tab and Shift+Tab take the keys from a text field in `content`, and travel
/// on to the application, which gives them to a control elsewhere.
pub(crate) fn tab_releases_keys<'a, Message>(
    content: impl Into<Element<'a, Message>>,
) -> EventGate<'a, Message> {
    EventGate::new(content, |event, _cursor, _bounds| match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Tab),
            modifiers: Modifiers::NONE | Modifiers::SHIFT,
            ..
        }) => Verdict::ReleaseKeys,
        _ => Verdict::Pass,
    })
}

/// Report a change in what sits under the cursor over `content`.
///
/// `locate` maps the cursor position relative to `content`, `None` when the
/// cursor is not over it, to the tracked value; every event re-evaluates it
/// against `current`, the value the view was built with, and a difference is
/// published through `on_change`. Re-evaluating on every event, not only on
/// cursor motion, is what lets the value follow a scroll that moves the
/// content under a resting cursor.
pub(crate) fn hover_tracker<'a, Message, T>(
    content: impl Into<Element<'a, Message>>,
    current: T,
    locate: impl Fn(Option<Point>) -> T + 'a,
    on_change: impl Fn(T) -> Message + 'a,
) -> EventGate<'a, Message>
where
    T: PartialEq + Copy + 'a,
{
    EventGate::new(content, move |_event, cursor, bounds| {
        let now = locate(cursor.position_in(bounds));
        if now == current {
            Verdict::Pass
        } else {
            Verdict::Notify(on_change(now))
        }
    })
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for EventGate<'_, Message, Theme, Renderer>
where
    Renderer: renderer::Renderer,
{
    fn children(&self) -> Vec<tree::Tree> {
        vec![tree::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut tree::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut tree::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut tree::Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut tree::Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let mut offered = None;
        let mut releases = false;
        let mut press = None;
        match (self.gate)(event, cursor, layout.bounds()) {
            Verdict::Drop => return,
            Verdict::Publish(message) if !shell.is_event_captured() => {
                shell.publish(message);
                shell.capture_event();
                return;
            }
            Verdict::Notify(message) if !shell.is_event_captured() => shell.publish(message),
            Verdict::OnePress { waits: true, .. } if self.answered => {
                shell.capture_event();
                return;
            }
            Verdict::OnePress { in_play, late, .. } => {
                releases = !self.answered && is_main_press(event);
                press = Some((in_play, late.filter(|_| self.answered)));
            }
            Verdict::ReleaseKeys => releases = true,
            Verdict::Offer(message) => offered = Some(message),
            Verdict::Publish(_) | Verdict::Notify(_) | Verdict::Pass => {}
        }
        if releases {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                &mut focusable::unfocus(),
            );
            shell.request_redraw();
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if let Some(message) = offered.filter(|_| !shell.is_event_captured()) {
            shell.publish(message);
            shell.capture_event();
        }
        if let Some((in_play, late)) = press {
            if let Some(message) = late {
                shell.publish(message);
            }
            // A control that had the keys has invalidated the view.
            if in_play || shell.are_widgets_invalid() {
                self.answered = true;
                shell.invalidate_widgets();
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &tree::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &tree::Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut tree::Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<EventGate<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: 'a + renderer::Renderer,
{
    fn from(event_gate: EventGate<'a, Message, Theme, Renderer>) -> Self {
        Self::new(event_gate)
    }
}
