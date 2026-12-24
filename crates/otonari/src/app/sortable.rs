//! Rows that can be dragged to another place with the mouse.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key::Named};
use iced::time::{Duration, Instant};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};
use iced::{mouse, window};
use otonari_core::client::{aside, edge_speed, landing};
use otonari_design::radius;

use super::style::Look;

/// How far the pointer goes before a click turns into a drag.
const SLACK: f32 = 6.0;
/// After a pause the list does not jump.
const LONGEST_FRAME: Duration = Duration::from_millis(50);

struct Sortable<'a, Message> {
    rows: Vec<Element<'a, Message>>,
    look: Look,
    version: u32,
    on_move: Box<dyn Fn(usize, usize) -> Message + 'a>,
    on_edge: Box<dyn Fn(f32) -> Message + 'a>,
}

/// `on_move` hears which row was put in front of which other one, and `on_edge` how far to scroll
/// when a row is held at the edge. A new `version` means other rows, so whatever is held is let go.
pub fn sortable<'a, Message: 'a>(
    rows: impl IntoIterator<Item = Element<'a, Message>>,
    look: Look,
    version: u32,
    on_move: impl Fn(usize, usize) -> Message + 'a,
    on_edge: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Sortable {
        rows: rows.into_iter().collect(),
        look,
        version,
        on_move: Box::new(on_move),
        on_edge: Box::new(on_edge),
    })
}

#[derive(Debug, Default)]
struct State {
    version: u32,
    held: Option<Held>,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    row: usize,
    /// Where the pointer was put down.
    start: Point,
    /// Where it is now.
    pointer: f32,
    is_lifted: bool,
    last_frame: Option<Instant>,
}

impl Held {
    /// Where the top of the row is drawn, inside the list.
    fn top(&self, list: Layout<'_>) -> f32 {
        let (list, row) = (list.bounds(), list.child(self.row).bounds());
        let top = row.y + self.pointer - self.start.y;
        top.clamp(list.y, (list.y + list.height - row.height).max(list.y))
    }

    fn before(&self, list: Layout<'_>) -> usize {
        let rows = list
            .children()
            .map(|row| (row.bounds().y, row.bounds().height));
        landing(rows, self.row, self.top(list))
    }
}

impl State {
    fn lifted(&self) -> Option<Held> {
        self.held.filter(|held| held.is_lifted)
    }
}

impl<Message> Sortable<'_, Message> {
    #[allow(clippy::too_many_arguments)] // as many as a widget gets
    fn pass_on(
        &mut self,
        trees: &mut [Tree],
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let rows = self.rows.iter_mut().zip(trees).zip(layout.children());
        for ((row, tree), layout) in rows {
            let row = row.as_widget_mut();
            row.update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    /// What happens while a row is in the air.
    fn drag(
        &self,
        state: &mut State,
        event: &Event,
        layout: Layout<'_>,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Some(held) = &mut state.held else { return };
        match event {
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let (row, before) = (held.row, held.before(layout));
                state.held = None;
                if row != before {
                    shell.publish((self.on_move)(row, before));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(Named::Escape),
                ..
            }) => {
                state.held = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(_) => shell.request_redraw(),
            Event::Window(window::Event::RedrawRequested(now)) => {
                let bottom = viewport.y + viewport.height;
                let speed = edge_speed(held.pointer, viewport.y, bottom);
                if speed == 0.0 {
                    held.last_frame = None;
                    return;
                }
                if let Some(last) = held.last_frame.replace(*now) {
                    let passed = now.duration_since(last).min(LONGEST_FRAME);
                    shell.publish((self.on_edge)(speed * passed.as_secs_f32()));
                }
                shell.request_redraw();
            }
            _ => {}
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Sortable<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            version: self.version,
            held: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.rows.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let is_gone = |held: &Held| held.row >= self.rows.len();
        if state.version != self.version || state.held.as_ref().is_some_and(is_gone) {
            *state = State {
                version: self.version,
                held: None,
            };
        }
        tree.diff_children(&self.rows);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(Length::Fill);
        let width = limits.max().width;
        let inside = layout::Limits::new(Size::ZERO, Size::new(width, f32::INFINITY));
        let mut height = 0.0;
        let rows = self.rows.iter_mut().zip(&mut tree.children);
        let rows = rows.map(|(row, tree)| {
            let row = row.as_widget_mut().layout(tree, renderer, &inside);
            let row = row.move_to(Point::new(0.0, height));
            height += row.size().height;
            row
        });
        let rows = rows.collect();
        layout::Node::with_children(Size::new(width, height), rows)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let rows = self.rows.iter_mut().zip(&mut tree.children);
            for ((row, tree), layout) in rows.zip(layout.children()) {
                let row = row.as_widget_mut();
                row.operate(tree, layout, renderer, operation);
            }
        });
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
        use mouse::Event::{ButtonPressed, ButtonReleased, CursorMoved};
        const RELEASE: Event = Event::Mouse(ButtonReleased(mouse::Button::Left));

        let state = tree.state.downcast_mut::<State>();
        // Outside the list it is still the same drag.
        let pointer = cursor.land().position();
        match (event, &mut state.held) {
            (Event::Mouse(ButtonPressed(mouse::Button::Left)), None) => {
                let over = |row: Layout<'_>| cursor.is_over(row.bounds());
                let row = layout.children().position(over);
                state.held = row.zip(pointer).map(|(row, start)| Held {
                    row,
                    start,
                    pointer: start.y,
                    is_lifted: false,
                    last_frame: None,
                });
            }
            (Event::Mouse(ButtonReleased(mouse::Button::Left)), held) => {
                held.take_if(|held| !held.is_lifted);
            }
            (Event::Mouse(CursorMoved { .. }), Some(held)) if !held.is_lifted => {
                held.is_lifted =
                    pointer.is_some_and(|pointer| (pointer.y - held.start.y).abs() > SLACK);
                if held.is_lifted {
                    // The button below forgets that it was pressed.
                    self.pass_on(
                        &mut tree.children,
                        &RELEASE,
                        layout,
                        mouse::Cursor::Unavailable,
                        renderer,
                        clipboard,
                        shell,
                        viewport,
                    );
                }
            }
            _ => {}
        }
        let is_lifted = state.lifted().is_some();
        if let Some((held, pointer)) = state.held.as_mut().zip(pointer) {
            held.pointer = pointer.y;
        }
        if is_lifted {
            self.drag(state, event, layout, shell, viewport);
        }
        let cursor = if is_lifted {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.pass_on(
            &mut tree.children,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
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
        use iced::advanced::Renderer as _;

        let held = tree.state.downcast_ref::<State>().lifted();
        let before = held.map(|held| held.before(layout));
        let cursor = held.map_or(cursor, |_| mouse::Cursor::Unavailable);
        let height = held.map_or(0.0, |held| layout.child(held.row).bounds().height);
        let draw = |renderer: &mut Renderer, row: usize, down: f32| {
            let translation = Vector::new(0.0, down);
            let seen = *viewport - translation;
            let layout = layout.child(row);
            if layout.bounds().intersects(&seen) {
                renderer.with_translation(translation, |renderer| {
                    let tree = &tree.children[row];
                    let row = self.rows[row].as_widget();
                    row.draw(tree, renderer, theme, style, layout, cursor, &seen);
                });
            }
        };
        for row in 0..self.rows.len() {
            match held.zip(before) {
                Some((held, _)) if held.row == row => {}
                Some((held, before)) => {
                    let down = f32::from(aside(row, held.row, before)) * height;
                    draw(renderer, row, down);
                }
                None => draw(renderer, row, 0.0),
            }
        }
        if let Some(held) = held {
            let row = layout.child(held.row).bounds();
            let down = held.top(layout) - row.y;
            let quad = renderer::Quad {
                bounds: row + Vector::new(0.0, down),
                border: iced::border::rounded(radius::CONTROL),
                shadow: self.look.floating().shadow,
                ..renderer::Quad::default()
            };
            renderer.with_layer(*viewport, |renderer| {
                renderer.fill_quad(quad, self.look.surface[2]);
                draw(renderer, held.row, down);
            });
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().lifted().is_some() {
            return mouse::Interaction::Grabbing;
        }
        let rows = self.rows.iter().zip(&tree.children).zip(layout.children());
        let interactions = rows.map(|((row, tree), layout)| {
            let row = row.as_widget();
            row.mouse_interaction(tree, layout, cursor, viewport, renderer)
        });
        interactions.max().unwrap_or_default()
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        if tree.state.downcast_ref::<State>().lifted().is_some() {
            return None;
        }
        overlay::from_children(
            &mut self.rows,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests;
