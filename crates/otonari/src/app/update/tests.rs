use iced::Point;
use otonari_core::client::Subject;
use otonari_core::{Output, SearchResults, Volume};
use otonari_design::Scheme;

use super::super::prefs::Prefs;
use super::super::preview::{demo, playlists, uri};
use super::super::settings::Setting;
use super::*;
use crate::link::Link;

mod window;

fn app() -> App {
    demo(Scheme::Dark, iced::Size::new(1280.0, 820.0))
}

fn room(id: &str) -> OutputId {
    format!("sonos:{id}").parse().unwrap()
}

fn press(app: &mut App, key: Key, modifiers: keyboard::Modifiers) {
    let _ = app.update(Message::Key(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    }));
}

/// The earlier searches of whoever's library is shown.
fn kept(app: &App) -> Vec<String> {
    let kept = app.prefs.searches.matching(app.viewer().unwrap(), "");
    kept.into_iter().map(str::to_owned).collect()
}

#[test]
fn the_player_shows_what_plays_until_a_room_is_chosen() {
    let mut app = app();
    assert_eq!(app.output().unwrap().id, room("RINCON_1"));
    assert_eq!(app.target(), None);
    let _ = app.update(Message::Choose(room("RINCON_2")));
    assert_eq!(app.output().unwrap().id, room("RINCON_2"));
    assert_eq!(app.leader().unwrap().id, room("RINCON_1"));
    let gone = Event::OutputGone {
        output: room("RINCON_2"),
    };
    let _ = app.update(Message::Told(gone));
    assert_eq!(app.output().unwrap().id, room("RINCON_1"));
}

#[test]
fn no_song_plays_in_a_room_nobody_chose() {
    let mut app = app();
    let song = vec![uri("track", 2)];
    let _ = app.update(Message::Play(song, PlayMode::Now));
    assert_eq!(app.toast.take().unwrap().text, "Choose a room first");
    let _ = app.update(Message::PlayFrom(Shelf::Liked, 0));
    assert!(app.toast.take().is_some());
    let output = room("RINCON_1");
    let _ = app.update(Message::Told(Event::OutputGone { output }));
    assert_eq!(app.output(), None);
    let _ = app.update(Message::PlayPause);
    assert!(app.toast.is_some());
    app.size.width = 400.0;
    let _ = app.update(Message::PlayPause);
    assert_eq!(app.page, Page::Rooms);
}

fn now(app: &mut App, id: &str, status: Status) {
    let output = room(id);
    let playback = Playback {
        status,
        ..app.state.outputs()[&output].playback.clone()
    };
    let _ = app.update(Message::Told(Event::PlaybackChanged { output, playback }));
}

#[test]
fn a_paused_room_stays_in_the_player_but_gets_no_new_music() {
    let mut app = app();
    let _ = app.update(Message::Desktop(Control::PlayPause));
    assert_eq!(app.leader().unwrap().playback.status, Status::Paused);
    now(&mut app, "RINCON_3", Status::Playing);
    assert_eq!(app.output().unwrap().id, room("RINCON_1"));
    assert_eq!(app.target(), None);
    assert_eq!(app.prefs.output, None);
    let _ = app.update(Message::Play(vec![uri("track", 2)], PlayMode::Now));
    assert_eq!(app.toast.take().unwrap().text, "Choose a room first");
}

#[test]
fn a_song_that_starts_can_be_paused_at_once() {
    let mut app = app();
    let _ = app.update(Message::Choose(room("RINCON_4")));
    let _ = app.update(Message::Play(vec![uri("track", 2)], PlayMode::Now));
    let status = |app: &App| app.leader().unwrap().playback.status;
    assert_eq!(status(&app), Status::Loading);
    now(&mut app, "RINCON_4", Status::Paused);
    assert_eq!(status(&app), Status::Loading, "only the song before pauses");
    let _ = app.update(Message::PlayPause);
    assert_eq!(status(&app), Status::Paused);
}

#[test]
fn a_pressed_button_does_not_flip_back() {
    let mut app = app();
    let status = |app: &App| app.leader().unwrap().playback.status;
    let _ = app.update(Message::PlayPause);
    now(&mut app, "RINCON_1", Status::Playing);
    assert_eq!(status(&app), Status::Paused, "an old answer");
    let mut told = app.leader().unwrap().clone();
    told.playback.status = Status::Playing;
    let _ = app.update(Message::Told(Event::OutputChanged { output: told }));
    assert_eq!(status(&app), Status::Paused, "in every kind of news");
    let _ = app.update(Message::Done(app.presses.last(), Ok(None)));
    assert_eq!(status(&app), Status::Paused);
    now(&mut app, "RINCON_1", Status::Playing);
    assert_eq!(status(&app), Status::Playing, "somebody else goes on");
}

#[test]
fn a_command_that_failed_leaves_no_trace() {
    let mut app = app();
    let failed = || Err("No answer".into());
    let status = |app: &App| app.leader().unwrap().playback.status;
    let _ = app.update(Message::PlayPause);
    let _ = app.update(Message::Done(app.presses.last(), failed()));
    assert_eq!(status(&app), Status::Playing, "it did not pause");

    let _ = app.update(Message::Choose(room("RINCON_4")));
    let before = status(&app);
    let _ = app.update(Message::Play(vec![uri("track", 2)], PlayMode::Now));
    let play = app.presses.last();
    let _ = app.update(Message::PlayPause);
    let pause = app.presses.last();
    let _ = app.update(Message::Done(play, failed()));
    assert_eq!(status(&app), Status::Paused, "the later one counts");
    let _ = app.update(Message::Done(pause, failed()));
    assert_eq!(status(&app), before);
    let _ = app.update(Message::Play(vec![uri("track", 2)], PlayMode::Now));
    let _ = app.update(Message::Done(app.presses.last(), failed()));
    assert_eq!(status(&app), before);
}

#[test]
fn the_player_follows_the_music_when_nobody_used_it() {
    let mut app = app();
    now(&mut app, "RINCON_3", Status::Playing);
    assert_eq!(app.output().unwrap().id, room("RINCON_1"), "it still plays");
    now(&mut app, "RINCON_1", Status::Stopped);
    assert_eq!(app.output().unwrap().id, room("RINCON_3"));
}

#[test]
fn a_chosen_room_that_is_gone_is_not_replaced() {
    let mut app = app();
    let _ = app.update(Message::Choose(room("RINCON_4")));
    for id in [
        "sonos:RINCON_1",
        "sonos:RINCON_2",
        "sonos:RINCON_4",
        "connect:phone",
        "local",
    ] {
        let output = id.parse().unwrap();
        let _ = app.update(Message::Told(Event::OutputGone { output }));
    }
    assert_eq!(app.state.outputs().len(), 1);
    assert_eq!(app.target(), None);
}

#[test]
fn a_long_list_plays_where_it_was_started() {
    let mut app = app();
    let _ = app.update(Message::PlayAll(Shelf::Liked));
    assert_eq!(app.toast.take().unwrap().text, "Choose a room first");
    let _ = app.update(Message::Choose(room("RINCON_4")));
    let place = app.place().unwrap();
    let _ = app.update(Message::PlayAll(Shelf::Liked));
    let first = app.wish;
    let _ = app.update(Message::Choose(room("RINCON_3")));
    assert_ne!(app.place().unwrap(), place);
    let _ = app.update(Message::Play(vec![uri("track", 2)], PlayMode::Now));
    let late = Err("this one was given up".into());
    let _ = app.update(Message::Gathered(first, place, late));
    assert!(app.toast.is_none());
}

#[test]
fn a_room_that_belongs_to_somebody_plays_from_their_account() {
    let mut app = app();
    assert_eq!(app.place(), None);
    let who = |app: &App| app.place().unwrap().profile.map(|who| who.to_string());
    let _ = app.update(Message::Choose(room("RINCON_4")));
    assert_eq!(who(&app).as_deref(), Some("alex"));
    let _ = app.update(Message::View("kids".parse().unwrap()));
    assert_eq!(who(&app).as_deref(), Some("kids"));
    let _ = app.update(Message::Choose(room("RINCON_3")));
    assert_eq!(who(&app), None);
}

#[test]
fn a_drag_stays_with_its_room() {
    let mut app = app();
    let (living, nursery) = (room("RINCON_1"), room("RINCON_3"));
    let _ = app.update(Message::VolumeMoved(living.clone(), 40.0));
    now(&mut app, "RINCON_1", Status::Paused);
    now(&mut app, "RINCON_3", Status::Playing);
    assert_eq!(app.output().unwrap().id, living);
    let _ = app.update(Message::VolumeMoved(nursery.clone(), 70.0));
    assert!(app.dials.value(&nursery).is_none());
    let _ = app.update(Message::Released);
    let _ = app.update(Message::VolumeSent(living.clone(), Ok(())));
    app.dials.reported(&living);
    assert!(app.dials.is_empty(), "it was let go");
    let _ = app.update(Message::VolumeMoved(nursery.clone(), 15.0));
    assert!(app.dials.value(&nursery).is_some());
}

#[test]
fn a_jump_belongs_to_its_track() {
    let mut app = app();
    let _ = app.update(Message::Seeking(90_000.0));
    let next = Playback {
        item: app.state.outputs()[&room("RINCON_3")].playback.item.clone(),
        position_ms: 0,
        ..app.leader().unwrap().playback.clone()
    };
    let output = room("RINCON_1");
    let _ = app.update(Message::Told(Event::PlaybackChanged {
        output,
        playback: next,
    }));
    assert_eq!(app.sought(), None);
    let _ = app.update(Message::Released);
    assert_eq!(app.leader().unwrap().playback.position_ms, 0);
    assert!(app.seeking.is_none());
}

#[test]
fn the_ring_of_a_room_follows_a_jump_in_it() {
    let mut app = app();
    let share = |app: &App, id: &str| app.share(&app.state.outputs()[&room(id)]);
    let (living, nursery) = (share(&app, "RINCON_1"), share(&app, "RINCON_3"));
    assert!((living.unwrap() - 63.0 / 157.0).abs() < 0.001);
    assert_eq!(nursery, Some(0.0));
    let _ = app.update(Message::Seeking(78_500.0));
    assert!((share(&app, "RINCON_1").unwrap() - 0.5).abs() < 0.001);
    assert_eq!(share(&app, "RINCON_3"), nursery);
    assert_eq!(share(&app, "RINCON_4"), None, "nothing plays there");
}

#[test]
fn bars_move_until_somebody_turns_that_off() {
    let mut app = app();
    assert!(!app.prefs.still_bars);
    let _ = app.update(Message::Set(Setting::MovingBars(false)));
    assert!(app.prefs.still_bars);
    let _ = app.update(Message::Set(Setting::MovingBars(true)));
    assert!(!app.prefs.still_bars);
}

#[test]
fn another_login_shows_another_library() {
    let mut app = app();
    assert!(app.shelf(&Shelf::Liked).is_some());
    let mut profiles: Vec<_> = app.state.profiles().values().cloned().collect();
    for profile in &mut profiles {
        profile.login_until = profile.login_until.map(|until| until + 60);
    }
    let _ = app.update(Message::Told(Event::ProfilesChanged { profiles }));
    assert!(app.shelf(&Shelf::Liked).is_none());
    let home = app.shelf(&Shelf::Recent);
    assert!(home.is_some_and(|list| list.loading), "loaded again");
}

#[test]
fn a_queue_that_does_not_load_says_so() {
    let mut app = app();
    let id = room("RINCON_1");
    let failed = Err("No answer".to_owned());
    let _ = app.update(Message::QueueLoaded(0, id.clone(), failed.clone()));
    assert!(app.queue().is_some(), "the old one is better than nothing");
    assert!(app.toast.take().is_some());
    app.queue = None;
    let _ = app.update(Message::QueueLoaded(0, id.clone(), failed.clone()));
    assert_eq!(app.queue, Some((id, failed)));
}

#[tokio::test]
async fn looking_only_remembers_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let settings = r#"{"sonos": {"speakers": ["127.0.0.1:9"]}}"#;
    std::fs::write(folder.path().join("settings.json"), settings).unwrap();
    let store = otonari_engine::Store::open(folder.path()).unwrap();
    let engine = otonari_engine::Engine::start(otonari_engine::Config::new(store)).unwrap();
    let path = folder.path().join("window.json");
    for (link, is_kept) in [
        (Link::only_looking(engine.clone()), false),
        (Link::new(engine), true),
    ] {
        let mut app = App::new(link, Prefs::default(), Some(folder.path().to_owned()));
        let _ = app.update(Message::Choose(room("RINCON_1")));
        assert_eq!(path.exists(), is_kept);
    }
}

#[tokio::test]
async fn agents_get_in_while_that_is_turned_on() {
    let folder = tempfile::tempdir().unwrap();
    let settings = r#"{"sonos": {"speakers": ["127.0.0.1:9"]}}"#;
    std::fs::write(folder.path().join("settings.json"), settings).unwrap();
    let store = otonari_engine::Store::open(folder.path()).unwrap();
    let engine = otonari_engine::Engine::start(otonari_engine::Config::new(store)).unwrap();
    let (path, door) = (folder.path().join(PREFS), folder.path().join("mcp.sock"));
    let start = |link| App::new(link, Prefs::load(&path), Some(folder.path().to_owned()));
    let turn = |app: &mut App, on| {
        let _ = app.update(Message::Set(Setting::Agent(on)));
    };
    let mut app = start(Link::new(engine.clone()));
    assert!(!door.exists(), "it is off at first");
    turn(&mut app, true);
    assert!(door.exists() && app.toast.is_none());
    drop(app);
    assert!(!door.exists());

    let mut looking = start(Link::only_looking(engine.clone()));
    assert!(!door.exists() && looking.toast.is_none());
    turn(&mut looking, true);
    assert!(!door.exists() && looking.toast.is_some());

    let mut app = start(Link::new(engine.clone()));
    assert!(door.exists(), "it was left on");
    turn(&mut app, false);
    assert!(!door.exists() && !Prefs::load(&path).agent);

    std::fs::write(&door, "not a socket").unwrap();
    turn(&mut app, true);
    assert!(app.toast.is_some() && !Prefs::load(&path).agent);
}

#[test]
fn back_returns_to_where_one_came_from() {
    let mut app = app();
    let _ = app.update(Message::Go(Page::Rooms));
    let _ = app.update(Message::Go(Page::Queue));
    let _ = app.update(Message::Go(Page::Queue));
    press(
        &mut app,
        Key::Named(Named::Escape),
        keyboard::Modifiers::default(),
    );
    assert_eq!(app.page, Page::Rooms);
    let _ = app.update(Message::Back);
    let _ = app.update(Message::Back);
    assert_eq!(app.page, Page::Home);
    press(
        &mut app,
        Key::Character("k".into()),
        keyboard::Modifiers::CTRL,
    );
    assert_eq!(app.page, Page::Search);
}

#[test]
fn only_the_last_search_counts() {
    let mut app = app();
    let _ = app.update(Message::Search("even".into()));
    let first = app.search.generation;
    let _ = app.update(Message::SearchNow(first));
    let _ = app.update(Message::Search("evening".into()));
    let late = Ok(Answer::Found(SearchResults::default()));
    let _ = app.update(Message::Found(first + 1, late.clone()));
    assert!(app.search.results.is_none() && app.search.loading);
    let _ = app.update(Message::Found(app.search.generation, late));
    assert!(app.search.results.is_some() && !app.search.loading);
    let _ = app.update(Message::Search(" ".into()));
    assert!(app.search.results.is_none() && !app.search.loading);
}

#[test]
fn a_search_is_kept_once_it_is_complete() {
    let mut app = app();
    let _ = app.update(Message::Go(Page::Search));
    for text in ["r", "rai", "rain"] {
        let _ = app.update(Message::Search(text.into()));
    }
    let _ = app.update(Message::SearchNow(app.search.generation));
    assert!(kept(&app).is_empty(), "somebody still types");
    let _ = app.update(Message::Go(Page::Home));
    assert_eq!(kept(&app), ["rain"]);

    let _ = app.update(Message::Back);
    let _ = app.update(Message::Search("fox".into()));
    let _ = app.update(Message::Searched);
    assert_eq!(kept(&app), ["fox", "rain"]);
    let _ = app.update(Message::Search("ra".into()));
    assert_eq!(app.offered(), ["rain"]);
    let _ = app.update(Message::SearchAgain("rain".into()));
    assert!(app.search.loading && app.search.text == "rain");
    assert!(app.offered().is_empty(), "the results are what counts now");
    assert_eq!(kept(&app), ["rain", "fox"]);
    let _ = app.update(Message::ForgetSearch("fox".into()));
    assert_eq!(kept(&app), ["rain"]);

    let profiles = app.state.profiles().values();
    let profiles = profiles.filter(|one| one.id.to_string() != "alex");
    let profiles = profiles.cloned().collect();
    let _ = app.update(Message::Told(Event::ProfilesChanged { profiles }));
    let alex = "alex".parse().unwrap();
    assert!(app.prefs.searches.matching(&alex, "").is_empty());
}

#[test]
fn a_search_belongs_to_whom_the_library_was_shown_of() {
    let mut app = app();
    let _ = app.update(Message::Go(Page::Search));
    let _ = app.update(Message::Search("rain".into()));
    let _ = app.update(Message::View("kids".parse().unwrap()));
    assert!(kept(&app).is_empty());
    let _ = app.update(Message::View("alex".parse().unwrap()));
    assert_eq!(kept(&app), ["rain"]);
}

#[test]
fn a_moving_slider_is_not_pulled_back() {
    let mut app = app();
    let id = room("RINCON_1");
    let shown = |app: &App| app.volume(app.state.outputs().get(&id).unwrap());
    let report = |volume| {
        Message::Told(Event::VolumeChanged {
            output: id.clone(),
            volume: Volume::new(volume),
            muted: false,
        })
    };
    let _ = app.update(Message::VolumeMoved(id.clone(), 40.0));
    let _ = app.update(Message::VolumeMoved(id.clone(), 50.0));
    let _ = app.update(report(40));
    assert!((shown(&app) - 50.0).abs() < 0.1);
    let _ = app.update(Message::VolumeSent(id.clone(), Ok(())));
    let _ = app.update(Message::Released);
    let _ = app.update(Message::VolumeSent(id.clone(), Ok(())));
    assert!((shown(&app) - 50.0).abs() < 0.1);
    // A limit of 45 kept it lower.
    let _ = app.update(report(45));
    assert!((shown(&app) - 45.0).abs() < 0.1);
}

#[test]
fn a_volume_that_did_not_arrive_goes_back() {
    let mut app = app();
    let id = room("RINCON_1");
    let _ = app.update(Message::VolumeMoved(id.clone(), 70.0));
    let _ = app.update(Message::VolumeSent(id, Err("No answer".into())));
    assert!(app.dials.is_empty());
    assert_eq!(app.toast.as_ref().unwrap().text, "No answer");
}

#[test]
fn seeking_shows_the_new_position_at_once() {
    let mut app = app();
    let _ = app.update(Message::Seeking(90_000.0));
    let _ = app.update(Message::Released);
    let position = app.leader().unwrap().playback.position_at(now_ms());
    assert!((90_000..91_000).contains(&position), "{position}");
    let _ = app.update(Message::Desktop(Control::SeekBy(-200_000)));
    assert!(app.leader().unwrap().playback.position_at(now_ms()) < 1000);
}

#[test]
fn the_heart_belongs_to_the_track_and_the_viewer() {
    let mut app = app();
    assert!(app.heart.is_some());
    let _ = app.update(Message::View("kids".parse().unwrap()));
    assert!(app.heart.is_none());
    let answer = Ok(Answer::Saved(vec![false]));
    let kids: ProfileId = "kids".parse().unwrap();
    let alex: ProfileId = "alex".parse().unwrap();
    let _ = app.update(Message::Hearts(alex, uri("track", 1), answer.clone()));
    assert!(app.heart.is_none(), "somebody else's");
    let _ = app.update(Message::Hearts(kids, uri("track", 1), answer));
    assert!(app.heart.is_some());
    let _ = app.update(Message::Heart(uri("track", 1), true));
    assert!(app.heart.as_ref().is_some_and(|(_, _, saved)| *saved));
    let failed = Err("Offline".into());
    let kids: ProfileId = "kids".parse().unwrap();
    let _ = app.update(Message::Hearted(kids, uri("track", 1), failed));
    assert!(app.heart.is_none(), "asked again");
}

#[test]
fn escape_closes_the_menu_before_it_leaves_the_page() {
    let mut app = app();
    let _ = app.update(Message::Go(Page::Library(Shelf::Liked)));
    let song = Subject::entry(&playlists().remove(0));
    let _ = app.update(Message::Offer(Box::new(song), Point::ORIGIN));
    let none = keyboard::Modifiers::empty();
    press(&mut app, Key::Character("/".into()), none);
    assert!(app.menu.is_some(), "other keys are for the menu");
    let mut escape = || {
        press(&mut app, Key::Named(Named::Escape), none);
        (app.menu.is_some(), app.page.clone())
    };
    assert_eq!(escape(), (false, Page::Library(Shelf::Liked)));
    assert_eq!(escape(), (false, Page::Home));
}

#[test]
fn the_desktop_sees_the_chosen_room() {
    let mut app = app();
    let shown = app.shown.subscribe();
    assert!((shown.borrow().volume - 0.32).abs() < 0.001);
    let _ = app.update(Message::Choose(room("RINCON_3")));
    assert!((shown.borrow().volume - 0.12).abs() < 0.001);
    assert_eq!(shown.borrow().playback.status, Status::Paused);
}

#[test]
fn a_new_room_appears() {
    let mut app = app();
    let output = Output::new(room("RINCON_9"), "Attic");
    let _ = app.update(Message::Told(Event::OutputChanged { output }));
    assert_eq!(app.state.outputs().len(), 7);
}

#[tokio::test]
async fn what_is_known_plays_even_when_the_rest_is_missing() {
    let sam: ProfileId = "sam".parse().unwrap();
    let known = vec![uri("track", 1)];
    let ask = |known, next| play::gather(Link::nowhere(), sam.clone(), Shelf::Liked, known, next);
    assert_eq!(ask(known.clone(), Some(1)).await, Ok(known.clone()));
    assert_eq!(ask(known.clone(), None).await, Ok(known));
    assert!(ask(Vec::new(), Some(0)).await.is_err());
}
