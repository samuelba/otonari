//! The Spotify app that everybody brings, and the accounts that are linked in Sonos.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::ProfileId;
use otonari_core::api::{Change, Setup, SonosAccount};

use super::settings::{Section, change};
use crate::api;
use crate::app::use_app;
use crate::icon::{Glyph, Icon};
use crate::widget::{IconButton, Note, Pill};

const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

#[component]
pub fn SpotifyApp() -> impl IntoView {
    let app = use_app();
    let client = Memo::new(move |_| app.setup.with(|setup| setup.as_ref()?.client_id.clone()));
    let is_editing = RwSignal::new(false);
    let is_loaded = Memo::new(move |_| app.setup.with(Option::is_some));
    move || {
        is_loaded.get().then(|| match client.get() {
            Some(client) if !is_editing.get() => {
                let start: String = client.chars().take(6).collect();
                view! {
                    <Section name="Your Spotify app">
                        <div class="head">
                            <Glyph icon=Icon::Done/>
                            <span class="names">{format!("Client ID {start}…")}</span>
                            <button type="button" class="secondary" on:click=move |_| is_editing.set(true)>
                                "Change"
                            </button>
                        </div>
                    </Section>
                }
                .into_any()
            }
            known => view! { <Steps known is_editing/> }.into_any(),
        })
    }
}

#[component]
fn Steps(known: Option<String>, is_editing: RwSignal<bool>) -> impl IntoView {
    let app = use_app();
    let read = move |read: fn(&Setup) -> String| {
        app.setup
            .with(|setup| setup.as_ref().map(read).unwrap_or_default())
    };
    let redirect = move || read(|setup| setup.redirect.clone());
    let can_log_in = app
        .setup
        .with_untracked(|setup| setup.as_ref().is_some_and(|setup| setup.can_log_in));
    let copy = move || {
        let text = redirect();
        spawn_local(async move {
            app.say(if api::copy(&text).await {
                "Copied"
            } else {
                "The browser cannot copy here. Select the address instead."
            });
        });
    };
    let is_change = known.is_some();
    let draft = RwSignal::new(known.unwrap_or_default());
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let client_id = draft.get_untracked().trim().to_owned();
        change(app, Change::ClientId { client_id }, move |is_done| {
            if is_done {
                is_editing.set(false);
            }
        });
    };
    view! {
        <Section
            name="Your Spotify app"
            explanation="Spotify asks everybody to bring their own app. It is free and takes a few \
                         minutes. Whoever creates it needs Spotify Premium."
        >
            <ol class="steps">
                <li>
                    <span>"Create an app that uses the Web API."</span>
                    <a class="secondary" href=DASHBOARD target="_blank" rel="noreferrer">
                        <Glyph icon=Icon::External/>"Open Spotify"
                    </a>
                </li>
                <li>
                    <span>"Enter this as a redirect URI:"</span>
                    <span class="copy">
                        <code>{redirect}</code>
                        <IconButton icon=Icon::Copy label="Copy" press=copy/>
                    </span>
                </li>
                <li>"Add everybody who listens under “User Management”."</li>
                <li>
                    <form class="entry" on:submit=save>
                        <input
                            type="text"
                            placeholder="Client ID"
                            aria-label="Client ID"
                            autocomplete="off"
                            autocapitalize="off"
                            spellcheck="false"
                            prop:value=draft
                            on:input=move |event| draft.set(event_target_value(&event))
                        />
                        <button type="submit" class="primary">"Save"</button>
                    </form>
                </li>
            </ol>
            {(!can_log_in).then(|| view! {
                <Note text="Spotify only comes back to an address with HTTPS. Set \
                            OTONARI_PUBLIC_URL to one before anybody logs in."/>
            })}
            {is_change.then(|| view! {
                <Note text="Everybody has to log in again after a change."/>
            })}
        </Section>
    }
}

#[component]
pub fn SonosAccounts() -> impl IntoView {
    let app = use_app();
    let accounts = RwSignal::new(None::<Vec<SonosAccount>>);
    let searching = RwSignal::new(false);
    let linked = Memo::new(move |_| {
        app.setup
            .with(|setup| setup.as_ref().map(|setup| setup.linked.clone()))
            .unwrap_or_default()
    });
    let find = move |_| {
        searching.set(true);
        spawn_local(async move {
            let found = api::post("/api/sonos-accounts", &()).await;
            match app.noted(found) {
                Ok(found) => accounts.set(Some(found)),
                Err(error) => app.say(error),
            }
            searching.set(false);
        });
    };
    let known = move || {
        let linked = linked.get();
        (!linked.is_empty() && accounts.with(Option::is_none)).then(|| {
            let names: Vec<_> = linked.iter().map(|(_, id)| app.name(id)).collect();
            view! { <Note text=format!("Linked: {}", names.join(", "))/> }
        })
    };
    let nothing = move || {
        let is_empty = accounts.with(|accounts| accounts.as_ref().is_some_and(Vec::is_empty));
        is_empty.then(|| view! {
            <Note text="No account found. In the Sonos app, add Spotify and save a playlist or an \
                        album from it to your favorites, then look again."/>
        })
    };
    let found = move || {
        let accounts = accounts.get().unwrap_or_default().into_iter();
        accounts
            .map(|account| view! { <Account account linked/> })
            .collect_view()
    };
    view! {
        <Section
            name="Spotify accounts in Sonos"
            explanation="Rooms play from the accounts that are added in the Sonos app. Say whose is \
                         whose. Looking for them makes no sound: Otonari puts a song into the queue \
                         of a quiet room and takes it out again."
        >
            {known}
            {found}
            {nothing}
            <p>
                <button type="button" class="secondary" disabled=searching on:click=find>
                    <Glyph icon=Icon::Search/>
                    {move || if searching.get() { "Looking…" } else { "Find accounts" }}
                </button>
            </p>
        </Section>
    }
}

#[component]
fn Account(account: SonosAccount, linked: Memo<Vec<(u32, ProfileId)>>) -> impl IntoView {
    let app = use_app();
    let serial = account.serial;
    let owner = Memo::new(move |_| {
        let linked = linked.read();
        let owner = linked.iter().find(|(known, _)| *known == serial);
        owner.map(|(_, id)| id.clone())
    });
    let titles = account.favorites.iter().take(4).cloned();
    let titles = titles.collect::<Vec<_>>().join(", ");
    let suggestion = StoredValue::new(account.suggestion);
    let people = Memo::new(move |_| {
        app.state.with(|state| {
            let people = state.profiles().values();
            people
                .map(|person| (person.id.clone(), person.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let pill = move |(id, name): (ProfileId, String)| {
        let chosen = {
            let id = id.clone();
            Memo::new(move |_| owner.get().as_ref() == Some(&id))
        };
        let is_guess = suggestion.with_value(|guess| guess.as_ref() == Some(&id));
        let label = Signal::derive(move || {
            if is_guess && owner.get().is_none() {
                format!("{name}?")
            } else {
                name.clone()
            }
        });
        let press = move || {
            let profile = id.clone();
            change(app, Change::LinkSonos { profile, serial }, |_| {});
        };
        view! { <Pill label chosen press/> }
    };
    view! {
        <div class="owner stacked">
            <span>{format!("The account with {titles}")}</span>
            <div class="pills">{move || people.get().into_iter().map(pill).collect_view()}</div>
        </div>
    }
}
