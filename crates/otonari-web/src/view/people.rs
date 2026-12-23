//! Whose library is shown.

use leptos::prelude::*;
use otonari_core::Profile;

use crate::app::use_app;
use crate::icon::{Glyph, Icon};
use crate::widget::{Note, Pill};

/// Chooses whose library is shown, when there is a choice.
#[component]
pub fn Listeners() -> impl IntoView {
    let app = use_app();
    let people = Memo::new(move |_| {
        app.state.with(|state| {
            let people = state.profiles().values();
            let people = people.filter(|person| person.has_spotify).cloned();
            people.collect::<Vec<_>>()
        })
    });
    let pill = move |person: Profile| {
        let id = person.id.clone();
        let chosen = Memo::new(move |_| app.viewer.with(|viewer| viewer.as_ref() == Some(&id)));
        let choose = move || {
            let id = person.id.clone();
            app.prefs.update(|prefs| prefs.viewer = Some(id));
        };
        view! { <Pill label=person.name.clone() chosen press=choose/> }
    };
    move || {
        let people = people.get();
        (people.len() > 1).then(|| {
            view! {
                <div class="listeners" role="group" aria-label="Library of">
                    <p class="note">"Library of"</p>
                    <div class="pills">{people.into_iter().map(pill).collect_view()}</div>
                </div>
            }
        })
    }
}

/// Shows `children` to somebody who is logged in to Spotify, and a hint to everybody else.
#[component]
pub fn ForViewer(children: ChildrenFn) -> impl IntoView {
    let app = use_app();
    let has_viewer = Memo::new(move |_| app.viewer.with(Option::is_some));
    move || {
        if has_viewer.get() {
            return children().into_any();
        }
        if !app.connected.get() {
            return view! { <Note text="Loading…"/> }.into_any();
        }
        view! {
            <section class="card">
                <h2>"Nobody is logged in to Spotify"</h2>
                <Note text="Search and libraries need a login. Rooms can be controlled without one."/>
                <p>
                    <a class="primary" href="/settings"><Glyph icon=Icon::LogIn/>"Log in"</a>
                </p>
            </section>
        }
        .into_any()
    }
}
