use iced::mouse;
use iced_test::simulator::Simulator;
use otonari_core::{MediaList, PlaylistName};
use otonari_design::Scheme;

use super::super::preview::{RENDERER, demo, draw, paint, playlists, uri};
use super::super::{art, widget};
use super::*;

const DESKTOP: iced::Size = iced::Size::new(1280.0, 820.0);
const PHONE: iced::Size = iced::Size::new(400.0, 780.0);
/// One of the songs on every page.
const SONG: &str = "Glass Garden";

fn alex() -> ProfileId {
    "alex".parse().unwrap()
}

fn own() -> Entry {
    playlists().remove(0)
}

fn on(page: Page, size: iced::Size) -> App {
    let mut app = demo(Scheme::Dark, size);
    app.page = page;
    app
}

/// Does `act` in the window, and says what that asks for.
fn act(app: &App, act: impl FnOnce(&mut Simulator<'_, Message>)) -> Vec<Message> {
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut window = Simulator::with_size(widget::settings(), app.size, app.view());
    act(&mut window);
    window.into_messages().collect()
}

fn right_click(window: &mut Simulator<'_, Message>, on: &str) {
    let place = window.find(on).expect("it is there");
    window.point_at(place.visible_bounds().expect("it can be seen").center());
    let button = mouse::Button::Right;
    let _ = window.simulate([
        iced::Event::Mouse(mouse::Event::ButtonPressed(button)),
        iced::Event::Mouse(mouse::Event::ButtonReleased(button)),
    ]);
}

fn update(app: &mut App, messages: Vec<Message>) {
    for message in messages {
        let _ = app.update(message);
    }
}

fn click(app: &mut App, on: &str) {
    let messages = act(app, |window| {
        window.click(on).expect("it is there");
    });
    assert!(!messages.is_empty(), "{on} does nothing");
    update(app, messages);
}

fn open(app: &mut App, on: &str) {
    let messages = act(app, |window| right_click(window, on));
    assert!(matches!(messages.as_slice(), [Message::Offer(..)]));
    update(app, messages);
}

fn menu(app: &App) -> &Menu {
    &app.menu.as_ref().expect("a menu").0
}

fn known(app: &mut App, is_saved: bool) {
    let uri = menu(app).subject.uri.clone();
    let answer = Ok(Answer::Saved(vec![is_saved]));
    let _ = app.update(Message::Menu(Pick::Known(uri, answer)));
}

fn said(app: &mut App) -> String {
    app.toast.take().expect("something is said").text
}

#[test]
fn a_song_is_added_to_a_playlist() {
    for (size, name) in [(DESKTOP, "desktop"), (PHONE, "phone")] {
        let mut app = on(Page::Library(Shelf::Liked), size);
        open(&mut app, SONG);
        known(&mut app, true);
        draw(&mut app, &format!("menu-song-{name}"), None);
        click(&mut app, "Add to a playlist…");
        assert!(app.chooses_playlist());
        draw(&mut app, &format!("menu-playlists-{name}"), None);
        let messages = act(&app, |window| {
            window.click("Good Night Stories").expect("an own playlist");
        });
        let [Message::Menu(Pick::AddTo(playlist))] = messages.as_slice() else {
            panic!("{messages:?}")
        };
        assert_eq!(playlist.uri, uri("playlist", 2));
        update(&mut app, messages);
        assert!(app.menu.is_none());
    }
}

#[test]
fn the_menu_opens_at_the_pointer_also_in_a_list_that_scrolls() {
    let app = on(Page::Library(Shelf::Liked), DESKTOP);
    let messages = act(&app, |window| right_click(window, SONG));
    let [Message::Offer(subject, at)] = messages.as_slice() else {
        panic!("{messages:?}")
    };
    assert_eq!(subject.title, SONG);
    assert!(at.y > 200.0, "{at:?}");
}

#[test]
fn the_menu_stays_inside_the_window() {
    let mut app = on(Page::Library(Shelf::Liked), PHONE);
    let song = Subject::entry(&own());
    let _ = app.update(Message::Offer(Box::new(song), Point::new(390.0, 770.0)));
    let last = act(&app, |window| {
        window.click("Copy the link").expect("it can be seen");
    });
    assert!(matches!(
        last.as_slice(),
        [Message::Menu(Pick::Choose(Choice::Share))]
    ));
}

#[test]
fn the_menu_has_a_cover_even_when_the_page_does_not_show_it() {
    let cover = Some("cover-99".to_owned());
    let mut song = Subject::entry(&own());
    song.uri = uri("track", 99);
    song.art_url = cover.clone();
    let mut playlist = Subject::entry(&own());
    playlist.art_url = cover;
    for (subject, size) in [(song, art::Size::Row), (playlist, art::Size::Card)] {
        let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
        let key = ("cover-99".to_owned(), size);
        assert!(!app.pictures().contains(&key));
        let _ = app.update(Message::Offer(Box::new(subject), Point::ORIGIN));
        assert!(app.pictures().contains(&key));
    }
}

#[test]
fn a_menu_closes_without_doing_anything() {
    let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
    open(&mut app, SONG);
    let beside = act(&app, |window| {
        window.point_at(Point::new(20.0, 400.0));
        let _ = window.simulate(iced_test::simulator::click());
    });
    assert!(matches!(beside.as_slice(), [Message::Menu(Pick::Close)]));
    let _ = app.update(Message::Menu(Pick::Close));
    assert!(app.menu.is_none());

    open(&mut app, SONG);
    let _ = app.update(Message::Go(Page::Home));
    assert!(app.menu.is_none(), "another page");
    open(&mut app, SONG);
    let _ = app.update(Message::View("kids".parse().unwrap()));
    assert!(app.menu.is_none(), "another library");
}

#[test]
fn a_song_is_taken_out_of_an_own_playlist_only() {
    let mut app = on(Page::Open(own()), DESKTOP);
    let shelf = Shelf::of(&own().uri);
    let songs = |app: &App| app.shelf(&shelf).unwrap().tracks.len();
    let before = songs(&app);
    open(&mut app, SONG);
    click(&mut app, "Remove from this playlist");
    assert_eq!(songs(&app), before - 1);

    app.page = Page::Library(Shelf::Liked);
    open(&mut app, SONG);
    let choices = menu(&app).choices();
    assert!(!choices.contains(&(Choice::TakeOut, true)));
}

#[test]
fn a_playlist_gets_another_name() {
    let mut app = on(Page::Open(own()), DESKTOP);
    app.history = vec![Page::Library(Shelf::Playlists), Page::Open(own())];
    let subject = Subject::entry(&own());
    let _ = app.update(Message::Offer(Box::new(subject), Point::new(500.0, 200.0)));
    draw(&mut app, "menu-playlist", None);
    click(&mut app, "Rename…");
    draw(&mut app, "menu-rename", None);
    assert_eq!(menu(&app).stage, Stage::OtherName("Sunday Morning".into()));
    let _ = app.update(Message::Menu(Pick::Write("Monday".into())));
    let messages = act(&app, |window| {
        window.click("Rename").expect("the button");
    });
    assert!(matches!(messages.as_slice(), [Message::Menu(Pick::Name)]));
    let edit = menu(&app).named().unwrap();
    let edited = |answer| {
        let done = edit_done(&edit, "");
        Message::Menu(Pick::Edited(alex(), edit.clone(), done, answer))
    };
    let _ = app.update(edited(Err("Offline".into())));
    assert_eq!(said(&mut app), "Offline");
    assert_eq!(app.page, Page::Open(own()));
    let _ = app.update(edited(Ok(own().uri)));
    assert_eq!(said(&mut app), "It is called “Monday” now");
    for page in [&app.page, &app.history[1]] {
        assert!(matches!(page, Page::Open(entry) if entry.title == "Monday"));
    }
    let list = app.shelf(&Shelf::Playlists).unwrap();
    assert_eq!(list.entries[0].title, "Monday");
}

#[test]
fn a_deleted_playlist_is_left() {
    let mut app = on(Page::Open(own()), DESKTOP);
    app.history = vec![Page::Library(Shelf::Playlists), Page::Open(own())];
    let subject = Subject::entry(&own());
    let _ = app.update(Message::Offer(Box::new(subject), Point::new(500.0, 200.0)));
    click(&mut app, "Delete this playlist…");
    draw(&mut app, "menu-delete", None);
    click(&mut app, "Delete");
    assert_eq!(app.page, Page::Library(Shelf::Playlists));
    assert!(app.history.is_empty());
    let list = app.shelf(&Shelf::Playlists).unwrap();
    assert!(list.entries.iter().all(|entry| entry.uri != own().uri));
    let failed = Message::Hearted(alex(), own().uri, Err("Offline".into()));
    let _ = app.update(failed);
    assert_eq!(said(&mut app), "Offline");
}

#[test]
fn an_album_is_saved_as_an_album_or_as_a_playlist() {
    let album = Entry {
        uri: uri("album", 1),
        title: "Evening Rooms".into(),
        can_change: false,
        is_own: None,
        ..own()
    };
    let mut app = on(Page::Open(album.clone()), DESKTOP);
    let ask = |app: &mut App| {
        let subject = Box::new(Subject::entry(&album));
        let _ = app.update(Message::Offer(subject, Point::new(500.0, 200.0)));
        known(app, false);
    };
    ask(&mut app);
    click(&mut app, "Save as an album");
    assert_eq!(said(&mut app), "Saved to your library");
    ask(&mut app);
    click(&mut app, "Save as a playlist");
    assert!(app.menu.is_none());
    let edit = Edit::Create {
        name: PlaylistName::from_title("Evening Rooms").unwrap(),
        media: otonari_core::MediaList::one(album.uri),
    };
    let done = edit_done(&edit, "");
    let made = Message::Menu(Pick::Edited(alex(), edit, done, Ok(uri("playlist", 9))));
    let _ = app.update(made);
    assert_eq!(said(&mut app), "Made the playlist “Evening Rooms”");
}

#[test]
fn a_new_playlist_needs_a_name() {
    let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
    open(&mut app, SONG);
    click(&mut app, "Add to a playlist…");
    click(&mut app, "New playlist…");
    let nothing = act(&app, |window| {
        window.click("Make it").expect("the button");
    });
    assert!(nothing.is_empty());
    let _ = app.update(Message::Menu(Pick::Write("Rain".into())));
    assert!(
        matches!(menu(&app).named(), Some(Edit::Create { name, .. }) if name.as_str() == "Rain")
    );
    click(&mut app, "Make it");
    assert!(app.menu.is_none());
}

#[test]
fn all_playlists_are_offered_but_a_failure_waits_for_somebody() {
    let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
    open(&mut app, SONG);
    click(&mut app, "Add to a playlist…");
    let next = |app: &App| app.shelf(&Shelf::Playlists).unwrap().loading;
    let answer = |offset, next| {
        let page = otonari_core::Page {
            items: playlists(),
            next,
            order: None,
        };
        let answer = Ok(Answer::Entries(page));
        Message::Loaded(alex(), Shelf::Playlists, offset, answer)
    };
    let _ = app.update(answer(0, Some(50)));
    assert!(next(&app), "the rest is loaded at once");
    let failed = Err("Too many requests".into());
    let _ = app.update(Message::Loaded(alex(), Shelf::Playlists, 50, failed));
    assert!(!next(&app));
    draw(&mut app, "menu-playlists-failed", None);
    click(&mut app, "Try again");
    assert!(next(&app));
    let _ = app.update(answer(50, None));
    assert!(!next(&app));
}

#[test]
fn what_plays_has_a_menu_too() {
    // Below the picture on phones, and at the left of the bar.
    let bar = (200_u16..300, 740_u16..820);
    let beside = (300..420, 500..560);
    for (size, page, (across, down)) in
        [(DESKTOP, Page::Rooms, bar), (PHONE, Page::Playing, beside)]
    {
        let mut app = on(page, size);
        paint(&mut app);
        let messages = act(&app, |window| {
            for y in down.step_by(12) {
                for x in across.clone().step_by(12) {
                    window.point_at(Point::new(x.into(), y.into()));
                    let _ = window.simulate(iced_test::simulator::click());
                }
            }
        });
        let is_offer = |message: &Message| {
            let Message::Offer(subject, _) = message else {
                return false;
            };
            subject.title == "Paper Lanterns"
        };
        assert!(messages.iter().any(is_offer), "{size:?}");
    }
    let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
    open(&mut app, SONG);
    let messages = act(&app, |window| {
        window.click("Play next").expect("it can be chosen");
    });
    update(&mut app, messages);
    assert_eq!(said(&mut app), "Choose a room first");
}

#[test]
fn a_mix_is_kept_as_a_playlist() {
    let mut app = on(Page::Home, DESKTOP);
    click(&mut app, "Past year");
    assert!(matches!(&app.page, Page::Made(made) if made.title == "Past year"));
    click(&mut app, "Save as a playlist");
    assert_eq!(said(&mut app), "Making the playlist…");
    let messages = act(&app, |window| {
        window.click("Save as a playlist").expect("it is there");
    });
    assert!(messages.is_empty(), "it is being made already");
    let other = Edit::Create {
        name: "Another".parse().unwrap(),
        media: MediaList::one(uri("track", 1)),
    };
    let mix = app.keeping.clone().expect("it is being made");
    for (edit, is_done) in [(other, false), (mix, true)] {
        let answer = Ok(uri("playlist", 9));
        let _ = app.update(Message::Menu(Pick::Edited(
            alex(),
            edit,
            String::new(),
            answer,
        )));
        assert_eq!(app.keeping.is_none(), is_done);
    }
    let _ = app.update(Message::Choose("sonos:RINCON_4".parse().unwrap()));
    let before = app.wish;
    click(&mut app, "Play");
    assert_ne!(app.wish, before);
}

#[test]
fn a_song_leads_to_its_station() {
    let mut app = on(Page::Library(Shelf::Liked), DESKTOP);
    open(&mut app, SONG);
    click(&mut app, "Show its station");
    assert!(app.menu.is_none());
    let Page::Made(made) = &app.page else {
        panic!("the station is open");
    };
    assert_eq!(made.shelf, Shelf::Station(uri("track", 3)));
    assert_eq!(made.title, SONG);
    assert!(app.shelves_on().contains(&made.shelf));
}

#[test]
fn a_mood_has_playlists_and_nothing_to_play_at_once() {
    let mut app = on(Page::Home, DESKTOP);
    click(&mut app, "Chill");
    assert!(matches!(&app.page, Page::Made(made) if made.kind == "Mood"));
    act(&app, |window| {
        assert!(window.find("Good Night Stories").is_ok());
        assert!(window.find("Play").is_err());
    });
    let _ = app.update(Message::Back);
    assert_eq!(app.page, Page::Home);
}

#[test]
fn a_mood_leads_to_the_others_and_back_leaves_them_all() {
    let mut app = on(Page::Home, DESKTOP);
    click(&mut app, "Chill");
    for name in ["Party", "Road trip"] {
        click(&mut app, name);
        assert!(matches!(&app.page, Page::Made(made) if made.title == name));
    }
    let _ = app.update(Message::Back);
    assert_eq!(app.page, Page::Home);
}

#[test]
fn a_mix_has_the_cover_of_whose_library_is_shown() {
    let mut app = on(Page::Home, DESKTOP);
    click(&mut app, "Past year");
    let Page::Made(made) = app.page.clone() else {
        panic!("the mix is open");
    };
    assert!(app.art_of(&made).is_some());
    let _ = app.update(Message::View("kids".parse().unwrap()));
    assert_eq!(app.art_of(&made), None);
}
