//! Logging in to Spotify happens in the browser, which then comes back to this computer.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::response::Html;
use axum::routing::get;
use otonari_core::ProfileId;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use url::Url;

use crate::link::Link;

/// Spotify only sends the browser to addresses entered for the app.
pub const REDIRECT: &str = "http://127.0.0.1:43821/auth/spotify/callback";
const PORT: u16 = 43821;
const PATIENCE: Duration = Duration::from_secs(10 * 60);

type Answer = Result<ProfileId, String>;

/// Opens `page` and waits until the browser is back. Forgetting the future ends the wait.
pub async fn log_in(link: Link, page: Url) -> Answer {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| format!("Cannot wait for the browser on port {PORT}: {error}"))?;
    open(page.as_str())?;
    receive(link, listener, state(page.query())).await
}

/// What tells the answer to this login from any other request.
fn state(query: Option<&str>) -> Option<String> {
    let mut pairs = url::form_urlencoded::parse(query?.as_bytes());
    let (_, state) = pairs.find(|(key, _)| key == "state")?;
    Some(state.into_owned())
}

struct Waiting {
    link: Link,
    state: Option<String>,
    sender: mpsc::Sender<Answer>,
}

async fn receive(link: Link, listener: TcpListener, state: Option<String>) -> Answer {
    let (sender, mut answers) = mpsc::channel(1);
    let app = Router::new()
        .route("/auth/spotify/callback", get(back))
        .with_state(Arc::new(Waiting {
            link,
            state,
            sender,
        }));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, app).with_graceful_shutdown(async {
        let _ = stopped.await;
    });
    let answer = async {
        let answer = tokio::time::timeout(PATIENCE, answers.recv()).await;
        // Lets the browser have its page.
        let _ = stop.send(());
        answer
            .ok()
            .flatten()
            .unwrap_or_else(|| Err("Nobody logged in".into()))
    };
    let (_, answer) = tokio::join!(
        async {
            tokio::time::timeout(PATIENCE + Duration::from_secs(5), server.into_future()).await
        },
        answer
    );
    answer
}

async fn back(State(waiting): State<Arc<Waiting>>, RawQuery(query): RawQuery) -> Html<String> {
    // An old tab, or a page that guesses the address.
    if state(query.as_deref()) != waiting.state {
        return Html(page(true));
    }
    let link = waiting.link.clone();
    let answer = link.finish_login(query.unwrap_or_default()).await;
    let page = page(answer.is_err());
    let _ = waiting.sender.try_send(answer);
    Html(page)
}

fn page(failed: bool) -> String {
    let (title, text) = if failed {
        (
            "That did not work",
            "Go back to Otonari to see why, and try again.",
        )
    } else {
        (
            "You are logged in",
            "You can close this page and go back to Otonari.",
        )
    };
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><title>Otonari</title>\
         <meta name=viewport content='width=device-width'><style>{}\
         body{{background:var(--background);color:var(--text);font:16px system-ui;display:grid;\
         place-content:center;min-height:90vh;text-align:center}}p{{color:var(--muted)}}</style>\
         <h1>{title}</h1><p>{text}</p></html>",
        otonari_design::css()
    )
}

/// Opens `page` with whatever the desktop uses for it.
pub fn open(page: &str) -> Result<(), String> {
    let mut opener = std::process::Command::new("xdg-open")
        .arg(page)
        .spawn()
        .map_err(|error| format!("Cannot open the browser: {error}"))?;
    std::thread::spawn(move || opener.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[tokio::test]
    async fn the_browser_always_gets_a_page() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let visit = async |query: &str| {
            let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
            let request = format!(
                "GET /auth/spotify/callback?{query} HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n"
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut page = String::new();
            stream.read_to_string(&mut page).await.unwrap();
            page
        };
        let page = Url::parse("https://example.com/?state=ours").unwrap();
        let answer = receive(Link::nowhere(), listener, state(page.query()));
        let mut answer = std::pin::pin!(answer);
        for stranger in ["error=x", "code=a&state=theirs"] {
            tokio::select! {
                _ = &mut answer => panic!("a stranger ended the login"),
                page = visit(stranger) => assert!(page.contains("That did not work"), "{page}"),
            }
        }
        let (answer, page) = tokio::join!(answer, visit("error=x&state=ours"));
        assert_eq!(answer.unwrap_err(), "Otonari is not running");
        assert!(page.contains("That did not work"), "{page}");
    }

    #[test]
    fn the_redirect_is_this_computer() {
        assert!(REDIRECT.contains(&format!("127.0.0.1:{PORT}/")));
        assert!(page(false).contains("You are logged in"));
    }
}
