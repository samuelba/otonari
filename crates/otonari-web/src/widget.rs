//! Controls that more than one page uses.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::client::{silence, time};
use otonari_core::{Action, MediaKind, MediaUri, Output, OutputId, Repeat};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::Closure;

use crate::api;
use crate::app::{App, is_on, press, use_app};
use crate::icon::{Glyph, Icon};

/// A round button that is only an icon.
#[component]
pub fn IconButton(
    #[prop(into)] icon: Signal<Icon>,
    #[prop(into)] label: Signal<String>,
    #[prop(into, default = Signal::stored(false))] on: Signal<bool>,
    #[prop(optional)] class: &'static str,
    press: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=format!("icon {class}")
            class:on=on
            aria-label=label
            title=label
            on:click=move |event| {
                event.stop_propagation();
                press();
            }
        >
            <Glyph icon/>
        </button>
    }
}

/// With `share` it is the button of a room, inside a ring that shows how much of the track is over.
#[component]
pub fn PlayButton(
    #[prop(into)] on: Signal<bool>,
    #[prop(into, optional)] share: Option<Signal<Option<f64>>>,
    #[prop(optional)] class: &'static str,
    #[prop(into, default = Signal::stored(false))] disabled: Signal<bool>,
    press: impl Fn() + 'static,
) -> impl IntoView {
    let icon = Signal::derive(move || {
        if on.get() {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        }
    });
    let label = move || if on.get() { "Pause" } else { "Play" };
    view! {
        <button
            type="button"
            class=format!("play {class}")
            class:ringed=share.is_some()
            aria-label=label
            title=label
            disabled=disabled
            on:click=move |event| {
                event.stop_propagation();
                event.prevent_default();
                press();
            }
        >
            {share.map(|share| view! { <Ring share/> })}
            <Glyph icon/>
        </button>
    }
}

#[component]
fn Ring(share: Signal<Option<f64>>) -> impl IntoView {
    // In steps too small to see, so that the page changes only when the ring does.
    let share = Memo::new(move |_| share.get().map(|share| (share * 1000.0).round() / 1000.0));
    let is_known = Memo::new(move |_| share.read().is_some());
    let dashes = move || format!("{} 2", share.get().unwrap_or_default());
    let is_new = move || share.get().unwrap_or_default() <= 0.0;
    move || {
        is_known.get().then(|| {
            view! {
                <svg class="ring" aria-hidden="true">
                    <circle cx="50%" cy="50%"/>
                    <circle
                        class="over"
                        class:new=is_new
                        cx="50%"
                        cy="50%"
                        pathLength="1"
                        stroke-dasharray=dashes
                    />
                </svg>
            }
        })
    }
}

/// Moves while a room plays. Does not follow the sound, which plays elsewhere.
#[component]
pub fn Bars() -> impl IntoView {
    let app = use_app();
    let is_still = Memo::new(move |_| app.prefs.with(|prefs| prefs.still_bars));
    view! {
        <span class="bars" class:still=is_still aria-hidden="true">
            <i></i><i></i><i></i><i></i>
        </span>
    }
}

/// One of a few choices.
#[component]
pub fn Pill(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] chosen: Signal<bool>,
    press: impl Fn() + 'static,
) -> impl IntoView {
    let pressed = move || if chosen.get() { "true" } else { "false" };
    view! {
        <button type="button" class="pill" aria-pressed=pressed on:click=move |_| press()>
            {label}
        </button>
    }
}

/// A picture, or a note where there is none or it does not load.
#[component]
pub fn Cover(
    #[prop(into)] url: Signal<Option<String>>,
    #[prop(optional)] class: &'static str,
) -> impl IntoView {
    let broken = RwSignal::new(None::<String>);
    let shown = move || {
        url.get()
            .filter(|url| broken.with(|broken| broken.as_ref() != Some(url)))
    };
    view! {
        <span class=format!("cover {class}")>
            {move || match shown() {
                Some(url) => {
                    let source = api::art(&url);
                    let fail = move |_| broken.set(Some(url.clone()));
                    view! { <img src=source alt="" loading="lazy" decoding="async" on:error=fail/> }
                        .into_any()
                }
                None => view! { <Glyph icon=Icon::Music/> }.into_any(),
            }}
        </span>
    }
}

/// Where a kind of collection is shown.
pub fn path(uri: &otonari_core::MediaUri) -> String {
    format!("/{}/{}", uri.kind().as_str(), uri.id())
}

pub const fn kind_name(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Artist => "Artist",
        MediaKind::Playlist => "Playlist",
        _ => "Album",
    }
}

/// `title`, or what it is while nobody knows its name.
pub fn name_of(title: &str, uri: &MediaUri) -> String {
    if title.is_empty() {
        kind_name(uri.kind()).to_owned()
    } else {
        title.to_owned()
    }
}

#[component]
pub fn Note(#[prop(into)] text: Signal<String>) -> impl IntoView {
    view! { <p class="note">{text}</p> }
}

/// What went wrong, and a way to try it again.
#[component]
pub fn Trouble(#[prop(into)] text: Signal<String>, again: impl Fn() + 'static) -> impl IntoView {
    view! {
        <div class="card trouble" role="alert">
            <Glyph icon=Icon::Warning/>
            <p>{text}</p>
            <button type="button" class="secondary" on:click=move |_| again()>
                "Try again"
            </button>
        </div>
    }
}

/// How many pixels a finger moves sideways before it changes a slider.
const SWIPE: i32 = 6;

/// How far `value` is on the way to `max`, for the filled part of a slider.
fn fill(value: f64, max: f64) -> String {
    format!("{:.2}%", (value / max.max(1.0) * 100.0).clamp(0.0, 100.0))
}

#[component]
pub fn Slider(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<f64>,
    #[prop(into)] max: Signal<f64>,
    #[prop(into, optional)] text: Option<Signal<String>>,
    #[prop(default = 0.0)] min: f64,
    #[prop(default = 1.0)] step: f64,
    #[prop(optional)] class: &'static str,
    moved: impl Fn(f64) + 'static,
    released: impl Fn() + 'static,
) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let is_held = StoredValue::new(false);
    // Where a finger came down, until it is clear that it does not only scroll.
    let finger = StoredValue::new(None::<i32>);
    let take = move || {
        if let Some(value) = input
            .get_untracked()
            .and_then(|input| input.value().parse().ok())
        {
            is_held.set_value(true);
            moved(value);
        }
    };
    let take = StoredValue::new_local(take);
    let let_go = move || {
        // Not every browser tells when a slider ends where it began.
        if is_held.try_update_value(std::mem::take) == Some(true) {
            released();
        }
    };
    let let_go = StoredValue::new_local(let_go);
    let decide = move || {
        if finger.try_update_value(Option::take).flatten().is_some() {
            take.with_value(|take| take());
        }
    };
    let up = window_event_listener(leptos::ev::pointerup, move |_| {
        decide();
        let_go.with_value(|let_go| let_go());
    });
    let scrolled = window_event_listener(leptos::ev::pointercancel, move |_| {
        let was_scroll = finger.try_update_value(Option::take).flatten().is_some();
        if let Some(input) = input.get_untracked().filter(|_| was_scroll) {
            input.set_value(&value.get_untracked().to_string());
        }
        let_go.with_value(|let_go| let_go());
    });
    on_cleanup(move || {
        up.remove();
        scrolled.remove();
    });
    view! {
        <input
            type="range"
            node_ref=input
            class=format!("slider {class}")
            aria-label=label
            aria-valuetext=move || text.map(|text| text.get())
            min=min
            max=max
            step=step
            prop:value=value
            style=("--fill", move || fill(value.get() - min, max.get() - min))
            on:click=|event| event.stop_propagation()
            on:pointerdown=move |event| {
                let is_finger = event.pointer_type() == "touch";
                finger.set_value(is_finger.then(|| event.client_x()));
            }
            on:pointermove=move |event| {
                let is_swipe = |start: i32| (event.client_x() - start).abs() > SWIPE;
                if finger.get_value().is_some_and(is_swipe) {
                    decide();
                }
            }
            on:input=move |_| {
                if finger.get_value().is_none() {
                    take.with_value(|take| take());
                }
            }
            on:change=move |_| {
                if finger.get_value().is_none() {
                    let_go.with_value(|let_go| let_go());
                }
            }
            on:blur=move |_| let_go.with_value(|let_go| let_go())
        />
    }
}

#[component]
pub fn VolumeControl(#[prop(into)] room: Signal<Option<Output>>) -> impl IntoView {
    let app = use_app();
    let volume = Memo::new(move |_| {
        room.with(|room| {
            room.as_ref()
                .map_or(0.0, |room| f64::from(app.volume(room)))
        })
    });
    let muted = Memo::new(move |_| room.with(|room| room.as_ref().is_some_and(|room| room.muted)));
    let name = Memo::new(move |_| {
        room.with(|room| {
            room.as_ref()
                .map(|room| room.name.clone())
                .unwrap_or_default()
        })
    });
    let id = move || room.with_untracked(|room| room.as_ref().map(|room| room.id.clone()));
    // A slider that disappears under the finger does not notice that it was let go.
    let held = StoredValue::new(None::<OutputId>);
    let let_go = move || {
        if let Some(room) = held.try_update_value(Option::take).flatten() {
            app.let_go(&room);
        }
    };
    on_cleanup(let_go);
    let icon = Signal::derive(move || match (muted.get(), volume.get() < 34.0) {
        (true, _) => Icon::Muted,
        (false, true) => Icon::Quiet,
        (false, false) => Icon::Volume,
    });
    let mute_label = Signal::derive(move || {
        let what = if muted.get() { "Unmute" } else { "Mute" };
        format!("{what} {}", name.get())
    });
    let mute = move || {
        if let Some(room) = id() {
            let muted = !muted.get_untracked();
            app.execute(room, Action::SetMuted { muted });
        }
    };
    let moved = move |value: f64| {
        // The room under the finger, even if another one takes its place on the screen.
        let room = held.get_value().or_else(id);
        if let Some(room) = room {
            held.set_value(Some(room.clone()));
            #[allow(clippy::cast_possible_truncation)] // between 0 and 100
            app.turn(room, value as f32);
        }
    };
    view! {
        <div class="volume" class:muted=muted>
            <IconButton icon label=mute_label press=mute/>
            <Slider
                label=Signal::derive(move || format!("Volume of {}", name.get()))
                value=volume
                max=Signal::stored(100.0)
                moved
                released=let_go
            />
            <span class="number">{move || format!("{:.0}", volume.get())}</span>
        </div>
    }
}

/// How much of the track in `room` is over, for its [`PlayButton`].
pub fn share_in(app: App, room: Signal<Option<Output>>) -> Signal<Option<f64>> {
    Signal::derive(move || room.with(|room| app.share(room.as_ref()?)))
}

/// Shuffle, back, play, on and repeat for the player's room.
#[component]
pub fn Controls(#[prop(optional)] class: &'static str) -> impl IntoView {
    let app = use_app();
    let playback = move |read: fn(&Output) -> bool| {
        Memo::new(move |_| app.leader.with(|room| room.as_ref().is_some_and(read)))
    };
    let on = playback(is_on);
    let share = share_in(app, app.leader.into());
    let shuffle = playback(|room| room.playback.shuffle);
    let repeat = Memo::new(move |_| {
        app.leader.with(|room| {
            room.as_ref()
                .map(|room| room.playback.repeat)
                .unwrap_or_default()
        })
    });
    let next_repeat = move || match repeat.get_untracked() {
        Repeat::Off => Repeat::All,
        Repeat::All => Repeat::One,
        Repeat::One => Repeat::Off,
    };
    let repeat_icon = Signal::derive(move || match repeat.get() {
        Repeat::One => Icon::RepeatOne,
        _ => Icon::Repeat,
    });
    let repeat_label = Signal::derive(move || {
        let label = match repeat.get() {
            Repeat::Off => "Repeat",
            Repeat::All => "Repeat this song",
            Repeat::One => "Do not repeat",
        };
        label.to_owned()
    });
    view! {
        <div class=format!("controls {class}")>
            <IconButton
                icon=Icon::Shuffle
                label="Shuffle"
                on=shuffle
                press=move || app.act(Action::SetShuffle { shuffle: !shuffle.get_untracked() })
            />
            <IconButton icon=Icon::Previous label="Previous" press=move || app.act(Action::Previous)/>
            <PlayButton on share press=move || app.play_pause()/>
            <IconButton icon=Icon::Next label="Next" press=move || app.act(Action::Next)/>
            <IconButton
                icon=repeat_icon
                label=repeat_label
                on=Signal::derive(move || repeat.get() != Repeat::Off)
                press=move || app.act(Action::SetRepeat { repeat: next_repeat() })
            />
        </div>
    }
}

#[component]
pub fn Progress() -> impl IntoView {
    let app = use_app();
    let duration = Memo::new(move |_| {
        app.item
            .with(|item| item.as_ref()?.duration_ms)
            .filter(|duration| *duration > 0)
    });
    let hint = Memo::new(move |_| app.leader.with(|room| room.as_ref().and_then(silence)));
    // Another track gets another slider: what was held belongs to the one before.
    let track = Memo::new(move |_| (app.playing(), duration.get()));
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // a track has at most a few hours
    move || {
        let (_, duration) = track.get();
        let duration = duration?;
        if let Some(text) = hint.get() {
            return Some(view! { <p class="note stalled" role="status">{text}</p> }.into_any());
        }
        on_cleanup(move || app.seek_dropped());
        let position = Signal::derive(move || app.position());
        let elapsed = Signal::derive(move || time(position.get() as u64));
        Some(
            view! {
                <div class="progress">
                    <span class="number">{elapsed}</span>
                    <Slider
                        class="lamp"
                        label="Position"
                        text=elapsed
                        value=position
                        max=Signal::stored(duration as f64)
                        step=1000.0
                        moved=move |position| app.seek(position)
                        released=move || app.seek_released()
                    />
                    <span class="number">{time(duration)}</span>
                </div>
            }
            .into_any(),
        )
    }
}

#[component]
pub fn HeartButton() -> impl IntoView {
    let app = use_app();
    move || {
        let (uri, saved) = app.heart()?;
        let (icon, label) = if saved {
            (Icon::HeartFilled, "Remove from liked songs")
        } else {
            (Icon::Heart, "Add to liked songs")
        };
        let press = move || app.save(uri.clone(), !saved);
        let class = if saved { "saved" } else { "" };
        Some(view! { <IconButton icon label class press/> })
    }
}

/// Plays or pauses one room, wherever the player is.
#[component]
pub fn RoomPlayButton(#[prop(into)] room: Signal<Option<Output>>) -> impl IntoView {
    let app = use_app();
    let on = Memo::new(move |_| room.with(|room| room.as_ref().is_some_and(is_on)));
    let press = move || {
        if let Some(room) = room.get_untracked() {
            let action = press(&room);
            app.execute(room.id, action);
        }
    };
    view! { <PlayButton on share=share_in(app, room) class="small" press/> }
}

/// Calls `seen` once this comes close to the screen.
#[component]
pub fn Sentinel(seen: impl Fn() + 'static) -> impl IntoView {
    let end = NodeRef::<leptos::html::Div>::new();
    let watcher = StoredValue::new_local(None);
    let seen = StoredValue::new_local(seen);
    Effect::new(move |_| {
        let Some(end) = end.get() else { return };
        let look = move |entries: js_sys::Array| {
            let is_near = |entry: wasm_bindgen::JsValue| {
                let entry = entry.unchecked_into::<web_sys::IntersectionObserverEntry>();
                entry.is_intersecting()
            };
            if entries.iter().any(is_near) {
                seen.try_with_value(|seen| seen());
            }
        };
        let look = Closure::<dyn Fn(js_sys::Array)>::new(look);
        let options = web_sys::IntersectionObserverInit::new();
        options.set_root_margin("600px");
        let observer = web_sys::IntersectionObserver::new_with_options(
            look.as_ref().unchecked_ref(),
            &options,
        );
        if let Ok(observer) = observer {
            observer.observe(&end);
            watcher.set_value(Some((observer, look)));
        }
    });
    on_cleanup(move || {
        let watching = watcher.try_update_value(Option::take).flatten();
        if let Some((observer, _)) = watching {
            observer.disconnect();
        }
    });
    view! { <div node_ref=end class="note sentinel">"Loading…"</div> }
}

/// Something to enter elsewhere.
#[component]
pub fn CopyLine(#[prop(into)] text: Signal<String>) -> impl IntoView {
    let app = use_app();
    let copy = move || {
        let text = text.get_untracked();
        spawn_local(async move {
            app.say(if api::copy(&text).await {
                "Copied"
            } else {
                "The browser cannot copy here. Select the text instead."
            });
        });
    };
    view! {
        <span class="copy">
            <code>{text}</code>
            <IconButton icon=Icon::Copy label="Copy" press=copy/>
        </span>
    }
}
