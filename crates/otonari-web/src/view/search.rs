//! Finds something to play.

use leptos::html::{Div, Input};
use leptos::prelude::*;
use otonari_core::SearchResults;
use wasm_bindgen::JsCast as _;
use web_sys::{FocusEvent, HtmlElement, KeyboardEvent, Node};

use super::lists::{Single, Strip};
use super::people::ForViewer;
use crate::app::use_app;
use crate::icon::{Glyph, Icon};
use crate::widget::{IconButton, Note, Trouble};

const SONGS: usize = 6;
/// Earlier searches to offer while somebody types.
const OFFERED: usize = 5;

#[component]
pub fn Search() -> impl IntoView {
    view! { <ForViewer><Field/><Results/></ForViewer> }
}

#[component]
fn Field() -> impl IntoView {
    let app = use_app();
    let finder = NodeRef::<Div>::new();
    let field = NodeRef::<Input>::new();
    Effect::new(move |_| {
        if let Some(field) = field.get() {
            let _ = field.focus();
        }
    });
    let label = "Songs, artists, albums, playlists or a link";
    let text = Memo::new(move |_| app.search.with(|search| search.text.clone()));
    let submit = move |event: KeyboardEvent| {
        if event.key() == "Enter" && !event.is_composing() {
            leave();
        }
    };
    let step = move |event: KeyboardEvent| {
        match event.key().as_str() {
            "ArrowDown" => step(finder, 1),
            "ArrowUp" => step(finder, -1),
            "Escape" => leave(),
            _ => return,
        }
        event.prevent_default();
    };
    let left = move |event: FocusEvent| {
        let next = event.related_target().and_then(|to| to.dyn_into().ok());
        let is_inside = |to: Node| finder.get_untracked()?.contains(Some(&to)).then_some(());
        // Somebody who only looks at another window still types.
        let is_here = document().has_focus().unwrap_or(true);
        if is_here && next.and_then(is_inside).is_none() {
            app.keep_search();
        }
    };
    view! {
        <h1 class="hidden">"Search"</h1>
        <div class="finder" node_ref=finder on:keydown=step on:focusout=left>
            <input
                node_ref=field
                type="search"
                class="search stop"
                placeholder=label
                aria-label=label
                autocomplete="off"
                enterkeyhint="search"
                prop:value=text
                on:input=move |event| app.type_search(event_target_value(&event))
                on:keydown=submit
            />
            <Earlier field/>
        </div>
    }
}

/// What was searched for before. Only shown while the focus is in the field or in here.
#[component]
fn Earlier(field: NodeRef<Input>) -> impl IntoView {
    let app = use_app();
    let offered = Memo::new(move |_| {
        let viewer = app.viewer.get()?;
        let search = app.search.read();
        let most = if search.text.trim().is_empty() {
            usize::MAX
        } else {
            OFFERED
        };
        let state = app.state.read();
        let searches = state.searches().matching(&viewer, &search.text);
        let searches = searches.into_iter().take(most).map(ToOwned::to_owned);
        Some(searches.collect::<Vec<String>>())
    });
    let offered = move || offered.get().unwrap_or_default();
    let line = move |text: String| {
        let (again, gone) = (text.clone(), text.clone());
        let label = format!("Forget “{text}”");
        let again = move |_| {
            app.search_again(again.clone());
            leave();
        };
        let forget = move || {
            app.forget_search(gone.clone());
            // The button that had it is gone.
            if let Some(field) = field.get_untracked() {
                let _ = field.focus();
            }
        };
        view! {
            <li>
                <button type="button" class="line stop" on:click=again>
                    <Glyph icon=Icon::Earlier/>
                    <span class="title">{text}</span>
                </button>
                <IconButton icon=Icon::Remove label press=forget/>
            </li>
        }
    };
    view! {
        <Show when=move || !offered().is_empty()>
            // A press must not take the focus away, or this disappears before it is a click.
            <ul
                class="earlier"
                aria-label="Earlier searches"
                on:mousedown=|event| event.prevent_default()
            >
                <For each=offered key=String::clone children=line/>
            </ul>
        </Show>
    }
}

/// Lets go of the field, which also hides the keyboard of a phone.
fn leave() {
    let active = document().active_element();
    if let Some(active) = active.and_then(|active| active.dyn_into::<HtmlElement>().ok()) {
        let _ = active.blur();
    }
}

/// Moves the focus between the field and the searches below it.
fn step(finder: NodeRef<Div>, by: i64) {
    let Some(finder) = finder.get_untracked() else {
        return;
    };
    let stops = finder.get_elements_by_class_name("stop");
    let active = document().active_element();
    let here = (0..stops.length()).find(|stop| stops.item(*stop) == active);
    let next = i64::from(here.unwrap_or_default()) + by;
    let next = u32::try_from(next).ok().and_then(|next| stops.item(next));
    if let Some(next) = next.and_then(|next| next.dyn_into::<HtmlElement>().ok()) {
        let _ = next.focus();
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
