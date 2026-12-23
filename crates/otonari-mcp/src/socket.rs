//! Talks to agents on the same computer through a file that only its owner can open.

use std::io;
use std::path::Path;
use std::time::Duration;

use otonari_engine::Engine;
use rmcp::ServiceExt as _;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, copy};
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::Dj;

/// More than anybody has agents.
const MOST: usize = 16;
/// How long an agent may take to introduce itself. Others may be waiting for its place.
const HELLO: Duration = Duration::from_secs(10);

/// Answers every agent that comes, until dropped. That also ends the conversations.
pub async fn serve_socket(engine: Engine, listener: UnixListener) {
    let dj = Dj::new(engine);
    let mut agents = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = agents.join_next() => {}
            came = listener.accept(), if agents.len() < MOST => match came {
                Ok((stream, _)) => {
                    agents.spawn(talk(dj.clone(), stream));
                }
                Err(error) => {
                    tracing::warn!(error = &error as &dyn std::error::Error, "an agent could not come in");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            },
        }
    }
}

async fn talk(dj: Dj, stream: UnixStream) {
    match timeout(HELLO, dj.serve(stream)).await {
        Ok(Ok(agent)) => {
            let _ = agent.waiting().await;
        }
        Err(_) => tracing::debug!("an agent said nothing"),
        Ok(Err(error)) => {
            tracing::debug!(
                error = &error as &dyn std::error::Error,
                "an agent left at once"
            );
        }
    }
}

/// Connects an agent that speaks through `input` and `output` with the Otonari that listens at
/// `path`. Returns when either of them is done.
pub async fn relay(
    path: &Path,
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    let (mut from, mut to) = UnixStream::connect(path).await?.into_split();
    let asks = async {
        copy(&mut input, &mut to).await?;
        // Otonari answers what it was asked, and then hangs up.
        to.shutdown().await?;
        std::future::pending::<io::Result<()>>().await
    };
    let answers = async {
        copy(&mut from, &mut output).await?;
        output.flush().await
    };
    tokio::select! {
        done = asks => done,
        done = answers => done,
    }
}
