//! What the player's room plays next.

use std::num::NonZeroU32;

use leptos::prelude::*;
use otonari_core::{Action, OutputId, Queue};

use super::lists::Row;
use crate::app::use_app;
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

#[component]
pub fn QueueRows() -> impl IntoView {
    let app = use_app();
    app.follow_queue();
    let room = Memo::new(move |_| {
        app.leader
            .with(|room| room.as_ref().map(|room| room.id.clone()))
    });
    move || {
        let Some(room) = room.get() else {
            return view! { <Note text="No room is chosen."/> }.into_any();
        };
        if matches!(room, OutputId::Connect(_)) {
            return view! { <Note text="This device does not show its queue here."/> }.into_any();
        }
        let queue = app.queue.get().filter(|(shown, _)| *shown == room);
        match queue.map(|(_, queue)| queue) {
            None => view! { <Note text="Loading…"/> }.into_any(),
            Some(Err(error)) => {
                view! { <Trouble text=error again=move || app.load_queue_again()/> }.into_any()
            }
            Some(Ok(queue)) if queue.items.is_empty() => {
                view! { <Note text="The queue is empty."/> }.into_any()
            }
            Some(Ok(queue)) => view! { <Rows room queue/> }.into_any(),
        }
    }
}

#[component]
fn Rows(room: OutputId, queue: Queue) -> impl IntoView {
    let app = use_app();
    let coming = queue.on_their_way().map(|text| view! { <Note text/> });
    let Queue {
        items,
        current,
        version,
        read_only,
        ..
    } = queue;
    let rows = (1..).zip(items).filter_map(|(index, item)| {
        let position = NonZeroU32::new(index)?;
        let go = {
            let room = room.clone();
            move || app.execute(room.clone(), Action::PlayFromQueue { position, version })
        };
        let remove = (!read_only).then(|| {
            let room = room.clone();
            let label = format!("Remove {}", item.title);
            let press =
                move || app.execute(room.clone(), Action::RemoveFromQueue { position, version });
            view! {
                <span class="extras">
                    <IconButton icon=Icon::Remove label press/>
                </span>
            }
        });
        let number = usize::try_from(index).ok();
        let current = Signal::stored(current == Some(index));
        Some(view! { <Row item number current disabled=read_only press=go>{remove}</Row> })
    });
    view! {
        <ol class="tracks">{rows.collect_view()}</ol>
        {coming}
    }
}
