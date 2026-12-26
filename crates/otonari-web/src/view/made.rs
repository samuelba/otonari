//! Mixes and stations with their songs, and moods with their playlists.

use leptos::prelude::*;
use leptos_router::components::A;
use leptos_router::hooks::use_params_map;
use otonari_core::client::{MOODS, Made, PERIODS, Shelf};
use otonari_core::{Entry, MediaKind, MediaUri, Period};
use serde::Serialize;

use super::NotFound;
use super::collection::Head;
use super::lists::Contents;
use super::people::ForViewer;
use crate::app::{App, use_app};
use crate::icon::{Glyph, Icon};
use crate::widget::{self, Cover, PlayButton};

fn href(shelf: &Shelf) -> Option<String> {
    let path = |kind: &str, name| format!("/{kind}/{name}");
    match shelf {
        Shelf::Mix(period) => Some(path("mix", name(period)?)),
        Shelf::Mood(mood) => Some(path("mood", name(mood)?)),
        Shelf::Station(of) => Some(format!("/station{}", widget::path(of))),
        _ => None,
    }
}

fn name(value: impl Serialize) -> Option<String> {
    let name = serde_json::to_value(value).ok()?;
    name.as_str().map(str::to_owned)
}

/// What the page at `path` shows.
fn at(path: &str) -> Option<Shelf> {
    if let Some(of) = path.strip_prefix("/station/") {
        let of: MediaUri = format!("spotify:{}", of.replace('/', ":")).parse().ok()?;
        let has_station = matches!(of.kind(), MediaKind::Track | MediaKind::Artist);
        return has_station.then_some(Shelf::Station(of));
    }
    let mixes = PERIODS.map(Shelf::Mix).into_iter();
    let mut all = mixes.chain(MOODS.map(Shelf::Mood));
    all.find(|shelf| href(shelf).as_deref() == Some(path))
}

fn made(app: App, shelf: &Shelf) -> Option<Made> {
    match shelf {
        Shelf::Mix(period) => {
            let viewer = app.viewer.get();
            let shelves = app.shelves.read();
            Some(Made::mix(*period, shelves.get(viewer.as_ref(), shelf)))
        }
        Shelf::Mood(mood) => Some(Made::mood(*mood)),
        Shelf::Station(of) => Some(station(app, of)),
        _ => None,
    }
}

/// After following a link from elsewhere, its first song tells the name.
fn station(app: App, of: &MediaUri) -> Made {
    app.names_found.track();
    if let Some(known) = app.recall(of) {
        return Made::station(of.clone(), known.title, known.subtitle, known.art_url);
    }
    let viewer = app.viewer.get();
    let shelves = app.shelves.read();
    let list = shelves.get(viewer.as_ref(), &Shelf::Station(of.clone()));
    let first = list.and_then(|list| list.tracks.first());
    let song = first.filter(|song| song.uri.as_ref() == Some(of)).cloned();
    match song {
        Some(song) => Made::station(of.clone(), song.title, song.artist, song.art_url),
        None => Made::station(of.clone(), String::new(), String::new(), None),
    }
}

fn has_songs(app: App, shelf: &Shelf) -> bool {
    let viewer = app.viewer.get();
    let shelves = app.shelves.read();
    let list = shelves.get(viewer.as_ref(), shelf);
    list.is_some_and(|list| !list.tracks.is_empty())
}

#[component]
pub fn MadePage(kind: &'static str) -> impl IntoView {
    let params = use_params_map();
    let shelf = Memo::new(move |_| {
        let name = params.read().get("name")?;
        at(&format!("/{kind}/{name}"))
    });
    move || match shelf.get() {
        Some(shelf) => {
            let shelf = StoredValue::new(shelf);
            view! { <ForViewer><Known shelf=shelf.get_value()/></ForViewer> }.into_any()
        }
        None => view! { <NotFound/> }.into_any(),
    }
}

#[component]
fn Known(shelf: Shelf) -> impl IntoView {
    let app = use_app();
    if let Shelf::Station(of) = &shelf {
        let of = of.clone();
        Effect::new(move |_| app.look_up_name(of.clone()));
    }
    let is_mood = matches!(shelf, Shelf::Mood(_));
    let shelf = StoredValue::new(shelf);
    let made = Memo::new(move |_| shelf.with_value(|shelf| made(app, shelf)));
    let read = move |read: fn(&Made) -> String| {
        Signal::derive(move || made.with(|made| made.as_ref().map(read).unwrap_or_default()))
    };
    let title = read(|made| made.title.clone());
    let heading = Signal::derive(move || {
        let title = title.get();
        if title.is_empty() {
            "Station".to_owned()
        } else {
            title
        }
    });
    let is_busy = move || title.read().is_empty() || app.keeping.with(Option::is_some);
    let can_play = Memo::new(move |_| shelf.with_value(|shelf| has_songs(app, shelf)));
    let keep = move |_| {
        if let Some(made) = made.get_untracked() {
            app.keep(&made);
        }
    };
    let actions = move || {
        can_play.get().then(|| {
            view! {
                <button type="button" class="primary" on:click=move |_| app.play_all(shelf.get_value())>
                    <Glyph icon=Icon::Play/>"Play"
                </button>
                <button type="button" class="secondary" disabled=is_busy on:click=keep>
                    <Glyph icon=Icon::Plus/>"Save as a playlist"
                </button>
            }
        })
    };
    let url = Signal::derive(move || made.with(|made| made.as_ref()?.art_url.clone()));
    view! {
        <Head
            kind=read(|made| made.kind.to_owned())
            title=heading
            subtitle=read(|made| made.subtitle.clone())
            cover=(!is_mood).then(|| view! { <Cover url/> }.into_any())
        >
            {actions}
        </Head>
        // Going back leaves the moods, however many were looked at.
        {is_mood.then(|| view! { <MoodLinks replace=true/> })}
        <Contents shelf=Signal::stored(shelf.get_value())/>
    }
}

/// Those with songs.
#[component]
pub fn Mixes() -> impl IntoView {
    let app = use_app();
    Effect::new(move |_| {
        for period in PERIODS {
            app.open(Shelf::Mix(period));
        }
    });
    let mixes = Memo::new(move |_| {
        let mixes = PERIODS.map(Shelf::Mix).into_iter();
        let mixes = mixes.filter(|mix| has_songs(app, mix));
        mixes.filter_map(|mix| made(app, &mix)).collect::<Vec<_>>()
    });
    view! { <Tiles name="Top mixes" all=mixes/> }
}

/// For the songs played the most.
#[component]
pub fn Stations() -> impl IntoView {
    let app = use_app();
    let stations = Memo::new(move |_| {
        let viewer = app.viewer.get();
        let shelves = app.shelves.read();
        let songs = shelves.get(viewer.as_ref(), &Shelf::Mix(Period::default()));
        songs.map(Made::stations).unwrap_or_default()
    });
    view! { <Tiles name="Stations" all=stations/> }
}

#[component]
fn Tiles(name: &'static str, all: Memo<Vec<Made>>) -> impl IntoView {
    move || {
        let all = all.get();
        (!all.is_empty()).then(|| {
            view! {
                <section>
                    <h2>{name}</h2>
                    <div class="covers strip">
                        {all.into_iter().map(|made| view! { <Tile made/> }).collect_view()}
                    </div>
                </section>
            }
        })
    }
}

#[component]
fn Tile(made: Made) -> impl IntoView {
    let app = use_app();
    let href = href(&made.shelf).unwrap_or_default();
    let shelf = made.shelf.clone();
    let known = made.clone();
    let open = move |_| {
        if let Shelf::Station(of) = &known.shelf {
            app.remember(&Entry {
                uri: of.clone(),
                title: known.title.clone(),
                subtitle: known.subtitle.clone(),
                art_url: known.art_url.clone(),
                can_change: false,
                is_own: None,
            });
        }
    };
    view! {
        <article class="tile">
            <A href on:click=open>
                <Cover url=made.art_url/>
                <span class="title">{made.title}</span>
                <span class="by">{made.subtitle}</span>
            </A>
            <PlayButton on=false press=move || app.play_all(shelf.clone())/>
        </article>
    }
}

#[component]
pub fn Moods() -> impl IntoView {
    view! {
        <section>
            <h2>"Moods"</h2>
            <MoodLinks replace=false/>
        </section>
    }
}

/// `replace` is whether they take the place of the current page in the history.
#[component]
fn MoodLinks(replace: bool) -> impl IntoView {
    let mood = |mood| {
        let href = href(&Shelf::Mood(mood)).unwrap_or_default();
        view! { <A href attr:class="pill" prop:replace=replace>{mood.name()}</A> }
    };
    view! { <nav class="pills" aria-label="Moods">{MOODS.map(mood)}</nav> }
}
