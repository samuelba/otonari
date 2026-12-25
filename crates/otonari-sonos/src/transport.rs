//! Playback events: what plays, and how.

use std::collections::BTreeSet;

use otonari_core::{Cause, Item, MediaUri, Repeat, Status};

use roxmltree::Node;

use crate::ParseError;
use crate::xml::{find, last_change, parse, text, val};

/// What changed. Sonos leaves out what did not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransportChange {
    pub status: Option<Status>,
    pub mode: Option<Mode>,
    pub crossfade: Option<bool>,
    /// `Some(None)` when the queue ran empty.
    pub item: Option<Option<Item>>,
    /// The `sn` of the Spotify account that plays.
    pub account_serial: Option<u32>,
    pub failure: Option<Box<Failure>>,
}

/// A song that did not play. Only events tell, and they tell it once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Empty when the speaker does not tell.
    pub title: String,
    pub cause: Cause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    pub shuffle: bool,
    pub repeat: Repeat,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        let (shuffle, repeat) = match text {
            "NORMAL" => (false, Repeat::Off),
            "REPEAT_ALL" => (false, Repeat::All),
            "REPEAT_ONE" => (false, Repeat::One),
            "SHUFFLE_NOREPEAT" => (true, Repeat::Off),
            "SHUFFLE" => (true, Repeat::All),
            "SHUFFLE_REPEAT_ONE" => (true, Repeat::One),
            _ => return None,
        };
        Some(Self { shuffle, repeat })
    }

    pub const fn as_str(self) -> &'static str {
        match (self.shuffle, self.repeat) {
            (false, Repeat::Off) => "NORMAL",
            (false, Repeat::All) => "REPEAT_ALL",
            (false, Repeat::One) => "REPEAT_ONE",
            (true, Repeat::Off) => "SHUFFLE_NOREPEAT",
            (true, Repeat::All) => "SHUFFLE",
            (true, Repeat::One) => "SHUFFLE_REPEAT_ONE",
        }
    }
}

pub fn parse_event(event: &str) -> Result<TransportChange, ParseError> {
    let inner = last_change(event)?;
    let document = parse(&inner)?;
    let root = document.root();
    let track_uri = val(root, "CurrentTrackURI");
    let item = match val(root, "CurrentTrackMetaData") {
        None => None,
        Some("" | "NOT_IMPLEMENTED") => Some(None),
        Some(didl) => Some(Some(parse_item(didl, track_uri)?)),
    };
    Ok(TransportChange {
        status: val(root, "TransportState").and_then(parse_status),
        mode: val(root, "CurrentPlayMode").and_then(Mode::parse),
        crossfade: val(root, "CurrentCrossfadeMode").map(|value| value == "1"),
        item,
        account_serial: track_uri.and_then(account_serial),
        failure: failure(root),
    })
}

fn failure(root: Node<'_, '_>) -> Option<Box<Failure>> {
    let status = val(root, "TransportStatus").filter(|status| status.starts_with("ERROR"))?;
    let cause = if status.contains("STREAM_LIMIT") {
        Cause::PlaysElsewhere
    } else if status.contains("ACCESS_DENIED") {
        Cause::NotAllowed
    } else {
        Cause::Unknown
    };
    // `4,2311,<title>,Spotify,x-sonos-spotify:<address>,,0`, and a title may have commas as well.
    let title = val(root, "TransportErrorDescription").and_then(|text| {
        let song = text.splitn(3, ',').nth(2)?;
        let (song, _address) = song.rsplit_once(",x-")?;
        let (title, _service) = song.rsplit_once(',')?;
        Some(title)
    });
    Some(Box::new(Failure {
        title: title.unwrap_or_default().to_owned(),
        cause,
    }))
}

pub fn parse_status(text: &str) -> Option<Status> {
    match text {
        "PLAYING" => Some(Status::Playing),
        "PAUSED_PLAYBACK" => Some(Status::Paused),
        "TRANSITIONING" => Some(Status::Loading),
        "STOPPED" | "NO_MEDIA_PRESENT" => Some(Status::Stopped),
        _ => None,
    }
}

/// Reads a track's DIDL-Lite. `art_url` may be a path on the speaker.
pub fn parse_item(didl: &str, track_uri: Option<&str>) -> Result<Item, ParseError> {
    let document = parse(didl)?;
    Ok(item(document.root(), track_uri))
}

/// Reads the DIDL-Lite of a queue.
pub fn parse_items(didl: &str) -> Result<Vec<Item>, ParseError> {
    let document = parse(didl)?;
    let items = document
        .descendants()
        .filter(|node| node.tag_name().name() == "item");
    Ok(items
        .map(|node| item(node, text(node, "res").as_deref()))
        .collect())
}

/// The accounts the tracks of a queue play from.
pub fn parse_serials(didl: &str) -> Result<BTreeSet<u32>, ParseError> {
    let document = parse(didl)?;
    let tracks = document
        .descendants()
        .filter(|node| node.tag_name().name() == "res");
    Ok(tracks
        .filter_map(|node| account_serial(node.text()?))
        .collect())
}

fn item(node: Node<'_, '_>, track_uri: Option<&str>) -> Item {
    let field = |name| text(node, name).unwrap_or_default();
    Item {
        uri: track_uri.and_then(spotify_uri),
        title: field("title"),
        artist: field("creator"),
        album: field("album"),
        art_url: text(node, "albumArtURI"),
        duration_ms: find(node, "res")
            .and_then(|node| node.attribute("duration"))
            .and_then(parse_duration),
    }
}

/// The `sn` in a queued URI: which account it plays from.
pub fn account_serial(uri: &str) -> Option<u32> {
    let (_, query) = uri.split_once('?')?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("sn="))?
        .parse()
        .ok()
}

/// `h:mm:ss` in milliseconds.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut parts = text.split(':').map(|part| part.parse::<u64>().ok());
    let (hours, minutes, seconds) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || minutes > 59 || seconds > 59 {
        return None;
    }
    hours
        .checked_mul(3600)?
        .checked_add(minutes * 60 + seconds)?
        .checked_mul(1000)
}

/// What a queued URI plays from Spotify.
pub fn spotify_uri(uri: &str) -> Option<MediaUri> {
    uri.strip_prefix("x-sonos-spotify:")?
        .split('?')
        .next()?
        .replace("%3a", ":")
        .replace("%3A", ":")
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::escape;
    use crate::xml::tests::event;

    const URI: &str =
        "x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&flags=8232&sn=7";

    fn didl() -> String {
        format!(
            r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/"
                xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"
                xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="-1">
                <res duration="0:02:51">{}</res><upnp:albumArtURI>/getaa?s=1</upnp:albumArtURI>
                <dc:title>Rock &amp; Roll</dc:title><dc:creator>Someone</dc:creator>
                <upnp:album>Songs</upnp:album></item></DIDL-Lite>"#,
            escape(URI)
        )
    }

    fn change(fields: &str) -> TransportChange {
        parse_event(&event(
            "LastChange",
            &format!(r#"<Event><InstanceID val="0">{fields}</InstanceID></Event>"#),
        ))
        .unwrap()
    }

    #[test]
    fn reads_a_track() {
        let change = change(&format!(
            r#"<TransportState val="PLAYING"/><CurrentPlayMode val="SHUFFLE"/>
               <CurrentCrossfadeMode val="1"/><CurrentTrackURI val="{}"/><CurrentTrackMetaData val="{}"/>"#,
            escape(URI),
            escape(&didl()),
        ));
        assert_eq!(change.status, Some(Status::Playing));
        assert_eq!(
            change.mode,
            Some(Mode {
                shuffle: true,
                repeat: Repeat::All
            })
        );
        assert_eq!(change.crossfade, Some(true));
        assert_eq!(change.account_serial, Some(7));
        let item = change.item.unwrap().unwrap();
        assert_eq!(item.title, "Rock & Roll");
        assert_eq!(item.artist, "Someone");
        assert_eq!(item.duration_ms, Some(171_000));
        assert_eq!(
            item.uri.unwrap().to_string(),
            "spotify:track:4uLU6hMCjMI75M1A2tKUQC"
        );
    }

    #[test]
    fn reads_a_queue() {
        let row = didl();
        let row = &row[row.find("<item").unwrap()..row.find("</DIDL").unwrap()];
        let head = &didl()[..didl().find("<item").unwrap()].to_owned();
        let items = parse_items(&format!("{head}{row}{row}</DIDL-Lite>")).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], parse_item(&didl(), Some(URI)).unwrap());
        assert!(
            parse_items(&format!("{head}</DIDL-Lite>"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_pause_changes_nothing_else() {
        let change = change(r#"<TransportState val="PAUSED_PLAYBACK"/>"#);
        assert_eq!(
            change,
            TransportChange {
                status: Some(Status::Paused),
                ..TransportChange::default()
            }
        );
    }

    #[test]
    fn an_empty_queue_clears_the_track() {
        let change = change(r#"<CurrentTrackURI val=""/><CurrentTrackMetaData val=""/>"#);
        assert_eq!(change.item, Some(None));
    }

    #[test]
    fn a_song_that_does_not_play_is_told() {
        let failed = |status, description: &str| {
            let description = escape(description);
            let fields = format!(
                r#"<TransportStatus val="{status}"/><TransportErrorDescription val="{description}"/>"#
            );
            change(&fields).failure
        };
        let because = |title: &str, cause| {
            let title = title.into();
            Some(Box::new(Failure { title, cause }))
        };
        let song = "4,2311,Music, Soul & Me,Spotify,\
            x-sonos-spotify:spotify%3atrack%3a1?sid=9&flags=8240&sn=3,,0";
        assert_eq!(
            failed("ERROR_ACCESS_DENIED", song),
            because("Music, Soul & Me", Cause::NotAllowed)
        );
        assert_eq!(
            failed("ERROR_SONOS_STREAM_LIMIT", song),
            because("Music, Soul & Me", Cause::PlaysElsewhere)
        );
        assert_eq!(
            failed("ERROR_SOMETHING_NEW", song),
            because("Music, Soul & Me", Cause::Unknown)
        );
        assert_eq!(failed("OK", song), None);
        for unreadable in [
            "",
            "4",
            "4,2311",
            "4,2311,",
            "4,2311,Song",
            "4,2311,,Spotify,x-a:1,,0",
        ] {
            assert_eq!(
                failed("ERROR_ACCESS_DENIED", unreadable),
                because("", Cause::NotAllowed)
            );
        }
    }

    #[test]
    fn modes_round_trip() {
        for shuffle in [false, true] {
            for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
                let mode = Mode { shuffle, repeat };
                assert_eq!(Mode::parse(mode.as_str()), Some(mode));
            }
        }
        assert_eq!(Mode::parse("BACKWARDS"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("1:00:01"), Some(3_601_000));
        for text in ["", "NOT_IMPLEMENTED", "1:2", "0:60:00", "0:00:00:00"] {
            assert_eq!(parse_duration(text), None, "{text}");
        }
        assert_eq!(parse_duration("18446744073709551615:00:00"), None);
    }

    #[test]
    fn other_sources_have_no_spotify_uri() {
        assert_eq!(spotify_uri("x-rincon-stream:RINCON_A"), None);
        assert_eq!(account_serial("x-rincon-stream:RINCON_A"), None);
    }
}
