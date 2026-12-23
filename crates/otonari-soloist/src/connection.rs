//! One WebSocket to a Soloist that runs.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{self, Message as Frame};
use tokio_tungstenite::{WebSocketStream, client_async};

use crate::wire::{Command, Message};

const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct Connection(WebSocketStream<TcpStream>);

impl Connection {
    pub async fn open(address: SocketAddr) -> Result<Self, tungstenite::Error> {
        let opened = timeout(PATIENCE, async {
            let stream = TcpStream::connect(address).await?;
            client_async(format!("ws://{address}/"), stream).await
        });
        let late = |_| tungstenite::Error::Io(io::ErrorKind::TimedOut.into());
        let (socket, _) = opened.await.map_err(late)??;
        Ok(Self(socket))
    }

    /// `None` once the connection is over.
    pub async fn next(&mut self) -> Option<Message> {
        loop {
            match self.0.next().await? {
                Ok(Frame::Text(text)) => match serde_json::from_str(&text) {
                    Ok(message) => return Some(message),
                    Err(error) => {
                        let error = &error as &dyn std::error::Error;
                        tracing::debug!(error, "Soloist said something unexpected");
                    }
                },
                Ok(Frame::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    pub async fn send(&mut self, command: &Command) -> Result<(), tungstenite::Error> {
        self.0.send(Frame::text(command.json())).await
    }
}
