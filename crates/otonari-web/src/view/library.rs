//! What somebody has saved.

use leptos::prelude::*;
use leptos_router::components::A;
use leptos_router::hooks::use_params_map;
use otonari_core::client::Shelf;

use super::lists::Contents;
use super::people::{ForViewer, Listeners};
use crate::app::use_app;
use crate::icon::{Glyph, Icon};

pub const TABS: [(&str, &str, Shelf); 4] = [
    ("Liked songs", "liked", Shelf::Liked),
    ("Playlists", "playlists", Shelf::Playlists),
    ("Albums", "albums", Shelf::Albums),
    ("Favourite artists", "artists", Shelf::TopArtists),
];

#[component]
pub fn Library() -> impl IntoView {
    let app = use_app();
    let params = use_params_map();
    let shelf = Memo::new(move |_| {
        let name = params.read().get("shelf").unwrap_or_default();
        let tab = TABS.into_iter().find(|(_, path, _)| *path == name);
        tab.map_or(Shelf::Liked, |(.., shelf)| shelf)
    });
    let can_play = Memo::new(move |_| {
        let viewer = app.viewer.get();
        let has_songs = |shelves: &otonari_core::client::Shelves| {
            let list = shelves.get(viewer.as_ref(), &Shelf::Liked);
            list.is_some_and(|list| !list.tracks.is_empty())
        };
        shelf.get() == Shelf::Liked && app.shelves.with(has_songs)
    });
    let play =
        move || {
            can_play.get().then(|| view! {
            <button type="button" class="primary" on:click=move |_| app.play_all(Shelf::Liked)>
                <Glyph icon=Icon::Play/>"Play"
            </button>
        })
        };
    view! {
        <ForViewer>
            <header><h1>"Library"</h1>{play}</header>
            <div class="narrow"><Listeners/></div>
            <nav class="pills" aria-label="Library">
                {TABS.map(|(name, path, _)| view! {
                    <A href=format!("/library/{path}") attr:class="pill">{name}</A>
                })}
            </nav>
            <Contents shelf/>
        </ForViewer>
    }
}
