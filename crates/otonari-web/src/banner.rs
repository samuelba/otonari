//! A line of text that moves past when it does not fit.

use leptos::prelude::*;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::Closure;

const PIXELS_PER_SECOND: f64 = 40.0;

/// Fills the element around it, which has to cut off what is too long.
#[component]
pub fn Banner(#[prop(into)] text: Signal<String>) -> impl IntoView {
    // Another text starts again from its beginning.
    view! {
        <For each=move || [text.get()] key=String::clone let:text>
            <Run text/>
        </For>
    }
}

#[component]
fn Run(text: String) -> impl IntoView {
    let run = NodeRef::<leptos::html::Span>::new();
    let first = NodeRef::<leptos::html::Span>::new();
    let seconds = RwSignal::new(None::<f64>);
    let watcher = StoredValue::new_local(None);
    Effect::new(move |_| {
        let Some(line) = run.get().and_then(|run| run.parent_element()) else {
            return;
        };
        let around = line.clone();
        let measure = Closure::<dyn Fn()>::new(move || {
            let Some(Some(first)) = first.try_get_untracked() else {
                return;
            };
            let width = first.get_bounding_client_rect().width();
            let is_long = width > around.get_bounding_client_rect().width();
            let next = is_long.then_some(width / PIXELS_PER_SECOND);
            if seconds.try_get_untracked().is_some_and(|now| now != next) {
                seconds.set(next);
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(measure.as_ref().unchecked_ref()) {
            observer.observe(&line);
            watcher.set_value(Some((observer, measure)));
        }
    });
    on_cleanup(move || {
        let watching = watcher.try_update_value(Option::take).flatten();
        if let Some((observer, _)) = watching {
            observer.disconnect();
        }
    });
    let moves = move || seconds.get().is_some();
    let duration = move || seconds.get().map(|seconds| format!("{seconds:.1}s"));
    let again = text.clone();
    view! {
        <span node_ref=run class="run" class:moves=moves style:animation-duration=duration>
            <span node_ref=first>{text}</span>
            {move || moves().then(|| view! { <span aria-hidden="true">{again.clone()}</span> })}
        </span>
    }
}
