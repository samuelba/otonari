//! What plays in the chosen room: a bar on wide screens, a line on phones, and the big view.

use leptos::prelude::*;
use leptos_router::components::A;
use leptos_router::hooks::use_location;
use otonari_core::client::silence;
use otonari_core::{Action, Output, OutputId};

use super::menu::PlayingMenu;
use super::pull::{Pull, PullPanel};
use super::queue::QueueRows;
use crate::api;
use crate::app::{App, is_on, use_app};
use crate::banner::Banner;
use crate::icon::{Glyph, Icon};
use crate::widget::{
    Controls, Cover, HeartButton, IconButton, PlayButton, Progress, VolumeControl, share_in,
};

/// Opens the big view over any page. Only the query changes, so that the page stays behind it.
pub const OPEN: &str = "?playing";

fn art(app: App) -> Signal<Option<String>> {
    Memo::new(move |_| app.item.with(|item| item.as_ref()?.art_url.clone())).into()
}

fn title(app: App) -> impl Fn() -> String + Clone {
    move || {
        app.item.with(|item| {
            let title = item.as_ref().map(|item| item.title.clone());
            title.unwrap_or_else(|| "Nothing plays".into())
        })
    }
}

fn artist(app: App) -> impl Fn() -> String + Clone {
    move || {
        app.item
            .with(|item| item.as_ref().map(|item| item.artist.clone()))
            .unwrap_or_default()
    }
}

#[component]
pub fn PlayerBar() -> impl IntoView {
    let app = use_app();
    view! {
        <footer class="bar" aria-label="Player">
            <div class="left">
                <a href=OPEN data-noscroll class="now">
                    <Cover url=art(app)/>
                    <span class="names">
                        <span class="title">{title(app)}</span>
                        <span class="by">{artist(app)}</span>
                    </span>
                </a>
                <HeartButton/>
                <PlayingMenu/>
            </div>
            <div class="middle"><Controls/><Progress/></div>
            <div class="right"><RoomLink/><Volume/></div>
        </footer>
    }
}

/// Phones have it too, because their buttons only change the media volume of the phone.
#[component]
fn Volume() -> impl IntoView {
    let app = use_app();
    let has_room = Memo::new(move |_| app.output.with(Option::is_some));
    move || {
        has_room
            .get()
            .then(|| view! { <VolumeControl room=app.output/> })
    }
}

#[component]
pub fn MiniPlayer() -> impl IntoView {
    let app = use_app();
    let has_room = Memo::new(move |_| app.leader.with(Option::is_some));
    let on = Memo::new(move |_| app.leader.with(|room| room.as_ref().is_some_and(is_on)));
    let hint = Memo::new(move |_| app.leader.with(|room| room.as_ref().and_then(silence)));
    let by = move || {
        if let Some(hint) = hint.get() {
            return hint;
        }
        let room = app
            .output
            .with(|room| room.as_ref().map(|room| room.name.clone()))
            .unwrap_or_default();
        match artist(app)() {
            artist if artist.is_empty() => room,
            artist => format!("{room} · {artist}"),
        }
    };
    let content = move || {
        if !has_room.get() {
            return view! { <RoomLink/> }.into_any();
        }
        view! {
            <a href=OPEN data-noscroll class="now">
                <Cover url=art(app)/>
                <span class="names">
                    <span class="title">{title(app)}</span>
                    <span class="by">{by}</span>
                </span>
            </a>
            <PlayButton
                on
                share=share_in(app, app.leader.into())
                class="small"
                press=move || app.play_pause()
            />
            <IconButton icon=Icon::Next label="Next" press=move || app.act(Action::Next)/>
        }
        .into_any()
    };
    view! { <footer class="mini" aria-label="Player">{content}</footer> }
}

/// Which room it is. Leads to the others.
#[component]
pub fn RoomLink() -> impl IntoView {
    let app = use_app();
    let icon = Signal::derive(move || {
        app.output
            .with(|output| match output.as_ref().map(|output| &output.id) {
                Some(OutputId::Local) => Icon::Computer,
                Some(OutputId::Connect(_)) => Icon::Phone,
                Some(OutputId::Sonos(_)) | None => Icon::Speaker,
            })
    });
    let name = move || {
        let output = app.output.get();
        let name = output.map_or_else(|| "Choose a room".into(), |output: Output| output.name);
        let leader = app.leader.get();
        let others = leader.map_or(0, |leader| {
            app.state.with(|state| state.group(&leader.id).len()) - 1
        });
        if others > 0 {
            format!("{name} + {others}")
        } else {
            name
        }
    };
    view! { <A href="/rooms" attr:class="room"><Glyph icon/><span>{name}</span></A> }
}

#[component]
pub fn Playing() -> impl IntoView {
    let app = use_app();
    let art = art(app);
    let page = use_location().pathname;
    let close = move || match window().history() {
        // A player that was opened here has nothing to go back to.
        Ok(history) if history.length().is_ok_and(|length| length > 1) => {
            let _ = history.back();
        }
        _ => app.go(&page.get_untracked()),
    };
    let pull = Pull::new(close);
    let backdrop = move || {
        let source = api::art(&art.get()?);
        Some(view! { <img class="backdrop" src=source alt=""/> })
    };
    view! {
        <main class="over" class:leaving=move || pull.is_leaving()>
            <PullPanel pull class="playing">
                {backdrop}
                <header>
                    <IconButton icon=Icon::Down label="Close" press=move || pull.close()/>
                    <RoomLink/>
                    <A href="/queue" attr:class="icon" attr:aria-label="Queue" attr:title="Queue">
                        <Glyph icon=Icon::Queue/>
                    </A>
                </header>
                <div class="stage">
                    <Cover url=art class="big"/>
                    <div class="what">
                        <div class="names">
                            <h1 class="title"><Banner text=Signal::derive(title(app))/></h1>
                            <p class="by"><Banner text=Signal::derive(artist(app))/></p>
                        </div>
                        <HeartButton/>
                        <PlayingMenu/>
                    </div>
                    <Progress/>
                    <Controls class="large"/>
                    <Volume/>
                </div>
                <section class="beside"><h2>"Queue"</h2><QueueRows/></section>
            </PullPanel>
        </main>
    }
}
