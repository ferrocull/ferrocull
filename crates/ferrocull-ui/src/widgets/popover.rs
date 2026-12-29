//! A surface that opens under the control that asks for it.
//!
//! The caller owns whether it is open. While it is, a press outside it is spent
//! on dismissing it, so it never also tags or focuses a photograph.

use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, tree::Tree},
    },
    touch,
};

use super::is_key_press;

/// Space between the control and the surface: past the edge of the bar the
/// control sits in.
const DROP: f32 = 14.0;
/// Space kept between the surface and the window's edges.
const GAP: f32 = 8.0;

pub(crate) struct Popover<'a, Message> {
    anchor: Element<'a, Message>,
    /// The surface, while it is open.
    surface: Option<Element<'a, Message>>,
    on_dismiss: Message,
}

impl<'a, Message> Popover<'a, Message> {
    pub(crate) fn new(
        anchor: impl Into<Element<'a, Message>>,
        surface: Option<Element<'a, Message>>,
        on_dismiss: Message,
    ) -> Self {
        Self {
            anchor: anchor.into(),
            surface,
            on_dismiss,
        }
    }
}

/// Where a surface of `size` goes: its left edge on the control's, moved left as
/// far as the window asks.
fn position(anchor: Rectangle, size: Size, window: Size) -> Point {
    let rightmost = (window.width - size.width - GAP).max(GAP);
    Point::new(
        anchor.x.clamp(GAP, rightmost),
        anchor.y + anchor.height + DROP,
    )
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Popover<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        std::iter::once(&self.anchor)
            .chain(&self.surface)
            .map(Tree::new)
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let children: Vec<_> = std::iter::once(&self.anchor).chain(&self.surface).collect();
        tree.diff_children(&children);
    }

    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.anchor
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
        self.anchor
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
        self.anchor.as_widget_mut().update(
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
        self.anchor.as_widget().mouse_interaction(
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
        self.anchor.as_widget().draw(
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
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let Some(surface) = &mut self.surface else {
            return self.anchor.as_widget_mut().overlay(
                &mut tree.children[0],
                layout,
                renderer,
                viewport,
                translation,
            );
        };
        Some(overlay::Element::new(Box::new(Overlay {
            anchor: layout.bounds() + translation,
            surface,
            tree: &mut tree.children[1],
            on_dismiss: &self.on_dismiss,
            lets_by: false,
        })))
    }
}

impl<'a, Message: Clone + 'a> From<Popover<'a, Message>> for Element<'a, Message> {
    fn from(popover: Popover<'a, Message>) -> Self {
        Self::new(popover)
    }
}

struct Overlay<'a, 'b, Message> {
    anchor: Rectangle,
    surface: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    on_dismiss: &'b Message,
    /// Whether a press outside is for what lies beneath: the surface is dismissed
    /// already, or a key that arrived with the press is yet to act there, and the
    /// application dismisses the surface after it.
    lets_by: bool,
}

impl<Message: Clone> overlay::Overlay<Message, Theme, Renderer> for Overlay<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, window: Size) -> layout::Node {
        let top = self.anchor.y + self.anchor.height + DROP;
        let room = Size::new(
            (window.width - 2.0 * GAP).max(0.0),
            (window.height - top - GAP).max(0.0),
        );
        let node = self.surface.as_widget_mut().layout(
            self.tree,
            renderer,
            &layout::Limits::new(Size::ZERO, room),
        );
        let at = position(self.anchor, node.size(), window);
        node.move_to(at)
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.surface
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        self.surface.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds,
        );
        self.lets_by |= is_key_press(event) && !shell.is_event_captured();
        let is_press = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if is_press && !shell.is_event_captured() {
            if !cursor.is_over(bounds) {
                if self.lets_by {
                    return;
                }
                shell.publish(self.on_dismiss.clone());
                self.lets_by = true;
            }
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let inside = self
            .surface
            .as_widget()
            .mouse_interaction(self.tree, layout, cursor, &bounds, renderer);
        // Anything but `None` keeps the pointer from what lies beneath.
        if inside == mouse::Interaction::None && cursor.is_over(bounds) {
            mouse::Interaction::Idle
        } else {
            inside
        }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.surface.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        self.surface.as_widget_mut().overlay(
            self.tree,
            layout,
            renderer,
            &layout.bounds(),
            Vector::ZERO,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::{
        Element, Point, Rectangle, Size,
        widget::{Space, button, container, stack},
    };

    use super::{Popover, position};
    use crate::headless::press;

    #[derive(Debug, Clone, PartialEq)]
    enum Sent {
        Beneath,
        Inside,
        Dismissed,
    }

    #[test]
    fn a_surface_opens_under_its_control_and_stays_in_the_window() {
        let window = Size::new(400.0, 300.0);
        let size = Size::new(200.0, 100.0);
        let anchor = |x| Rectangle::new(Point::new(x, 16.0), Size::new(60.0, 28.0));
        assert_eq!(position(anchor(50.0), size, window), Point::new(50.0, 58.0));
        assert_eq!(
            position(anchor(330.0), size, window),
            Point::new(192.0, 58.0)
        );
    }

    /// A press outside an open surface only closes it: what it lands on does not
    /// hear of it. The control is at the top left, the surface below it.
    #[test]
    fn a_press_outside_only_dismisses() {
        let window = Size::new(300.0, 300.0);
        let view = |is_open: bool| -> Element<'_, Sent> {
            let surface = is_open.then(|| {
                button(Space::new().width(80).height(80))
                    .padding(0)
                    .on_press(Sent::Inside)
                    .into()
            });
            let beneath = button(Space::new().width(300).height(300))
                .padding(0)
                .on_press(Sent::Beneath);
            let anchor = container(Space::new().width(40).height(20));
            stack![beneath, Popover::new(anchor, surface, Sent::Dismissed)].into()
        };
        let outside = Point::new(200.0, 200.0);
        let inside = Point::new(30.0, 60.0);
        assert_eq!(press(view(false), window, outside), [Sent::Beneath]);
        assert_eq!(press(view(true), window, outside), [Sent::Dismissed]);
        assert_eq!(press(view(true), window, inside), [Sent::Inside]);
    }
}
