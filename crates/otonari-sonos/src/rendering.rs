//! Volume events.

use otonari_core::Volume;

use crate::ParseError;
use crate::xml::{last_change, parse};

/// What changed. Sonos leaves out what did not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderingChange {
    pub volume: Option<Volume>,
    pub muted: Option<bool>,
}

pub fn parse_event(event: &str) -> Result<RenderingChange, ParseError> {
    let inner = last_change(event)?;
    let document = parse(&inner)?;
    let master = |name: &str| {
        document
            .descendants()
            .find(|node| {
                node.tag_name().name() == name && node.attribute("channel") == Some("Master")
            })
            .and_then(|node| node.attribute("val"))
    };
    Ok(RenderingChange {
        volume: master("Volume")
            .and_then(|value| value.parse::<u8>().ok())
            .map(Volume::new),
        muted: master("Mute").map(|value| value == "1"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::tests::event;

    #[test]
    fn reads_the_master_channel() {
        let change = parse_event(&event(
            "LastChange",
            r#"<Event xmlns="urn:schemas-upnp-org:metadata-1-0/RCS/"><InstanceID val="0">
               <Volume channel="LF" val="100"/><Volume channel="Master" val="35"/>
               <Mute channel="LF" val="0"/><Mute channel="Master" val="1"/></InstanceID></Event>"#,
        ));
        assert_eq!(
            change.unwrap(),
            RenderingChange {
                volume: Some(Volume::new(35)),
                muted: Some(true)
            }
        );
    }

    #[test]
    fn a_bass_change_leaves_the_volume_alone() {
        let change = parse_event(&event(
            "LastChange",
            r#"<Event><InstanceID val="0"><Bass val="2"/></InstanceID></Event>"#,
        ));
        assert_eq!(change.unwrap(), RenderingChange::default());
    }
}
