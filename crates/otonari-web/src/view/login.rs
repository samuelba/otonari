//! The only page without the password.

use leptos::ev::SubmitEvent;
use leptos::html::Input;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;
use crate::app::{Session, use_app};

#[component]
pub fn Login() -> impl IntoView {
    let app = use_app();
    let field = NodeRef::<Input>::new();
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(field) = field.get() {
            let _ = field.focus();
        }
    });
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        let password = field.get_untracked().map(|field| field.value());
        let Some(password) = password.filter(|password| !password.is_empty()) else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::log_in(password).await {
                Ok(()) => app.session.set(Session::Open),
                Err(failure) => {
                    busy.set(false);
                    error.set(Some(failure.to_string()));
                    if let Some(field) = field.get_untracked() {
                        field.select();
                    }
                }
            }
        });
    };
    let is_wrong = move || error.with(Option::is_some).then_some("true");
    view! {
        <main class="door">
            <form on:submit=submit>
                <img src="/icon.svg" alt="" width="72" height="72"/>
                <h1>"Otonari"</h1>
                // Lets password managers tell this login from others.
                <input type="text" name="username" value="otonari" autocomplete="username" hidden/>
                <label for="password">"Password"</label>
                <input
                    node_ref=field
                    id="password"
                    name="password"
                    type="password"
                    autocomplete="current-password"
                    aria-invalid=is_wrong
                    aria-describedby="wrong"
                    required
                />
                <p id="wrong" class="wrong" role="alert">{error}</p>
                <button type="submit" class="primary" disabled=busy>
                    {move || if busy.get() { "Opening…" } else { "Open" }}
                </button>
            </form>
        </main>
    }
}

#[component]
pub fn Unreachable() -> impl IntoView {
    let app = use_app();
    let again = move |_| spawn_local(app.look_at_session());
    view! {
        <main class="door">
            <div class="form">
                <img src="/icon.svg" alt="" width="72" height="72"/>
                <h1>"Otonari does not answer"</h1>
                <p class="note">"Is this device at home, and is the server on?"</p>
                <button type="button" class="primary" on:click=again>"Try again"</button>
            </div>
        </main>
    }
}
