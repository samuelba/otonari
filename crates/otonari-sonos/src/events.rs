//! Receives the events speakers send over HTTP.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use reqwest::Method;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::soap::Service;
use crate::{Network, Speaker};

/// How long a speaker keeps sending without a renewal.
const LEASE: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(5);
/// Real events are around 10 kB. Large households send more.
const MAX_BODY: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub service: Service,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SubscribeError {
    #[error("the speaker does not answer: {0}")]
    Unreachable(#[from] reqwest::Error),
    #[error("cannot tell which address the speaker should call: {0}")]
    Address(#[from] io::Error),
    #[error("the speaker refused the subscription ({0})")]
    Refused(StatusCode),
    #[error("this machine has another address now")]
    Moved,
    #[error("no random numbers: {0}")]
    Random(getrandom::Error),
}

type Routes = Arc<Mutex<HashMap<String, (Service, mpsc::Sender<Notification>)>>>;

/// The HTTP server speakers call. Stops when dropped.
#[derive(Debug)]
pub struct Listener {
    subscriber: Subscriber,
    server: JoinHandle<()>,
}

/// Asks speakers to call the [`Listener`].
#[derive(Debug, Clone)]
pub struct Subscriber {
    network: Network,
    port: u16,
    public: Option<SocketAddr>,
    routes: Routes,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// A speaker's promise to send events. [`Subscriber::cancel`] ends it early.
#[derive(Debug)]
pub struct Subscription {
    url: String,
    id: String,
    secret: String,
    /// Where the speaker sends the events.
    callback: SocketAddr,
}

impl Listener {
    /// Listens on `port`, or on any free one for 0. Speakers call `public` when it is set, for
    /// example the host's address when this runs in a container.
    pub async fn start(
        network: Network,
        port: u16,
        public: Option<SocketAddr>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
        let port = listener.local_addr()?.port();
        let routes = Routes::default();
        let app = Router::new()
            .route("/events/{secret}", axum::routing::any(receive))
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .with_state(routes.clone());
        let server = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                tracing::error!(
                    error = &error as &dyn std::error::Error,
                    "the Sonos event listener stopped"
                );
            }
        });
        Ok(Self {
            subscriber: Subscriber {
                network,
                port,
                public,
                routes,
            },
            server,
        })
    }

    pub const fn subscriber(&self) -> &Subscriber {
        &self.subscriber
    }
}

impl Subscriber {
    /// The events go to `inbox`. While it is full, only this speaker waits.
    pub async fn subscribe(
        &self,
        speaker: &Speaker,
        service: Service,
        inbox: mpsc::Sender<Notification>,
    ) -> Result<Subscription, SubscribeError> {
        let address = self.callback(speaker).await?;
        // Whoever knows it can send events, so it cannot be guessed. The route exists before the
        // speaker knows about it, because the first event can arrive before its answer does.
        let secret = secret().map_err(SubscribeError::Random)?;
        self.routes().insert(secret.clone(), (service, inbox));
        let url = format!("http://{}{}", speaker.address(), service.event_path());
        let callback = format!("<http://{address}/events/{secret}>");
        let id = self
            .request(
                "SUBSCRIBE",
                &url,
                &[("CALLBACK", &callback), ("NT", "upnp:event")],
            )
            .await;
        match id {
            Ok(id) => Ok(Subscription {
                url,
                id,
                secret,
                callback: address,
            }),
            Err(error) => {
                self.routes().remove(&secret);
                Err(error)
            }
        }
    }

    /// Fails when this machine has moved to another address: the speaker would accept the renewal
    /// and keep calling the old one.
    pub async fn renew(
        &self,
        speaker: &Speaker,
        subscription: &Subscription,
    ) -> Result<(), SubscribeError> {
        if self.callback(speaker).await? != subscription.callback {
            return Err(SubscribeError::Moved);
        }
        self.request("SUBSCRIBE", &subscription.url, &[("SID", &subscription.id)])
            .await
            .map(drop)
    }

    /// Ends `subscription`. A speaker that is gone cannot be told, which is fine: it forgets.
    pub async fn cancel(&self, subscription: Subscription) {
        self.routes().remove(&subscription.secret);
        let id = [("SID", subscription.id.as_str())];
        if let Err(error) = self.request("UNSUBSCRIBE", &subscription.url, &id).await {
            tracing::debug!(
                error = &error as &dyn std::error::Error,
                "could not end a Sonos subscription"
            );
        }
    }

    async fn callback(&self, speaker: &Speaker) -> io::Result<SocketAddr> {
        match self.public {
            Some(public) => Ok(public),
            None => Ok(SocketAddr::new(
                address_towards(speaker.address()).await?,
                self.port,
            )),
        }
    }

    /// Returns the subscription's ID, which is empty for an `UNSUBSCRIBE`.
    async fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<String, SubscribeError> {
        let method = Method::from_bytes(method.as_bytes()).unwrap_or_default();
        let request = self
            .network
            .request(method, url)
            .timeout(TIMEOUT)
            .header("TIMEOUT", format!("Second-{}", LEASE.as_secs()));
        let answer = headers
            .iter()
            .fold(request, |request, (name, value)| {
                request.header(*name, *value)
            })
            .send()
            .await?;
        if !answer.status().is_success() {
            return Err(SubscribeError::Refused(answer.status()));
        }
        let id = answer.headers().get("SID").and_then(|id| id.to_str().ok());
        Ok(id.unwrap_or_default().to_owned())
    }

    fn routes(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, (Service, mpsc::Sender<Notification>)>> {
        self.routes.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn receive(
    State(routes): State<Routes>,
    Path(secret): Path<String>,
    body: String,
) -> StatusCode {
    let route = routes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&secret)
        .cloned();
    let Some((service, inbox)) = route else {
        // UPnP's way to say that the subscription is not known, so the speaker ends it.
        return StatusCode::PRECONDITION_FAILED;
    };
    match inbox.send(Notification { service, body }).await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::PRECONDITION_FAILED,
    }
}

/// This machine's address in the speaker's network.
async fn address_towards(speaker: SocketAddr) -> io::Result<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.connect(speaker).await?;
    Ok(socket.local_addr()?.ip())
}

fn secret() -> Result<String, getrandom::Error> {
    Ok(format!(
        "{:016x}{:016x}",
        getrandom::u64()?,
        getrandom::u64()?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_address_needs_a_new_subscription() {
        let app = Router::new().fallback(|| async { [("SID", "uuid:1")] });
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(server, app).await.unwrap() });
        let network = Network::new().unwrap();
        let speaker = Speaker::new(network.clone(), address);
        let listener = Listener::start(network, 0, None).await.unwrap();
        let subscriber = listener.subscriber();
        let (inbox, _events) = mpsc::channel(1);
        let service = Service::AvTransport;
        let subscription = subscriber.subscribe(&speaker, service, inbox).await;
        let mut subscription = subscription.unwrap();
        subscriber.renew(&speaker, &subscription).await.unwrap();
        subscription.callback = "192.0.2.1:80".parse().unwrap();
        let error = subscriber.renew(&speaker, &subscription).await;
        assert!(matches!(error, Err(SubscribeError::Moved)));
    }
}
