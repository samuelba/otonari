//! The server as a browser sees it.

use std::net::SocketAddr;
use std::time::Duration;

use futures::StreamExt as _;
use otonari_engine::{Config, Engine, SonosSettings, Store};
use otonari_server::Server;
use reqwest::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, HeaderMap, ORIGIN,
    RETRY_AFTER, SET_COOKIE,
};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};

const PASSWORD: &str = "correct horse";
const PUBLIC: &str = "https://otonari.example.com";
const SCRIPT: &str = "/app-0123456789abcdef.js";

struct Site {
    address: SocketAddr,
    client: Client,
    engine: Engine,
    folder: tempfile::TempDir,
}

impl Site {
    async fn new(public: &str, trust_proxy: bool) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let web = folder.path().join("web");
        std::fs::create_dir(&web).unwrap();
        std::fs::write(web.join("index.html"), "<html>the app</html>").unwrap();
        std::fs::write(web.join("sw.js"), "worker").unwrap();
        std::fs::write(web.join(&SCRIPT[1..]), "script").unwrap();
        std::fs::write(folder.path().join("secret"), "secret").unwrap();
        let store = Store::open(folder.path()).unwrap();
        // With an address, nobody searches the network for speakers.
        let network = SonosSettings {
            speakers: vec!["127.0.0.1:9".parse().unwrap()],
            ..SonosSettings::default()
        };
        let engine = Engine::start(Config {
            network: Some(network),
            ..Config::new(store)
        })
        .unwrap();
        let server = Server::new(
            engine.clone(),
            PASSWORD,
            public.parse().unwrap(),
            trust_proxy,
            folder.path(),
            &web,
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, server.into_service()).await });
        Self {
            address,
            client: Client::new(),
            engine,
            folder,
        }
    }

    /// As sent by the web app.
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = format!("http://{}{path}", self.address);
        let request = self.client.request(method, url);
        let host = PUBLIC.trim_start_matches("https://");
        request.header(HOST, host).header(ORIGIN, PUBLIC)
    }

    async fn log_in(&self, password: &str) -> Response {
        let login = self.request(Method::POST, "/api/login");
        let login = login.json(&json!({ "password": password }));
        login.send().await.unwrap()
    }

    async fn session(&self) -> String {
        cookie(self.log_in(PASSWORD).await.headers())
    }

    async fn get(&self, session: &str, path: &str) -> Response {
        let request = self.request(Method::GET, path).header(COOKIE, session);
        request.send().await.unwrap()
    }

    async fn post(&self, session: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self.request(Method::POST, path).header(COOKIE, session);
        let answer = request.json(&body).send().await.unwrap();
        (answer.status(), answer.json().await.unwrap_or_default())
    }
}

fn cookie(headers: &HeaderMap) -> String {
    let cookie = headers[SET_COOKIE].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
}

async fn problem(answer: Response) -> String {
    let answer: Value = answer.json().await.unwrap();
    answer["error"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn nothing_private_is_told_without_the_password() {
    let site = Site::new(PUBLIC, false).await;
    for (method, path) in [
        (Method::GET, "/api/session"),
        (Method::GET, "/api/events"),
        (Method::GET, "/api/setup"),
        (Method::GET, "/api/queue?output=local"),
        (Method::GET, "/api/art?url=/getaa?x"),
        (Method::GET, "/api/unknown"),
        (Method::POST, "/api/command"),
        (Method::POST, "/api/ask"),
        (Method::POST, "/api/save"),
        (Method::POST, "/api/searches"),
        (Method::POST, "/api/change-playlist"),
        (Method::POST, "/api/edit-playlists"),
        (Method::POST, "/api/setup"),
        (Method::POST, "/api/agent-key"),
        (Method::POST, "/api/sonos-accounts"),
        (Method::POST, "/api/spotify-login"),
        (Method::POST, "/api/logout"),
    ] {
        for guess in ["", "__Host-otonari=", "__Host-otonari=00", "otonari=1"] {
            let request = site.request(method.clone(), path).header(COOKIE, guess);
            let answer = request.send().await.unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
    }
}

#[tokio::test]
async fn the_password_opens_a_session_until_logging_out() {
    let site = Site::new(PUBLIC, false).await;
    let wrong = site.log_in("wrong horse").await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(wrong.headers().get(SET_COOKIE).is_none());
    assert_eq!(problem(wrong).await, "That is not the password");

    let right = site.log_in(PASSWORD).await;
    assert_eq!(right.status(), StatusCode::OK);
    let full = right.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    for part in [
        "__Host-otonari=",
        "HttpOnly",
        "SameSite=Strict",
        "Secure",
        "Path=/;",
    ] {
        assert!(full.contains(part), "{full}");
    }
    let session = cookie(right.headers());
    let look = site.get(&session, "/api/session").await;
    assert_eq!(look.headers()[CACHE_CONTROL], "no-store");
    let look: Value = look.json().await.unwrap();
    assert_eq!(look["version"], env!("CARGO_PKG_VERSION"));

    let (status, _) = site.post(&session, "/api/logout", json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let after = site.get(&session, "/api/session").await;
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_new_login_ends_the_old_session() {
    let site = Site::new(PUBLIC, false).await;
    let old = site.session().await;
    let again = site
        .request(Method::POST, "/api/login")
        .header(COOKIE, &old);
    let again = again.json(&json!({ "password": PASSWORD }));
    let new = cookie(again.send().await.unwrap().headers());
    let look = site.get(&old, "/api/session").await;
    assert_eq!(look.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        site.get(&new, "/api/session").await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn guessing_is_stopped_for_the_one_who_guesses() {
    let site = Site::new(PUBLIC, true).await;
    let guess = async |chain: &str, password: &str| {
        let login = site.request(Method::POST, "/api/login");
        let login = login.header("x-forwarded-for", chain);
        let login = login.json(&json!({ "password": password }));
        login.send().await.unwrap()
    };
    for number in 0..5 {
        // Only what the proxy itself added counts.
        let chain = format!("198.51.100.{number}, 192.0.2.1");
        let answer = guess(&chain, "wrong horse").await;
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    }
    let blocked = guess("192.0.2.1", PASSWORD).await;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = blocked.headers()[RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((200..=300).contains(&wait), "{wait}");
    assert!(
        problem(blocked)
            .await
            .starts_with("Too many wrong passwords")
    );
    let other = guess("192.0.2.2", PASSWORD).await;
    assert_eq!(other.status(), StatusCode::OK);
}

#[tokio::test]
async fn an_address_is_only_believed_from_a_trusted_proxy() {
    let site = Site::new(PUBLIC, false).await;
    for number in 0..6 {
        let login = site.request(Method::POST, "/api/login");
        let login = login.header("x-forwarded-for", format!("192.0.2.{number}"));
        let login = login.json(&json!({ "password": "wrong horse" }));
        let status = login.send().await.unwrap().status();
        assert_eq!(status == StatusCode::TOO_MANY_REQUESTS, number == 5);
    }
}

#[tokio::test]
async fn other_websites_can_do_nothing() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let url = |path: &str| format!("http://{}{path}", site.address);
    let host = "otonari.example.com";
    let body = json!({"change": "add_person", "name": "Eve"});
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let mut request = site.client.post(url("/api/setup")).header(HOST, host);
        if let Some(origin) = origin {
            request = request.header(ORIGIN, origin);
        }
        let answer = request.header(COOKIE, &session).json(&body).send();
        assert_eq!(answer.await.unwrap().status(), StatusCode::FORBIDDEN);
    }
    assert!(site.engine.settings().people.is_empty());
    let rebound = site.client.get(url("/")).header(HOST, "evil.example");
    let rebound = rebound.send().await.unwrap();
    assert_eq!(rebound.status(), StatusCode::MISDIRECTED_REQUEST);
    assert_eq!(problem(rebound).await, format!("Open Otonari at {PUBLIC}"));
}

#[tokio::test]
async fn the_web_app_is_served_and_nothing_else() {
    let site = Site::new(PUBLIC, false).await;
    for path in ["/", "/settings", "/library/liked"] {
        let answer = site.get("", path).await;
        assert_eq!(answer.headers()[CACHE_CONTROL], "no-cache");
        assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
        let policy = answer.headers()[CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(policy.contains("frame-ancestors 'none'"));
        assert_eq!(answer.text().await.unwrap(), "<html>the app</html>");
    }
    let script = site.get("", SCRIPT).await;
    assert!(
        script.headers()[CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let worker = site.get("", "/sw.js").await;
    assert_eq!(worker.headers()[CACHE_CONTROL], "no-cache");
    for path in [
        "/old-0123456789abcde0.js",
        "/..%2fsecret",
        "/%2e%2e/sessions.json",
    ] {
        let answer = site.get("", path).await;
        let status = answer.status();
        let text = answer.text().await.unwrap();
        assert!(
            !text.contains("secret") && !text.contains("argon2"),
            "{path}"
        );
        assert!(
            status.is_client_error() || text == "<html>the app</html>",
            "{path}"
        );
    }
    assert!(site.folder.path().join("secret").exists());
}

#[tokio::test]
async fn an_open_app_learns_about_changes() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let connect = async |origin: &str, session: &str| {
        let url = format!("ws://{}/api/events", site.address);
        let mut request = url.into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("host", "otonari.example.com".parse().unwrap());
        headers.insert("origin", origin.parse().unwrap());
        headers.insert("cookie", session.parse().unwrap());
        tokio_tungstenite::connect_async(request).await
    };
    for (origin, session, status) in [
        ("https://evil.example", session.as_str(), 403),
        (PUBLIC, "", 401),
    ] {
        let Err(SocketError::Http(answer)) = connect(origin, session).await else {
            panic!("it got in");
        };
        assert_eq!(answer.status(), status);
    }
    let (mut socket, _) = connect(PUBLIC, &session).await.unwrap();
    let mut next = async || {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        let Message::Text(text) = message.unwrap().unwrap().unwrap() else {
            panic!("not text");
        };
        serde_json::from_str::<Value>(&text).unwrap()
    };
    assert_eq!(next().await["event"], "snapshot");
    let person = json!({"change": "add_person", "name": " Sam "});
    let (status, _) = site.post(&session, "/api/setup", person).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let event = next().await;
    assert_eq!(event["event"], "profiles_changed");
    assert_eq!(event["profiles"][0]["name"], "Sam");
    let search = json!({"profile": "sam", "text": "rain", "kept": true});
    let (status, _) = site.post(&session, "/api/searches", search).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let event = next().await;
    assert_eq!(event["event"], "searches_changed");
    assert_eq!(event["searches"], json!({"sam": ["rain"]}));

    let (mut other, _) = connect(PUBLIC, &session).await.unwrap();
    let snapshot = other.next().await.unwrap().unwrap().into_text().unwrap();
    let snapshot: Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(snapshot["searches"], json!({"sam": ["rain"]}));
    let search = json!({"profile": "sam", "text": "rain", "kept": false});
    site.post(&session, "/api/searches", search).await;
    assert_eq!(next().await["searches"], json!({"sam": []}));
}

#[tokio::test]
async fn everything_can_be_set_up() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let change = async |change: Value| site.post(&session, "/api/setup", change).await;
    let (status, answer) = change(json!({"change": "add_person", "name": "  "})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"], "A name has 1 to 40 letters");
    let (status, _) = change(json!({"change": "client_id", "client_id": "nonsense"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let client = "0123456789abcdef0123456789abcdef";
    for good in [
        json!({"change": "add_person", "name": "Kids"}),
        json!({"change": "client_id", "client_id": format!(" {client}\n")}),
        json!({"change": "volume_cap", "profile": "kids", "cap": 25}),
        json!({"change": "room_owner", "room": "sonos:RINCON_1", "owner": "kids"}),
        json!({"change": "log_out", "profile": "kids"}),
    ] {
        assert_eq!(
            change(good.clone()).await.0,
            StatusCode::NO_CONTENT,
            "{good}"
        );
    }
    let setup: Value = site.get(&session, "/api/setup").await.json().await.unwrap();
    assert_eq!(setup["client_id"], client);
    assert_eq!(setup["redirect"], format!("{PUBLIC}/auth/spotify/callback"));
    let settings = site.engine.settings();
    assert_eq!(settings.people[0].volume_cap.unwrap().percent(), 25);
    assert_eq!(settings.rooms.len(), 1);

    let begin = json!({"profile": "kids"});
    let (_, page) = site.post(&session, "/api/spotify-login", begin).await;
    let url = page["url"].as_str().unwrap();
    assert!(url.starts_with("https://accounts.spotify.com/authorize?"));
    assert!(url.contains("otonari.example.com"));

    let link = json!({"change": "link_sonos", "profile": "kids", "serial": 3});
    let (status, answer) = change(link).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"], "No Sonos speaker was found");
    let accounts = site.post(&session, "/api/sonos-accounts", json!({})).await;
    assert_eq!(accounts.0, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _) = change(json!({"change": "remove_person", "profile": "kids"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = change(json!({"change": "remove_person", "profile": "kids"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn problems_are_told_as_sentences() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let pause = json!({"output": "sonos:RINCON_1", "action": {"type": "pause"}});
    let (status, answer) = site.post(&session, "/api/command", pause).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        answer["error"],
        "There is no output sonos:RINCON_1 right now"
    );
    let queue = site.get(&session, "/api/queue?output=sonos:RINCON_1").await;
    assert_eq!(queue.status(), StatusCode::NOT_FOUND);
    let art = site.get(&session, "/api/art?url=http://192.0.2.1/x").await;
    assert_eq!(art.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let ask = json!({"profile": "sam", "query": {"ask": "recent_tracks"}});
    assert_eq!(
        site.post(&session, "/api/ask", ask).await.0,
        StatusCode::NOT_FOUND
    );
    let track = "spotify:track:0000000000000000000001";
    let save = json!({"profile": "sam", "media": [track], "saved": true});
    assert_eq!(
        site.post(&session, "/api/save", save).await.0,
        StatusCode::NOT_FOUND
    );
    let search = json!({"profile": "sam", "text": "rain", "kept": true});
    assert_eq!(
        site.post(&session, "/api/searches", search).await.0,
        StatusCode::NOT_FOUND
    );
    let playlist = "spotify:playlist:0000000000000000000001";
    let step = json!({"type": "move", "position": 1, "before": 0});
    let change = json!({"playlist": playlist, "step": step, "version": "v1"});
    let change = json!({"profile": "sam", "change": change});
    assert_eq!(
        site.post(&session, "/api/change-playlist", change).await.0,
        StatusCode::NOT_FOUND
    );
    for (name, songs, expected) in [
        ("Rain", 1, StatusCode::NOT_FOUND),
        (" ", 1, StatusCode::UNPROCESSABLE_ENTITY),
        ("Rain", 501, StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let edit = json!({"type": "create", "name": name, "media": vec![track; songs]});
        let edit = json!({"profile": "sam", "edit": edit});
        let answer = site.post(&session, "/api/edit-playlists", edit).await;
        assert_eq!(answer.0, expected);
    }
}

#[tokio::test]
async fn a_made_up_answer_from_spotify_is_refused() {
    let site = Site::new(PUBLIC, false).await;
    for query in ["", "?code=1&state=guess", "?error=%3Cscript%3E&state=x"] {
        let answer = site
            .get("", &format!("/auth/spotify/callback{query}"))
            .await;
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        assert!(!answer.text().await.unwrap().contains("<script>"));
    }
    let style = site.get("", "/auth/page.css").await;
    assert_eq!(style.headers()[CONTENT_TYPE], "text/css");
}

#[tokio::test]
async fn without_https_spotify_cannot_come_back() {
    let site = Site::new("http://nas.lan:4700", false).await;
    let url = |path: &str| format!("http://{}{path}", site.address);
    let post = |path: &str, body: Value| {
        let request = site.client.post(url(path)).header(HOST, "nas.lan:4700");
        request.header(ORIGIN, "http://nas.lan:4700").json(&body)
    };
    let login = post("/api/login", json!({ "password": PASSWORD }));
    let login = login.send().await.unwrap();
    let full = login.headers()[SET_COOKIE].to_str().unwrap();
    assert!(full.starts_with("otonari=") && !full.contains("Secure"));
    let begin = post("/api/spotify-login", json!({"profile": "sam"}));
    let begin = begin.header(COOKIE, cookie(login.headers())).send();
    assert!(problem(begin.await.unwrap()).await.contains("HTTPS"));
}

#[tokio::test]
async fn health_needs_no_name() {
    let site = Site::new(PUBLIC, false).await;
    let url = format!("http://{}/api/health", site.address);
    let answer = site.client.get(url).send().await.unwrap();
    assert_eq!(answer.text().await.unwrap(), "ok");
}

/// As an agent asks: without a cookie, and not from a page.
async fn ask_as_agent(
    site: &Site,
    key: &str,
    change: fn(RequestBuilder) -> RequestBuilder,
) -> Response {
    let url = format!("http://{}/mcp", site.address);
    let request = site.client.post(url);
    let request = request
        .header(HOST, PUBLIC.trim_start_matches("https://"))
        .header("accept", "application/json, text/event-stream")
        .header("authorization", format!("Bearer {key}"))
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "list_people", "arguments": {}},
        }));
    change(request).send().await.unwrap()
}

#[tokio::test]
async fn an_agent_gets_in_with_its_key_until_that_is_taken_back() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let is_off = ask_as_agent(&site, "", |request| request).await;
    assert_eq!(is_off.status(), StatusCode::NOT_FOUND);
    let setup: Value = site.get(&session, "/api/setup").await.json().await.unwrap();
    assert_eq!(setup["agent_address"], "https://otonari.example.com/mcp");
    assert_eq!(setup["has_agent"], false);

    let (status, answer) = site.post(&session, "/api/agent-key", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let key = answer["key"].as_str().unwrap().to_owned();
    let setup: Value = site.get(&session, "/api/setup").await.json().await.unwrap();
    assert_eq!(setup["has_agent"], true);
    assert!(!setup.to_string().contains(&key));

    site.engine.add_person("Sam").unwrap();
    let answer = ask_as_agent(&site, &key, |request| request).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let answer: Value = answer.json().await.unwrap();
    let people = &answer["result"]["structuredContent"]["people"];
    assert_eq!(people[0]["name"], "Sam", "{answer}");

    let (_, answer) = site.post(&session, "/api/agent-key", json!({})).await;
    let new = answer["key"].as_str().unwrap();
    let old = ask_as_agent(&site, &key, |request| request).await;
    assert_eq!(old.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(old.headers()["www-authenticate"], "Bearer");
    let answer = ask_as_agent(&site, new, |request| request).await;
    assert_eq!(answer.status(), StatusCode::OK);

    let stop = json!({"change": "stop_agent"});
    let (status, _) = site.post(&session, "/api/setup", stop).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let stopped = ask_as_agent(&site, new, |request| request).await;
    assert_eq!(stopped.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_key_and_the_password_open_different_doors() {
    let site = Site::new(PUBLIC, false).await;
    let session = site.session().await;
    let (_, answer) = site.post(&session, "/api/agent-key", json!({})).await;
    let key = answer["key"].as_str().unwrap();

    let with_cookie = site.request(Method::POST, "/mcp").header(COOKIE, &session);
    let with_cookie = with_cookie.json(&json!({})).send().await.unwrap();
    assert_eq!(with_cookie.status(), StatusCode::UNAUTHORIZED);
    let settings = site.request(Method::GET, "/api/setup").bearer_auth(key);
    let settings = settings.header(COOKIE, format!("__Host-otonari={key}"));
    assert_eq!(
        settings.send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let elsewhere = |request: RequestBuilder| request.header(ORIGIN, "https://evil.example");
    let elsewhere = ask_as_agent(&site, key, elsewhere).await;
    assert_eq!(elsewhere.status(), StatusCode::FORBIDDEN);
    let long = |request: RequestBuilder| request.body(vec![b' '; 300 * 1024]);
    let long = ask_as_agent(&site, key, long).await;
    assert_eq!(long.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let discovery = site
        .get("", "/.well-known/oauth-protected-resource/mcp")
        .await;
    assert_eq!(discovery.status(), StatusCode::NOT_FOUND);
}
