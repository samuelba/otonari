//! Draws the window with a made-up household, without a display and without contacting anything.
//! With `OTONARI_PREVIEW=<folder>` the pictures are written there to look at.

use iced::widget::image::Handle;
use iced::{Color, Size, mouse};
use iced_test::core::renderer::Headless;
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::simulator::Simulator;
use otonari_core::api::SonosAccount;
use otonari_core::client::{Made, Shelf};
use otonari_core::{
    Answer, Entry, Event, Item, LocalPlayer, LocalStage, MediaUri, Mood, Order, Output, OutputId,
    Page as Part, Period, Playback, Profile, Queue, Repeat, SearchResults, Searches, State, Status,
    Volume,
};
use otonari_design::Scheme;

use super::art::Picture;
use super::prefs::{Appearance, Prefs};
use super::settings::Setting;
use super::{App, Message, Page, now_ms};
use crate::link::Link;

const DESKTOP: Size = Size::new(1280.0, 820.0);
const TABLET: Size = Size::new(900.0, 700.0);
const PHONE: Size = Size::new(400.0, 780.0);

pub fn uri(kind: &str, number: usize) -> MediaUri {
    format!("spotify:{kind}:{number:022}").parse().unwrap()
}

fn item(number: usize, title: &str, artist: &str, album: &str) -> Item {
    Item {
        uri: Some(uri("track", number)),
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: album.to_owned(),
        art_url: Some(format!("cover-{}", number % 7)),
        duration_ms: Some(140_000 + 17_000 * number as u64),
    }
}

fn songs() -> Vec<Item> {
    vec![
        item(1, "Paper Lanterns", "Mira Halden", "Evening Rooms"),
        item(2, "The Slow Tide", "Harbour Choir", "Low Water"),
        item(3, "Glass Garden", "Ada Voss", "Glass Garden"),
        item(4, "窓の灯り", "小川ゆき", "隣の音"),
        item(
            5,
            "Cloud Counting",
            "Little Bear Band",
            "Songs for Sleepy Heads",
        ),
        item(6, "Northbound", "Ivo Lindqvist", "Night Trains"),
        item(7, "Copper Kettle", "Mira Halden", "Evening Rooms"),
        item(
            8,
            "A Very Long Title About Everything That Happened Last Summer by the Lake",
            "The Orchestra of Unfinished Sentences and Friends",
            "Everything That Happened, Collected and Remastered",
        ),
    ]
}

fn entry(kind: &str, number: usize, title: &str, subtitle: &str) -> Entry {
    Entry {
        uri: uri(kind, number),
        title: title.to_owned(),
        subtitle: subtitle.to_owned(),
        art_url: (number % 5 != 4).then(|| format!("cover-{}", number % 7)),
        can_change: kind == "playlist" && subtitle == "Alex",
        is_own: (kind == "playlist").then_some(subtitle == "Alex"),
    }
}

pub fn playlists() -> Vec<Entry> {
    vec![
        entry("playlist", 1, "Sunday Morning", "Alex"),
        entry("playlist", 2, "Good Night Stories", "Alex"),
        entry(
            "playlist",
            3,
            "Deep Focus for Long Afternoons at the Desk",
            "Robin",
        ),
        entry("playlist", 4, "Dinner", "Alex"),
        entry("playlist", 5, "Road Trip", "Robin"),
        entry("playlist", 6, "Rain", "Alex"),
    ]
}

fn person(id: &str, name: &str) -> Profile {
    Profile {
        id: id.parse().unwrap(),
        name: name.to_owned(),
        has_sonos: true,
        has_spotify: true,
        login_until: Some(now_ms() / 1000 + 170 * 24 * 60 * 60),
        volume_cap: None,
    }
}

fn household() -> Event {
    let room = |id: &str, name: &str, volume| Output {
        volume: Volume::new(volume),
        ..Output::new(format!("sonos:{id}").parse().unwrap(), name)
    };
    let mut living = room("RINCON_1", "Living Room", 32);
    living.playback = Playback {
        status: Status::Playing,
        item: songs().into_iter().next(),
        profile: Some("alex".parse().unwrap()),
        position_ms: 63_000,
        // Ahead of the clock, so that the picture is the same every time.
        measured_at_ms: u64::MAX,
        shuffle: true,
        repeat: Repeat::Off,
        crossfade: Some(false),
        trouble: None,
    };
    let mut kitchen = room("RINCON_2", "Kitchen", 24);
    kitchen.follows = Some(living.id.clone());
    let mut nursery = room("RINCON_3", "Kids' Bedroom", 12);
    nursery.default_profile = Some("kids".parse().unwrap());
    nursery.playback = Playback {
        status: Status::Paused,
        item: songs().into_iter().nth(4),
        ..Playback::default()
    };
    let study = room("RINCON_4", "Study", 18);
    let phone = Output {
        volume: Volume::new(60),
        ..Output::new("connect:phone".parse().unwrap(), "Robin's Phone")
    };
    let computer = Output {
        volume: Volume::new(35),
        ..Output::new(OutputId::Local, "This computer")
    };
    let mut kids = person("kids", "Kids");
    kids.volume_cap = Some(Volume::new(25));
    Event::Snapshot {
        outputs: vec![living, kitchen, nursery, study, phone, computer],
        profiles: vec![person("alex", "Alex"), kids],
        local: Some(LocalPlayer {
            stage: LocalStage::Ready,
            until: Some(now_ms() / 1000 + 5 * 24 * 60 * 60 + 60),
            profile: Some("alex".parse().unwrap()),
        }),
        searches: Searches::default(),
        now_ms: now_ms(),
    }
}

fn picture(url: &str) -> Picture {
    // Large pictures take long to make, and only matter to somebody who looks at them.
    let side: u16 = if std::env::var_os("OTONARI_PREVIEW").is_some() {
        320
    } else {
        64
    };
    let scale = f32::from(side) / 320.0;
    let number: usize = url.trim_start_matches("cover-").parse().unwrap_or(0);
    let colors = [
        (0x2b, 0x3a, 0x67),
        (0xc9, 0x5d, 0x4a),
        (0x3f, 0x7d, 0x6e),
        (0xe0, 0xa4, 0x58),
        (0x7a, 0x4e, 0x8a),
        (0x4a, 0x8f, 0xb8),
        (0xb0, 0x3a, 0x5b),
    ];
    let (red, green, blue) = colors[number % colors.len()];
    let tint = Color::from_rgb8(red, green, blue);
    let pixels = (0..side).flat_map(|y| {
        (0..side).flat_map(move |x| {
            let (x, y) = (f32::from(x) / scale, f32::from(y) / scale);
            let moon = (52.5 - (x - 210.0).hypot(y - 110.0)).clamp(0.0, 1.0);
            let shade = y / 10.0;
            let light = (shade + (90.0 - shade) * moon) / 255.0;
            let [red, green, blue] = [tint.r, tint.g, tint.b].map(|part| (part + light).min(1.0));
            Color::from_rgb(red, green, blue).into_rgba8()
        })
    });
    Picture {
        handle: Handle::from_rgba(side.into(), side.into(), pixels.collect::<Vec<u8>>()),
        tint,
    }
}

/// The window of a household where somebody listens already.
pub fn demo(scheme: Scheme, size: Size) -> App {
    let prefs = Prefs {
        appearance: match scheme {
            Scheme::Dark => Appearance::Dark,
            Scheme::Light => Appearance::Light,
        },
        width: size.width,
        height: size.height,
        ..Prefs::default()
    };
    let mut app = App::new(Link::nowhere(), prefs, None);
    app.dress();
    app.setup.open = false;
    app.setup.client_id = Some("0123456789abcdef0123456789abcdef".to_owned());
    let _ = app.update(Message::Told(household()));
    let alex = "alex".parse().unwrap();
    let tracks = |items| {
        Answer::Tracks(Part {
            items,
            next: None,
            order: None,
        })
    };
    let entries = |items| {
        Answer::Entries(Part {
            items,
            next: None,
            order: None,
        })
    };
    let own = |items: Vec<Item>| {
        let places = (0..).take(items.len()).collect();
        let version = Some("v1".to_owned());
        Answer::Tracks(Part {
            items,
            next: None,
            order: Some(Order { places, version }),
        })
    };
    let artists = vec![
        entry("artist", 1, "Mira Halden", ""),
        entry("artist", 2, "Harbour Choir", ""),
        entry("artist", 3, "Ivo Lindqvist", ""),
        entry("artist", 4, "Ada Voss", ""),
    ];
    let shelves = [
        (Shelf::Recent, tracks(songs())),
        (Shelf::Mix(Period::Weeks), tracks(songs())),
        (Shelf::Mix(Period::Months), tracks(songs())),
        (Shelf::Mix(Period::Year), tracks(songs())),
        (Shelf::Mood(Mood::Chill), entries(playlists())),
        (Shelf::Liked, tracks(songs())),
        (Shelf::Playlists, entries(playlists())),
        (Shelf::TopArtists, entries(artists.clone())),
        (Shelf::Artists, entries(artists)),
        (Shelf::of(&uri("playlist", 1)), own(songs())),
    ];
    for (shelf, answer) in shelves {
        app.shelves.open(&alex, &shelf, 0);
        app.shelves.loaded(&alex, &shelf, 0, Ok(answer), 0);
    }
    let queue = Queue {
        items: songs(),
        current: Some(1),
        version: 7,
        read_only: false,
        coming: 0,
    };
    app.queue = Some(("sonos:RINCON_1".parse().unwrap(), Ok(queue)));
    app.heart = Some((alex, uri("track", 1), true));
    app
}

fn on(page: Page, scheme: Scheme, size: Size) -> App {
    let mut app = demo(scheme, size);
    app.page = page;
    app
}

/// The headless renderer is not safe to use from several tests at once.
pub static RENDERER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Fills in the covers.
pub fn paint(app: &mut App) {
    for key in app.pictures() {
        let picture = picture(&key.0);
        app.covers.insert(key, Some(picture));
    }
}

/// Draws the window, and keeps the picture if somebody wants to look at it.
pub fn save(window: &mut Simulator<'_, Message>, app: &App, name: &str) {
    let snapshot = window.snapshot(&app.theme).expect("the window draws");
    if let Some(folder) = std::env::var_os("OTONARI_PREVIEW") {
        let path = std::path::Path::new(&folder).join(name);
        assert!(
            snapshot.matches_image(&path).expect("the picture saves"),
            "{name} looks different now: remove the old picture first"
        );
    }
}

/// Draws the window, and says what a click on the text `on` asks for.
pub fn draw(app: &mut App, name: &str, on: Option<&str>) -> Vec<Message> {
    paint(app);
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut simulator = Simulator::with_size(super::widget::settings(), app.size, app.view());
    save(&mut simulator, app, name);
    if let Some(label) = on {
        simulator.click(label).expect("the text is there");
    }
    simulator.into_messages().collect()
}

pub fn mix() -> Made {
    Made {
        art_url: Some("cover-3".into()),
        ..Made::mix(Period::Weeks, None)
    }
}

fn draw_browsing(size: Size, device: &str) {
    let sunday = Page::Open(playlists().remove(0));
    for (page, name) in [
        (Page::Home, "home"),
        (Page::Library(Shelf::Liked), "liked"),
        (Page::Library(Shelf::Playlists), "playlists"),
        (sunday, "playlist"),
        (Page::Made(mix()), "mix"),
        (Page::Made(Made::mood(Mood::Chill)), "mood"),
    ] {
        let mut app = on(page, Scheme::Dark, size);
        draw(&mut app, &format!("{name}-{device}"), None);
    }
}

fn draw_playing(size: Size, device: &str) {
    for (page, name) in [
        (Page::Rooms, "rooms"),
        (Page::Queue, "queue"),
        (Page::Playing, "playing"),
        (Page::Settings, "settings"),
    ] {
        let mut app = on(page, Scheme::Dark, size);
        draw(&mut app, &format!("{name}-{device}"), None);
    }
}

#[test]
fn browsing_draws_on_a_desktop() {
    draw_browsing(DESKTOP, "desktop");
}

#[test]
fn browsing_draws_on_a_tablet() {
    draw_browsing(TABLET, "tablet");
}

#[test]
fn browsing_draws_on_a_phone() {
    draw_browsing(PHONE, "phone");
}

#[test]
fn rooms_and_player_draw_on_a_desktop() {
    draw_playing(DESKTOP, "desktop");
}

#[test]
fn rooms_and_player_draw_on_a_tablet() {
    draw_playing(TABLET, "tablet");
}

#[test]
fn rooms_and_player_draw_on_a_phone() {
    draw_playing(PHONE, "phone");
}

#[test]
fn a_tab_that_does_not_play_says_what_to_do() {
    let hint = "Nothing is playing yet. Open the Spotify tab and press play there.";
    for (page, size, name) in [
        (Page::Rooms, DESKTOP, "stalled-desktop"),
        (Page::Playing, TABLET, "stalled-tablet"),
        (Page::Playing, PHONE, "stalled-phone"),
    ] {
        let mut app = on(page, Scheme::Dark, size);
        let id: OutputId = "connect:phone".parse().unwrap();
        let mut tab = app.state.outputs()[&id].clone();
        tab.name = "Web Player (Chrome)".into();
        tab.playback.status = Status::Stalled;
        tab.playback.item = songs().into_iter().next();
        let _ = app.update(Message::Told(Event::OutputChanged { output: tab }));
        let _ = app.update(Message::Choose(id));
        draw(&mut app, name, Some(hint));
    }
}

#[test]
fn light_windows_draw() {
    for (page, name) in [
        (Page::Home, "home-light"),
        (Page::Playing, "playing-light"),
        (Page::Settings, "settings-light"),
    ] {
        draw(&mut on(page, Scheme::Light, DESKTOP), name, None);
    }
    draw(
        &mut on(Page::Rooms, Scheme::Light, PHONE),
        "rooms-light",
        None,
    );
}

#[test]
fn search_shows_what_it_finds() {
    let mut app = on(Page::Search, Scheme::Dark, DESKTOP);
    draw(&mut app, "search-empty", None);
    let alex = "alex".parse().unwrap();
    for text in ["rain", "evergreen", "mira halden"] {
        app.prefs.searches.remember(&alex, text);
    }
    let messages = draw(&mut app, "search-earlier", Some("rain"));
    assert!(matches!(messages.as_slice(), [Message::SearchAgain(text)] if text == "rain"));
    app.search.text = "evening".to_owned();
    app.search.results = Some(SearchResults::default());
    draw(&mut app, "search-nothing", None);
    app.search.results = Some(SearchResults {
        tracks: songs(),
        albums: vec![entry("album", 1, "Evening Rooms", "Mira Halden")],
        artists: vec![entry("artist", 1, "Mira Halden", "")],
        playlists: playlists(),
    });
    app.search.text = "eve".to_owned();
    app.search.is_typed = true;
    let messages = draw(&mut app, "search-typing", Some("evergreen"));
    assert!(matches!(messages.as_slice(), [Message::SearchAgain(text)] if text == "evergreen"));
    app.search.is_typed = false;
    let messages = draw(&mut app, "search", Some("The Slow Tide"));
    assert!(matches!(
        messages.as_slice(),
        [Message::Play(media, otonari_core::PlayMode::Now)] if *media == [uri("track", 2)]
    ));
}

#[test]
fn an_open_room_offers_the_others() {
    let mut app = demo(Scheme::Dark, DESKTOP);
    app.expanded = Some("sonos:RINCON_1".parse().unwrap());
    app.say("Plays next in Living Room");
    let messages = draw(&mut app, "room-open", Some("+ Study"));
    let [Message::Do(room, otonari_core::Action::Join { leader })] = messages.as_slice() else {
        panic!("{messages:?}")
    };
    assert_eq!(room.to_string(), "sonos:RINCON_4");
    assert_eq!(leader.to_string(), "sonos:RINCON_1");
    let messages = draw(&mut app, "room-open", Some("On"));
    assert!(matches!(
        messages.as_slice(),
        [Message::Do(
            _,
            otonari_core::Action::SetCrossfade { crossfade: true }
        )]
    ));
}

#[test]
fn the_first_start_asks_for_one_thing_after_the_other() {
    let mut app = App::new(Link::nowhere(), Prefs::default(), None);
    assert!(app.setup.open);
    draw(&mut app, "welcome", None);
    app.setup.client_id = Some("0123456789abcdef0123456789abcdef".to_owned());
    draw(&mut app, "welcome-people", None);
    let _ = app.update(Message::Told(household()));
    app.setup.accounts = Some(vec![SonosAccount {
        serial: 3,
        favorites: vec!["Sunday Morning".to_owned(), "Dinner".to_owned()],
        suggestion: Some("alex".parse().unwrap()),
    }]);
    // Tall enough to see all of it.
    app.size.height = 1500.0;
    let messages = draw(&mut app, "welcome-accounts", Some("Alex?"));
    assert!(matches!(
        messages.as_slice(),
        [Message::Set(Setting::Link(person, 3))] if person.as_str() == "alex"
    ));
}

/// What the window asks for when the pointer does `event` at `at`.
fn point(
    app: &App,
    cache: Cache,
    renderer: &mut iced::Renderer,
    at: iced::Point,
    event: mouse::Event,
) -> (Vec<Message>, Cache) {
    let mut window = UserInterface::build(app.view(), app.size, cache, renderer);
    let mut messages = Vec::new();
    let _ = window.update(
        &[iced::Event::Mouse(event)],
        mouse::Cursor::Available(at),
        renderer,
        &mut iced_test::core::clipboard::Null,
        &mut messages,
    );
    (messages, window.into_cache())
}

#[test]
fn a_slider_that_changes_its_room_under_the_pointer_moves_nothing() {
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let renderer = <iced::Renderer as Headless>::new(
        super::widget::REGULAR,
        iced::Pixels(16.0),
        Some("tiny-skia"),
    );
    let mut renderer = futures::executor::block_on(renderer).unwrap();
    let mut app = demo(Scheme::Dark, DESKTOP);
    let press = mouse::Event::ButtonPressed(mouse::Button::Left);
    let bar = (740_u16..816).step_by(4);
    let (at, messages, cache) = bar
        .map(|y| iced::Point::new(1150.0, y.into()))
        .find_map(|at| {
            let (messages, cache) = point(&app, Cache::default(), &mut renderer, at, press);
            let is_volume = |message: &Message| matches!(message, Message::VolumeMoved(..));
            messages
                .iter()
                .any(is_volume)
                .then_some((at, messages, cache))
        })
        .expect("a volume in the player");
    for message in messages {
        let _ = app.update(message);
    }
    let _ = app.update(Message::Choose("sonos:RINCON_4".parse().unwrap()));
    let position = iced::Point::new(at.x + 40.0, at.y);
    let moved = mouse::Event::CursorMoved { position };
    let (messages, _) = point(&app, cache, &mut renderer, position, moved);
    let study = "sonos:RINCON_4".parse().unwrap();
    assert!(matches!(messages.as_slice(), [Message::VolumeMoved(room, _)] if *room == study));
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.dials.value(&study).is_none());
}

#[test]
fn the_ring_of_a_room_presses_its_button_once() {
    let mut app = on(Page::Rooms, Scheme::Dark, PHONE);
    paint(&mut app);
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut simulator = Simulator::with_size(super::widget::settings(), app.size, app.view());
    // The first card that has a button is that of the paused room.
    let title = simulator.find("Cloud Counting").expect("a paused room");
    let middle = title.bounds().y + 22.0;
    let right = app.size.width - 2.0 * otonari_design::space::L;
    for left_by in [1.5, 22.0] {
        simulator.point_at(iced::Point::new(right - left_by, middle));
        simulator.simulate(iced_test::simulator::click());
    }
    let messages: Vec<_> = simulator.into_messages().collect();
    let resumes = |message: &Message| {
        matches!(message, Message::Do(room, otonari_core::Action::Resume)
            if room.to_string() == "sonos:RINCON_3")
    };
    assert!(
        messages.len() == 2 && messages.iter().all(resumes),
        "{messages:?}"
    );
}

#[test]
fn removing_somebody_fits_on_a_phone() {
    let mut app = on(Page::Settings, Scheme::Dark, Size::new(360.0, 780.0));
    app.setup.removing = Some("alex".parse().unwrap());
    let messages = draw(&mut app, "settings-remove", Some("Keep"));
    assert!(matches!(
        messages.as_slice(),
        [Message::Set(Setting::AskRemove(None))]
    ));
}

#[test]
fn a_queue_can_be_asked_for_again() {
    let mut app = on(Page::Queue, Scheme::Dark, DESKTOP);
    let error = Err("The speaker does not answer".to_owned());
    app.queue = Some(("sonos:RINCON_1".parse().unwrap(), error));
    let messages = draw(&mut app, "queue-error", Some("Try again"));
    assert!(matches!(messages.as_slice(), [Message::Go(Page::Queue)]));
}

#[test]
fn the_first_page_says_once_what_went_wrong() {
    use otonari_core::client::HOME;

    let mut app = on(Page::Home, Scheme::Dark, DESKTOP);
    let alex: otonari_core::ProfileId = "alex".parse().unwrap();
    let later = u64::MAX / 2;
    for shelf in HOME {
        app.shelves.open(&alex, &shelf, later);
        let error = Err("Spotify is taking a break, back in 43 min".to_owned());
        app.shelves.loaded(&alex, &shelf, 0, error, later);
    }
    let messages = draw(&mut app, "home-break", Some("Try again"));
    assert!(matches!(messages.as_slice(), [Message::Go(Page::Home)]));
    let _one_at_a_time = RENDERER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut window = Simulator::with_size(super::widget::settings(), app.size, app.view());
    for shown in ["Jump back in", "Playlists", "Played the most"] {
        assert!(window.find(shown).is_ok(), "{shown} is kept");
    }
}

#[test]
fn the_sidebar_leads_to_every_part_of_the_library() {
    let short = Size::new(DESKTOP.width, 560.0);
    for (label, shelf) in [
        ("Liked songs", Shelf::Liked),
        ("Playlists", Shelf::Playlists),
        ("Albums", Shelf::Albums),
        ("Artists", Shelf::Artists),
    ] {
        let mut app = on(Page::Queue, Scheme::Dark, DESKTOP);
        let messages = draw(&mut app, "sidebar", Some(label));
        let [Message::Go(page)] = messages.as_slice() else {
            panic!("{label} asks for {messages:?}");
        };
        assert_eq!(*page, Page::Library(shelf));
    }
    let mut app = on(Page::Library(Shelf::Albums), Scheme::Dark, short);
    let messages = draw(&mut app, "sidebar-short", Some("Settings"));
    assert!(matches!(messages.as_slice(), [Message::Go(Page::Settings)]));
}

#[test]
fn an_empty_household_explains_itself() {
    let mut app = demo(Scheme::Dark, DESKTOP);
    app.state = State::default();
    draw(&mut app, "empty", None);
    app.page = Page::Rooms;
    draw(&mut app, "empty-rooms", None);
}

#[test]
fn this_computer_asks_for_what_is_missing() {
    let mut app = on(Page::Settings, Scheme::Dark, Size::new(900.0, 2600.0));
    for (stage, name, shows) in [
        (LocalStage::Off, "computer-off", None),
        (
            LocalStage::NotInstalled,
            "computer-install",
            Some("Get Soloist"),
        ),
        (LocalStage::NoKey, "computer-key", None),
        (LocalStage::Unpaired, "computer-pair", None),
        (LocalStage::Taken, "computer-taken", None),
        (LocalStage::Expired, "computer-expired", Some("Get Soloist")),
    ] {
        let local = Some(LocalPlayer {
            stage,
            ..LocalPlayer::default()
        });
        let _ = app.update(Message::Told(Event::LocalChanged { local }));
        let messages = draw(&mut app, name, shows);
        assert_eq!(messages.len(), usize::from(shows.is_some()), "{name}");
    }
}

#[tokio::test]
async fn the_way_in_for_agents_draws() {
    let folder = tempfile::tempdir().unwrap();
    let settings = r#"{"sonos": {"speakers": ["127.0.0.1:9"]}}"#;
    std::fs::write(folder.path().join("settings.json"), settings).unwrap();
    let store = otonari_engine::Store::open(folder.path()).unwrap();
    let engine = otonari_engine::Engine::start(otonari_engine::Config::new(store)).unwrap();
    for (size, name) in [
        (Size::new(900.0, 2600.0), "agent"),
        (Size::new(400.0, 3400.0), "agent-phone"),
    ] {
        let mut app = on(Page::Settings, Scheme::Dark, size);
        app.setup.agent_command = "claude mcp add --scope user otonari -- otonari mcp".into();
        draw(&mut app, &format!("{name}-off"), None);
        app.door = Some(
            Link::new(engine.clone())
                .let_agents_in(folder.path())
                .unwrap(),
        );
        draw(&mut app, &format!("{name}-on"), None);
    }
}
