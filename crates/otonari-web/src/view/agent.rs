//! The way in for an AI agent.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::api::{AGENT_RISK, AgentKey, Change};

use super::settings::{Section, change, load};
use crate::api;
use crate::app::use_app;
use crate::icon::{Glyph, Icon};
use crate::widget::{CopyLine, Note};

#[component]
pub fn Agent() -> impl IntoView {
    let app = use_app();
    let is_on = Memo::new(move |_| {
        app.setup
            .with(|setup| setup.as_ref().is_some_and(|setup| setup.has_agent))
    });
    let key = RwSignal::new(None::<String>);
    let begin = move |_| {
        spawn_local(async move {
            match app.noted(api::post::<AgentKey>("/api/agent-key", &()).await) {
                Ok(new) => key.set(Some(new.key)),
                Err(error) => app.say(error),
            }
            load(app).await;
        });
    };
    let stop = move |_| {
        change(app, Change::StopAgent, move |is_done| {
            if is_done {
                key.set(None);
            }
        });
    };
    let command = move || {
        let address = app
            .setup
            .with(|setup| setup.as_ref().map(|setup| setup.agent_address.clone()));
        key.get().zip(address).map(|(key, address)| {
            format!(
                "claude mcp add --scope user --transport http otonari {address} \
                 --header \"Authorization: Bearer {key}\""
            )
        })
    };
    view! {
        <Section
            name="AI agent"
            explanation="Lets your own AI agent choose the music. It sees everybody's library, and \
                         volume limits count for it too."
        >
            <div class="risk"><Glyph icon=Icon::Warning/><Note text=AGENT_RISK/></div>
            {move || command().map(|command| view! {
                <div class="new-key">
                    <span>"To connect Claude Code, enter this in a terminal:"</span>
                    <CopyLine text=command/>
                    <Note text="Other agents need the same address and header. The key is only \
                                shown now. Whoever has it can play music here and see \
                                everybody's library."/>
                </div>
            })}
            <div class="pills">
                {move || if is_on.get() {
                    view! {
                        <button type="button" class="secondary" on:click=begin>"New key"</button>
                        <button type="button" class="secondary" on:click=stop>"Turn off"</button>
                        <Show when=move || key.with(Option::is_none)>
                            <Note text="On. A new key ends the old one."/>
                        </Show>
                    }.into_any()
                } else {
                    view! {
                        <button type="button" class="secondary" on:click=begin>"Turn on"</button>
                    }.into_any()
                }}
            </div>
        </Section>
    }
}
