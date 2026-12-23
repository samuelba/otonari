//! Media keys and the desktop's player controls, through MPRIS.

use std::collections::HashMap;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::{SinkExt as _, Stream, StreamExt as _};
use otonari_core::{Playback, Repeat, Status};
use tokio::sync::watch;
use zbus::{ObjectPath, Variant};
use zbus::{connection, fdo, interface, proxy};

const BUS_NAME: &str = "org.mpris.MediaPlayer2.otonari";
const OBJECT: &str = "/org/mpris/MediaPlayer2";
const TRACK: &str = "/dev/samuelba/Otonari/track";

/// What the desktop asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    Raise,
    Quit,
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    SeekTo(u64),
    SeekBy(i64),
    Volume(f64),
    Shuffle(bool),
    Repeat(Repeat),
}

/// What the desktop shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub playback: Playback,
    pub volume: f64,
}

/// Offers the controls while the stream is polled.
pub fn serve(shown: watch::Receiver<Shown>) -> impl Stream<Item = Control> {
    iced::stream::channel(16, async move |mut output| {
        let (sender, mut controls) = unbounded();
        let served = async {
            let player = Player {
                controls: sender.clone(),
                shown: shown.clone(),
            };
            let connection = connection::Builder::session()
                .name(BUS_NAME)
                .serve_at(OBJECT, Root { controls: sender })
                .serve_at(OBJECT, player)
                .build()
                .await?;
            announce(&connection, shown).await
        };
        let passed_on = async {
            while let Some(control) = controls.next().await {
                if output.send(control).await.is_err() {
                    break;
                }
            }
        };
        let (served, ()) = tokio::join!(served, passed_on);
        if let Err(error) = served {
            tracing::warn!(error = &error as &dyn std::error::Error, "no media keys");
        }
    })
}

async fn announce(
    connection: &zbus::Connection,
    mut shown: watch::Receiver<Shown>,
) -> zbus::Result<()> {
    let player = connection
        .object_server()
        .interface::<_, Player>(OBJECT)
        .await?;
    let mut before = shown.borrow_and_update().clone();
    while shown.changed().await.is_ok() {
        let now = shown.borrow_and_update().clone();
        let context = player.signal_emitter();
        let player = player.get().await;
        let (old, new) = (&before.playback, &now.playback);
        if old.status != new.status {
            player.playback_status_changed(context).await?;
        }
        if old.item != new.item {
            player.metadata_changed(context).await?;
        }
        if old.shuffle != new.shuffle {
            player.shuffle_changed(context).await?;
        }
        if old.repeat != new.repeat {
            player.loop_status_changed(context).await?;
        }
        if (before.volume - now.volume).abs() > f64::EPSILON {
            player.volume_changed(context).await?;
        }
        let expected = old.position_at(new.measured_at_ms);
        if new.position_ms.abs_diff(expected) > 1500 {
            Player::seeked(context, micros(new.position_ms)).await?;
        }
        before = now;
    }
    Ok(())
}

fn micros(ms: u64) -> i64 {
    i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX)
}

fn send(controls: &UnboundedSender<Control>, control: Control) -> fdo::Result<()> {
    controls
        .unbounded_send(control)
        .map_err(|_| fdo::Error::Failed("Otonari is closing".into()))
}

struct Root {
    controls: UnboundedSender<Control>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
#[allow(clippy::unused_self)]
impl Root {
    fn raise(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Raise)
    }

    fn quit(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Quit)
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "Otonari"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &'static str {
        crate::APP_ID
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    controls: UnboundedSender<Control>,
    shown: watch::Receiver<Shown>,
}

impl Player {
    fn playback(&self) -> Playback {
        self.shown.borrow().playback.clone()
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
#[allow(clippy::unused_self)]
impl Player {
    fn play(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Play)
    }

    fn pause(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Pause)
    }

    fn play_pause(&self) -> fdo::Result<()> {
        send(&self.controls, Control::PlayPause)
    }

    fn stop(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Pause)
    }

    fn next(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Next)
    }

    fn previous(&self) -> fdo::Result<()> {
        send(&self.controls, Control::Previous)
    }

    fn seek(&self, offset: i64) -> fdo::Result<()> {
        send(&self.controls, Control::SeekBy(offset / 1000))
    }

    #[allow(clippy::needless_pass_by_value)]
    fn set_position(&self, track: ObjectPath<'_>, position: i64) -> fdo::Result<()> {
        match u64::try_from(position) {
            // Meant for another track, or before its start.
            Ok(position) if track.as_str() == TRACK => {
                send(&self.controls, Control::SeekTo(position / 1000))
            }
            _ => Ok(()),
        }
    }

    fn open_uri(&self, uri: &str) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported(format!(
            "cannot open {uri}: choose music in Otonari"
        )))
    }

    #[zbus(signal)]
    async fn seeked(
        context: &zbus::object_server::SignalEmitter<'_>,
        position: i64,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        match self.playback().status {
            Status::Playing | Status::Loading | Status::Stalled => "Playing",
            Status::Paused => "Paused",
            Status::Stopped => "Stopped",
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, zbus::OwnedVariant> {
        metadata(&self.playback())
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        micros(self.playback().position_at(crate::app::now_ms()))
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.shown.borrow().volume
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) -> zbus::Result<()> {
        Ok(send(
            &self.controls,
            Control::Volume(volume.clamp(0.0, 1.0)),
        )?)
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.playback().shuffle
    }

    #[zbus(property)]
    fn set_shuffle(&self, shuffle: bool) -> zbus::Result<()> {
        Ok(send(&self.controls, Control::Shuffle(shuffle))?)
    }

    #[zbus(property)]
    fn loop_status(&self) -> &'static str {
        match self.playback().repeat {
            Repeat::Off => "None",
            Repeat::One => "Track",
            Repeat::All => "Playlist",
        }
    }

    #[zbus(property)]
    fn set_loop_status(&self, status: &str) -> zbus::Result<()> {
        let repeat = match status {
            "None" => Repeat::Off,
            "Track" => Repeat::One,
            "Playlist" => Repeat::All,
            _ => return Err(fdo::Error::InvalidArgs(status.into()).into()),
        };
        Ok(send(&self.controls, Control::Repeat(repeat))?)
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

fn metadata(playback: &Playback) -> HashMap<String, zbus::OwnedVariant> {
    let Some(item) = &playback.item else {
        return HashMap::new();
    };
    let track = ObjectPath::from_static_str_unchecked(TRACK);
    let mut fields = vec![
        ("mpris:trackid", Variant::from(track)),
        ("xesam:title", Variant::from(item.title.clone())),
        ("xesam:album", Variant::from(item.album.clone())),
        ("xesam:artist", Variant::from(vec![item.artist.clone()])),
    ];
    if let Some(length) = item.duration_ms {
        fields.push(("mpris:length", Variant::from(micros(length))));
    }
    // Pictures on speakers have no address the desktop could use.
    if let Some(art) = item
        .art_url
        .as_ref()
        .filter(|art| art.starts_with("https:"))
    {
        fields.push(("mpris:artUrl", Variant::from(art.clone())));
    }
    fields
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_owned(), value.try_into().ok()?)))
        .collect()
}

#[proxy(
    interface = "org.mpris.MediaPlayer2",
    default_service = "org.mpris.MediaPlayer2.otonari",
    default_path = "/org/mpris/MediaPlayer2"
)]
trait Other {
    fn raise(&self) -> zbus::Result<()>;
}

/// Brings the window of the Otonari that already runs to the front.
pub async fn raise_the_other() -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    OtherProxy::new(&connection).await?.raise().await
}

#[cfg(test)]
mod tests {
    use otonari_core::Item;

    use super::*;

    #[test]
    fn a_track_is_described() {
        let item = Item {
            uri: None,
            title: "Song".into(),
            artist: "Someone".into(),
            album: "Songs".into(),
            art_url: Some("/getaa?s=1".into()),
            duration_ms: Some(2_000),
        };
        let playback = Playback {
            item: Some(item),
            ..Playback::default()
        };
        let fields = metadata(&playback);
        assert_eq!(
            i64::try_from(fields["mpris:length"].clone()).unwrap(),
            2_000_000
        );
        assert_eq!(
            String::try_from(fields["xesam:title"].clone()).unwrap(),
            "Song"
        );
        assert!(!fields.contains_key("mpris:artUrl"));
        assert!(metadata(&Playback::default()).is_empty());
    }
}
