use iced_test::simulator::{Simulator, click, tap_key};
use otonari_core::client::Shelf;
use otonari_core::{Action, Event as Told, OutputId};
use otonari_design::Scheme;

use super::super::preview::{RENDERER, demo, paint, playlists, save};
use super::super::{App, BESIDE, CONTENT, Message, Page, widget};
use super::*;

const SIZE: Size = Size::new(1280.0, 820.0);
const ROW: f32 = 56.0;
/// In the fifth row.
const SONG: &str = "Cloud Counting";
const PRESS: Event = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
const RELEASE: Event = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

fn on(page: Page) -> App {
    let mut app = demo(Scheme::Dark, SIZE);
    app.page = page;
    paint(&mut app);
    app
}

fn playlist() -> Page {
    Page::Open(playlists().remove(0))
}

fn moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

/// Takes the song by its name, `down` that far, and lets `end` happen there.
fn drag(app: &App, down: f32, picture: &str, end: impl IntoIterator<Item = Event>) -> Vec<Message> {
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut window = Simulator::with_size(widget::settings(), app.size, app.view());
    let song = window.find(SONG).expect("the song is there");
    let start = song.visible_bounds().expect("it can be seen").center();
    window.point_at(start);
    let _ = window.simulate([PRESS]);
    for step in [0.5, 1.0] {
        let there = start + Vector::new(0.0, down * step);
        window.point_at(there);
        let _ = window.simulate([moved(there)]);
    }
    save(&mut window, app, picture);
    let _ = window.simulate(end);
    window.into_messages().collect()
}

fn drag_through_the_queue(page: &Page, name: &str) {
    for (rows, before) in [(-2.0, 2), (2.0, 7), (99.0, 8), (-99.0, 0)] {
        let picture = format!("drag-{name}-{before}");
        let messages = drag(&on(page.clone()), rows * ROW, &picture, [RELEASE]);
        let [Message::MoveInQueue(4, to)] = messages.as_slice() else {
            panic!("{messages:?}")
        };
        assert_eq!(*to, before);
    }
}

#[test]
fn a_song_is_dragged_through_the_queue() {
    drag_through_the_queue(&Page::Queue, "queue");
}

#[test]
fn a_song_is_dragged_through_the_queue_beside_the_player() {
    drag_through_the_queue(&Page::Playing, "playing");
}

#[test]
fn a_song_is_dragged_through_a_playlist() {
    let messages = drag(&on(playlist()), -2.0 * ROW, "drag-playlist", [RELEASE]);
    let [Message::Rearrange(shelf, 4, 2)] = messages.as_slice() else {
        panic!("{messages:?}")
    };
    assert!(matches!(shelf, Shelf::Tracks(_)));
}

#[test]
fn a_drag_that_ends_where_it_began_does_nothing() {
    assert!(drag(&on(Page::Queue), 0.3 * ROW, "drag-nowhere", [RELEASE]).is_empty());
    let escape = tap_key(Named::Escape, None);
    let given_up = escape.chain([RELEASE]);
    assert!(drag(&on(Page::Queue), 2.0 * ROW, "drag-escape", given_up).is_empty());
}

#[test]
fn a_click_still_plays() {
    let messages = drag(&on(Page::Queue), 2.0, "drag-click", [RELEASE]);
    assert!(matches!(
        messages.as_slice(),
        [Message::Do(_, Action::PlayFromQueue { position, .. })] if position.get() == 5
    ));
    let again = drag(&on(playlist()), 0.0, "drag-click-list", click().skip(1));
    assert!(matches!(again.as_slice(), [Message::PlayFrom(_, 4)]));
}

#[test]
fn a_list_scrolls_while_a_song_is_held_at_its_edge() {
    let now = Instant::now();
    let frames = [0, 20, 40].map(|ms| {
        let at = now + Duration::from_millis(ms);
        Event::Window(window::Event::RedrawRequested(at))
    });
    for (page, list) in [(Page::Queue, CONTENT), (Page::Playing, BESIDE)] {
        let messages = drag(
            &on(page),
            2000.0,
            &format!("drag-edge-{list}"),
            frames.clone(),
        );
        let Some(Message::Scroll(one, by)) = messages.last() else {
            panic!("{messages:?}")
        };
        assert_eq!(*one, list);
        assert!((17.0..19.0).contains(by), "{by}");
    }
}

#[test]
fn songs_stay_where_nobody_may_move_them() {
    let mut growing = on(Page::Queue);
    let Some((_, Ok(queue))) = &mut growing.queue else {
        unreachable!()
    };
    queue.coming = 3;
    let liked = on(Page::Library(Shelf::Liked));
    for (app, name) in [(growing, "drag-growing"), (liked, "drag-liked")] {
        assert!(drag(&app, 2.0 * ROW, name, [RELEASE]).is_empty());
    }
}

#[test]
fn a_moved_song_shows_at_once() {
    let mut app = on(Page::Queue);
    let titles = |app: &App| -> Vec<String> {
        let items = &app.queue().unwrap().items;
        items.iter().map(|item| item.title.clone()).collect()
    };
    let before = titles(&app);
    let _ = app.update(Message::MoveInQueue(4, 0));
    assert_eq!(titles(&app)[0], SONG);
    let queue = app.queue().unwrap();
    assert_eq!((queue.current, queue.version), (Some(2), 8));
    let _ = app.update(Message::MoveInQueue(0, 5));
    assert_eq!(titles(&app), before);
    let gone = "sonos:RINCON_1".parse::<OutputId>().unwrap();
    let _ = app.update(Message::Told(Told::OutputGone { output: gone }));
    let _ = app.update(Message::MoveInQueue(4, 0));
}

#[test]
fn a_playlist_that_could_not_be_changed_is_loaded_again() {
    let page = playlist();
    let mut app = on(page.clone());
    let Page::Open(entry) = page else {
        unreachable!()
    };
    let shelf = Shelf::of(&entry.uri);
    let first = |app: &App| app.shelf(&shelf).unwrap().tracks[0].title.clone();
    let _ = app.update(Message::Rearrange(shelf.clone(), 4, 0));
    assert_eq!(first(&app), SONG);
    let alex = app.viewer().unwrap().clone();
    let done = |version| Message::PlaylistChanged(alex.clone(), shelf.clone(), version);
    let _ = app.update(done(Ok("v2".into())));
    assert!(app.shelf(&shelf).unwrap().can_change());
    let _ = app.update(Message::Rearrange(shelf.clone(), 0, 2));
    let _ = app.update(done(Err("Spotify refused".into())));
    assert!(app.toast.is_some());
    let list = app.shelf(&shelf).unwrap();
    assert!(list.loading && !list.can_change());
}

#[test]
fn a_late_queue_does_not_undo_a_move() {
    let mut app = on(Page::Queue);
    let old = app.queue.clone().unwrap();
    let _ = app.update(Message::MoveInQueue(4, 0));
    let late = |moves| Message::QueueLoaded(moves, old.0.clone(), old.1.clone());
    let _ = app.update(late(0));
    assert_eq!(app.queue().unwrap().items[0].title, SONG);
    let _ = app.update(late(1));
    assert_ne!(app.queue().unwrap().items[0].title, SONG);
}

#[test]
fn a_held_row_is_let_go_when_the_rows_are_others() {
    let look = on(Page::Queue).look;
    let list = |version| {
        let rows = (0..3).map(|_| iced::widget::text("Song").into());
        sortable::<()>(rows, look, version, |_, _| (), |_| ())
    };
    let mut tree = Tree::new(list(1));
    let held = Held {
        row: 1,
        start: Point::ORIGIN,
        pointer: 0.0,
        is_lifted: true,
        last_frame: None,
    };
    tree.state.downcast_mut::<State>().held = Some(held);
    tree.diff(list(1));
    assert!(tree.state.downcast_ref::<State>().held.is_some());
    tree.diff(list(2));
    assert!(tree.state.downcast_ref::<State>().held.is_none());
}
