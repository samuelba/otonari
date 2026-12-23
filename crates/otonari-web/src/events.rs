//! Hears everything that happens, for as long as the page is open.

use futures_util::future::{Either, select};
use futures_util::{StreamExt as _, pin_mut};
use gloo_net::websocket::Message;
use gloo_net::websocket::futures::WebSocket;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use otonari_core::Event;

use crate::app::{App, Session};

const FIRST_WAIT_MS: u32 = 500;
const LONGEST_WAIT_MS: u32 = 15_000;
/// A phone that slept this long may hold a connection that is dead without knowing.
const DOZED_MS: f64 = 20_000.0;
const LOOK_MS: u32 = 1_000;

/// `turn` tells this run from an earlier one that has not noticed yet that the session ended.
pub async fn listen(app: App, turn: u32) {
    let is_current =
        || app.listening.get_value() == turn && app.session.get_untracked() == Session::Open;
    let mut wait = FIRST_WAIT_MS;
    while is_current() {
        if follow(app, is_current).await {
            wait = FIRST_WAIT_MS;
        }
        app.online.set(false);
        // The socket does not say why it closed.
        app.look_at_session().await;
        pause(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT_MS);
    }
}

/// Until the connection breaks. Whether there was one.
async fn follow(app: App, is_current: impl Fn() -> bool) -> bool {
    let Some(mut socket) = address().and_then(|address| WebSocket::open(&address).ok()) else {
        return false;
    };
    let mut was_open = false;
    let dozed = dozed();
    pin_mut!(dozed);
    loop {
        let message = match select(socket.next(), dozed.as_mut()).await {
            Either::Left((Some(Ok(message)), _)) => message,
            Either::Left(_) => return was_open,
            Either::Right(_) => return true,
        };
        if !is_current() {
            return false;
        }
        let Message::Text(text) = message else {
            continue;
        };
        if let Ok(event) = serde_json::from_str::<Event>(&text) {
            was_open = true;
            app.online.set(true);
            app.reported(event);
        }
    }
}

fn address() -> Option<String> {
    let origin = window().location().origin().ok()?;
    Some(format!("{}/api/events", origin.replacen("http", "ws", 1)))
}

/// Ends after the page was frozen for a while: a timer that comes far too late shows it.
async fn dozed() {
    let mut before = js_sys::Date::now();
    loop {
        TimeoutFuture::new(LOOK_MS).await;
        let now = js_sys::Date::now();
        // Hidden pages are slowed down to one look per minute, which is no reason to reconnect.
        if now - before > DOZED_MS && !document().hidden() {
            return;
        }
        before = now;
    }
}

/// Shorter when somebody looks at the page again.
async fn pause(wait: u32) {
    let was_hidden = document().hidden();
    let end = js_sys::Date::now() + f64::from(wait);
    while js_sys::Date::now() < end {
        TimeoutFuture::new(wait.min(250)).await;
        if was_hidden && !document().hidden() {
            return;
        }
    }
}
