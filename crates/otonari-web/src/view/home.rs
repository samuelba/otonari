//! What somebody listened to and what is theirs.

use leptos::prelude::*;
use leptos_router::components::A;
use otonari_core::client::{HOME, Shelf, Subject};
use otonari_core::{Item, PlayMode};

use super::lists::{Single, Strip};
use super::made::{Mixes, Moods, Stations};
use super::menu::{MoreButton, right_click};
use super::people::{ForViewer, Listeners};
use crate::app::use_app;
use crate::widget::{Cover, Note, Trouble};

const RECENT: usize = 8;
const MOST_PLAYED: usize = 5;

#[component]
pub fn Home() -> impl IntoView {
    let app = use_app();
    let greeting = move || {
        let viewer = app.viewer.get();
        viewer.map(|viewer| format!("Hello, {}", app.name(&viewer)))
    };
    let trouble = Memo::new(move |_| {
        let viewer = app.viewer.get();
        app.shelves
            .with(|shelves| shelves.home_trouble(viewer.as_ref()).map(str::to_owned))
    });
    let again = move || HOME.into_iter().for_each(|shelf| app.open(shelf));
    view! {
        <ForViewer>
            <h1>{greeting}</h1>
            <div class="narrow"><Listeners/></div>
            {move || trouble.get().map(|text| view! { <Trouble text again/> })}
            {HOME.map(|shelf| {
                let is_first = shelf == Shelf::Recent;
                view! {
                    <Section shelf/>
                    {is_first.then(|| view! { <Moods/><Mixes/><Stations/> })}
                }
            })}
        </ForViewer>
    }
}

#[component]
fn Section(shelf: Shelf) -> impl IntoView {
    let app = use_app();
    let shelf = StoredValue::new(shelf);
    Effect::new(move |_| app.open(shelf.get_value()));
    let name = shelf.with_value(|shelf| match shelf {
        Shelf::Recent => "Jump back in",
        Shelf::Playlists => "Playlists",
        Shelf::Mix(_) => "Played the most",
        _ => "Favourite artists",
    });
    let all = shelf.with_value(|shelf| *shelf == Shelf::Playlists);
    move || {
        let viewer = app.viewer.get();
        let list = app.shelves.with(|shelves| {
            shelf.with_value(|shelf| shelves.get(viewer.as_ref(), shelf).cloned())
        })?;
        let content = if !list.entries.is_empty() {
            view! { <Strip entries=list.entries/> }.into_any()
        } else if list.tracks.is_empty() {
            // An empty library needs no headings, and what went wrong is said once above.
            list.loading
                .then(|| view! { <Note text="Loading…"/> })?
                .into_any()
        } else if shelf.with_value(|shelf| *shelf == Shelf::Recent) {
            view! { <Recent tracks=list.tracks/> }.into_any()
        } else {
            let tracks = list.tracks.into_iter().take(MOST_PLAYED);
            let tracks = tracks.map(|item| view! { <Single item/> }).collect_view();
            view! { <ol class="tracks">{tracks}</ol> }.into_any()
        };
        let all = all.then(|| view! { <A href="/library/playlists">"See all"</A> });
        Some(view! {
            <section>
                <header><h2>{name}</h2>{all}</header>
                {content}
            </section>
        })
    }
}

/// The last tracks as wide tiles, each once.
#[component]
fn Recent(tracks: Vec<Item>) -> impl IntoView {
    let app = use_app();
    let mut seen: Vec<Item> = Vec::new();
    for item in tracks {
        if item.uri.is_some() && !seen.iter().any(|other| other.uri == item.uri) {
            seen.push(item);
        }
    }
    let tiles = seen.into_iter().take(RECENT).map(|item| {
        let uri = item.uri.clone();
        let playing = item.uri.clone();
        let current = Memo::new(move |_| app.playing() == playing);
        let press = move |_| app.play(uri.clone().into_iter().collect(), PlayMode::Now);
        let subject = StoredValue::new(Subject::track(&item, None));
        let menu = move |event| right_click(app, subject.get_value(), &event);
        view! {
            <div class="recent" class:current=current on:contextmenu=menu>
                <button type="button" class="line" on:click=press>
                    <Cover url=item.art_url/>
                    <span class="names">
                        <span class="title">{item.title.clone()}</span>
                        <span class="by">{item.artist}</span>
                    </span>
                </button>
                <MoreButton title=item.title subject=move || subject.get_value()/>
            </div>
        }
    });
    view! { <div class="recents">{tiles.collect_view()}</div> }
}
