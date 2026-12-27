//! Runs the client against a fake Spotify that checks tokens and records every request.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Form, Query, Request, State};
use axum::http::{HeaderMap, Response, StatusCode};
use axum::routing::{get, post};
use otonari_core::{
    DeviceId, Edit, MediaList, MediaUri, Mood, Period, PlaylistChange, Repeat, SearchResults,
    Status, Step, Volume,
};
use otonari_spotify::{Endpoints, Login, Moody, Quota, Spotify, SpotifyError, Start, Tokens};
use serde_json::{Value, json};

const CLIENT: &str = "0123456789abcdef0123456789abcdef";
const REDIRECT: &str = "http://127.0.0.1:43821/auth/spotify/callback";
const FRESH: u64 = 99_999_999_999;

#[derive(Debug, Default)]
struct Fake {
    /// The only access token that works. Every refresh makes a new one.
    access: String,
    refreshes: usize,
    /// Answers to `/api/token` instead of tokens.
    token_error: Option<(u16, &'static str)>,
    token_form: HashMap<String, String>,
    answers: BTreeMap<&'static str, Value>,
    /// Sent before anything else, once each: status, `Retry-After` and body.
    failures: Vec<(u16, u64, Value)>,
    /// How many more changes work.
    refuse_after: Option<usize>,
    /// `METHOD path?query body`
    log: Vec<String>,
}

type Shared = Arc<Mutex<Fake>>;

fn json_answer(status: u16, body: &Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn token(
    State(fake): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Response<Body> {
    // Gives requests that need a new token at the same time a chance to ask twice.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut fake = fake.lock().unwrap();
    fake.token_form = form;
    if let Some((status, error)) = fake.token_error {
        return json_answer(status, &json!({"error": error}));
    }
    fake.refreshes += 1;
    fake.access = format!("access-{}", fake.refreshes);
    let refresh = format!("refresh-{}", fake.refreshes);
    json_answer(
        200,
        &json!({"access_token": fake.access, "token_type": "Bearer", "expires_in": 3600,
            "refresh_token": refresh}),
    )
}

/// Knows the names of everything but `Deep Sleep`.
async fn shared(
    State(fake): State<Shared>,
    Query(asked): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response<Body> {
    assert!(!headers.contains_key("authorization"));
    let link = asked["url"].clone();
    fake.lock().unwrap().log.push(format!("shared {link}"));
    if link.ends_with("37i9dQZF1DWYcDQ1hSjOpY") {
        return json_answer(404, &json!({}));
    }
    json_answer(
        200,
        &json!({"title": "By Spotify", "thumbnail_url": "large"}),
    )
}

async fn api(State(fake): State<Shared>, request: Request) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, 10_000).await.unwrap();
    let mut fake = fake.lock().unwrap();
    let uri = parts.uri.to_string();
    let line = format!(
        "{} {uri} {}",
        parts.method,
        String::from_utf8(body.to_vec()).unwrap()
    );
    fake.log.push(line.trim_end().to_owned());
    if parts.method != "GET" {
        assert!(parts.headers.contains_key("content-length"));
    }
    if !fake.failures.is_empty() {
        let (status, wait, body) = fake.failures.remove(0);
        let mut answer = json_answer(status, &body);
        answer.headers_mut().insert("Retry-After", wait.into());
        return answer;
    }
    if parts.method != "GET"
        && let Some(left) = &mut fake.refuse_after
    {
        if *left == 0 {
            return json_answer(403, &json!({"error": {"message": "no"}}));
        }
        *left -= 1;
    }
    if parts.headers["authorization"] != format!("Bearer {}", fake.access) {
        return json_answer(
            401,
            &json!({"error": {"status": 401, "message": "expired"}}),
        );
    }
    let path = parts.uri.path().trim_start_matches("/v1");
    let whole = uri.trim_start_matches("/v1");
    match fake.answers.get(whole).or_else(|| fake.answers.get(path)) {
        Some(answer) => json_answer(200, answer),
        None if parts.method == "GET" && path != "/me/player" => json_answer(
            404,
            &json!({"error": {"status": 404, "message": "Not found"}}),
        ),
        None => Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .unwrap(),
    }
}

async fn serve() -> (Endpoints, Shared) {
    let fake = Shared::new(Mutex::new(Fake {
        access: "access-0".into(),
        ..Fake::default()
    }));
    let app = Router::new()
        .route("/api/token", post(token))
        .route("/open/oembed", get(shared))
        .fallback(api)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let endpoints = Endpoints {
        accounts: format!("http://{address}"),
        api: format!("http://{address}/v1"),
        open: format!("http://{address}/open"),
    };
    (endpoints, fake)
}

fn tokens(access: &str, access_until: u64) -> Tokens {
    let stored = json!({"access": access, "refresh": "refresh-0", "access_until": access_until,
        "authorized_at": 1_000});
    serde_json::from_value(stored).unwrap()
}

async fn start_with(tokens: Tokens) -> (Spotify, Shared) {
    let (endpoints, fake) = serve().await;
    let client = CLIENT.parse().unwrap();
    let spotify = Spotify::new(
        reqwest::Client::new(),
        endpoints,
        client,
        tokens,
        Quota::default(),
    );
    (spotify, fake)
}

async fn start(answers: &[(&'static str, Value)]) -> (Spotify, Shared) {
    let (spotify, fake) = start_with(tokens("access-0", FRESH)).await;
    fake.lock().unwrap().answers = answers.iter().cloned().collect();
    (spotify, fake)
}

fn log(fake: &Shared) -> Vec<String> {
    fake.lock().unwrap().log.clone()
}

/// A valid ID made of one letter.
fn id(letter: char) -> String {
    letter.to_string().repeat(22)
}

fn uri(kind: &str, letter: char) -> MediaUri {
    format!("spotify:{kind}:{}", id(letter)).parse().unwrap()
}

fn track(letter: char) -> Value {
    json!({
        "uri": uri("track", letter), "name": format!("Track {letter}"), "duration_ms": 180_000,
        "artists": [{"name": "One"}, {"name": "Two"}],
        "album": {"name": "Album", "images": [
            {"url": "large", "width": 640}, {"url": "medium", "width": 300},
            {"url": "small", "width": 64}]},
    })
}

fn local_file() -> Value {
    json!({"uri": "spotify:local:a:b:c:1", "name": "Mine", "duration_ms": 1, "artists": [],
        "album": {"name": "", "images": []}})
}

fn me() -> (&'static str, Value) {
    ("/me", json!({"id": "someone", "display_name": "Someone"}))
}

#[tokio::test]
async fn a_login_ends_with_tokens() {
    let (endpoints, fake) = serve().await;
    let login = Login::new(CLIENT.parse().unwrap(), REDIRECT);
    let url = login.url(&endpoints).unwrap();
    let query = format!("code=the%2Bcode&state={}", login.state());
    let http = reqwest::Client::new();
    let tokens = login.finish(&http, &endpoints, &query).await.unwrap();
    let form = fake.lock().unwrap().token_form.clone();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "the+code");
    assert_eq!(form["redirect_uri"], REDIRECT);
    assert!(form["code_verifier"].len() >= 43);
    assert!(!url.as_str().contains(&form["code_verifier"]));
    let stored = serde_json::to_value(&tokens).unwrap();
    assert_eq!(stored["access"], "access-1");
    assert_eq!(stored["refresh"], "refresh-1");
}

#[tokio::test]
async fn a_login_by_someone_else_is_refused() {
    let (endpoints, fake) = serve().await;
    let http = reqwest::Client::new();
    for query in ["code=x", "code=x&state=guess", ""] {
        let login = Login::new(CLIENT.parse().unwrap(), REDIRECT);
        let error = login.finish(&http, &endpoints, query).await.unwrap_err();
        assert!(matches!(error, SpotifyError::WrongLogin));
    }
    let login = Login::new(CLIENT.parse().unwrap(), REDIRECT);
    let query = format!("error=access_denied&state={}", login.state());
    let error = login.finish(&http, &endpoints, &query).await.unwrap_err();
    assert!(matches!(error, SpotifyError::LoginRefused(reason) if reason == "access_denied"));
    assert_eq!(fake.lock().unwrap().refreshes, 0, "Spotify was not asked");
}

#[tokio::test]
async fn requests_at_once_share_one_refresh() {
    let (spotify, fake) = start_with(tokens("access-0", 0)).await;
    fake.lock().unwrap().answers = [me()].into();
    let mut stored = spotify.tokens();
    stored.mark_unchanged();
    let (a, b, c) = tokio::join!(spotify.account(), spotify.account(), spotify.account());
    assert_eq!(a.unwrap().id, "someone");
    b.unwrap();
    c.unwrap();
    assert_eq!(fake.lock().unwrap().refreshes, 1);
    assert_eq!(
        fake.lock().unwrap().token_form["refresh_token"],
        "refresh-0"
    );
    assert!(
        stored.has_changed().unwrap(),
        "the new login must be stored"
    );
    let new = serde_json::to_value(&*stored.borrow()).unwrap();
    assert_eq!(new["refresh"], "refresh-1");
    assert_eq!(new["authorized_at"], 1_000, "refreshing does not extend it");
}

#[tokio::test]
async fn a_rejected_token_is_replaced_once() {
    let (spotify, fake) = start_with(tokens("revoked", FRESH)).await;
    fake.lock().unwrap().answers = [me()].into();
    spotify.account().await.unwrap();
    assert_eq!(fake.lock().unwrap().refreshes, 1);

    let refused = || (401, 0, json!({}));
    fake.lock().unwrap().failures = vec![refused(), refused(), refused()];
    let error = spotify.account().await.unwrap_err();
    assert!(
        matches!(error, SpotifyError::Refused { status: 401, .. }),
        "the login itself still works"
    );
    assert_eq!(fake.lock().unwrap().refreshes, 2);
}

#[tokio::test]
async fn a_request_that_is_given_up_does_not_lose_the_login() {
    let (spotify, fake) = start_with(tokens("access-0", 0)).await;
    let mut stored = spotify.tokens();
    let hurried = tokio::time::timeout(Duration::from_millis(10), spotify.account());
    assert!(hurried.await.is_err());
    tokio::time::timeout(Duration::from_secs(5), stored.changed())
        .await
        .expect("the new login was lost")
        .unwrap();
    let new = serde_json::to_value(&*stored.borrow()).unwrap();
    assert_eq!(new["refresh"], "refresh-1");
    assert_eq!(fake.lock().unwrap().refreshes, 1);
}

#[tokio::test]
async fn only_spotify_ends_a_login() {
    let (spotify, fake) = start_with(tokens("access-0", 0)).await;
    fake.lock().unwrap().token_error = Some((503, "down"));
    let error = spotify.account().await.unwrap_err();
    assert!(matches!(error, SpotifyError::Down(503)));
    fake.lock().unwrap().token_error = Some((400, "invalid_grant"));
    let error = spotify.account().await.unwrap_err();
    assert!(matches!(error, SpotifyError::LoginExpired));
}

#[tokio::test]
async fn short_waits_are_waited_out() {
    let (spotify, fake) = start(&[me()]).await;
    fake.lock().unwrap().failures = vec![(429, 0, json!({})), (429, 0, json!({}))];
    spotify.account().await.unwrap();
    assert_eq!(log(&fake).len(), 3);
}

#[tokio::test]
async fn a_short_outage_goes_unnoticed_when_only_looking() {
    let (spotify, fake) = start(&[me()]).await;
    fake.lock().unwrap().failures = vec![(503, 0, json!({})), (502, 0, json!({}))];
    spotify.account().await.unwrap();
    assert_eq!(log(&fake).len(), 3);
}

#[tokio::test]
async fn a_longer_outage_is_reported() {
    let (spotify, fake) = start(&[me()]).await;
    fake.lock().unwrap().failures = vec![(503, 0, json!({})); 4];
    let error = spotify.account().await.unwrap_err();
    assert_eq!(error.to_string(), "Spotify has a problem right now (503)");
    assert_eq!(log(&fake).len(), 3);
}

#[tokio::test]
async fn a_change_is_not_repeated_after_an_outage() {
    let (spotify, fake) = start(&[]).await;
    let device: DeviceId = "phone".parse().unwrap();
    fake.lock().unwrap().failures = vec![(503, 0, json!({}))];
    let error = spotify.next(&device).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Down(503)));
    assert_eq!(log(&fake).len(), 1, "it may have been done already");
}

#[tokio::test]
async fn a_used_up_allowance_is_left_alone() {
    let (spotify, fake) = start(&[me()]).await;
    let quota = json!({"error": {"status": 429, "message": "", "reason": "QUOTA_EXCEEDED"}});
    fake.lock().unwrap().failures = vec![(429, 60, quota)];
    for _ in 0..3 {
        let error = spotify.account().await.unwrap_err();
        assert!(matches!(error, SpotifyError::QuotaExceeded(wait) if wait.as_secs() >= 59));
    }
    assert_eq!(log(&fake).len(), 1);
}

#[tokio::test]
async fn a_used_up_allowance_stops_only_what_it_is_for() {
    let playlist = json!({"items": []});
    let (one, other) = (id('a'), id('b'));
    let (spotify, fake) = start(&[("/me", json!({"id": "me"})), ("/me/playlists", playlist)]).await;
    let quota = json!({"error": {"reason": "QUOTA_EXCEEDED"}});
    fake.lock().unwrap().failures = vec![(429, 60, quota.clone())];
    spotify.account().await.unwrap_err();
    spotify.playlists(0).await.unwrap();

    fake.lock().unwrap().failures = vec![(429, 60, quota)];
    let album = |id: &str| format!("spotify:album:{id}").parse::<MediaUri>().unwrap();
    spotify.tracks(&album(&one), 0).await.unwrap_err();
    let asked = log(&fake).len();
    let error = spotify.tracks(&album(&other), 0).await.unwrap_err();
    assert!(matches!(error, SpotifyError::QuotaExceeded(_)), "{error}");
    assert_eq!(log(&fake).len(), asked, "another album is no other request");
}

#[tokio::test]
async fn a_used_up_allowance_is_known_to_all_accounts_and_later() {
    let (endpoints, fake) = serve().await;
    let quota = Quota::default();
    let open = |quota: &Quota| {
        let http = reqwest::Client::new();
        let tokens = tokens("access-0", FRESH);
        let client = CLIENT.parse().unwrap();
        Spotify::new(http, endpoints.clone(), client, tokens, quota.clone())
    };
    let (sam, kids) = (open(&quota), open(&quota));
    let mut changes = quota.changes();
    let used_up = json!({"error": {"reason": "QUOTA_EXCEEDED"}});
    fake.lock().unwrap().failures = vec![(429, 2600, used_up)];
    sam.account().await.unwrap_err();
    kids.account().await.unwrap_err();

    assert!(changes.has_changed().unwrap());
    let stored = serde_json::to_string(&*changes.borrow_and_update()).unwrap();
    let restored = Quota::new(serde_json::from_str(&stored).unwrap());
    let error = open(&restored).account().await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Spotify is taking a break, back in 44 min"
    );
    assert_eq!(log(&fake).len(), 1);

    quota.forget();
    fake.lock().unwrap().answers = BTreeMap::from([("/me", json!({"id": "me"}))]);
    sam.account().await.unwrap();
}

#[tokio::test]
async fn a_long_pause_is_not_cut_short_and_a_short_one_is_shared() {
    let (spotify, fake) = start(&[me()]).await;
    let quota = json!({"error": {"reason": "QUOTA_EXCEEDED"}});
    fake.lock().unwrap().failures = vec![(429, 60, quota), (429, 1, json!({}))];
    let (one, two) = tokio::join!(spotify.account(), spotify.account());
    for error in [one.unwrap_err(), two.unwrap_err()] {
        assert!(matches!(error, SpotifyError::QuotaExceeded(_)));
    }
    assert_eq!(log(&fake).len(), 2);

    let (spotify, fake) = start(&[me()]).await;
    fake.lock().unwrap().failures = vec![(429, 1, json!({}))];
    let later = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let asked = log(&fake).len();
        let start = std::time::Instant::now();
        spotify.account().await.unwrap();
        (asked, start.elapsed())
    };
    let (first, (asked, waited)) = tokio::join!(spotify.account(), later);
    first.unwrap();
    assert_eq!(asked, 1);
    assert!(waited > Duration::from_millis(500), "{waited:?}");
}

#[tokio::test]
async fn search_skips_what_cannot_be_used() {
    let playlist = json!({"uri": uri("playlist", 'p'), "name": "Mix", "images": null,
        "owner": {"display_name": "Owner"}});
    let artist = json!({"uri": uri("artist", 'r'), "name": "Artist",
        "images": [{"url": "only", "width": null}]});
    let album = json!({"uri": uri("album", 'l'), "name": "Album", "artists": [{"name": "One"}]});
    let found = json!({
        "tracks": {"items": [track('a'), {"broken": true}]}, "albums": {"items": [album]},
        "artists": {"items": [artist]}, "playlists": {"items": [null, playlist]},
    });
    let (spotify, fake) = start(&[("/search", found)]).await;
    let results = spotify.search("good night & more", 10).await.unwrap();
    assert_eq!(results.tracks.len(), 1);
    assert_eq!(results.tracks[0].artist, "One, Two");
    assert_eq!(results.tracks[0].art_url.as_deref(), Some("medium"));
    assert_eq!(results.albums[0].subtitle, "One");
    assert_eq!(results.artists[0].art_url.as_deref(), Some("only"));
    assert_eq!(results.playlists[0].subtitle, "Owner");
    let asked = "GET /v1/search?q=good+night+%26+more&type=track%2Calbum%2Cartist%2Cplaylist\
          &limit=10&offset=10";
    assert!(log(&fake).iter().any(|line| line == asked));
    let before = log(&fake).len();
    assert_eq!(spotify.search("  ", 0).await.unwrap().tracks, []);
    assert_eq!(log(&fake).len(), before, "nothing to search for");
}

#[tokio::test]
async fn lists_continue_after_skipped_entries() {
    let rows = json!({"offset": 50, "next": "https://more", "items": [
        {"track": track('a')}, {"track": local_file()}, {"track": null}]});
    let last = json!({"offset": 100, "next": null, "items": [
        {"item": track('b'), "track": track('b')}, {"item": track('c'), "track": true}]});
    let path = "/playlists/pppppppppppppppppppppp/items";
    let (spotify, _) = start(&[("/me/tracks", rows), (path, last)]).await;
    let liked = spotify.liked_tracks(50).await.unwrap();
    assert_eq!(liked.items.len(), 1);
    assert_eq!(liked.next, Some(53));
    let tracks = spotify.tracks(&uri("playlist", 'p'), 100).await.unwrap();
    assert_eq!(tracks.items[0].uri, Some(uri("track", 'b')));
    assert_eq!(tracks.items.len(), 2);
    assert_eq!(tracks.next, None);
}

#[tokio::test]
async fn only_somebody_who_may_change_a_playlist_gets_its_version() {
    let playlist = uri("playlist", 'p');
    let rows = json!({"items": [{"item": track('a')}, {"item": local_file()}, {"item": null},
        {"item": track('b')}]});
    for (owner, collaborative, version) in [
        ("sam", false, Some("v1")),
        ("robin", false, None),
        ("robin", true, Some("v1")),
    ] {
        let rights = json!({"snapshot_id": "v1", "owner": {"id": owner},
            "collaborative": collaborative});
        let (spotify, fake) = start(&[
            ("/me", json!({"id": "sam"})),
            ("/playlists/pppppppppppppppppppppp", rights),
            ("/playlists/pppppppppppppppppppppp/items", rows.clone()),
        ])
        .await;
        for _ in 0..2 {
            let order = spotify.tracks(&playlist, 0).await.unwrap().order.unwrap();
            assert_eq!(order.places, [0, 3], "what cannot be played counts too");
            assert_eq!(order.version.as_deref(), version);
        }
        let later = spotify.tracks(&playlist, 100).await.unwrap();
        assert_eq!(later.order.unwrap().version, None);
        let log = log(&fake);
        let asked = |path: &str| log.iter().filter(|line| line.contains(path)).count();
        assert_eq!((asked("/v1/me"), asked("fields=")), (1, 2));
    }
}

#[tokio::test]
async fn a_playlist_shows_even_if_nobody_knows_who_may_change_it() {
    let path = "/playlists/pppppppppppppppppppppp/items";
    let (spotify, _) = start(&[(path, json!({"items": [{"item": track('a')}]}))]).await;
    let tracks = spotify.tracks(&uri("playlist", 'p'), 0).await.unwrap();
    assert_eq!(tracks.items.len(), 1);
    assert_eq!(tracks.order.unwrap().version, None);
}

#[tokio::test]
async fn a_track_moves_within_a_playlist_and_leaves_it() {
    let path = "/playlists/pppppppppppppppppppppp/items";
    let (spotify, fake) = start(&[(path, json!({"snapshot_id": "v2"}))]).await;
    let mut change = PlaylistChange {
        playlist: uri("playlist", 'p'),
        step: Step::Move {
            position: 4,
            before: 1,
        },
        version: "v1".into(),
    };
    assert_eq!(spotify.change_playlist(&change).await.unwrap(), "v2");
    let track = uri("track", 'a');
    change.step = Step::Remove {
        track: track.clone(),
    };
    assert_eq!(spotify.change_playlist(&change).await.unwrap(), "v2");
    assert_eq!(
        log(&fake),
        [
            format!(
                "PUT /v1{path} {{\"insert_before\":1,\"range_start\":4,\"snapshot_id\":\"v1\"}}"
            ),
            format!(
                "DELETE /v1{path} {{\"items\":[{{\"uri\":\"{track}\"}}],\"snapshot_id\":\"v1\"}}"
            ),
        ]
    );
    change.playlist = uri("album", 'l');
    let error = spotify.change_playlist(&change).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Unsupported(_)));
}

#[tokio::test]
async fn a_hidden_playlist_says_so() {
    let (spotify, _) = start(&[]).await;
    let error = spotify.tracks(&uri("playlist", 'p'), 0).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Hidden));
}

#[tokio::test]
async fn album_tracks_know_their_album() {
    let album = json!({"uri": uri("album", 'l'), "name": "The Album",
        "images": [{"url": "cover", "width": 300}], "artists": []});
    let mut bare = track('a');
    bare.as_object_mut().unwrap().remove("album");
    let (spotify, _) = start(&[
        ("/albums/llllllllllllllllllllll", album),
        (
            "/albums/llllllllllllllllllllll/tracks",
            json!({"items": [bare]}),
        ),
    ])
    .await;
    let tracks = spotify.tracks(&uri("album", 'l'), 0).await.unwrap();
    assert_eq!(tracks.items[0].album, "The Album");
    assert_eq!(tracks.items[0].art_url.as_deref(), Some("cover"));
    assert!(matches!(
        spotify.tracks(&uri("artist", 'r'), 0).await,
        Err(SpotifyError::Unsupported(_))
    ));
}

#[tokio::test]
async fn the_library_is_read() {
    let album = json!({"uri": uri("album", 'l'), "name": "Saved", "artists": []});
    let artist = json!({"uri": uri("artist", 'r'), "name": "Top"});
    let list = |item: Value| json!({"items": [item]});
    let (spotify, fake) = start(&[
        ("/me/albums", list(json!({"album": album}))),
        (
            "/me/playlists",
            list(json!({"uri": uri("playlist", 'p'), "name": "P"})),
        ),
        (
            "/me/player/recently-played",
            list(json!({"track": track('a')})),
        ),
        ("/me/top/tracks", list(track('b'))),
        ("/me/top/artists", list(artist)),
        ("/artists/rrrrrrrrrrrrrrrrrrrrrr/albums", list(album)),
    ])
    .await;
    assert_eq!(
        spotify.saved_albums(0).await.unwrap().items[0].title,
        "Saved"
    );
    assert_eq!(spotify.playlists(0).await.unwrap().items[0].title, "P");
    assert_eq!(spotify.recent_tracks().await.unwrap()[0].title, "Track a");
    let top = spotify.top_tracks(Period::Weeks).await.unwrap();
    assert_eq!(top[0].title, "Track b");
    let artists = spotify.top_artists(Period::Year).await.unwrap();
    assert_eq!(artists[0].title, "Top");
    let albums = spotify.artist_albums(&uri("artist", 'r'), 0).await.unwrap();
    assert_eq!(albums.items.len(), 1);
    let log = log(&fake);
    for period in ["short_term", "long_term"] {
        let asked = format!("time_range={period}");
        assert!(log.iter().any(|line| line.contains(&asked)));
    }
}

#[tokio::test]
async fn everybody_who_is_followed_is_listed_by_name() {
    let part = |letter: char, name: &str, after: Option<&str>| {
        let artist = json!({"uri": uri("artist", letter), "name": name});
        json!({"artists": {"items": [artist], "cursors": {"after": after}}})
    };
    let (spotify, fake) = start(&[
        ("/me/following", part('a', "mira", Some("one"))),
        (
            "/me/following?type=artist&limit=50&after=one",
            part('b', "Ada", None),
        ),
    ])
    .await;
    let artists = spotify.followed_artists().await.unwrap();
    let names: Vec<_> = artists.iter().map(|artist| &*artist.title).collect();
    assert_eq!(names, ["Ada", "mira"]);
    assert_eq!(log(&fake).len(), 2);
}

#[tokio::test]
async fn an_older_login_lacks_a_permission() {
    let (spotify, fake) = start(&[]).await;
    let refused = json!({"error": {"status": 403, "message": "Insufficient client scope"}});
    fake.lock().unwrap().failures = vec![(403, 0, refused)];
    let error = spotify.followed_artists().await.unwrap_err();
    assert!(matches!(error, SpotifyError::MissingPermission));
}

#[tokio::test]
async fn saving_goes_in_batches() {
    let answers = json!(vec![true; 40]);
    let (spotify, fake) = start(&[("/me/library/contains", answers)]).await;
    let media = vec![uri("track", 'a'); 80];
    assert_eq!(spotify.are_saved(&media).await.unwrap(), [true; 80]);
    spotify.set_saved(&media[..41], true).await.unwrap();
    spotify.set_saved(&media[..1], false).await.unwrap();
    let log = log(&fake);
    assert_eq!(log.len(), 5);
    assert_eq!(log[2].matches("track").count(), 40);
    let one = format!("/v1/me/library?uris=spotify%3Atrack%3A{}", id('a'));
    assert_eq!(log[3], format!("PUT {one}"));
    assert_eq!(log[4], format!("DELETE {one}"));
    let error = spotify.are_saved(&media[..3]).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Unexpected(_)));
}

#[tokio::test]
async fn new_playlists_are_private() {
    let playlist = uri("playlist", 'p');
    let (spotify, fake) = start(&[("/me/playlists", json!({"uri": playlist}))]).await;
    let create = Edit::Create {
        name: "Night".parse().unwrap(),
        media: MediaList::one(uri("track", 'a')),
    };
    assert_eq!(spotify.edit(&create).await.unwrap(), playlist);
    let log = log(&fake);
    assert_eq!(
        log[0],
        r#"POST /v1/me/playlists {"name":"Night","public":false}"#
    );
    assert!(log[1].starts_with("POST /v1/playlists/pppppppppppppppppppppp/items {\"uris\":["));
}

#[tokio::test]
async fn a_whole_album_goes_into_a_playlist() {
    let album = uri("album", 'l');
    let about = json!({"uri": album, "name": "The Album", "artists": []});
    let songs = json!({"items": [track('a'), track('b')]});
    let (spotify, fake) = start(&[
        ("/albums/llllllllllllllllllllll", about),
        ("/albums/llllllllllllllllllllll/tracks", songs),
    ])
    .await;
    let mut add = Edit::Add {
        playlist: uri("playlist", 'p'),
        media: vec![uri("track", 'c'), album.clone()].try_into().unwrap(),
    };
    assert_eq!(spotify.edit(&add).await.unwrap(), uri("playlist", 'p'));
    let uris = json!({"uris": [uri("track", 'c'), uri("track", 'a'), uri("track", 'b')]});
    let expected = format!("POST /v1/playlists/{}/items {uris}", id('p'));
    assert_eq!(log(&fake).last(), Some(&expected));

    if let Edit::Add { playlist, .. } = &mut add {
        *playlist = album;
    }
    assert!(spotify.edit(&add).await.is_err());
}

#[tokio::test]
async fn nothing_is_made_from_what_spotify_hides() {
    let (spotify, fake) = start(&[]).await;
    let copy = Edit::Create {
        name: "Copy".parse().unwrap(),
        media: MediaList::one(uri("playlist", 'p')),
    };
    let error = spotify.edit(&copy).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Hidden));
    assert!(log(&fake).iter().all(|line| line.starts_with("GET")));
}

#[tokio::test]
async fn half_a_playlist_is_not_called_nothing() {
    let playlist = uri("playlist", 'p');
    let (spotify, fake) = start(&[("/me/playlists", json!({"uri": playlist}))]).await;
    let create = Edit::Create {
        name: "Long".parse().unwrap(),
        media: vec![uri("track", 'a'); 101].try_into().unwrap(),
    };
    fake.lock().unwrap().refuse_after = Some(1);
    let error = spotify.edit(&create).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Incomplete(_)));

    let songs = json!({"items": vec![track('a'); 50], "next": "more"});
    let album = json!({"uri": uri("album", 'l'), "name": "Endless", "artists": []});
    let (spotify, fake) = start(&[
        ("/albums/llllllllllllllllllllll", album),
        ("/albums/llllllllllllllllllllll/tracks", songs),
    ])
    .await;
    let add = Edit::Add {
        playlist,
        media: vec![uri("album", 'l'); 100].try_into().unwrap(),
    };
    let error = spotify.edit(&add).await.unwrap_err();
    assert!(matches!(error, SpotifyError::TooMany(2000)));
    assert!(log(&fake).iter().all(|line| line.starts_with("GET")));
}

#[tokio::test]
async fn a_playlist_gets_another_name() {
    let (spotify, fake) = start(&[]).await;
    let rename = Edit::Rename {
        playlist: uri("playlist", 'p'),
        name: "Rain".parse().unwrap(),
    };
    spotify.edit(&rename).await.unwrap();
    let expected = format!("PUT /v1/playlists/{} {{\"name\":\"Rain\"}}", id('p'));
    assert_eq!(log(&fake), [expected]);
}

#[tokio::test]
async fn a_mood_starts_with_playlists_by_spotify() {
    let playlist = json!({"uri": uri("playlist", 'p'), "name": "Rain", "owner": {"id": "sam"}});
    let found = json!({"playlists": {"items": [null, playlist], "next": "more"}});
    let (spotify, fake) = start(&[("/search", found), ("/me", json!({"id": "sam"}))]).await;
    let Moody { page, is_whole } = spotify.mood(Mood::Sleep, 0).await.unwrap();
    assert!(is_whole, "one that is gone does not come back");
    let titles: Vec<_> = page.items.iter().map(|entry| &*entry.title).collect();
    assert_eq!(
        titles,
        ["By Spotify", "Rain"],
        "without the one that is gone"
    );
    assert_eq!(page.items[0].art_url.as_deref(), Some("large"));
    assert_eq!(page.items[0].is_own, Some(false));
    assert_eq!(page.items[1].is_own, Some(true));
    assert_eq!(page.next, Some(2));

    let before = log(&fake).len();
    let page = spotify.mood(Mood::Sleep, 2).await.unwrap().page;
    assert_eq!(page.items.len(), 1);
    let asked = "GET /v1/search?q=sleep&type=playlist&limit=10&offset=2";
    assert_eq!(log(&fake)[before..], [asked]);

    let last = json!({"playlists": {"items": [null], "offset": 990, "next": "more"}});
    fake.lock().unwrap().answers.insert("/search", last);
    let page = spotify.mood(Mood::Sleep, 990).await.unwrap().page;
    assert_eq!(page.next, None, "there is an end");
}

#[tokio::test]
async fn a_station_comes_from_the_playlists_of_others() {
    let playlist = |letter: char, owner: &str| {
        json!({"uri": uri("playlist", letter), "name": "Like it", "owner": {"id": "x",
            "display_name": owner}})
    };
    let found = [
        playlist('s', "Spotify"),
        playlist('p', "Robin"),
        playlist('q', "Kim"),
    ];
    let song = |letter: char, artist: &str| {
        let mut song = track(letter);
        song["artists"] = json!([{"name": artist}]);
        json!({"item": song})
    };
    let first = json!({"items": [song('b', "B"), song('a', "One"), song('c', "C")]});
    let answers = [
        ("/tracks/aaaaaaaaaaaaaaaaaaaaaa", track('a')),
        (
            "/artists/rrrrrrrrrrrrrrrrrrrrrr",
            json!({"name": "One, or Two"}),
        ),
        ("/search", json!({"playlists": {"items": found}})),
        ("/playlists/pppppppppppppppppppppp/items", first),
    ];
    let (spotify, fake) = start(&answers).await;
    let songs = spotify.station(&uri("track", 'a')).await.unwrap();
    let titles: Vec<_> = songs.iter().map(|song| &*song.title).collect();
    assert_eq!(titles, ["Track a", "Track b", "Track c"]);
    let lines = log(&fake);
    for text in ["songs+like+Track+a+One", "One+radio"] {
        let asked = format!("GET /v1/search?q={text}&type=playlist&limit=10&offset=0");
        assert!(lines.contains(&asked));
    }
    let read = lines.iter().filter(|line| line.contains("/items"));
    assert_eq!(read.count(), 2, "not the one by Spotify, and each once");

    let before = lines.len();
    assert_eq!(spotify.station(&uri("track", 'a')).await.unwrap(), songs);
    assert_eq!(log(&fake).len(), before, "it was made already");

    let songs = spotify.station(&uri("artist", 'r')).await.unwrap();
    assert_eq!(songs.len(), 3);
    let error = spotify.station(&uri("album", 'l')).await.unwrap_err();
    assert!(matches!(error, SpotifyError::Unsupported(_)));
}

#[tokio::test]
async fn a_link_finds_what_it_leads_to() {
    let named = |kind: &str, letter: char| json!({"uri": uri(kind, letter), "name": kind, "owner": {"id": "sam"}});
    let answers = [
        ("/me", json!({"id": "sam"})),
        ("/tracks/aaaaaaaaaaaaaaaaaaaaaa", track('a')),
        ("/albums/llllllllllllllllllllll", named("album", 'l')),
        ("/artists/rrrrrrrrrrrrrrrrrrrrrr", named("artist", 'r')),
        ("/playlists/pppppppppppppppppppppp", named("playlist", 'p')),
    ];
    let (spotify, fake) = start(&answers).await;
    let link = |kind: &str, letter: char| format!(" {}?si=1 ", uri(kind, letter).link());
    let song = spotify.search(&link("track", 'a'), 0).await.unwrap();
    assert_eq!(song.tracks[0].title, "Track a");
    let more = spotify.search(&link("track", 'a'), 10).await.unwrap();
    assert_eq!(more, SearchResults::default());
    let album = spotify.search(&link("album", 'l'), 0).await.unwrap();
    assert_eq!((album.albums.len(), album.tracks.len()), (1, 0));
    let artist = spotify.search(&link("artist", 'r'), 0).await.unwrap();
    assert_eq!(artist.artists[0].title, "artist");
    let own = spotify.search(&link("playlist", 'p'), 0).await.unwrap();
    assert_eq!(own.playlists[0].is_own, Some(true));
    let hidden = spotify.search(&link("playlist", 'h'), 0).await.unwrap();
    let hidden = &hidden.playlists[0];
    assert_eq!((&*hidden.title, &*hidden.subtitle), ("By Spotify", ""));
    let gone = "spotify:playlist:37i9dQZF1DWYcDQ1hSjOpY";
    let gone = spotify.search(gone, 0).await.unwrap();
    assert_eq!(gone, SearchResults::default());
    let show = spotify.search(&link("show", 's'), 0).await.unwrap_err();
    assert_eq!(show.to_string(), "not possible with shows");
    assert!(!log(&fake).iter().any(|line| line.contains("/search")));
}

#[tokio::test]
async fn a_station_needs_a_playlist_that_can_be_read() {
    let playlist = json!({"uri": uri("playlist", 'p'), "name": "Like it"});
    let episode = json!({"uri": uri("episode", 'e'), "name": "Talk", "show": {"name": "Show"}});
    let answers = [
        ("/tracks/aaaaaaaaaaaaaaaaaaaaaa", track('a')),
        ("/search", json!({"playlists": {"items": [playlist]}})),
    ];
    let (spotify, fake) = start(&answers).await;
    let station = async || spotify.station(&uri("track", 'a')).await;
    assert!(matches!(station().await, Err(SpotifyError::NoStation)));
    let set = |songs: Value| {
        let path = "/playlists/pppppppppppppppppppppp/items";
        fake.lock().unwrap().answers.insert(path, songs);
    };
    set(json!({"items": [{"item": episode}]}));
    assert!(matches!(station().await, Err(SpotifyError::NoStation)));
    set(json!({"items": [{"item": episode}, {"item": track('b')}]}));
    assert_eq!(station().await.unwrap().len(), 2, "an error is not kept");
}

#[tokio::test]
async fn library_and_search_tell_which_playlists_may_be_changed() {
    let playlist = |owner: &str, collaborative: bool| {
        json!({"uri": uri("playlist", 'p'), "name": "P", "owner": {"id": owner},
            "collaborative": collaborative})
    };
    let mine = json!({"items": [playlist("sam", false), playlist("robin", false),
        playlist("robin", true), {"uri": uri("playlist", 'q'), "name": "Q"}]});
    let yours = Some(true);
    let theirs = Some(false);
    for (me, expected, own) in [
        (
            Some("sam"),
            [true, false, true, false],
            [yours, theirs, theirs, None],
        ),
        (None, [false, false, true, false], [None; 4]),
    ] {
        let found = json!({"playlists": mine});
        let mut answers = vec![("/me/playlists", mine.clone()), ("/search", found)];
        answers.extend(me.map(|me| ("/me", json!({"id": me}))));
        let (spotify, _) = start(&answers).await;
        let library = spotify.playlists(0).await.unwrap().items;
        let found = spotify.search("p", 0).await.unwrap().playlists;
        for playlists in [library, found] {
            let can_change: Vec<_> = playlists.iter().map(|entry| entry.can_change).collect();
            assert_eq!(can_change, expected);
            assert!(playlists.iter().map(|entry| entry.is_own).eq(own));
        }
    }
}

#[tokio::test]
async fn devices_that_cannot_be_controlled_are_left_out() {
    let devices = json!({"devices": [
        {"id": "abc", "name": "Phone", "is_restricted": false, "volume_percent": 40},
        {"id": "def", "name": "Car", "is_restricted": true, "volume_percent": 40},
        {"id": null, "name": "Ghost", "is_restricted": false, "volume_percent": null}]});
    let (spotify, _) = start(&[("/me/player/devices", devices)]).await;
    let devices = spotify.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id.to_string(), "connect:abc");
    assert_eq!(devices[0].volume, Volume::new(40));
}

#[tokio::test]
async fn playback_is_understood() {
    let (spotify, fake) = start(&[]).await;
    assert_eq!(spotify.playing().await.unwrap(), None);
    let device = json!({"id": "abc", "name": "Phone", "volume_percent": 40});
    let playing = json!({"device": device, "is_playing": true, "progress_ms": 5_000,
        "shuffle_state": true, "repeat_state": "context", "item": track('a')});
    fake.lock().unwrap().answers = [("/me/player", playing)].into();
    let output = spotify.playing().await.unwrap().unwrap();
    assert_eq!(output.name, "Phone");
    assert_eq!(output.playback.status, Status::Playing);
    assert_eq!(output.playback.repeat, Repeat::All);
    assert!(output.playback.shuffle);
    assert_eq!(output.playback.position_ms, 5_000);
    assert_eq!(output.playback.item.unwrap().title, "Track a");

    let episode = json!({"uri": uri("episode", 'e'), "name": "Talk", "duration_ms": 1_000,
        "show": {"name": "The Show", "images": []}});
    let paused = json!({"device": device, "is_playing": false, "item": episode});
    fake.lock().unwrap().answers = [("/me/player", paused)].into();
    let output = spotify.playing().await.unwrap().unwrap();
    assert_eq!(output.playback.status, Status::Paused);
    assert_eq!(output.playback.item.unwrap().album, "The Show");
}

#[tokio::test]
async fn every_control_names_its_device() {
    let (spotify, fake) = start(&[]).await;
    let device: DeviceId = "abc".parse().unwrap();
    let (track, album) = (uri("track", 'a'), uri("album", 'l'));
    spotify
        .start(&device, Start::Collection(&album))
        .await
        .unwrap();
    spotify
        .start(&device, Start::Tracks(std::slice::from_ref(&track)))
        .await
        .unwrap();
    spotify.enqueue(&device, &track).await.unwrap();
    spotify.resume(&device).await.unwrap();
    spotify.pause(&device).await.unwrap();
    spotify.next(&device).await.unwrap();
    spotify.previous(&device).await.unwrap();
    spotify.seek(&device, 5_000).await.unwrap();
    spotify.set_volume(&device, Volume::new(20)).await.unwrap();
    spotify.set_shuffle(&device, true).await.unwrap();
    spotify.set_repeat(&device, Repeat::One).await.unwrap();
    spotify.transfer(&device, false).await.unwrap();
    let (a, l) = (id('a'), id('l'));
    assert_eq!(
        log(&fake),
        [
            format!(
                "PUT /v1/me/player/play?device_id=abc {{\"context_uri\":\"spotify:album:{l}\"}}"
            ),
            format!("PUT /v1/me/player/play?device_id=abc {{\"uris\":[\"spotify:track:{a}\"]}}"),
            format!("POST /v1/me/player/queue?device_id=abc&uri=spotify%3Atrack%3A{a}"),
            "PUT /v1/me/player/play?device_id=abc".into(),
            "PUT /v1/me/player/pause?device_id=abc".into(),
            "POST /v1/me/player/next?device_id=abc".into(),
            "POST /v1/me/player/previous?device_id=abc".into(),
            "PUT /v1/me/player/seek?device_id=abc&position_ms=5000".into(),
            "PUT /v1/me/player/volume?device_id=abc&volume_percent=20".into(),
            "PUT /v1/me/player/shuffle?device_id=abc&state=true".into(),
            "PUT /v1/me/player/repeat?device_id=abc&state=track".into(),
            "PUT /v1/me/player {\"device_ids\":[\"abc\"],\"play\":false}".into(),
        ]
    );
}

#[tokio::test]
async fn impossible_starts_are_refused_here() {
    let (spotify, fake) = start(&[]).await;
    let device: DeviceId = "abc".parse().unwrap();
    let (track, album) = (uri("track", 'a'), uri("album", 'l'));
    assert!(spotify.enqueue(&device, &album).await.is_err());
    for start in [
        Start::Collection(&track),
        Start::Tracks(std::slice::from_ref(&album)),
    ] {
        let error = spotify.start(&device, start).await.unwrap_err();
        assert!(matches!(error, SpotifyError::Unsupported(_)));
    }
    assert!(log(&fake).is_empty());
}
