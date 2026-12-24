//! Tracks in rows, and albums, artists and playlists as covers.

use leptos::prelude::*;
use leptos_router::components::A;
use otonari_core::client::{List, Shelf, time};
use otonari_core::{Entry, Item, MediaKind, PlayMode};

use super::sort::{Grip, Sorter};
use crate::app::{Offer, use_app};
use crate::icon::{Glyph, Icon};
use crate::prefs;
use crate::widget::{Cover, IconButton, Note, PlayButton, Sentinel, Trouble, path};

/// What is in `shelf`, whatever that is, as far as it was scrolled to.
#[component]
pub fn Contents(#[prop(into)] shelf: Signal<Shelf>) -> impl IntoView {
    let app = use_app();
    Effect::new(move |_| app.open(shelf.get()));
    let read = move |read: fn(&List) -> Mark| {
        Memo::new(move |_| {
            let viewer = app.viewer.get();
            shelf.with(|shelf| {
                app.shelves
                    .with(|shelves| shelves.get(viewer.as_ref(), shelf).map(read))
            })
        })
    };
    let list = move || {
        let viewer = app.viewer.get();
        let shelves = app.shelves.read();
        shelf
            .with(|shelf| shelves.get(viewer.as_ref(), shelf).cloned())
            .unwrap_or_default()
    };
    let mark = read(Mark::of);
    let can_sort = Memo::new(move |_| {
        let viewer = app.viewer.get();
        let shelves = app.shelves.read();
        shelf.with(|shelf| {
            let list = shelves.get(viewer.as_ref(), shelf);
            list.is_some_and(List::can_change)
        })
    });
    let put = move |from, before| app.rearrange(shelf.get_untracked(), from, before);
    let sorter = Sorter::new(can_sort.into(), put);
    let edition = Memo::new(move |_| {
        let viewer = app.viewer.get();
        let shelf = shelf.get();
        let shelves = app.shelves.read();
        let edition = shelves.get(viewer.as_ref(), &shelf).map(List::edition);
        (viewer, shelf, edition)
    });
    Effect::new(move |_| {
        // The held row may be another song now.
        edition.get();
        sorter.let_go();
    });
    let tracks = move || {
        let list = list();
        list.tracks.into_iter().enumerate().collect::<Vec<_>>()
    };
    let entries = move || list().entries;
    let again = move || match mark.get_untracked() {
        Some(Mark { next: Some(_), .. }) => app.more(shelf.get_untracked()),
        _ => app.open(shelf.get_untracked()),
    };
    view! {
        <ol class="tracks" class:sorting=move || sorter.is_sorting() node_ref=sorter.list>
            <For each=tracks key=|(index, item)| (*index, item.uri.clone()) let((index, item))>
                <Track
                    item
                    number=index + 1
                    press=move || app.play_from(&shelf.get_untracked(), index)
                    sorter
                />
            </For>
        </ol>
        <div class="covers">
            <For each=entries key=|entry| entry.uri.clone() let(entry)>
                <Card entry/>
            </For>
        </div>
        {move || {
            let mark = mark.get().unwrap_or(Mark { loading: true, ..Mark::default() });
            if let Some(error) = mark.error {
                return view! { <Trouble text=error again/> }.into_any();
            }
            match (mark.next, mark.is_empty, mark.loading) {
                (Some(_), ..) => {
                    view! { <Sentinel seen=move || app.more(shelf.get_untracked())/> }.into_any()
                }
                (None, true, true) => view! { <Note text="Loading…"/> }.into_any(),
                (None, true, false) => view! { <Note text="There is nothing here yet."/> }.into_any(),
                (None, false, _) => ().into_any(),
            }
        }}
    }
}

/// How far a list has come. Small, so that the end of a list is only drawn when it changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Mark {
    next: Option<u32>,
    is_empty: bool,
    loading: bool,
    error: Option<String>,
}

impl Mark {
    fn of(list: &List) -> Self {
        let is_empty = list.tracks.is_empty() && list.entries.is_empty();
        Self {
            next: list.following(),
            is_empty,
            // Only matters while there is nothing to show.
            loading: is_empty && list.loading,
            error: list.error.clone(),
        }
    }
}

/// A track that plays by itself.
#[component]
pub fn Single(item: Item) -> impl IntoView {
    let app = use_app();
    let uri = item.uri.clone();
    let press = move || app.play(uri.clone().into_iter().collect(), PlayMode::Now);
    view! { <Track item press/> }
}

#[component]
pub fn Track(
    item: Item,
    #[prop(optional)] number: Option<usize>,
    press: impl Fn() + 'static,
    #[prop(optional)] sorter: Option<Sorter>,
) -> impl IntoView {
    let app = use_app();
    let place = sorter
        .zip(number)
        .map(|(sorter, number)| (sorter, number - 1));
    let uri = item.uri.clone();
    let playing = item.uri.clone();
    let current = Memo::new(move |_| playing.is_some() && app.playing() == playing);
    let extras = uri.map(|uri| {
        let play = |mode| {
            let uri = uri.clone();
            move || app.play(vec![uri.clone()], mode)
        };
        let offer = Offer {
            item: item.clone(),
            uri: uri.clone(),
        };
        view! {
            <span class="extras">
                <IconButton class="wide" icon=Icon::PlayNext label="Play next" press=play(PlayMode::Next)/>
                <IconButton class="wide" icon=Icon::PlayLast label="Add to the queue" press=play(PlayMode::Last)/>
                <IconButton
                    class="touch"
                    icon=Icon::More
                    label=format!("More for {}", offer.item.title)
                    press=move || app.offer.set(Some(offer.clone()))
                />
                {place.map(|(sorter, row)| view! { <Grip sorter row title=item.title.clone()/> })}
            </span>
        }
    });
    let disabled = item.uri.is_none();
    view! { <Row item number current disabled press place>{extras}</Row> }
}

#[component]
pub fn Row(
    item: Item,
    number: Option<usize>,
    #[prop(into)] current: Signal<bool>,
    disabled: bool,
    press: impl Fn() + 'static,
    /// The list it can be moved in, and which row of it this is.
    place: Option<(Sorter, usize)>,
    children: Children,
) -> impl IntoView {
    let shift = move || place.and_then(|(sorter, row)| sorter.shift(row));
    let is_held = move || place.is_some_and(|(sorter, row)| sorter.is_held(row));
    let sort = move |act: fn(Sorter, &web_sys::PointerEvent)| {
        move |event: web_sys::PointerEvent| {
            if let Some((sorter, _)) = place {
                act(sorter, &event);
            }
        }
    };
    let mark = move || {
        let number = number?;
        Some(view! {
            <span class="mark">
                {move || if current.get() {
                    view! { <Glyph icon=Icon::Volume/> }.into_any()
                } else {
                    number.into_any()
                }}
            </span>
        })
    };
    let is_current = move || current.get().then_some("true");
    view! {
        <li
            class="track"
            class:current=current
            class:held=is_held
            style:transform=shift
            aria-current=is_current
            on:pointerdown=move |event| {
                if let Some((sorter, row)) = place {
                    sorter.down(row, &event);
                }
            }
            on:pointermove=sort(Sorter::moved)
            on:pointerup=sort(Sorter::up)
            on:pointercancel=sort(|sorter, _| sorter.let_go())
            on:dragstart=|event| event.prevent_default()
            on:click:capture=move |event| {
                if let Some((sorter, _)) = place {
                    sorter.clicked(&event);
                }
            }
        >
            <button type="button" class="line" disabled=disabled on:click=move |_| press()>
                {mark()}
                <Cover url=item.art_url/>
                <span class="names">
                    <span class="title">{item.title}</span>
                    <span class="by">{item.artist}</span>
                </span>
                <span class="album">{item.album}</span>
                <span class="number">{item.duration_ms.map(time)}</span>
            </button>
            {children()}
        </li>
    }
}

/// Covers side by side, as many as fit into one row.
#[component]
pub fn Strip(entries: Vec<Entry>) -> impl IntoView {
    view! {
        <div class="covers strip">
            {entries.into_iter().map(|entry| view! { <Card entry/> }).collect_view()}
        </div>
    }
}

#[component]
fn Card(entry: Entry) -> impl IntoView {
    let app = use_app();
    let is_artist = entry.uri.kind() == MediaKind::Artist;
    let href = path(&entry.uri);
    let play = (!is_artist).then(|| {
        let uri = entry.uri.clone();
        let press = move || app.play(vec![uri.clone()], PlayMode::Now);
        view! { <PlayButton on=false press/> }
    });
    let (title, subtitle) = (entry.title.clone(), entry.subtitle.clone());
    let url = entry.art_url.clone();
    view! {
        <article class="tile" class:artist=is_artist>
            <A href on:click=move |_| prefs::remember(&entry)>
                <Cover url/>
                <span class="title">{title}</span>
                <span class="by">{subtitle}</span>
            </A>
            {play}
        </article>
    }
}

/// What else can be done with a track, for fingers.
#[component]
pub fn OfferSheet() -> impl IntoView {
    let app = use_app();
    let close = move || app.offer.set(None);
    let sheet = NodeRef::<leptos::html::Dialog>::new();
    // As a modal dialog it keeps the focus, listens to Escape and gives the focus back.
    Effect::new(move |_| {
        if let Some(sheet) = sheet.get() {
            let _ = sheet.show_modal();
        }
    });
    let leave = move || {
        if let Some(sheet) = sheet.get_untracked() {
            sheet.close();
        }
    };
    move || {
        let Offer { item, uri } = app.offer.get()?;
        let name = item.title.clone();
        let choice = |icon, label, mode| {
            let uri = uri.clone();
            let press = move |_| {
                leave();
                app.play(vec![uri.clone()], mode);
            };
            view! {
                <button type="button" on:click=press><Glyph icon/>{label}</button>
            }
        };
        Some(view! {
            <dialog
                class="sheet"
                aria-label=name
                node_ref=sheet
                on:click=move |_| leave()
                on:close=move |_| close()
            >
                <div>
                    <div class="about">
                        <Cover url=item.art_url/>
                        <span class="names">
                            <span class="title">{item.title}</span>
                            <span class="by">{item.artist}</span>
                        </span>
                    </div>
                    {choice(Icon::Play, "Play now", PlayMode::Now)}
                    {choice(Icon::PlayNext, "Play next", PlayMode::Next)}
                    {choice(Icon::PlayLast, "Add to the queue", PlayMode::Last)}
                    <button type="button"><Glyph icon=Icon::Remove/>"Close"</button>
                </div>
            </dialog>
        })
    }
}
