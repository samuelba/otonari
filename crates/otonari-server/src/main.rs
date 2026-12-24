use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::{Context as _, ensure};
use clap::Parser as _;
use otonari_engine::{Config, Engine, Store};
use otonari_server::Server;
use otonari_server::config::{Options, password};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

const DEFAULT_LOG: &str = "warn,otonari_server=info";
/// How long open requests and the goodbye to the speakers may take.
const PATIENCE: Duration = Duration::from_secs(5);

fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    if options.health {
        return is_healthy(options.listen);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG)),
        )
        .init();
    let password = password(|name| std::env::var(name).ok())?;
    tokio::runtime::Runtime::new()?.block_on(run(options, &password))
}

async fn run(options: Options, password: &str) -> anyhow::Result<()> {
    let store = Store::open(&options.data)
        .with_context(|| format!("cannot use the folder {}", options.data.display()))?;
    let _only_one = store.lock()?.context("Otonari already uses this folder")?;
    let public = options.public_url.clone();
    if !public.can_log_in() {
        tracing::warn!("nobody can log in to Spotify: that needs an address with HTTPS");
    }
    let engine = Engine::start(Config {
        network: options.network(),
        cache: Some(options.data.join("cache")),
        ..Config::new(store)
    })?;
    let server = Server::new(
        engine.clone(),
        password,
        public.clone(),
        options.trust_proxy,
        &options.data,
        &options.web,
    )?;
    let listener = TcpListener::bind(options.listen)
        .await
        .with_context(|| format!("cannot listen on {}", options.listen))?;
    tracing::info!("open {} in a browser", public.origin());
    let mut terminate = signal(SignalKind::terminate())?;
    let stop = async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    };
    let (stopping, stopped) = tokio::sync::oneshot::channel();
    let serve = axum::serve(listener, server.into_service()).with_graceful_shutdown(async move {
        stop.await;
        let _ = stopping.send(());
    });
    let overdue = async {
        let _ = stopped.await;
        tokio::time::sleep(PATIENCE).await;
    };
    tokio::select! {
        done = serve.into_future() => done?,
        () = overdue => {}
    }
    let _ = tokio::time::timeout(PATIENCE, engine.close()).await;
    Ok(())
}

/// For Docker, whose image has nothing else to ask with.
fn is_healthy(mut address: SocketAddr) -> anyhow::Result<()> {
    if address.ip().is_unspecified() {
        address.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let mut stream = TcpStream::connect_timeout(&address, PATIENCE)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(b"GET /api/health HTTP/1.0\r\n\r\n")?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    ensure!(answer.starts_with("HTTP/1.0 200"), "Otonari is not well");
    Ok(())
}
