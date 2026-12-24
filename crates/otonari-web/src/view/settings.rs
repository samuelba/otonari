//! Accounts, limits and looks. The first start walks through the same sections.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::api::{BeginLogin, Change, LoginPage, Setup};
use otonari_core::{Output, OutputId, Profile, ProfileId, Volume};

use super::agent::Agent;
use super::spotify::{SonosAccounts, SpotifyApp};
use crate::api;
use crate::app::{App, use_app};
use crate::icon::{Glyph, Icon};
use crate::prefs::Appearance;
use crate::widget::{IconButton, Note, Pill, Slider};

const SOURCE: &str = "https://github.com/samuelba/otonari";
const DAY: u64 = 24 * 60 * 60;
/// Spotify ends every login after half a year. This leaves time to notice.
const SOON: u64 = 14;
/// Where a new volume limit starts.
const FIRST_LIMIT: u8 = 40;

/// Has the server change something, and says when it did not. `done` gets whether it did.
pub fn change(app: App, change: Change, done: impl FnOnce(bool) + 'static) {
    spawn_local(async move {
        let changed = api::tell("/api/setup", &change).await;
        let changed = app.noted(changed);
        let is_done = changed.is_ok();
        if let Err(error) = changed {
            app.say(error);
        }
        load(app).await;
        done(is_done);
    });
}

pub async fn load(app: App) {
    match app.noted(api::get::<Setup>("/api/setup").await) {
        Ok(setup) => app.setup.set(Some(setup)),
        Err(error) => app.say(error),
    }
}

#[component]
pub fn Settings() -> impl IntoView {
    let app = use_app();
    spawn_local(load(app));
    view! {
        <div class="settings">
            <h1>"Settings"</h1>
            <Everybody/>
            <Owners/>
            <SonosAccounts/>
            <Look/>
            <SpotifyApp/>
            <Agent/>
            <About/>
        </div>
    }
}

#[component]
pub fn Welcome() -> impl IntoView {
    let app = use_app();
    spawn_local(load(app));
    let has_people = Memo::new(move |_| app.state.with(|state| !state.profiles().is_empty()));
    let has_client = Memo::new(move |_| {
        app.setup.with(|setup| {
            setup
                .as_ref()
                .is_some_and(|setup| setup.client_id.is_some())
        })
    });
    let finish = move |_| {
        app.prefs.update(|prefs| prefs.welcomed = true);
        app.welcome.set(false);
    };
    view! {
        <main class="welcome settings">
            <img src="/icon.svg" alt="" width="64" height="64"/>
            <h1>"Welcome to Otonari"</h1>
            <p>"Music from Spotify, in every room, from everybody's own account."</p>
            <SpotifyApp/>
            <Show when=move || has_client.get()><Everybody/></Show>
            <Show when=move || has_people.get()><SonosAccounts/></Show>
            <p>
                {move || if has_people.get() {
                    view! {
                        <button type="button" class="primary" on:click=finish>
                            <Glyph icon=Icon::Done/>"Start listening"
                        </button>
                    }.into_any()
                } else {
                    view! {
                        <button type="button" class="secondary" on:click=finish>
                            "Only control my rooms"
                        </button>
                    }.into_any()
                }}
            </p>
        </main>
    }
}

#[component]
pub fn Section(
    name: &'static str,
    #[prop(optional)] explanation: Option<&'static str>,
    children: Children,
) -> impl IntoView {
    view! {
        <section class="card">
            <h2>{name}</h2>
            {explanation.map(|text| view! { <Note text/> })}
            {children()}
        </section>
    }
}

#[component]
fn Everybody() -> impl IntoView {
    let app = use_app();
    let people = Memo::new(move |_| {
        app.state
            .with(|state| state.profiles().keys().cloned().collect::<Vec<_>>())
    });
    let name = RwSignal::new(String::new());
    let is_empty = move || name.with(|name| name.trim().is_empty());
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !is_empty() {
            let person = Change::AddPerson {
                name: name.get_untracked().trim().to_owned(),
            };
            change(app, person, move |is_done| {
                if is_done {
                    name.set(String::new());
                }
            });
        }
    };
    view! {
        <Section
            name="Who listens"
            explanation="Everybody has their own library, and may have a volume limit."
        >
            <For each=move || people.get() key=ProfileId::clone let(id)><Person id/></For>
            <form class="entry" on:submit=add>
                <input
                    type="text"
                    placeholder="Name"
                    aria-label="Name"
                    maxlength="40"
                    autocomplete="off"
                    prop:value=name
                    on:input=move |event| name.set(event_target_value(&event))
                />
                <button type="submit" class="secondary" disabled=is_empty>
                    <Glyph icon=Icon::Plus/>"Add"
                </button>
            </form>
        </Section>
    }
}

#[component]
fn Person(id: ProfileId) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(id);
    let person = Memo::new(move |_| {
        app.state
            .with(|state| id.with_value(|id| state.profiles().get(id).cloned()))
    });
    let days = move || {
        let until = person.with(|person| person.as_ref()?.login_until)?;
        Some(until.saturating_sub(app.now_ms() / 1000) / DAY)
    };
    let has_spotify = Memo::new(move |_| {
        person.with(|person| person.as_ref().is_some_and(|person| person.has_spotify))
    });
    let ends_soon = move || has_spotify.get() && days().is_some_and(|days| days < SOON);
    let status = move || match (has_spotify.get(), days()) {
        (false, _) => "Not logged in to Spotify".to_owned(),
        (true, Some(days)) if days < SOON => format!("Spotify ends this login in {days} days"),
        (true, Some(days)) => format!("Logged in to Spotify for {days} more days"),
        (true, None) => "Logged in to Spotify".to_owned(),
    };
    let name = move || person.with(|person| person.as_ref().map(|person| person.name.clone()));
    let is_leaving = RwSignal::new(false);
    let log_out = move || {
        let profile = id.get_value();
        change(app, Change::LogOut { profile }, |_| {});
    };
    let login = move || match (has_spotify.get(), ends_soon()) {
        (true, false) => {
            view! { <IconButton icon=Icon::LogOut label="Log out" press=log_out/> }.into_any()
        }
        (true, true) => view! { <LogInButton id label="Log in again"/> }.into_any(),
        (false, _) => view! { <LogInButton id label="Log in"/> }.into_any(),
    };
    let remove = move |_| {
        let profile = id.get_value();
        change(app, Change::RemovePerson { profile }, |_| {});
    };
    view! {
        <div class="person">
            <div class="head">
                <Glyph icon=Icon::Person/>
                <div class="names">
                    <span class="title">{name}</span>
                    <span class="by" class:danger=ends_soon>{status}</span>
                </div>
                {login}
                <Show when=move || !is_leaving.get()>
                    <IconButton icon=Icon::Delete label="Remove" press=move || is_leaving.set(true)/>
                </Show>
            </div>
            <Show when=move || is_leaving.get()>
                <div class="pills">
                    <span class="note">{move || format!("Remove {}?", name().unwrap_or_default())}</span>
                    <button type="button" class="secondary" on:click=move |_| is_leaving.set(false)>
                        "Keep"
                    </button>
                    <button type="button" class="secondary" on:click=remove>
                        <Glyph icon=Icon::Delete/>"Remove"
                    </button>
                </div>
            </Show>
            <Limit person/>
        </div>
    }
}

/// Leaves for Spotify, which sends the browser back here.
#[component]
fn LogInButton(id: StoredValue<ProfileId>, label: &'static str) -> impl IntoView {
    let app = use_app();
    let can_log_in = move || {
        let is_ready = |setup: &Setup| setup.client_id.is_some() && setup.can_log_in;
        app.setup.with(|setup| setup.as_ref().is_some_and(is_ready))
    };
    let log_in = move |_| {
        let profile = id.get_value();
        spawn_local(async move {
            let page = api::post::<LoginPage>("/api/spotify-login", &BeginLogin { profile }).await;
            match app.noted(page) {
                Ok(page) => {
                    let _ = window().location().set_href(&page.url);
                }
                Err(error) => app.say(error),
            }
        });
    };
    view! {
        <button type="button" class="primary" disabled=move || !can_log_in() on:click=log_in>
            <Glyph icon=Icon::LogIn/>{label}
        </button>
    }
}

#[component]
fn Limit(person: Memo<Option<Profile>>) -> impl IntoView {
    let app = use_app();
    let cap = Memo::new(move |_| person.with(|person| person.as_ref()?.volume_cap));
    let cap_now = move || cap.try_get_untracked().flatten();
    let moved = RwSignal::new(None::<f64>);
    let switch = NodeRef::<leptos::html::Input>::new();
    let limit = move |cap: Option<Volume>| {
        if let Some(person) = person.get_untracked() {
            let profile = person.id;
            change(app, Change::VolumeCap { profile, cap }, move |_| {
                moved.set(None);
                // Shows what counts, also when the server refused.
                if let Some(switch) = switch.try_get_untracked().flatten() {
                    switch.set_checked(cap_now().is_some());
                }
            });
        }
    };
    let value = Signal::derive(move || {
        let known = cap.get().map_or(100.0, |cap| f64::from(cap.percent()));
        moved.get().unwrap_or(known)
    });
    let released = move || {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // between 1 and 100
        let cap = Volume::new(value.get_untracked() as u8);
        limit(Some(cap));
    };
    let turn = move |event| {
        limit(event_target_checked(&event).then_some(Volume::new(FIRST_LIMIT)));
    };
    view! {
        <div class="limit">
            <label class="switch">
                <input type="checkbox" role="switch" node_ref=switch prop:checked=move || cap.get().is_some() on:change=turn/>
                "Volume limit"
            </label>
            <Show when=move || cap.get().is_some()>
                <Slider
                    label="Loudest volume"
                    min=1.0
                    max=Signal::stored(100.0)
                    value
                    moved=move |value| moved.set(Some(value))
                    released
                />
                <span class="number">{move || format!("{:.0}", value.get())}</span>
            </Show>
        </div>
    }
}

/// Whose account plays in which room.
#[component]
fn Owners() -> impl IntoView {
    let app = use_app();
    let rooms = Memo::new(move |_| {
        app.state.with(|state| {
            let rooms = state.by_name().into_iter();
            let rooms = rooms.filter(|room| room.id != OutputId::Local);
            rooms
                .map(|room: &Output| (room.id.clone(), room.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Section
            name="Rooms"
            explanation="A room or device can belong to somebody. Then it always plays from their \
                         account and keeps their volume limit."
        >
            <Show when=move || rooms.read().is_empty()><Note text="No rooms yet."/></Show>
            <For each=move || rooms.get() key=Clone::clone let((id, name))><Owner id name/></For>
        </Section>
    }
}

#[component]
fn Owner(id: OutputId, name: String) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(id);
    let owner = Memo::new(move |_| {
        app.state.with(|state| {
            let room = id.with_value(|id| state.outputs().get(id))?;
            room.default_profile.clone()
        })
    });
    let people = Memo::new(move |_| {
        app.state.with(|state| {
            let people = state.profiles().values();
            let people = people.map(|person| (Some(person.id.clone()), person.name.clone()));
            let nobody = (None, "Whoever is listening".to_owned());
            [nobody].into_iter().chain(people).collect::<Vec<_>>()
        })
    });
    let label = name.clone();
    let pill = move |(person, name): (Option<ProfileId>, String)| {
        let chosen = {
            let person = person.clone();
            Memo::new(move |_| owner.get() == person)
        };
        let press = move || {
            let (room, owner) = (id.get_value(), person.clone());
            change(app, Change::RoomOwner { room, owner }, |_| {});
        };
        view! { <Pill label=name chosen press/> }
    };
    view! {
        <div class="owner" role="group" aria-label=label>
            <span class="title">{name}</span>
            <div class="pills">
                {move || people.get().into_iter().map(pill).collect_view()}
            </div>
        </div>
    }
}

#[component]
fn Look() -> impl IntoView {
    let app = use_app();
    let choices = [
        ("Like the system", Appearance::System),
        ("Dark", Appearance::Dark),
        ("Light", Appearance::Light),
    ];
    let pill = move |(label, look)| {
        let chosen = Memo::new(move |_| app.prefs.with(|prefs| prefs.appearance == look));
        let press = move || app.prefs.update(|prefs| prefs.appearance = look);
        view! { <Pill label chosen press/> }
    };
    let moves = move || app.prefs.with(|prefs| !prefs.still_bars);
    let turn = move |event| {
        let moves = event_target_checked(&event);
        app.prefs.update(|prefs| prefs.still_bars = !moves);
    };
    view! {
        <Section name="Appearance">
            <div class="pills">{choices.map(pill)}</div>
            <label class="switch">
                <input type="checkbox" role="switch" prop:checked=moves on:change=turn/>
                "Moving bars while a room plays"
            </label>
        </Section>
    }
}

#[component]
fn About() -> impl IntoView {
    let app = use_app();
    let version = concat!("Otonari ", env!("CARGO_PKG_VERSION"), ", MIT license");
    view! {
        <Section name="About">
            <div class="head">
                <span class="names">{version}</span>
                <a class="secondary" href=SOURCE target="_blank" rel="noreferrer">
                    <Glyph icon=Icon::External/>"Source"
                </a>
            </div>
            <Note text="Not made or endorsed by Spotify or Sonos. Icons by Lucide."/>
            <p>
                <button type="button" class="secondary" on:click=move |_| app.log_out()>
                    <Glyph icon=Icon::LogOut/>"Log out of this browser"
                </button>
            </p>
        </Section>
    }
}
