//! An album or a playlist with its tracks, or an artist with their albums.

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use otonari_core::client::{Shelf, Subject};
use otonari_core::{Entry, MediaKind, MediaUri, PlayMode};

use super::NotFound;
use super::lists::Contents;
use super::menu::MoreButton;
use super::people::ForViewer;
use crate::app::{App, use_app};
use crate::icon::{Glyph, Icon};
use crate::prefs;
use crate::widget::{Cover, IconButton, kind_name, name_of};

#[component]
pub fn Collection() -> impl IntoView {
    let params = use_params_map();
    let uri = Memo::new(move |_| {
        let params = params.read();
        let (kind, id) = (params.get("kind")?, params.get("id")?);
        let uri: MediaUri = format!("spotify:{kind}:{id}").parse().ok()?;
        let has_page = matches!(
            uri.kind(),
            MediaKind::Album | MediaKind::Playlist | MediaKind::Artist
        );
        has_page.then_some(uri)
    });
    move || match uri.get() {
        Some(uri) => {
            let uri = StoredValue::new(uri);
            view! { <ForViewer><Known uri=uri.get_value()/></ForViewer> }.into_any()
        }
        None => view! { <NotFound/> }.into_any(),
    }
}

/// Its name and cover. After following a link from elsewhere only its tracks tell, if at all.
fn about(app: App, uri: &MediaUri) -> Entry {
    let known = prefs::recall(uri);
    known.unwrap_or_else(|| {
        let viewer = app.viewer.get();
        let first = app.shelves.with(|shelves| {
            let list = shelves.get(viewer.as_ref(), &Shelf::of(uri))?;
            list.tracks.first().cloned()
        });
        let first = first.filter(|_| uri.kind() == MediaKind::Album);
        let (title, subtitle, art_url) = first
            .map(|item| (item.album, item.artist, item.art_url))
            .unwrap_or_default();
        Entry {
            uri: uri.clone(),
            title,
            subtitle,
            art_url,
            can_change: false,
            is_own: None,
        }
    })
}

#[component]
fn Known(uri: MediaUri) -> impl IntoView {
    let app = use_app();
    let is_artist = uri.kind() == MediaKind::Artist;
    let shelf = Shelf::of(&uri);
    let entry = {
        let uri = uri.clone();
        Memo::new(move |_| {
            // It may have got another name.
            app.library_changes.track();
            about(app, &uri)
        })
    };
    let play = (!is_artist).then(|| {
        let shelf = shelf.clone();
        let kind = uri.clone();
        let later = move || app.play(vec![kind.clone()], PlayMode::Last);
        view! {
            <button type="button" class="primary" on:click=move |_| app.play_all(shelf.clone())>
                <Glyph icon=Icon::Play/>"Play"
            </button>
            <IconButton icon=Icon::PlayLast label="Add to the queue" press=later/>
        }
    });
    let name = {
        let uri = uri.clone();
        Memo::new(move |_| name_of(&entry.read().title, &uri))
    };
    let more = move || {
        let title = name.get();
        let subject = move || Some(Subject::entry(&entry.get_untracked()));
        view! { <MoreButton title subject/> }
    };
    let back = || {
        if let Ok(history) = window().history() {
            let _ = history.back();
        }
    };
    view! {
        <IconButton icon=Icon::Back label="Back" press=back/>
        <div class="collection">
            <Cover
                class=if is_artist { "round" } else { "" }
                url=Signal::derive(move || entry.read().art_url.clone())
            />
            <div>
                <p class="note">{kind_name(uri.kind())}</p>
                <h1>{name}</h1>
                <p class="by">{move || entry.read().subtitle.clone()}</p>
                <div class="pills">{play}{more}</div>
            </div>
        </div>
        {is_artist.then(|| view! { <h2>"Albums"</h2> })}
        <Contents shelf=Signal::stored(shelf)/>
    }
}
