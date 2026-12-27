//! The gap beside a side panel, which resizes the panel when dragged.
//!
//! At rest it is only the gap: a grip appears while the pointer is over it or drags it. Dragging
//! emits raw widths for the caller to clamp, while a plain click with no meaningful movement fires
//! a toggle message instead. Once a drag is grabbed the widget keeps receiving `CursorMoved` past
//! its bounds, so no global event subscription is needed.

use iced::{
    Border, Color, Element, Length, Rectangle, Size,
    advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer, widget::tree},
};

/// Movement past this many pixels turns a click into a drag.
const DRAG_THRESHOLD: f32 = 3.0;

/// The grip shown in the middle of the gap.
const GRIP: Size = Size::new(4.0, 40.0);

/// Which side of the layout the resized panel sits on: a `Left` panel widens
/// when its handle is dragged right, a `Right` panel when dragged left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Default)]
struct State {
    drag: Option<Drag>,
    /// Whether the pointer was over the gap at the last event. iced redraws
    /// only on request, so a change is what asks for one.
    hovered: bool,
}

/// Active drag tracking.
struct Drag {
    grab_x: f32,
    start_width: f32,
    moved: bool,
}

/// A gap that resizes the panel beside it on drag and toggles it on click.
pub struct Splitter<'a, Message> {
    width: f32,
    grip: Color,
    panel_width: f32,
    side: Side,
    on_resize: Option<Box<dyn Fn(f32) -> Message + 'a>>,
    on_resize_end: Option<Message>,
    on_click: Option<Message>,
}

impl<'a, Message> Splitter<'a, Message> {
    /// A gap `width` wide beside the panel on the given `side`, currently
    /// `panel_width` wide. `grip` is the colour of the grip.
    pub fn new(width: f32, panel_width: f32, side: Side, grip: Color) -> Self {
        Self {
            width,
            grip,
            panel_width,
            side,
            on_resize: None,
            on_resize_end: None,
            on_click: None,
        }
    }

    /// Message published on every drag move, carrying the new raw width (caller clamps).
    #[must_use]
    pub fn on_resize(mut self, on_resize: impl Fn(f32) -> Message + 'a) -> Self {
        self.on_resize = Some(Box::new(on_resize));
        self
    }

    /// Message published once when a drag that actually moved ends (caller persists).
    #[must_use]
    pub fn on_resize_end(mut self, message: Message) -> Self {
        self.on_resize_end = Some(message);
        self
    }

    /// Message published when the handle is released without meaningful movement (caller toggles).
    #[must_use]
    pub fn on_click(mut self, message: Message) -> Self {
        self.on_click = Some(message);
        self
    }
}

/// Where the grip sits in the gap: in the middle, and never taller than it.
fn grip_bounds(gap: Rectangle) -> Rectangle {
    let height = GRIP.height.min(gap.height);
    Rectangle {
        x: gap.x + (gap.width - GRIP.width) / 2.0,
        y: gap.y + (gap.height - height) / 2.0,
        width: GRIP.width,
        height,
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Splitter<'_, Message>
where
    Renderer: renderer::Renderer,
    Message: Clone,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut tree::Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, self.width, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut tree::Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if shell.is_event_captured() {
            return;
        }

        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();

        let hovered = cursor.is_over(bounds);
        if state.hovered != hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }

        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(position) = cursor.position_over(bounds) else {
                    return;
                };

                state.drag = Some(Drag {
                    grab_x: position.x,
                    start_width: self.panel_width,
                    moved: false,
                });
                shell.capture_event();
            }
            iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(drag) = state.drag.as_mut() else {
                    return;
                };

                let delta_x = position.x - drag.grab_x;
                if delta_x.abs() > DRAG_THRESHOLD {
                    drag.moved = true;
                }

                if drag.moved {
                    let delta = match self.side {
                        Side::Left => delta_x,
                        Side::Right => -delta_x,
                    };
                    let new_width = drag.start_width + delta;
                    if let Some(on_resize) = self.on_resize.as_ref() {
                        shell.publish(on_resize(new_width));
                    }
                    shell.request_redraw();
                }
                shell.capture_event();
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let Some(drag) = state.drag.take() else {
                    return;
                };

                let message = if drag.moved {
                    self.on_resize_end.as_ref()
                } else {
                    self.on_click.as_ref()
                };
                if let Some(message) = message {
                    shell.publish(message.clone());
                }
                shell.request_redraw();
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &tree::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();

        if state.drag.is_some() || cursor.is_over(layout.bounds()) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &tree::Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        if state.drag.is_none() && !state.hovered {
            return;
        }
        let bounds = grip_bounds(layout.bounds());
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    radius: (bounds.width / 2.0).into(),
                    ..Border::default()
                },
                ..renderer::Quad::default()
            },
            self.grip,
        );
    }
}

impl<'a, Message, Theme, Renderer> From<Splitter<'a, Message>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a + Clone,
    Theme: 'a,
    Renderer: 'a + renderer::Renderer,
{
    fn from(splitter: Splitter<'a, Message>) -> Self {
        Self::new(splitter)
    }
}

#[cfg(test)]
mod tests {
    use iced::{
        Color, Element, Event, Point, Rectangle, Size,
        advanced::{Layout, Shell, clipboard, layout::Limits, widget::Tree},
        mouse,
        window::RedrawRequest,
    };

    use super::{Side, Splitter, State, grip_bounds};
    use crate::headless;

    #[test]
    fn the_grip_sits_in_the_middle_of_the_gap() {
        let gap = Rectangle {
            x: 258.0,
            y: 10.0,
            width: 8.0,
            height: 600.0,
        };
        let grip = Rectangle {
            x: 260.0,
            y: 290.0,
            width: 4.0,
            height: 40.0,
        };
        assert_eq!(grip_bounds(gap), grip);
    }

    #[test]
    fn a_short_gap_caps_the_grip() {
        let gap = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 30.0,
        };
        assert_eq!(grip_bounds(gap).height, 30.0);
        assert_eq!(grip_bounds(gap).y, 0.0);
    }

    /// iced redraws only on request, so without one the grip would neither
    /// appear nor go.
    #[test]
    fn the_grip_follows_the_pointer_in_and_out_of_the_gap() {
        let renderer = headless::renderer();
        let size = Size::new(8.0, 100.0);
        let mut gap: Element<'_, ()> = Splitter::new(8.0, 250.0, Side::Left, Color::BLACK).into();
        let mut tree = Tree::new(&gap);
        let node = gap
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
        for (x, hovered, redraw) in [
            (4.0, true, RedrawRequest::NextFrame),
            (5.0, true, RedrawRequest::Wait),
            (20.0, false, RedrawRequest::NextFrame),
        ] {
            let position = Point::new(x, 50.0);
            let mut messages = Vec::new();
            let mut shell = Shell::new(&mut messages);
            gap.as_widget_mut().update(
                &mut tree,
                &Event::Mouse(mouse::Event::CursorMoved { position }),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
            assert_eq!(shell.redraw_request(), redraw, "pointer at {x}");
            let state = tree.state.downcast_ref::<State>();
            assert_eq!(state.hovered, hovered, "pointer at {x}");
        }
    }
}
