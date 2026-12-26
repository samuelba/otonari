//! The menu of a song, an album or a playlist: a sheet for fingers, and beside the pointer
//! otherwise.

use leptos::html;
use leptos::prelude::*;
use otonari_core::client::{Choice, List, Menu, Shelf, Stage, Subject};
use otonari_core::{Entry, MediaKind, PlayMode};
use wasm_bindgen::JsCast as _;
use web_sys::{Element, HtmlElement, HtmlInputElement, MouseEvent, PointerEvent};

use super::pull::{Pull, PullPanel};
use crate::app::{App, use_app};
use crate::icon::{Glyph, Icon};
use crate::widget::{Cover, Note, Trouble, name_of};

/// Opens a menu instead of the one of the browser.
pub fn right_click(app: App, subject: Option<Subject>, event: &MouseEvent) {
    let target = event.target().and_then(|it| it.dyn_into::<Element>().ok());
    if target.is_some_and(|target| matches!(target.closest(".grip"), Ok(Some(_)))) {
        // A finger that rests on it is about to drag.
        event.prevent_default();
        return;
    }
    let at = (event.client_x(), event.client_y());
    if subject.is_some_and(|subject| app.offer(subject, at)) {
        event.prevent_default();
    }
}

#[component]
pub fn MoreButton(
    title: String,
    #[prop(optional)] class: &'static str,
    subject: impl Fn() -> Option<Subject> + 'static,
) -> impl IntoView {
    let app = use_app();
    let press = move |event: MouseEvent| {
        event.stop_propagation();
        let button = event.current_target();
        let button = button.and_then(|button| button.dyn_into::<Element>().ok());
        if let Some((button, subject)) = button.zip(subject()) {
            let place = button.get_bounding_client_rect();
            #[allow(clippy::cast_possible_truncation)] // pixels
            app.offer(subject, (place.left() as i32, place.bottom() as i32));
        }
    };
    view! {
        <button
            type="button"
            class=format!("icon {class}")
            aria-label=format!("More for {title}")
            title="More"
            aria-haspopup="dialog"
            on:click=press
        >
            <Glyph icon=Icon::More/>
        </button>
    }
}

/// The menu of what plays.
#[component]
pub fn PlayingMenu() -> impl IntoView {
    let app = use_app();
    let subject = Memo::new(move |_| {
        app.viewer.get()?;
        let subject = app.item.with(|item| Subject::track(item.as_ref()?, None))?;
        let is_song = matches!(subject.uri.kind(), MediaKind::Track | MediaKind::Episode);
        is_song.then_some(subject)
    });
    move || {
        let subject = subject.get()?;
        let title = subject.title.clone();
        Some(view! { <MoreButton title subject=move || Some(subject.clone())/> })
    }
}

const fn icon(choice: Choice) -> Icon {
    match choice {
        Choice::Play(PlayMode::Now) => Icon::Play,
        Choice::Play(PlayMode::Next) => Icon::PlayNext,
        Choice::Play(PlayMode::Last) => Icon::PlayLast,
        Choice::Save => Icon::Heart,
        Choice::Unsave => Icon::HeartFilled,
        Choice::Station => Icon::Station,
        Choice::AddTo => Icon::AddTo,
        Choice::CopyIt => Icon::Plus,
        Choice::Rename => Icon::Rename,
        Choice::TakeOut => Icon::Remove,
        Choice::Delete => Icon::Delete,
        Choice::Share => Icon::Copy,
    }
}

/// Stays on the page while it is closed: as a modal dialog it keeps the focus, listens to Escape
/// and gives the focus back.
#[component]
pub fn MenuSheet() -> impl IntoView {
    let app = use_app();
    let sheet = NodeRef::<html::Dialog>::new();
    let pull = Pull::new(move || app.menu.set(None));
    provide_context(pull);
    let subject = Memo::new(move |_| {
        app.menu
            .with(|menu| menu.as_ref().map(|menu| menu.subject.clone()))
    });
    // Without what is typed, so that the field stays.
    let stage = Memo::new(move |_| {
        app.menu
            .with(|menu| Some(std::mem::discriminant(&menu.as_ref()?.stage)))
    });
    Effect::new(move |_| {
        let Some(sheet) = sheet.get() else { return };
        match (stage.get().is_some(), sheet.open()) {
            (true, false) => {
                let _ = sheet.show_modal();
            }
            (false, true) => {
                sheet.close();
                pull.reset();
            }
            _ => {}
        }
        if stage.get().is_some() {
            request_animation_frame(focus_first);
        }
    });
    let closed = move |_| {
        if sheet.get_untracked().is_some_and(|sheet| !sheet.open()) {
            app.menu.set(None);
        }
    };
    // Selecting text may end outside.
    let is_pressed = StoredValue::new(false);
    let press = move |event: PointerEvent| {
        is_pressed.set_value(event.target() == event.current_target());
    };
    let close = move |_| {
        if is_pressed.get_value() {
            app.menu.set(None);
        }
    };
    let around = move |event: MouseEvent| {
        event.prevent_default();
        app.menu.set(None);
    };
    let content = move || {
        let shown = subject.get()?;
        stage.track();
        let stage = app
            .menu
            .with_untracked(|menu| menu.as_ref().map(|menu| menu.stage.clone()))?;
        let content = match stage {
            Stage::Choices => view! { <Choices/> }.into_any(),
            Stage::Playlists => view! { <Targets/> }.into_any(),
            Stage::NewName(name) => view! { <Name name label="Make it"/> }.into_any(),
            Stage::OtherName(name) => view! { <Name name label="Rename"/> }.into_any(),
            Stage::Delete => view! { <Deletion/> }.into_any(),
        };
        Some(view! {
            <div class="about">
                <Cover url=shown.art_url/>
                <span class="names">
                    <span class="title">{name_of(&shown.title, &shown.uri)}</span>
                    <span class="by">{shown.subtitle}</span>
                </span>
            </div>
            {content}
        })
    };
    let label = move || {
        subject.with(|subject| {
            let subject = subject.as_ref()?;
            Some(name_of(&subject.title, &subject.uri))
        })
    };
    view! {
        <dialog
            class="sheet"
            class:leaving=move || pull.is_leaving()
            aria-label=label
            node_ref=sheet
            style=("--x", move || format!("{}px", app.menu_at.get().0))
            style=("--y", move || format!("{}px", app.menu_at.get().1))
            on:pointerdown=press
            on:click=close
            on:contextmenu=around
            on:close=closed
        >
            <PullPanel
                pull
                on:click=|event| event.stop_propagation()
                on:contextmenu=|event| event.stop_propagation()
            >
                {content}
            </PullPanel>
        </dialog>
    }
}

fn focus_first() {
    const FIRST: &str = ".sheet input, .sheet .choices button:enabled, .sheet .ask button";
    let first = document().query_selector(FIRST);
    let Ok(Some(first)) = first else { return };
    if let Some(field) = first.dyn_ref::<HtmlInputElement>() {
        field.select();
    }
    if let Ok(first) = first.dyn_into::<HtmlElement>() {
        let _ = first.focus();
    }
}

#[component]
fn Choices() -> impl IntoView {
    let app = use_app();
    let choices = Memo::new(move |_| {
        app.menu.with(|menu| {
            menu.as_ref()
                .map(|menu| (menu.subject.uri.kind(), menu.choices()))
        })
    });
    let rows = move || {
        let (kind, choices) = choices.get()?;
        let rows = choices.into_iter().map(|(choice, is_ready)| {
            let press = move |_| app.choose_in_menu(choice);
            view! {
                <button type="button" disabled=!is_ready on:click=press>
                    <Glyph icon=icon(choice)/>{choice.label(kind)}
                </button>
            }
        });
        Some(rows.collect_view())
    };
    view! {
        <div class="choices">
            {rows}
            <Close/>
        </div>
    }
}

/// For fingers and screen readers, without a pointer to click beside it.
#[component]
fn Close() -> impl IntoView {
    let pull: Pull = expect_context();
    view! {
        <button type="button" class="close" on:click=move |_| pull.close()>
            <Glyph icon=Icon::Remove/>"Close"
        </button>
    }
}

/// The playlists of the viewer. All of them, because own ones may be at the end.
#[component]
fn Targets() -> impl IntoView {
    let app = use_app();
    let read = move |read: fn(&List) -> Option<String>| {
        let viewer = app.viewer.get();
        app.shelves
            .with(|shelves| read(shelves.get(viewer.as_ref(), &Shelf::Playlists)?))
    };
    Effect::new(move |_| app.open(Shelf::Playlists));
    let next = Memo::new(move |_| {
        let viewer = app.viewer.get();
        app.shelves.with(|shelves| {
            let list = shelves.get(viewer.as_ref(), &Shelf::Playlists)?;
            list.following()
                .filter(|_| !list.loading && list.error.is_none())
        })
    });
    Effect::new(move |_| {
        if next.get().is_some() {
            app.more(Shelf::Playlists);
        }
    });
    let targets = move || {
        let viewer = app.viewer.get();
        app.shelves.with(|shelves| {
            let list = shelves.get(viewer.as_ref(), &Shelf::Playlists);
            let entries = list.map_or(&[][..], |list| &list.entries);
            app.menu.with_untracked(|menu| {
                let targets = menu.as_ref().map(|menu| menu.targets(entries).cloned());
                targets.into_iter().flatten().collect::<Vec<_>>()
            })
        })
    };
    let target = move |playlist: Entry| {
        let (url, title) = (playlist.art_url.clone(), playlist.title.clone());
        let press = move |_| app.add_to_playlist(&playlist);
        view! {
            <button type="button" on:click=press><Cover url/><span class="title">{title}</span></button>
        }
    };
    let new = move |_| app.show_in_menu(Stage::NewName(String::new()));
    let below = move || {
        if let Some(text) = read(|list| list.error.clone()) {
            let again = move || {
                app.open(Shelf::Playlists);
                app.more(Shelf::Playlists);
                request_animation_frame(focus_first);
            };
            return Some(view! { <Trouble text again/> }.into_any());
        }
        read(|list| list.loading.then(|| "Loading…".to_owned()))
            .map(|text| view! { <Note text/> }.into_any())
    };
    view! {
        <div class="choices">
            <button type="button" on:click=new><Glyph icon=Icon::Plus/>"New playlist…"</button>
            <For each=targets key=|entry| (entry.uri.clone(), entry.title.clone()) children=target/>
            {below}
            <Close/>
        </div>
    }
}

#[component]
fn Name(name: String, label: &'static str) -> impl IntoView {
    let app = use_app();
    let is_one = Memo::new(move |_| {
        app.menu
            .with(|menu| menu.as_ref().and_then(Menu::named).is_some())
    });
    let write = move |event| {
        let text = event_target_value(&event);
        app.menu.update(|menu| {
            if let Some(menu) = menu {
                menu.write(text);
            }
        });
    };
    let submit = move |event: web_sys::SubmitEvent| {
        event.prevent_default();
        app.use_name();
    };
    view! {
        <form class="ask" on:submit=submit>
            <input
                type="text"
                aria-label="Name of the playlist"
                placeholder="Name of the playlist"
                autocomplete="off"
                value=name
                on:input=write
            />
            <Answers>
                <button class="primary" disabled=move || !is_one.get()>{label}</button>
            </Answers>
        </form>
    }
}

#[component]
fn Deletion() -> impl IntoView {
    let app = use_app();
    view! {
        <div class="ask">
            <p class="note" role="alert">
                "It disappears from every device. Spotify can bring it back for 90 days, on its website."
            </p>
            <Answers>
                <button type="button" class="secondary" on:click=move |_| app.delete_playlist()>
                    <Glyph icon=Icon::Delete/>"Delete"
                </button>
            </Answers>
        </div>
    }
}

#[component]
fn Answers(children: Children) -> impl IntoView {
    let app = use_app();
    view! {
        <div class="pills">
            <button type="button" class="secondary" on:click=move |_| app.menu.set(None)>"Cancel"</button>
            {children()}
        </div>
    }
}
