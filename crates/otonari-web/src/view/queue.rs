//! What the player's room plays next.

use std::num::NonZeroU32;

use leptos::prelude::*;
use otonari_core::client::Subject;
use otonari_core::{Action, Item, OutputId, Queue};

use super::lists::Row;
use super::menu::MoreButton;
use super::sort::{Grip, Sorter};
use crate::app::{App, use_app};
use crate::icon::{Glyph, Icon};
use crate::widget::{IconButton, Note, Trouble};

#[component]
pub fn QueuePage() -> impl IntoView {
    let app = use_app();
    let room = move || {
        app.leader
            .with(|room| room.as_ref().map(|room| format!("In {}", room.name)))
    };
    view! {
        <header>
            <div><h1>"Queue"</h1><p class="note">{room}</p></div>
            <ClearButton/>
        </header>
        <QueueRows/>
    }
}

#[component]
fn ClearButton() -> impl IntoView {
    let app = use_app();
    let can_clear = Memo::new(move |_| {
        let room = app
            .leader
            .with(|room| room.as_ref().map(|room| room.id.clone()));
        app.queue.with(|queue| match queue {
            Some((shown, Ok(queue))) => {
                Some(shown) == room.as_ref() && !queue.items.is_empty() && !queue.read_only
            }
            _ => false,
        })
    });
    move || {
        can_clear.get().then(|| view! {
            <button type="button" class="secondary" on:click=move |_| app.act(Action::ClearQueue)>
                <Glyph icon=Icon::Delete/>"Clear"
            </button>
        })
    }
}

/// What to show instead of the queue, or the room it belongs to.
#[derive(Clone, PartialEq)]
enum Shown {
    Note(&'static str),
    Trouble(String),
    Rows(OutputId),
}

impl Shown {
    fn of(app: App) -> Self {
        let room = app
            .leader
            .with(|room| room.as_ref().map(|room| room.id.clone()));
        let Some(room) = room else {
            return Self::Note("No room is chosen.");
        };
        if matches!(room, OutputId::Connect(_)) {
            return Self::Note("This device does not show its queue here.");
        }
        app.queue.with(|queue| match queue {
            Some((shown, queue)) if *shown == room => match queue {
                Err(error) => Self::Trouble(error.clone()),
                Ok(queue) if queue.items.is_empty() => Self::Note("The queue is empty."),
                Ok(_) => Self::Rows(room),
            },
            _ => Self::Note("Loading…"),
        })
    }
}

#[component]
pub fn QueueRows() -> impl IntoView {
    let app = use_app();
    app.follow_queue();
    let shown = Memo::new(move |_| Shown::of(app));
    move || match shown.get() {
        Shown::Note(text) => view! { <Note text/> }.into_any(),
        Shown::Trouble(text) => {
            view! { <Trouble text again=move || app.load_queue_again()/> }.into_any()
        }
        Shown::Rows(room) => view! { <Rows room/> }.into_any(),
    }
}

/// Rows stay when the queue changes elsewhere, so that a drag goes on.
#[component]
fn Rows(room: OutputId) -> impl IntoView {
    let app = use_app();
    let queue = {
        let room = room.clone();
        Memo::new(move |_| {
            app.queue.with(|queue| match queue {
                Some((shown, Ok(queue))) if *shown == room => queue.clone(),
                _ => Queue::default(),
            })
        })
    };
    let can_sort = Memo::new(move |_| queue.with(Queue::can_rearrange));
    let sorter = Sorter::new(can_sort.into(), move |from, before| {
        app.move_in_queue(from, before);
    });
    let version = Memo::new(move |_| queue.with(|queue| queue.version));
    Effect::new(move |_| {
        // The held row may be another song now.
        version.get();
        sorter.let_go();
    });
    let items = move || {
        let items = queue.with(|queue| queue.items.clone());
        (1..).zip(items).collect::<Vec<(u32, Item)>>()
    };
    let row = move |(index, item): (u32, Item)| {
        let position = NonZeroU32::new(index)?;
        let row = usize::try_from(index).ok()? - 1;
        let act = |action: fn(NonZeroU32, u32) -> Action| {
            let room = room.clone();
            move || app.execute(room.clone(), action(position, version.get_untracked()))
        };
        let go = act(|position, version| Action::PlayFromQueue { position, version });
        let remove = act(|position, version| Action::RemoveFromQueue { position, version });
        let read_only = queue.with_untracked(|queue| queue.read_only);
        let extras = (!read_only).then(|| {
            let title = item.title.clone();
            let label = format!("Remove {title}");
            let song = item.clone();
            let subject = move || Subject::track(&song, None);
            view! {
                <span class="extras">
                    <MoreButton class="wide" title=title.clone() subject/>
                    <IconButton icon=Icon::Remove label press=remove/>
                    <Grip sorter row title/>
                </span>
            }
        });
        let current = Signal::derive(move || queue.with(|queue| queue.current == Some(index)));
        Some(view! {
            <Row item number=Some(row + 1) current disabled=read_only press=go place=Some((sorter, row))>
                {extras}
            </Row>
        })
    };
    let coming = move || queue.with(Queue::on_their_way);
    view! {
        <ol class="tracks" class:sorting=move || sorter.is_sorting() node_ref=sorter.list>
            <For
                each=items
                key=|(index, item)| (*index, item.uri.clone(), item.title.clone())
                children=row
            />
        </ol>
        {move || coming().map(|text| view! { <Note text/> })}
    }
}
