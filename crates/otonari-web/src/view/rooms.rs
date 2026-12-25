//! Every room as a window. A room that plays has its light on.

use std::num::NonZeroU16;

use leptos::prelude::*;
use otonari_core::client::hint;
use otonari_core::{Action, Output, OutputId, Status};

use crate::app::use_app;
use crate::icon::Icon;
use crate::widget::{Bars, Cover, IconButton, Note, Pill, RoomPlayButton, VolumeControl};

const SLEEP: [u16; 4] = [15, 30, 60, 90];

#[component]
pub fn RoomsPage() -> impl IntoView {
    view! { <h1>"Rooms"</h1><div class="wide-rooms"><Windows/></div> }
}

#[component]
pub fn Windows() -> impl IntoView {
    let app = use_app();
    let leaders = Memo::new(move |_| {
        app.state.with(|state| {
            let outputs = state.by_name().into_iter();
            let leads = |id: &OutputId| state.leader(id).is_some_and(|leader| leader.id == *id);
            let leaders = outputs.filter(|output| leads(&output.id));
            let (devices, rooms): (Vec<_>, Vec<_>) = leaders
                .map(|output| output.id.clone())
                .partition(|id| matches!(id, OutputId::Connect(_)));
            (rooms, devices)
        })
    });
    let has_devices = Memo::new(move |_| !leaders.read().1.is_empty());
    let hint = move || {
        let (rooms, devices) = &*leaders.read();
        let text = match (rooms.is_empty() && devices.is_empty(), app.connected.get()) {
            (false, _) => return None,
            (true, true) => "No speakers yet. Otonari keeps looking for them in your network.",
            (true, false) => "Looking for speakers…",
        };
        Some(view! { <Note text/> })
    };
    view! {
        {hint}
        <div class="windows">
            <For each=move || leaders.get().0 key=OutputId::clone let(id)><Window id/></For>
        </div>
        <Show when=move || has_devices.get()>
            <p class="note">"Other devices, through Spotify Connect"</p>
            <div class="windows">
                <For each=move || leaders.get().1 key=OutputId::clone let(id)><Window id/></For>
            </div>
        </Show>
    }
}

/// A group of rooms, or one by itself.
#[component]
fn Window(id: OutputId) -> impl IntoView {
    let app = use_app();
    let can_open = !matches!(id, OutputId::Connect(_));
    let id = StoredValue::new(id);
    let group = Memo::new(move |_| {
        app.state.with(|state| {
            let group = id.with_value(|id| state.group(id));
            group.into_iter().cloned().collect::<Vec<_>>()
        })
    });
    let leader = Memo::new(move |_| group.read().first().cloned());
    let is_lit = Memo::new(move |_| {
        leader.with(|room| {
            room.as_ref()
                .is_some_and(|room| room.playback.status == Status::Playing)
        })
    });
    let is_chosen = Memo::new(move |_| {
        let chosen = app.prefs.with(|prefs| prefs.output.clone());
        chosen.is_some_and(|chosen| group.read().iter().any(|room| room.id == chosen))
    });
    let name = move || {
        let group = group.read();
        let names: Vec<_> = group.iter().map(|room| room.name.as_str()).collect();
        names.join(" + ")
    };
    let members = Memo::new(move |_| {
        let group = group.read();
        group.iter().map(|room| room.id.clone()).collect::<Vec<_>>()
    });
    let is_open = RwSignal::new(false);
    let more_icon = Signal::derive(move || {
        if is_open.get() {
            Icon::Remove
        } else {
            Icon::More
        }
    });
    let more_label = Signal::derive(move || if is_open.get() { "Less" } else { "More" }.to_owned());
    let choose = move |_| app.choose(id.get_value());
    let pressed = move || if is_chosen.get() { "true" } else { "false" };
    view! {
        <section class="card window" class:lit=is_lit class:chosen=is_chosen>
            <header>
                <Show
                    when=move || is_lit.get()
                    fallback=|| view! { <span class="lamp" aria-hidden="true"></span> }
                >
                    <Bars/>
                </Show>
                <button type="button" class="choose" aria-pressed=pressed on:click=choose>
                    {name}
                </button>
                {can_open.then(|| view! {
                    <IconButton
                        icon=more_icon
                        label=more_label
                        press=move || is_open.update(|open| *open = !*open)
                    />
                })}
            </header>
            <Heard room=leader/>
            <For each=move || members.get() key=OutputId::clone let(member)>
                <MemberVolume member group/>
            </For>
            <Show when=move || is_open.get()><More leader group/></Show>
        </section>
    }
}

#[component]
fn Heard(#[prop(into)] room: Signal<Option<Output>>) -> impl IntoView {
    let item = Memo::new(move |_| room.with(|room| room.as_ref()?.playback.item.clone()));
    let hint = Memo::new(move |_| room.with(|room| room.as_ref().and_then(hint)));
    move || match item.get() {
        None => view! { <p class="note">"Quiet"</p> }.into_any(),
        Some(item) => view! {
            <div class="heard">
                <Cover url=item.art_url/>
                <span class="names">
                    <span class="title">{item.title}</span>
                    <span class="by">{item.artist}</span>
                </span>
                <RoomPlayButton room/>
            </div>
            {move || hint.get().map(|text| view! { <Note text/> })}
        }
        .into_any(),
    }
}

#[component]
fn MemberVolume(member: OutputId, group: Memo<Vec<Output>>) -> impl IntoView {
    let room = Memo::new(move |_| {
        let group = group.read();
        group.iter().find(|room| room.id == member).cloned()
    });
    let name = move || {
        let is_shared = group.read().len() > 1;
        let name = room.with(|room| room.as_ref().map(|room| room.name.clone()));
        name.filter(|_| is_shared)
            .map(|name| view! { <span class="note name">{name}</span> })
    };
    view! { <div class="member">{name}<VolumeControl room/></div> }
}

/// Grouping, crossfade, the sleep timer, and whose music it is.
#[component]
fn More(leader: Memo<Option<Output>>, group: Memo<Vec<Output>>) -> impl IntoView {
    let app = use_app();
    let id = Memo::new(move |_| leader.with(|room| room.as_ref().map(|room| room.id.clone())));
    let others = Memo::new(move |_| {
        let leader = id.get();
        let is_sonos = |id: &OutputId| matches!(id, OutputId::Sonos(_));
        if !leader.as_ref().is_some_and(is_sonos) {
            return Vec::new();
        }
        app.state.with(|state| {
            let rooms = state.by_name().into_iter();
            let rooms =
                rooms.filter(|room| is_sonos(&room.id) && Some(&room.id) != leader.as_ref());
            rooms
                .map(|room| (room.id.clone(), room.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let join = move |(room, name): (OutputId, String)| {
        let is_member = {
            let room = room.clone();
            Memo::new(move |_| group.read().iter().any(|member| member.id == room))
        };
        let label = Signal::derive(move || {
            let mark = if is_member.get() { "×" } else { "+" };
            format!("{mark} {name}")
        });
        let press = move || {
            let Some(leader) = id.get_untracked() else {
                return;
            };
            let action = if is_member.get_untracked() {
                Action::Leave
            } else {
                Action::Join { leader }
            };
            app.execute(room.clone(), action);
        };
        view! { <Pill label chosen=is_member press/> }
    };
    let act = move |action: Action| {
        if let Some(room) = id.get_untracked() {
            app.execute(room, action);
        }
    };
    let crossfade = Memo::new(move |_| leader.with(|room| room.as_ref()?.playback.crossfade));
    let fade = move |label: &'static str, is_on: bool| {
        let chosen = Signal::derive(move || crossfade.get() == Some(is_on));
        let press = move || act(Action::SetCrossfade { crossfade: is_on });
        view! { <Pill label chosen press/> }
    };
    let sleep = SLEEP
        .into_iter()
        .filter_map(NonZeroU16::new)
        .map(|minutes| {
            let press = move || act(Action::StartSleepTimer { minutes });
            view! { <Pill label=format!("{minutes} min") chosen=false press/> }
        });
    let account = move || {
        let owner = leader.with(|room| {
            let room = room.as_ref()?;
            let account = room.playback.profile.as_ref();
            account.or(room.default_profile.as_ref()).cloned()
        })?;
        let text = format!("Plays from the account of {}", app.name(&owner));
        Some(view! { <Note text/> })
    };
    let cap = move || {
        let cap = app.state.with(|state| state.volume_cap(&id.get()?))?;
        let text = format!("No louder than {}", cap.percent());
        Some(view! { <Note text/> })
    };
    view! {
        <div class="more">
            {move || {
                let others = others.get();
                (!others.is_empty()).then(|| view! {
                    <p class="note">"Together with"</p>
                    <div class="pills">{others.into_iter().map(join).collect_view()}</div>
                })
            }}
            <Show when=move || crossfade.read().is_some()>
                <p class="note">"Crossfade"</p>
                <div class="pills" role="group" aria-label="Crossfade">
                    {fade("On", true)}
                    {fade("Off", false)}
                </div>
            </Show>
            <p class="note">"Pause after"</p>
            <div class="pills">
                {sleep.collect_view()}
                <Pill label="Off" chosen=false press=move || act(Action::CancelSleepTimer)/>
            </div>
            {account}
            {cap}
        </div>
    }
}
