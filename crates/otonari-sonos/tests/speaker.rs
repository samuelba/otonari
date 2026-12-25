//! Runs `Speaker` against a fake one that treats accounts the way real speakers do: the token
//! decides, and an unknown one silently means the default account.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use otonari_core::{MediaList, MediaUri, PlayMode, Repeat, Volume};
use otonari_sonos::soap::SoapError;
use otonari_sonos::transport::Mode;
use otonari_sonos::{Account, Cue, Music, Network, Rest, Speaker, SpeakerError};

const TOKEN: &str = "0a1b2c3d";
const SERIAL: u32 = 7;
const DEFAULT_SERIAL: u32 = 3;
const BATCH: usize = 16;

/// Changes the queue as the Sonos app would, once, right before the speaker does `action`.
#[derive(Debug)]
struct Meddler {
    action: &'static str,
    change: fn(&mut Vec<String>),
}

#[derive(Debug, Default)]
struct Fake {
    queue: Vec<String>,
    /// What is on every album.
    album: Vec<String>,
    version: usize,
    track: usize,
    meddler: Option<Meddler>,
    /// How many batches are accepted before the speaker refuses.
    patience: Option<usize>,
    batches: Vec<usize>,
    /// What the app adds right after the queue was cleared.
    after_clearing: Option<&'static str>,
    /// Part of an address that Spotify does not know.
    unknown: Option<&'static str>,
    /// How long the queue was when playback started.
    length_at_play: usize,
    /// Commands other than questions and queue changes, with their argument.
    log: Vec<String>,
}

type Shared = Arc<Mutex<Fake>>;

#[allow(clippy::too_many_lines)]
async fn answer(
    State(fake): State<Shared>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    let action = headers["SOAPACTION"].to_str().unwrap();
    let action = action.trim_matches('"').split_once('#').unwrap().1;
    let document = roxmltree::Document::parse(&body).unwrap();
    let argument = |name: &str| {
        document
            .descendants()
            .find(|node| node.tag_name().name() == name)
            .and_then(|node| node.text())
            .unwrap_or_default()
            .to_owned()
    };
    let position = |name: &str| argument(name).parse::<usize>().unwrap();
    let mut fake = fake.lock().unwrap();
    let mut answer = String::new();
    let moment = match action {
        "Browse" if !fake.batches.is_empty() => "Browse after adding",
        "AddMultipleURIsToQueue" if !fake.batches.is_empty() => "Add after adding",
        _ => action,
    };
    if let Some(meddler) = fake.meddler.take_if(|meddler| meddler.action == moment) {
        (meddler.change)(&mut fake.queue);
        fake.version += 1;
    }
    if action.ends_with("Queue") && action != "RemoveAllTracksFromQueue" {
        if position("UpdateID") != fake.version {
            return fault(1028);
        }
        if action.starts_with("Add") && fake.patience == Some(fake.batches.len()) {
            return fault(804);
        }
        let is_unknown = |part: &str| argument("EnqueuedURIs").contains(part);
        if fake.unknown.is_some_and(is_unknown) {
            return fault(800);
        }
        fake.version += 1;
    }
    match action {
        "Browse" => {
            let rows: String = fake
                .queue
                .iter()
                .skip(position("StartingIndex"))
                .take(position("RequestedCount"))
                .map(|uri| format!("<item><res>{}</res></item>", uri.replace('&', "&amp;")))
                .collect::<Vec<_>>()
                .concat();
            let didl = format!("<DIDL-Lite>{rows}</DIDL-Lite>")
                .replace('&', "&amp;")
                .replace('<', "&lt;");
            let total = fake.queue.len();
            let _ = write!(
                answer,
                "<Result>{didl}</Result><TotalMatches>{total}</TotalMatches>\
                 <UpdateID>{}</UpdateID>",
                fake.version
            );
        }
        "GetPositionInfo" => {
            let _ = write!(answer, "<Track>{}</Track>", fake.track);
        }
        "AddMultipleURIsToQueue" => {
            let (uris, metadata) = (argument("EnqueuedURIs"), argument("EnqueuedURIsMetaData"));
            let uris: Vec<_> = uris.split(' ').collect();
            assert_eq!(uris.len(), position("NumberOfURIs"));
            assert_eq!(uris.len(), metadata.matches("<DIDL-Lite ").count());
            assert!(uris.len() <= BATCH);
            let known = metadata.contains(&format!("-{TOKEN}-"));
            let serial = if known { SERIAL } else { DEFAULT_SERIAL };
            let first = position("DesiredFirstTrackNumberEnqueued");
            let mut added = Vec::new();
            for uri in &uris {
                match uri.split_once("&sn=").unwrap() {
                    (album, _) if album.starts_with("x-rincon-cpcontainer") => {
                        added.extend(fake.album.clone());
                    }
                    (track, _) => added.push(track.to_owned()),
                }
            }
            let count = added.len();
            let added = added.iter().map(|uri| format!("{uri}&sn={serial}"));
            fake.queue.splice(first - 1..first - 1, added);
            fake.batches.push(uris.len());
            let _ = write!(
                answer,
                "<FirstTrackNumberEnqueued>{first}</FirstTrackNumberEnqueued>\
                 <NumTracksAdded>{}</NumTracksAdded><NewQueueLength>{}</NewQueueLength>\
                 <NewUpdateID>{}</NewUpdateID>",
                count,
                fake.queue.len(),
                fake.version
            );
        }
        "RemoveTrackRangeFromQueue" => {
            let first = position("StartingIndex") - 1;
            fake.queue.drain(first..first + position("NumberOfTracks"));
            let _ = write!(answer, "<NewUpdateID>{}</NewUpdateID>", fake.version);
        }
        "ReorderTracksInQueue" => {
            assert_eq!(position("NumberOfTracks"), 1);
            let (from, before) = (position("StartingIndex"), position("InsertBefore"));
            let moved = fake.queue[from - 1].clone();
            fake.queue.insert(before - 1, moved);
            fake.queue
                .remove(if before < from { from } else { from - 1 });
        }
        "RemoveAllTracksFromQueue" => {
            fake.queue.clear();
            let late = fake.after_clearing.take().map(ToOwned::to_owned);
            fake.queue.extend(late);
            fake.version += 1;
        }
        "Pause" => return fault(701),
        "Next" if fake.track > 0 && fake.track == fake.queue.len() => return fault(711),
        _ => {
            let value = [
                "CurrentURI",
                "Target",
                "DesiredVolume",
                "DesiredMute",
                "NewPlayMode",
                "CrossfadeMode",
                "NewSleepTimerDuration",
            ]
            .iter()
            .map(|name| argument(name))
            .find(|value| !value.is_empty())
            .unwrap_or_default();
            if action == "Play" {
                fake.length_at_play = fake.queue.len();
            }
            fake.log
                .push(format!("{action} {value}").trim_end().to_owned());
        }
    }
    let body = format!(
        "<s:Envelope xmlns:s=\"urn:s\"><s:Body><u:{action}Response xmlns:u=\"urn:u\">{answer}\
         </u:{action}Response></s:Body></s:Envelope>"
    );
    (StatusCode::OK, body)
}

fn fault(code: u16) -> (StatusCode, String) {
    let body = format!(
        "<s:Envelope xmlns:s=\"urn:s\"><s:Body><s:Fault><detail><UPnPError>\
         <errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
    );
    (StatusCode::INTERNAL_SERVER_ERROR, body)
}

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

fn speaker(address: SocketAddr) -> Speaker {
    Speaker::new(Network::new().unwrap(), address)
}

async fn start(queued: usize, track: usize) -> (Speaker, Shared) {
    let fake = Shared::new(Mutex::new(Fake {
        queue: (0..queued).map(|n| format!("old-{n}?sn=1")).collect(),
        track,
        album: vec!["from-an-album?a=1".into()],
        ..Fake::default()
    }));
    let app = Router::new().fallback(answer).with_state(fake.clone());
    (speaker(serve(app).await), fake)
}

fn account(token: &str) -> Account {
    Account {
        token: token.to_owned().try_into().unwrap(),
        serial: SERIAL,
    }
}

/// Tracks whose IDs are all `a`, all `b` and so on.
fn media(count: usize) -> MediaList {
    let tracks: Vec<_> = ('a'..='z')
        .cycle()
        .take(count)
        .map(|letter| format!("spotify:track:{}", letter.to_string().repeat(22)))
        .map(|uri| uri.parse().unwrap())
        .collect();
    tracks.try_into().unwrap()
}

/// The queue as letters: `o` for an old track, otherwise the first letter of the track's ID.
fn letters(fake: &Shared) -> String {
    fake.lock()
        .unwrap()
        .queue
        .iter()
        .map(|uri| {
            uri.split_once("track%3a")
                .map_or('o', |(_, id)| id.chars().next().unwrap())
        })
        .collect()
}

#[tokio::test]
async fn playing_now_replaces_the_queue() {
    let (speaker, fake) = start(2, 1).await;
    let id = "RINCON_A".parse().unwrap();
    speaker
        .play(&id, Music::List(&media(3)), &account(TOKEN), &mut ())
        .await
        .unwrap();
    assert_eq!(letters(&fake), "abc");
    assert_eq!(
        fake.lock().unwrap().log,
        [
            "SetAVTransportURI x-rincon-queue:RINCON_A#0",
            "Seek 1",
            "Play"
        ]
    );
}

async fn play_now(speaker: &Speaker, list: &MediaList) -> Result<Rest, SpeakerError> {
    let id = "RINCON_A".parse().unwrap();
    let rest = speaker
        .play(&id, Music::List(list), &account(TOKEN), &mut ())
        .await;
    rest.map(|rest| rest.expect("something is left"))
}

fn alphabet(count: usize) -> String {
    ('a'..='z').cycle().take(count).collect()
}

#[tokio::test]
async fn a_long_list_plays_before_it_is_complete() {
    let (speaker, fake) = start(2, 1).await;
    let mut rest = play_now(&speaker, &media(40)).await.unwrap();
    assert_eq!(letters(&fake), alphabet(5));
    assert_eq!(fake.lock().unwrap().batches, [1, 2, 2]);
    assert_eq!(fake.lock().unwrap().length_at_play, 5);
    while !rest.is_empty() {
        speaker.extend(&mut rest, &()).await.unwrap();
    }
    assert_eq!(letters(&fake), alphabet(40));
    speaker.extend(&mut rest, &()).await.unwrap();
    assert_eq!(letters(&fake), alphabet(40), "nothing is left");
}

#[tokio::test]
async fn a_list_grows_where_it_ends_when_others_change_the_queue() {
    let (speaker, fake) = start(0, 1).await;
    let mut rest = play_now(&speaker, &media(7)).await.unwrap();
    let account = account(TOKEN);
    let other = |letter: &str| {
        let uri = format!("spotify:track:{}", letter.repeat(22));
        MediaList::try_from(vec![uri.parse().unwrap()]).unwrap()
    };
    let (next, last) = (other("X"), other("Y"));
    speaker
        .enqueue(&next, &account, PlayMode::Next)
        .await
        .unwrap();
    speaker
        .enqueue(&last, &account, PlayMode::Last)
        .await
        .unwrap();
    speaker.extend(&mut rest, &()).await.unwrap();
    assert_eq!(letters(&fake), "aXbcdefY");
    speaker.clear_queue().await.unwrap();
    let error = speaker.extend(&mut rest, &()).await.unwrap_err();
    assert!(matches!(error, SpeakerError::QueueChanged));
    assert_eq!(
        letters(&fake),
        "",
        "whoever cleared the queue wants it empty"
    );
}

#[tokio::test]
async fn albums_follow_each_other_whatever_is_put_between() {
    let (speaker, fake) = start(0, 1).await;
    fake.lock().unwrap().album = on_album(&media(7));
    let album = |letter: &str| {
        format!("spotify:album:{}", letter.repeat(22))
            .parse()
            .unwrap()
    };
    let albums = MediaList::try_from(vec![album("A"), album("B"), album("C")]).unwrap();
    let mut rest = play_now(&speaker, &albums).await.unwrap();
    assert_eq!((letters(&fake), rest.len()), ("abcdefg".into(), 2));
    speaker.extend(&mut rest, &()).await.unwrap();
    let song: MediaUri = format!("spotify:track:{}", "X".repeat(22)).parse().unwrap();
    let many = MediaList::try_from(vec![song; 120]).unwrap();
    speaker
        .enqueue(&many, &account(TOKEN), PlayMode::Next)
        .await
        .unwrap();
    speaker.extend(&mut rest, &()).await.unwrap();
    let expected = format!("a{}bcdefgabcdefgabcdefg", "X".repeat(120));
    assert_eq!(letters(&fake), expected);
}

#[tokio::test]
async fn a_list_goes_on_after_a_track_sonos_refuses() {
    let (speaker, fake) = start(2, 1).await;
    fake.lock().unwrap().patience = Some(2);
    let mut rest = play_now(&speaker, &media(6)).await.unwrap();
    assert_eq!(letters(&fake), "abc", "it plays with what there is");
    speaker.extend(&mut rest, &()).await.unwrap();
    fake.lock().unwrap().patience = None;
    speaker.extend(&mut rest, &()).await.unwrap();
    assert_eq!((letters(&fake), rest.len()), ("abce".into(), 1));
}

fn on_album(tracks: &MediaList) -> Vec<String> {
    let tracks = tracks.as_slice().iter();
    let row = |uri: &MediaUri| {
        let uri = uri.to_string().replace(':', "%3a");
        format!("x-sonos-spotify:{uri}?sid=9")
    };
    tracks.map(row).collect()
}

fn within<'a>(whole: &'a MediaUri, position: u32, track: &'a MediaUri) -> Music<'a> {
    Music::Within {
        whole,
        position,
        track,
    }
}

#[tokio::test]
async fn an_album_plays_from_any_of_its_tracks() {
    let id = "RINCON_A".parse().unwrap();
    let album = format!("spotify:album:{}", "z".repeat(22)).parse().unwrap();
    let tracks = media(5);
    // Sonos may leave tracks out, so the position is only a hint.
    for (position, track, target) in [(0, 0, "Seek 1"), (3, 3, "Seek 4"), (4, 1, "Seek 2")] {
        let (speaker, fake) = start(2, 1).await;
        fake.lock().unwrap().album = on_album(&tracks);
        let music = within(&album, position, &tracks.as_slice()[track]);
        let rest = speaker.play(&id, music, &account(TOKEN), &mut ()).await;
        assert!(rest.unwrap().is_none());
        assert_eq!(letters(&fake), "abcde");
        assert_eq!(fake.lock().unwrap().log[1], target);
        assert_eq!(fake.lock().unwrap().batches, [1]);
    }
}

#[tokio::test]
async fn an_album_without_the_track_leaves_the_queue_alone() {
    let (speaker, fake) = start(2, 1).await;
    fake.lock().unwrap().album = on_album(&media(5));
    let id = "RINCON_A".parse().unwrap();
    let album = format!("spotify:album:{}", "z".repeat(22)).parse().unwrap();
    let missing = media(6).as_slice()[5].clone();
    let error = speaker
        .play(&id, within(&album, 2, &missing), &account(TOKEN), &mut ())
        .await
        .unwrap_err();
    assert!(matches!(error, SpeakerError::NotInList));
    assert_eq!(letters(&fake), "oo");
    assert!(fake.lock().unwrap().log.is_empty(), "nothing plays");
}

/// Wanted until it was asked for this often.
struct Until(AtomicUsize);

impl Cue for Until {
    fn is_wanted(&self) -> bool {
        let left = self.0.load(Ordering::Relaxed);
        self.0.store(left.saturating_sub(1), Ordering::Relaxed);
        left > 0
    }

    fn started(&mut self) {}
}

#[tokio::test]
async fn music_nobody_wants_any_more_is_queued_but_does_not_play() {
    for (patience, plays) in [(0, 0), (1, 1)] {
        let (speaker, fake) = start(2, 1).await;
        let id = "RINCON_A".parse().unwrap();
        let mut cue = Until(AtomicUsize::new(patience));
        speaker
            .play(&id, Music::List(&media(3)), &account(TOKEN), &mut cue)
            .await
            .expect("there may be nothing to pause any more");
        assert_eq!(letters(&fake), "abc");
        let log = fake.lock().unwrap().log.clone();
        assert_eq!(log.iter().filter(|line| *line == "Play").count(), plays);
    }
}

fn remove_first(queue: &mut Vec<String>) {
    queue.remove(0);
}

fn insert_first(queue: &mut Vec<String>) {
    queue.insert(0, format!("app?sn={SERIAL}"));
}

#[tokio::test]
async fn the_sonos_app_may_change_the_queue_meanwhile() {
    let id = "RINCON_A".parse().unwrap();
    for action in ["AddMultipleURIsToQueue", "RemoveTrackRangeFromQueue"] {
        for change in [remove_first, insert_first] {
            let (speaker, fake) = start(2, 1).await;
            fake.lock().unwrap().meddler = Some(Meddler { action, change });
            speaker
                .play(&id, Music::List(&media(3)), &account(TOKEN), &mut ())
                .await
                .unwrap();
            assert_eq!(letters(&fake), "abc", "{action}");
        }
    }
}

/// Between adding a track and looking at its account, the track may move.
#[tokio::test]
async fn a_track_that_moved_is_still_checked() {
    let id = "RINCON_A".parse().unwrap();
    let track = media(1).as_slice()[0].clone();
    for (change, left) in [
        (remove_first as fn(&mut Vec<String>), "o"),
        (insert_first, "ooo"),
    ] {
        let start = async || {
            let (speaker, fake) = start(2, 1).await;
            let action = "Browse after adding";
            fake.lock().unwrap().meddler = Some(Meddler { action, change });
            (speaker, fake)
        };
        let (speaker, fake) = start().await;
        let error = speaker
            .play(&id, Music::List(&media(1)), &account("deadbeef"), &mut ())
            .await
            .unwrap_err();
        assert!(matches!(error, SpeakerError::WrongAccount { .. }));
        assert_eq!(letters(&fake), left);
        assert!(fake.lock().unwrap().log.is_empty(), "nothing plays");

        let (speaker, fake) = start().await;
        let serial = speaker.serial_of(&account(TOKEN).token, &track).await;
        assert_eq!(serial.unwrap(), Some(SERIAL));
        assert_eq!(letters(&fake), left);

        let (speaker, fake) = start().await;
        speaker
            .enqueue(&media(1), &account(TOKEN), PlayMode::Last)
            .await
            .unwrap();
        assert_eq!(letters(&fake), format!("{left}a"));
    }
}

/// What came out of an album cannot be told from other tracks, so it is not guessed.
#[tokio::test]
async fn an_album_that_moved_does_not_play() {
    let (speaker, fake) = start(2, 1).await;
    fake.lock().unwrap().meddler = Some(Meddler {
        action: "Browse after adding",
        change: insert_first,
    });
    let album = format!("spotify:album:{}", "a".repeat(22)).parse().unwrap();
    let error = speaker
        .play(
            &"RINCON_A".parse().unwrap(),
            Music::List(&vec![album].try_into().unwrap()),
            &account(TOKEN),
            &mut (),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, SpeakerError::QueueChanged));
    let fake = fake.lock().unwrap();
    assert_eq!(fake.queue.len(), 4, "nothing of the others is removed");
    assert!(fake.log.is_empty(), "nothing plays");
}

#[tokio::test]
async fn only_the_checked_track_starts() {
    let (speaker, fake) = start(2, 1).await;
    // The app changes the queue before the old tracks go, and adds one after they are gone.
    fake.lock().unwrap().after_clearing = Some("app?sn=99");
    fake.lock().unwrap().meddler = Some(Meddler {
        action: "RemoveTrackRangeFromQueue",
        change: remove_first,
    });
    speaker
        .play(
            &"RINCON_A".parse().unwrap(),
            Music::List(&media(1)),
            &account(TOKEN),
            &mut (),
        )
        .await
        .unwrap();
    assert_eq!(letters(&fake), "oa");
    assert_eq!(fake.lock().unwrap().log[1], "Seek 2");
}

#[tokio::test]
async fn a_failed_list_does_not_take_other_tracks_with_it() {
    for mode in [PlayMode::Next, PlayMode::Last] {
        let (speaker, fake) = start(3, 1).await;
        fake.lock().unwrap().patience = Some(2);
        fake.lock().unwrap().meddler = Some(Meddler {
            action: "Add after adding",
            change: remove_first,
        });
        let play = speaker.enqueue(&media(40), &account(TOKEN), mode).await;
        assert!(matches!(
            play,
            Err(SpeakerError::Soap(SoapError::Refused(804)))
        ));
        let queue = fake.lock().unwrap().queue.clone();
        let old = queue.iter().filter(|uri| uri.starts_with("old-"));
        assert_eq!(old.count(), 2, "the app removed one of three");
    }
}

#[tokio::test]
async fn a_list_that_fails_halfway_is_taken_back() {
    for mode in [PlayMode::Next, PlayMode::Last] {
        let (speaker, fake) = start(2, 1).await;
        fake.lock().unwrap().patience = Some(2);
        let error = speaker
            .enqueue(&media(40), &account(TOKEN), mode)
            .await
            .unwrap_err();
        assert!(matches!(error, SpeakerError::Soap(SoapError::Refused(804))));
        assert_eq!(letters(&fake), "oo");
    }
}

#[tokio::test]
async fn of_two_lists_at_once_one_stays() {
    let (speaker, fake) = start(2, 1).await;
    let list = media(40);
    let (one, two) = tokio::join!(play_now(&speaker, &list), play_now(&speaker, &list));
    assert_eq!((one.unwrap().len(), two.unwrap().len()), (35, 35));
    assert_eq!(letters(&fake), alphabet(5));
}

#[tokio::test]
async fn commands_are_not_forwarded_to_another_host() {
    let (_, elsewhere) = start(0, 0).await;
    let app = Router::new().fallback(answer).with_state(elsewhere.clone());
    let target = format!("http://{}/", serve(app).await);
    let redirect = move || async move { axum::response::Redirect::temporary(&target) };
    let liar = speaker(serve(Router::new().fallback(redirect)).await);
    assert!(liar.resume().await.is_err());
    assert!(elsewhere.lock().unwrap().log.is_empty());
}

#[tokio::test]
async fn queueing_keeps_the_order() {
    for (mode, expected) in [(PlayMode::Next, "oabo"), (PlayMode::Last, "ooab")] {
        let (speaker, fake) = start(2, 1).await;
        speaker
            .enqueue(&media(2), &account(TOKEN), mode)
            .await
            .unwrap();
        assert_eq!(letters(&fake), expected);
        assert!(fake.lock().unwrap().log.is_empty(), "nothing starts");
    }
}

#[tokio::test]
async fn a_wrong_account_leaves_the_queue_alone() {
    let (speaker, fake) = start(2, 1).await;
    let id = "RINCON_A".parse().unwrap();
    let error = speaker
        .play(&id, Music::List(&media(2)), &account("deadbeef"), &mut ())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        SpeakerError::WrongAccount {
            expected: SERIAL,
            actual: Some(DEFAULT_SERIAL)
        }
    ));
    assert_eq!(letters(&fake), "oo");
    assert!(fake.lock().unwrap().log.is_empty(), "nothing plays");
}

#[tokio::test]
async fn learning_an_account_leaves_no_trace() {
    let (speaker, fake) = start(1, 1).await;
    let track = media(1).as_slice()[0].clone();
    let serial = speaker
        .serial_of(&account(TOKEN).token, &track)
        .await
        .unwrap();
    assert_eq!(serial, Some(SERIAL));
    assert_eq!(letters(&fake), "o");
    assert!(fake.lock().unwrap().log.is_empty());
}

#[tokio::test]
async fn a_queue_can_be_read_and_changed() {
    let (speaker, fake) = start(450, 3).await;
    let queue = speaker.list_queue().await.unwrap();
    assert_eq!((queue.items.len(), queue.current), (450, Some(3)));
    speaker.remove_from_queue(2, queue.version).await.unwrap();
    assert_eq!(fake.lock().unwrap().queue.len(), 449);
    let id = "RINCON_1".parse().unwrap();
    for outdated in [
        speaker.remove_from_queue(2, queue.version).await,
        speaker.play_from_queue(&id, 2, queue.version).await,
    ] {
        assert!(matches!(outdated, Err(SpeakerError::QueueChanged)));
    }
    assert_eq!(fake.lock().unwrap().queue.len(), 449);
    let queue = speaker.list_queue().await.unwrap();
    speaker
        .play_from_queue(&id, 7, queue.version)
        .await
        .unwrap();
    speaker.clear_queue().await.unwrap();
    assert_eq!(speaker.list_queue().await.unwrap().items, []);
    assert_eq!(
        fake.lock().unwrap().log,
        [
            "SetAVTransportURI x-rincon-queue:RINCON_1#0",
            "Seek 7",
            "Play"
        ]
    );
}

#[tokio::test]
async fn a_track_moves_within_the_queue() {
    let (speaker, fake) = start(0, 0).await;
    speaker
        .enqueue(&media(4), &account(TOKEN), PlayMode::Last)
        .await
        .unwrap();
    for (position, before, after) in [(4, 1, "dabc"), (1, 5, "abcd"), (1, 3, "bacd")] {
        let version = speaker.list_queue().await.unwrap().version;
        speaker
            .move_in_queue(position, before, version)
            .await
            .unwrap();
        assert_eq!(letters(&fake), after);
        let outdated = speaker.move_in_queue(position, before, version).await;
        assert!(matches!(outdated, Err(SpeakerError::QueueChanged)));
        assert_eq!(letters(&fake), after);
    }
}

#[tokio::test]
async fn controls_reach_the_speaker() {
    let (speaker, fake) = start(0, 0).await;
    speaker.resume().await.unwrap();
    speaker.next().await.unwrap();
    speaker.previous().await.unwrap();
    speaker.seek(3_725_900).await.unwrap();
    speaker.set_volume(Volume::new(20)).await.unwrap();
    speaker.set_muted(true).await.unwrap();
    let mode = Mode {
        shuffle: true,
        repeat: Repeat::Off,
    };
    speaker.set_mode(mode).await.unwrap();
    speaker.set_crossfade(true).await.unwrap();
    speaker.set_crossfade(false).await.unwrap();
    speaker.set_sleep_timer(Some(90)).await.unwrap();
    speaker.set_sleep_timer(None).await.unwrap();
    speaker.join(&"RINCON_B".parse().unwrap()).await.unwrap();
    speaker.leave(|_| {}).await.unwrap();
    assert_eq!(
        fake.lock().unwrap().log,
        [
            "Play",
            "Next",
            "Previous",
            "Seek 1:02:05",
            "SetVolume 20",
            "SetMute 1",
            "SetPlayMode SHUFFLE_NOREPEAT",
            "SetCrossfadeMode 1",
            "SetCrossfadeMode 0",
            "ConfigureSleepTimer 01:30:00",
            "ConfigureSleepTimer",
            "SetAVTransportURI x-rincon:RINCON_B",
            "GetTransportInfo",
            "BecomeCoordinatorOfStandaloneGroup",
        ]
    );
}

#[tokio::test]
async fn refusals_that_mean_something_say_what() {
    let (speaker, fake) = start(1, 1).await;
    let error = speaker.next().await.unwrap_err();
    assert!(matches!(error, SpeakerError::EndOfQueue));
    fake.lock().unwrap().unknown = Some("spotify");
    let song = media(1);
    let enqueued = speaker
        .enqueue(&song, &account(TOKEN), PlayMode::Last)
        .await;
    let missing = &song.as_slice()[0];
    assert_eq!(
        enqueued.unwrap_err().to_string(),
        format!("Sonos cannot get {missing} from Spotify")
    );
    assert_eq!(fake.lock().unwrap().queue.len(), 1);
}

#[tokio::test]
async fn a_refusal_is_not_a_connection_problem() {
    let (speaker, _) = start(0, 0).await;
    assert!(matches!(
        speaker.pause().await,
        Err(SpeakerError::Soap(SoapError::Refused(701)))
    ));
    let nobody = self::speaker("127.0.0.1:1".parse().unwrap());
    assert!(matches!(
        nobody.pause().await,
        Err(SpeakerError::Unreachable(_))
    ));
}
