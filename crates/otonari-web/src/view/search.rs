//! Finds something to play.

use leptos::html::Input;
use leptos::prelude::*;
use otonari_core::SearchResults;

use super::lists::{Single, Strip};
use super::people::ForViewer;
use crate::app::use_app;
use crate::widget::{Note, Trouble};

const SONGS: usize = 6;

#[component]
pub fn Search() -> impl IntoView {
    view! { <ForViewer><Field/><Results/></ForViewer> }
}

#[component]
fn Field() -> impl IntoView {
    let app = use_app();
    let field = NodeRef::<Input>::new();
    Effect::new(move |_| {
        if let Some(field) = field.get() {
            let _ = field.focus();
        }
    });
    let label = "Songs, artists, albums, playlists or a link";
    view! {
        <h1 class="hidden">"Search"</h1>
        <input
            node_ref=field
            type="search"
            class="search"
            placeholder=label
            aria-label=label
            autocomplete="off"
            enterkeyhint="search"
            prop:value=app.search.with_untracked(|search| search.text.clone())
            on:input=move |event| app.type_search(event_target_value(&event))
        />
    }
}

#[component]
fn Results() -> impl IntoView {
    let app = use_app();
    move || {
        let search = app.search.read();
        if let Some(error) = search.error.clone() {
            let text = search.text.clone();
            let again = move || app.type_search(text.clone());
            return view! { <Trouble text=error again/> }.into_any();
        }
        match &search.results {
            None if search.loading => view! { <Note text="Searching…"/> }.into_any(),
            None => view! { <Note text="Find something to play."/> }.into_any(),
            Some(found) if is_empty(found) => {
                let text = format!("Nothing found for “{}”.", search.text.trim());
                view! { <Note text/> }.into_any()
            }
            Some(found) => view! { <Found found=found.clone()/> }.into_any(),
        }
    }
}

fn is_empty(found: &SearchResults) -> bool {
    found.tracks.is_empty()
        && [&found.albums, &found.artists, &found.playlists]
            .iter()
            .all(|list| list.is_empty())
}

#[component]
fn Found(found: SearchResults) -> impl IntoView {
    let songs = (!found.tracks.is_empty()).then(|| {
        let songs = found.tracks.into_iter().take(SONGS);
        let songs = songs.map(|item| view! { <Single item/> }).collect_view();
        view! { <section><h2>"Songs"</h2><ol class="tracks">{songs}</ol></section> }
    });
    let lists = [
        ("Artists", found.artists),
        ("Albums", found.albums),
        ("Playlists", found.playlists),
    ];
    let lists = lists.into_iter().filter(|(_, entries)| !entries.is_empty());
    let lists = lists.map(|(name, entries)| {
        view! { <section><h2>{name}</h2><Strip entries/></section> }
    });
    view! { {songs} {lists.collect_view()} }
}
