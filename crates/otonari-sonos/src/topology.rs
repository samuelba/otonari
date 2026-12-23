//! Which rooms there are and how they are grouped.

use std::net::SocketAddr;

use otonari_core::DeviceId;

use crate::ParseError;
use crate::xml::{find, parse, text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub uuid: DeviceId,
    pub name: String,
    pub address: SocketAddr,
    /// The room that leads the group. Its own `uuid` when it leads or plays alone.
    pub coordinator: DeviceId,
}

/// Reads a `ZoneGroupState` event, or the answer to `GetZoneGroupState`.
pub fn parse_groups(message: &str) -> Result<Vec<Room>, ParseError> {
    let outer = parse(message)?;
    let inner =
        text(outer.root(), "ZoneGroupState").ok_or(ParseError::Missing("ZoneGroupState"))?;
    let document = parse(&inner)?;
    let groups = find(document.root(), "ZoneGroups").ok_or(ParseError::Missing("ZoneGroups"))?;
    Ok(groups
        .children()
        .filter(|node| node.tag_name().name() == "ZoneGroup")
        .flat_map(|group| {
            let coordinator = group.attribute("Coordinator").unwrap_or_default();
            group
                .children()
                .filter(|node| node.tag_name().name() == "ZoneGroupMember")
                // The second speaker of a stereo pair and surround speakers are not rooms.
                .filter(|member| member.attribute("Invisible") != Some("1"))
                .filter_map(move |member| {
                    Some(Room {
                        uuid: member.attribute("UUID")?.parse().ok()?,
                        name: member.attribute("ZoneName")?.to_owned(),
                        address: address(member.attribute("Location")?)?,
                        coordinator: coordinator.parse().ok()?,
                    })
                })
        })
        .collect())
}

/// The address in `http://<ip>:<port>/…`. Names are refused: a speaker always gives its IP, and
/// Otonari sends commands there.
fn address(location: &str) -> Option<SocketAddr> {
    location
        .strip_prefix("http://")?
        .split_once('/')?
        .0
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::tests::event;

    fn member(uuid: &str, name: &str, host: &str, extra: &str) -> String {
        format!(
            r#"<ZoneGroupMember UUID="{uuid}" ZoneName="{name}" {extra}
               Location="http://{host}:1400/xml/device_description.xml"/>"#
        )
    }

    fn state(groups: &str) -> String {
        event(
            "ZoneGroupState",
            &format!(
                "<ZoneGroupState><ZoneGroups>{groups}</ZoneGroups>\
                 <VanishedDevices></VanishedDevices></ZoneGroupState>"
            ),
        )
    }

    #[test]
    fn reads_rooms_and_groups() {
        let rooms = parse_groups(&state(&format!(
            r#"<ZoneGroup Coordinator="RINCON_A">{}{}</ZoneGroup>
               <ZoneGroup Coordinator="RINCON_C">{}</ZoneGroup>"#,
            member("RINCON_A", "Kitchen", "192.0.2.1", ""),
            member("RINCON_B", "Bath &amp; Spa", "192.0.2.2", ""),
            member("RINCON_C", "Attic", "192.0.2.3", ""),
        )))
        .unwrap();
        let summary: Vec<_> = rooms
            .iter()
            .map(|room| (room.name.as_str(), room.coordinator.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("Kitchen", "RINCON_A"),
                ("Bath & Spa", "RINCON_A"),
                ("Attic", "RINCON_C")
            ]
        );
        assert_eq!(
            rooms[1].address,
            "192.0.2.2:1400".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn a_stereo_pair_is_one_room() {
        let rooms = parse_groups(&state(&format!(
            r#"<ZoneGroup Coordinator="RINCON_A">{}{}</ZoneGroup>"#,
            member("RINCON_A", "Den", "192.0.2.1", ""),
            member("RINCON_B", "Den", "192.0.2.2", r#"Invisible="1""#),
        )))
        .unwrap();
        assert_eq!(rooms.len(), 1);
    }

    #[test]
    fn commands_only_go_to_addresses() {
        for host in ["evil.example.com", "192.0.2.1@evil.example.com", ""] {
            let rooms = parse_groups(&state(&format!(
                r#"<ZoneGroup Coordinator="RINCON_A">{}</ZoneGroup>"#,
                member("RINCON_A", "Den", host, ""),
            )))
            .unwrap();
            assert!(rooms.is_empty(), "{host}");
        }
    }
}
