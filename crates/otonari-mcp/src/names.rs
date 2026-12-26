//! Finds rooms and people by what somebody would call them.

use otonari_core::{Output, OutputId, Profile, State};

/// Only letters and digits count: "Kids' Bedroom" is also "kids bedroom".
fn plain(name: &str) -> String {
    let letters = name.chars().filter(|letter| letter.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Only the whole name counts. A part of it could be meant for a room that is not there right now,
/// and "Bedroom" is not "Kids' Bedroom".
fn is(name: &str, wanted: &str) -> bool {
    let plain_name = plain(name);
    name == wanted || (!plain_name.is_empty() && plain_name == plain(wanted))
}

pub fn list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<_> = names.collect();
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

pub fn room<'a>(state: &'a State, wanted: &str) -> Result<&'a Output, String> {
    let known = wanted.parse::<OutputId>().ok();
    if let Some(room) = known.and_then(|id| state.outputs().get(&id)) {
        return Ok(room);
    }
    let rooms = state.outputs().values();
    let rooms: Vec<_> = rooms.filter(|room| is(&room.name, wanted)).collect();
    // A speaker can be a Connect device as well. Its own controls are the better ones.
    let is_sonos = |room: &&&Output| matches!(room.id, OutputId::Sonos(_));
    let sonos: Vec<_> = rooms.iter().filter(is_sonos).copied().collect();
    match (sonos.as_slice(), rooms.as_slice()) {
        ([one], _) | ([], [one]) => Ok(one),
        (_, []) => {
            let all = list(state.by_name().into_iter().map(|room| room.name.as_str()));
            Err(format!("There is no room {wanted:?}. The rooms are: {all}"))
        }
        (_, many) => {
            let ids = many
                .iter()
                .map(|room| format!("{} ({})", room.name, room.id));
            let ids = ids.collect::<Vec<_>>().join(", ");
            Err(format!(
                "{wanted:?} could be any of these, say which: {ids}"
            ))
        }
    }
}

pub fn person<'a>(state: &'a State, wanted: &str) -> Result<&'a Profile, String> {
    let people = || state.profiles().values();
    let found = people().filter(|person| is(&person.name, wanted));
    match found.collect::<Vec<_>>().as_slice() {
        [one] => Ok(one),
        [] => {
            let all = list(people().map(|person| person.name.as_str()));
            Err(format!(
                "There is nobody called {wanted:?}. The people are: {all}"
            ))
        }
        many => {
            let names = list(many.iter().map(|person| person.name.as_str()));
            Err(format!(
                "{wanted:?} could be any of these, say who: {names}"
            ))
        }
    }
}

/// Whose library is meant when nobody was named: only clear when just one person is logged in.
pub fn reader<'a>(state: &'a State, wanted: Option<&str>) -> Result<&'a Profile, String> {
    if let Some(wanted) = wanted {
        return person(state, wanted);
    }
    let people = state.profiles().values().filter(|one| one.has_spotify);
    match people.collect::<Vec<_>>().as_slice() {
        [one] => Ok(one),
        [] => Err("Nobody is logged in to Spotify. That is done in Otonari's settings.".into()),
        many => {
            let names = list(many.iter().map(|person| person.name.as_str()));
            Err(format!("Say whose library: {names}"))
        }
    }
}

/// Anybody's account finds the same.
pub fn searcher<'a>(state: &'a State, wanted: Option<&str>) -> Result<&'a Profile, String> {
    let anybody = state.profiles().values().find(|one| one.has_spotify);
    match (wanted, anybody) {
        (None, Some(anybody)) => Ok(anybody),
        _ => reader(state, wanted),
    }
}

#[cfg(test)]
mod tests {
    use otonari_core::{Event, Playback, Searches, Volume};

    use super::*;

    fn home() -> State {
        let room = |id: &str, name: &str| Output {
            id: id.parse().unwrap(),
            name: name.into(),
            volume: Volume::new(20),
            muted: false,
            follows: None,
            default_profile: None,
            playback: Playback::default(),
        };
        let person = |id: &str, name: &str, has_spotify| Profile {
            id: id.parse().unwrap(),
            name: name.into(),
            has_sonos: true,
            has_spotify,
            login_until: None,
            volume_cap: None,
        };
        State::default().apply(Event::Snapshot {
            now_ms: 0,
            local: None,
            searches: Searches::default(),
            profiles: vec![person("alex", "Alex", true), person("kids", "Kids", true)],
            outputs: vec![
                room("sonos:R1", "Kids' Bedroom"),
                room("sonos:R2", "Bedroom"),
                room("sonos:R3", "Living Room"),
                room("sonos:R4", "♫"),
                room("connect:c3", "LIVING ROOM"),
                room("connect:p1", "Phone"),
                room("connect:p2", "Phone"),
            ],
        })
    }

    #[test]
    fn rooms_go_by_what_people_call_them() {
        let state = home();
        for (wanted, id) in [
            ("kids bedroom", "sonos:R1"),
            ("Bedroom", "sonos:R2"),
            ("living-room", "sonos:R3"),
            ("♫", "sonos:R4"),
            ("connect:c3", "connect:c3"),
            ("connect:p2", "connect:p2"),
        ] {
            assert_eq!(room(&state, wanted).unwrap().id.to_string(), id);
        }
    }

    #[test]
    fn an_unclear_room_is_not_guessed() {
        let state = home();
        let unknown = room(&state, "Garage").unwrap_err();
        assert!(unknown.contains("Kids' Bedroom") && unknown.contains("Living Room"));
        let phones = room(&state, "phone").unwrap_err();
        assert!(phones.contains("connect:p1") && phones.contains("connect:p2"));
        for part in ["bed", "room", "living", "Kids", " ' ", ""] {
            let error = room(&state, part).unwrap_err();
            assert!(error.contains("There is no room"), "{part}");
        }
        assert!(person(&state, "Al").unwrap_err().contains("nobody called"));
    }

    #[test]
    fn a_library_is_not_guessed_either() {
        let state = home();
        assert_eq!(reader(&state, Some("kids")).unwrap().name, "Kids");
        assert_eq!(
            reader(&state, None).unwrap_err(),
            "Say whose library: Alex, Kids"
        );
        assert_eq!(searcher(&state, None).unwrap().name, "Alex");
        assert!(
            reader(&state, Some("Robin"))
                .unwrap_err()
                .contains("Alex, Kids")
        );
        let nobody = State::default();
        assert!(searcher(&nobody, None).unwrap_err().contains("Nobody"));
        assert!(room(&nobody, "Office").unwrap_err().contains("none"));
    }
}
