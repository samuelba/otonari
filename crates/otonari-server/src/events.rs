//! Tells an open web app everything that happens.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, State};
use axum::response::Response;
use otonari_core::Event;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, interval_at, timeout};

use crate::Server;
use crate::guard::Token;

const PING: Duration = Duration::from_secs(30);
/// A phone that went out of reach does not say goodbye.
const SILENCE: Duration = Duration::from_secs(75);
const SENDING: Duration = Duration::from_secs(10);
/// Nobody has anything to say here.
const LONGEST: usize = 1024;

pub async fn events(
    State(server): State<Arc<Server>>,
    Extension(token): Extension<Token>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade
        .max_message_size(LONGEST)
        .on_upgrade(async move |mut socket| {
            // Fails when the browser is gone.
            let _ = follow(&server, &token.0, &mut socket).await;
        })
}

async fn follow(server: &Server, token: &str, socket: &mut WebSocket) -> Option<()> {
    let mut pings = interval_at(Instant::now() + PING, PING);
    let mut heard = Instant::now();
    let (now, mut events) = server.engine.subscribe();
    send(socket, &now).await?;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => send(socket, &event).await?,
                Err(RecvError::Lagged(_)) => {
                    let (now, newer) = server.engine.subscribe();
                    events = newer;
                    send(socket, &now).await?;
                }
                Err(RecvError::Closed) => return None,
            },
            message = socket.recv() => {
                message?.ok()?;
                heard = Instant::now();
            }
            _ = pings.tick() => {
                if heard.elapsed() > SILENCE || !server.sessions.is_valid(token) {
                    return None;
                }
                deliver(socket, Message::Ping(Vec::new().into())).await?;
            }
        }
    }
}

async fn send(socket: &mut WebSocket, event: &Event) -> Option<()> {
    let text = serde_json::to_string(event).ok()?;
    deliver(socket, Message::Text(text.into())).await
}

async fn deliver(socket: &mut WebSocket, message: Message) -> Option<()> {
    timeout(SENDING, socket.send(message)).await.ok()?.ok()
}
