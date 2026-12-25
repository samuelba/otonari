//! The search field in a window that is pressed and typed in, with what the app asks of it.

use futures::{FutureExt as _, StreamExt as _};
use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::{Operation as _, Outcome, black_box};
use iced::advanced::{clipboard, mouse::Cursor};
use iced_test::Selector;
use iced_test::runtime::{self, UserInterface, task, user_interface::Cache};
use iced_test::selector::{Bounded, id};
use iced_test::simulator::{click, typewrite};

use super::super::super::{preview::RENDERER, released, widget};
use super::*;

type Interface<'a> = UserInterface<'a, Message, iced::Theme, iced::Renderer>;

struct Window {
    app: App,
    cache: Cache,
    renderer: iced::Renderer,
}

impl Window {
    fn new(app: App) -> Self {
        let renderer = <iced::Renderer as Headless>::new(
            widget::REGULAR,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        );
        Self {
            app,
            cache: Cache::default(),
            renderer: renderer.now_or_never().flatten().expect("a renderer"),
        }
    }

    fn with<T>(&mut self, act: impl FnOnce(&mut Interface<'_>, &mut iced::Renderer) -> T) -> T {
        let cache = std::mem::take(&mut self.cache);
        let mut interface =
            UserInterface::build(self.app.view(), self.app.size, cache, &mut self.renderer);
        let result = act(&mut interface, &mut self.renderer);
        self.cache = interface.into_cache();
        result
    }

    fn happens(&mut self, events: &[iced::Event], cursor: Cursor) {
        let mut messages = self.with(|interface, renderer| {
            let mut messages = Vec::new();
            let _ = interface.update(
                events,
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            messages
        });
        let window = iced::window::Id::unique();
        let listened = events.iter().cloned();
        messages.extend(
            listened.filter_map(|event| released(event, iced::event::Status::Ignored, window)),
        );
        for message in messages {
            self.update(message);
        }
    }

    /// Does all that `message` leads to without waiting.
    fn update(&mut self, message: Message) {
        let Some(mut actions) = task::into_stream(self.app.update(message)) else {
            return;
        };
        // A stream may pause although it has more.
        let mut next = || (0..10).find_map(|_| actions.next().now_or_never().flatten());
        while let Some(action) = next() {
            match action {
                runtime::Action::Output(message) => self.update(message),
                runtime::Action::Widget(operation) => {
                    self.with(|interface, renderer| {
                        let mut next = Some(operation);
                        while let Some(mut operation) = next.take() {
                            interface.operate(renderer, &mut operation);
                            if let Outcome::Chain(chained) = operation.finish() {
                                next = Some(chained);
                            }
                        }
                    });
                }
                _ => {}
            }
        }
    }

    fn find<S>(&mut self, target: S) -> iced::Rectangle
    where
        S: Selector + Send,
        S::Output: Bounded + Clone + Send,
    {
        let mut find = target.find();
        self.with(|interface, renderer| {
            interface.operate(renderer, &mut black_box(&mut find));
        });
        let Outcome::Some(Some(found)) = find.finish() else {
            panic!("it is not there")
        };
        found.visible_bounds().expect("it can be seen")
    }

    fn press(&mut self, at: iced::Point) {
        self.happens(&click().collect::<Vec<_>>(), Cursor::Available(at));
    }

    fn type_in(&mut self, text: &str) {
        self.happens(&typewrite(text).collect::<Vec<_>>(), Cursor::Unavailable);
    }
}

#[test]
fn a_search_is_kept_when_the_field_is_left() {
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _inside = runtime.enter();
    let mut window = Window::new(app());
    window.update(Message::Go(Page::Search));
    for letter in ["f", "o", "x"] {
        window.type_in(letter);
    }
    assert_eq!(window.app.search.text, "fox");
    let field = window.find(id(SEARCH));
    window.press(field.center());
    assert!(kept(&window.app).is_empty(), "somebody still types");
    let elsewhere = iced::Point::new(field.center_x(), field.y + 400.0);
    window.press(elsewhere);
    assert_eq!(kept(&window.app), ["fox"]);

    window.app.search.text.clear();
    window.press(field.center());
    window.type_in("f");
    assert_eq!(window.app.offered(), ["fox"]);
    let line = window.find("fox");
    let forget = iced::Point::new(field.x + field.width - 24.0, line.center_y());
    window.press(forget);
    assert!(kept(&window.app).is_empty(), "nor is the beginning kept");
    window.type_in("lute");
    window.app.search.results = Some(SearchResults {
        playlists: playlists(),
        ..SearchResults::default()
    });
    let title = playlists()[1].title.clone();
    let result = window.find(title.as_str());
    window.press(result.center());
    assert!(matches!(window.app.page, Page::Open(_)));
    assert_eq!(kept(&window.app), ["flute"]);
}
