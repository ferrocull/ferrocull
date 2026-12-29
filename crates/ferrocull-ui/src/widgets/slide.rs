//! A panel that slides in from a side of the window.
//!
//! It takes the room it shows, so what lies beside it moves with it, while its
//! content is always laid out at full width and never reflows on the way.

use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, tree::Tree},
    },
};

use super::splitter::Side;

pub(crate) struct Slide<'a, Message> {
    content: Element<'a, Message>,
    side: Side,
    width: f32,
    shown: f32,
}

impl<'a, Message> Slide<'a, Message> {
    /// `content`, `width` wide, of which the part `shown` (0 to 1) has come in
    /// from `side`.
    pub(crate) fn new(
        content: impl Into<Element<'a, Message>>,
        side: Side,
        width: f32,
        shown: f32,
    ) -> Self {
        Self {
            content: content.into(),
            side,
            width,
            shown,
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Slide<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let full = Size::new(self.width, limits.max().height);
        let content = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(full, full),
        );
        let shown = self.width * self.shown;
        // The edge that leads the way in is the one away from the window's.
        let left = match self.side {
            Side::Left => shown - self.width,
            Side::Right => 0.0,
        };
        layout::Node::with_children(
            Size::new(shown, full.height),
            vec![content.translate(Vector::new(left, 0.0))],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            operation,
        );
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.child(0),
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.child(0),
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
        renderer.with_layer(layout.bounds(), |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout.child(0),
                cursor,
                viewport,
            );
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Slide<'a, Message>> for Element<'a, Message> {
    fn from(slide: Slide<'a, Message>) -> Self {
        Self::new(slide)
    }
}

#[cfg(test)]
mod tests {
    use iced::{Element, Fill, Size, widget::Space};

    use super::{Side, Slide};
    use crate::headless::{lay_out, renderer};

    #[test]
    fn a_panel_keeps_its_width_while_it_comes_in() {
        let renderer = renderer();
        let window = Size::new(1000.0, 600.0);
        for (side, left) in [(Side::Left, -150.0), (Side::Right, 0.0)] {
            let panel: Element<'_, ()> =
                Slide::new(Space::new().width(Fill).height(Fill), side, 200.0, 0.25).into();
            let node = lay_out(&renderer, panel, window);
            assert_eq!(node.size(), Size::new(50.0, 600.0), "{side:?}");
            let content = node.children()[0].bounds();
            assert_eq!((content.x, content.width), (left, 200.0), "{side:?}");
        }
    }
}
