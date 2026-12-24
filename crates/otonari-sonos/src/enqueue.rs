//! What `AddURIToQueue` needs to play something from a chosen Spotify account.

use otonari_core::{MediaKind, MediaUri};

use crate::Account;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enqueue {
    pub media: MediaUri,
    pub uri: String,
    pub metadata: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EnqueueError {
    #[error("Sonos cannot queue a whole {}", .0.as_str())]
    Unsupported(MediaKind),
}

impl Enqueue {
    pub fn new(media: &MediaUri, account: &Account) -> Result<Self, EnqueueError> {
        let (scheme, prefix, flags, class) = match media.kind() {
            MediaKind::Track => (
                "x-sonos-spotify:",
                "10032020",
                8232,
                "object.item.audioItem.musicTrack",
            ),
            MediaKind::Album => (
                "x-rincon-cpcontainer:1004206c",
                "1004206c",
                8300,
                "object.container.album.musicAlbum",
            ),
            MediaKind::Playlist => (
                "x-rincon-cpcontainer:1006206c",
                "1006206c",
                8300,
                "object.container.playlistContainer",
            ),
            kind => return Err(EnqueueError::Unsupported(kind)),
        };
        let encoded = media.to_string().replace(':', "%3a");
        let uri = format!(
            "{scheme}{encoded}?sid=9&flags={flags}&sn={}",
            account.serial
        );
        let metadata = format!(
            "<DIDL-Lite xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" \
             xmlns:r=\"urn:schemas-rinconnetworks-com:metadata-1-0/\" \
             xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\">\
             <item id=\"{prefix}{encoded}\" parentID=\"-1\" restricted=\"true\">\
             <dc:title></dc:title><upnp:class>{class}</upnp:class>\
             <desc id=\"cdudn\" nameSpace=\"urn:schemas-rinconnetworks-com:metadata-1-0/\">\
             SA_RINCON2311_X_#Svc2311-{}-Token</desc></item></DIDL-Lite>",
            account.token.as_str()
        );
        Ok(Self {
            media: media.clone(),
            uri,
            metadata,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::account_serial;

    const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";

    fn enqueue(kind: &str) -> Result<Enqueue, EnqueueError> {
        let media = format!("spotify:{kind}:{ID}").parse().unwrap();
        let account = Account {
            token: "0a1b2c3d".to_owned().try_into().unwrap(),
            serial: 7,
        };
        Enqueue::new(&media, &account)
    }

    #[test]
    fn names_the_account_twice() {
        for kind in ["track", "album", "playlist"] {
            let enqueue = enqueue(kind).unwrap();
            assert_eq!(account_serial(&enqueue.uri), Some(7));
            assert!(enqueue.metadata.contains("#Svc2311-0a1b2c3d-Token<"));
            assert!(enqueue.uri.contains(&format!("spotify%3a{kind}%3a{ID}?")));
            roxmltree::Document::parse(&enqueue.metadata).unwrap();
        }
    }

    #[test]
    fn a_whole_artist_is_refused() {
        assert_eq!(
            enqueue("artist"),
            Err(EnqueueError::Unsupported(MediaKind::Artist))
        );
    }
}
