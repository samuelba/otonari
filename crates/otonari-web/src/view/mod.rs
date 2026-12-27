//! Where to go, the page itself, the rooms beside it and the player below. The style decides which
//! of them fit.

mod agent;
mod collection;
mod home;
mod library;
mod lists;
mod login;
mod made;
mod menu;
mod people;
mod player;
mod pull;
mod queue;
mod rooms;
mod search;
mod settings;
mod sort;
mod spotify;

use leptos::prelude::*;
use leptos_router::components::{A, Redirect, Route, Router, Routes};
use leptos_router::hooks::{use_location, use_navigate};
use leptos_router::{NavigateOptions, path};

use crate::app::{App, Session, is_on, use_app};
use crate::icon::{Glyph, Icon};
use crate::prefs::Appearance;
use people::Listeners;

const PLACES: [(Icon, &str, &str); 4] = [
    (Icon::Home, "Home", "/"),
    (Icon::Search, "Search", "/search"),
    (Icon::Library, "Library", "/library"),
    (Icon::Rooms, "Rooms", "/rooms"),
];
const QUEUE: (Icon, &str, &str) = (Icon::Queue, "Queue", "/queue");
const SETTINGS: (Icon, &str, &str) = (Icon::Settings, "Settings", "/settings");

#[component]
pub fn Root() -> impl IntoView {
    let app = App::new();
    provide_context(app);
    dress(app);
    Effect::new(move |_| {
        let playing = app.leader.with(|room| {
            let room = room.as_ref().filter(|room| is_on(room))?;
            let item = room.playback.item.as_ref()?;
            Some(format!("{} · {}", item.title, item.artist))
        });
        document().set_title(playing.as_deref().unwrap_or("Otonari"));
    });
    view! {
        {move || match app.session.get() {
            Session::Unknown => ().into_any(),
            Session::Unreachable => view! { <login::Unreachable/> }.into_any(),
            Session::LoggedOut => view! { <login::Login/> }.into_any(),
            Session::Open if app.welcome.get() => view! { <settings::Welcome/> }.into_any(),
            Session::Open => view! { <Router><Shell/></Router> }.into_any(),
        }}
        <Toast/>
    }
}

/// Follows the system unless somebody chose dark or light.
fn dress(app: App) {
    let appearance = Memo::new(move |_| app.prefs.with(|prefs| prefs.appearance));
    Effect::new(move |_| {
        let Some(page) = document().document_element() else {
            return;
        };
        let _ = match appearance.get() {
            Appearance::System => page.remove_attribute("data-theme"),
            Appearance::Dark => page.set_attribute("data-theme", "dark"),
            Appearance::Light => page.set_attribute("data-theme", "light"),
        };
    });
}

#[component]
fn Shell() -> impl IntoView {
    let app = use_app();
    let navigate = use_navigate();
    app.set_navigate(move |path| navigate(path, NavigateOptions::default()));
    let keys = window_event_listener(leptos::ev::keydown, move |event| app.key(&event));
    on_cleanup(move || keys.remove());
    let location = use_location();
    let is_playing = Memo::new(move |_| {
        location
            .query
            .with(|query| query.get_str("playing").is_some())
    });
    Effect::new(move |_| {
        location.pathname.track();
        is_playing.track();
        app.menu.set(None);
    });
    view! {
        <div class="shell" class:covered=is_playing inert=is_playing>
            <Sidebar/>
            <main>
                <Routes fallback=NotFound>
                    <Route path=path!("/") view=home::Home/>
                    <Route path=path!("/search") view=search::Search/>
                    <Route path=path!("/library") view=|| view! { <Redirect path="/library/liked"/> }/>
                    <Route path=path!("/library/:shelf") view=library::Library/>
                    <Route path=path!("/rooms") view=rooms::RoomsPage/>
                    <Route path=path!("/queue") view=queue::QueuePage/>
                    <Route path=path!("/playing") view=OldPlaying/>
                    <Route path=path!("/settings") view=settings::Settings/>
                    <Route path=path!("/mix/:name") view=|| view! { <made::MadePage kind="mix"/> }/>
                    <Route path=path!("/mood/:name") view=|| view! { <made::MadePage kind="mood"/> }/>
                    <Route path=path!("/station/*name") view=|| view! { <made::MadePage kind="station"/> }/>
                    <Route path=path!("/:kind/:id") view=collection::Collection/>
                </Routes>
            </main>
            <aside class="panel" aria-label="Rooms">
                <h2>"Rooms"</h2>
                <rooms::Windows/>
            </aside>
            <player::PlayerBar/>
            <player::MiniPlayer/>
            <Tabs/>
        </div>
        {move || is_playing.get().then(|| view! { <player::Playing/> })}
        <Offline/>
        <menu::MenuSheet/>
    }
}

/// Where the player was when it was a page of its own.
#[component]
fn OldPlaying() -> impl IntoView {
    let options = NavigateOptions {
        replace: true,
        ..Default::default()
    };
    view! { <Redirect path=format!("/{}", player::OPEN) options/> }
}

#[component]
fn NotFound() -> impl IntoView {
    view! {
        <h1>"There is nothing here"</h1>
        <p><A href="/">"Go home"</A></p>
    }
}

#[component]
fn Place(place: (Icon, &'static str, &'static str)) -> impl IntoView {
    let (icon, label, path) = place;
    view! {
        <A href=path exact={path == "/"} attr:title=label>
            <Glyph icon/>
            <span class="label">{label}</span>
        </A>
    }
}

/// The parts of the library, below it in the sidebar.
#[component]
fn Shortcuts() -> impl IntoView {
    view! {
        <div class="shortcuts" role="group" aria-label="Library">
            {library::TABS.map(|(name, path, _)| view! {
                <A href=format!("/library/{path}")>{name}</A>
            })}
        </div>
    }
}

#[component]
fn Sidebar() -> impl IntoView {
    view! {
        <nav class="sidebar" aria-label="Pages">
            <div class="brand">
                <img src="/icon.svg" alt="" width="28" height="28"/>
                <span class="label">"Otonari"</span>
            </div>
            {PLACES.map(|place| view! {
                <Place place/>
                {(place.0 == Icon::Library).then(|| view! { <Shortcuts/> })}
            })}
            <Place place=QUEUE/>
            <span class="gap"></span>
            <Listeners/>
            <Place place=SETTINGS/>
        </nav>
    }
}

#[component]
fn Tabs() -> impl IntoView {
    view! {
        <nav class="tabs" aria-label="Pages">
            {PLACES.map(|place| view! { <Place place/> })}
            <Place place=SETTINGS/>
        </nav>
    }
}

#[component]
fn Offline() -> impl IntoView {
    let app = use_app();
    move || {
        let text = "Otonari does not answer. Trying again…";
        let is_lost = !app.online.get();
        is_lost.then(|| view! { <p class="offline" role="status">{text}</p> })
    }
}

#[component]
fn Toast() -> impl IntoView {
    let app = use_app();
    view! {
        <div class="toasts" role="status">
            {move || app.toast.get().map(|text| view! {
                <button type="button" class="toast" on:click=move |_| app.toast.set(None)>
                    {text}
                </button>
            })}
        </div>
    }
}
