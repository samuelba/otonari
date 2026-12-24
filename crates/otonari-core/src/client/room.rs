//! Which room and whose music an app is about.

use crate::{Cause, Output, OutputId, ProfileId, State, Status, Trouble};

/// What Spotify calls a browser tab, followed by the browser.
const BROWSER_TAB: &str = "Web Player";

/// Why nothing is heard in `room` although nobody stopped it, and what to do.
pub fn silence(room: &Output) -> Option<String> {
    match room.playback.status {
        Status::Stalled => Some(stalled(room)),
        Status::Stopped => room.playback.trouble.as_ref().map(explain),
        _ => None,
    }
}

/// Like [`silence`], and also which song was left out while others play.
pub fn hint(room: &Output) -> Option<String> {
    silence(room).or_else(|| room.playback.trouble.as_ref().map(explain))
}

/// `trouble` as a sentence to show.
pub fn explain(trouble: &Trouble) -> String {
    let song = match trouble.title.as_str() {
        "" => "A song".into(),
        title => format!("“{title}”"),
    };
    match trouble.cause {
        Cause::PlaysElsewhere => format!(
            "{song} stopped because this Spotify account also plays somewhere else. \
             It can only play in one place at a time."
        ),
        Cause::NotAllowed => {
            format!("{song} was left out. Spotify does not let this account play it.")
        }
        Cause::Unknown => format!("{song} did not play."),
    }
}

/// Only the device itself can help.
fn stalled(room: &Output) -> String {
    let place = if room.name.starts_with(BROWSER_TAB) {
        "the Spotify tab".into()
    } else {
        format!("Spotify on {}", room.name)
    };
    format!("Nothing is playing yet. Open {place} and press play there.")
}

/// Where music plays and from whose account, as chosen when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub output: OutputId,
    /// `None` leaves it to the room, when it belongs to somebody.
    pub profile: Option<ProfileId>,
}

/// The room in the player while none is chosen. New music never plays there on its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Followed {
    pub room: Option<OutputId>,
    /// Somebody used it, so it stays when it pauses.
    pub is_used: bool,
}

impl Followed {
    /// The room to follow now: where something plays, unless the last one is still good.
    #[must_use]
    pub fn follow(self, state: &State) -> Self {
        let plays = |output: &Output| output.playback.status.is_on();
        let room = self.room.as_ref().and_then(|room| state.leader(room));
        if room.is_some_and(|room| self.is_used || plays(room)) {
            return self;
        }
        let playing = state.by_name().into_iter().find(|output| plays(output));
        Self {
            room: playing.map(|output| output.id.clone()),
            is_used: false,
        }
    }
}

impl State {
    /// Everything music can play on.
    pub fn by_name(&self) -> Vec<&Output> {
        let mut outputs: Vec<_> = self.outputs().values().collect();
        outputs.sort_by_key(|output| output.name.to_lowercase());
        outputs
    }

    /// Whether something is heard anywhere, so that progress has to move.
    pub fn is_playing(&self) -> bool {
        let mut outputs = self.outputs().values();
        outputs.any(|output| output.playback.status == Status::Playing)
    }

    /// `leader` and everything that plays along, the leader first.
    pub fn group(&self, leader: &OutputId) -> Vec<&Output> {
        let first = self.outputs().get(leader).into_iter();
        let others = self.by_name().into_iter().filter(|output| {
            output.id != *leader && self.leader(&output.id).is_some_and(|it| it.id == *leader)
        });
        first.chain(others).collect()
    }

    /// Whose library is shown: who was chosen, or the first who is logged in.
    pub fn viewer(&self, chosen: Option<&ProfileId>) -> Option<&ProfileId> {
        let profiles = self.profiles();
        let mut logged_in = profiles.values().filter(|one| one.has_spotify);
        let first = logged_in.clone().next();
        let chosen = logged_in.find(|one| Some(&one.id) == chosen);
        chosen.or(first).map(|one| &one.id)
    }

    /// Where music that `viewer` starts in `output` plays, and from whose account.
    pub fn place(&self, output: &OutputId, viewer: Option<&ProfileId>) -> Option<Place> {
        let output = self.outputs().get(output)?;
        let rooms = [Some(output), self.leader(&output.id)];
        let mut rooms = rooms.into_iter().flatten();
        let has_owner = rooms.any(|room| room.default_profile.is_some());
        Some(Place {
            output: output.id.clone(),
            profile: viewer.filter(|_| !has_owner).cloned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Profile};

    fn id(name: &str) -> OutputId {
        format!("sonos:{name}").parse().unwrap()
    }

    fn state() -> State {
        let room = |name: &str, follows: Option<&str>| {
            let mut output = Output::new(id(name), name);
            output.follows = follows.map(id);
            Event::OutputChanged { output }
        };
        let person = |name: &str, has_spotify| Profile {
            id: name.parse().unwrap(),
            name: name.into(),
            has_sonos: false,
            has_spotify,
            login_until: None,
            volume_cap: None,
        };
        let profiles = vec![
            person("alex", false),
            person("kids", true),
            person("sam", true),
        ];
        [
            room("Study", Some("Bath")),
            room("bath", None),
            room("Bath", None),
            Event::ProfilesChanged { profiles },
        ]
        .into_iter()
        .fold(State::default(), State::apply)
    }

    #[test]
    fn a_stalled_device_says_what_to_do() {
        let hint = |name: &str, status| {
            let mut output = Output::new("connect:tab".parse().unwrap(), name);
            output.playback.status = status;
            silence(&output)
        };
        assert_eq!(
            hint("Web Player (Chrome)", Status::Stalled).unwrap(),
            "Nothing is playing yet. Open the Spotify tab and press play there."
        );
        assert_eq!(
            hint("Robin's Phone", Status::Stalled).unwrap(),
            "Nothing is playing yet. Open Spotify on Robin's Phone and press play there."
        );
        assert_eq!(hint("Web Player (Chrome)", Status::Playing), None);
    }

    #[test]
    fn a_song_that_did_not_play_is_explained() {
        let room = |status, cause| {
            let mut output = Output::new(id("Bath"), "Bath");
            output.playback.status = status;
            output.playback.trouble = Some(Trouble {
                title: "Song".into(),
                cause,
                since_ms: 0,
            });
            output
        };
        let stopped = room(Status::Stopped, Cause::PlaysElsewhere);
        assert!(silence(&stopped).unwrap().contains("somewhere else"));
        assert_eq!(silence(&stopped), hint(&stopped));
        let skipped = room(Status::Playing, Cause::NotAllowed);
        assert_eq!(silence(&skipped), None, "other music plays");
        assert!(hint(&skipped).unwrap().starts_with("“Song” was left out."));
        let mut unknown = room(Status::Stopped, Cause::Unknown);
        unknown.playback.trouble.as_mut().unwrap().title.clear();
        assert_eq!(silence(&unknown).unwrap(), "A song did not play.");
    }

    #[test]
    fn a_group_starts_with_its_leader() {
        let state = state();
        let names = |rooms: Vec<&Output>| rooms.iter().map(|room| room.name.clone()).collect();
        let group: Vec<String> = names(state.group(&id("Bath")));
        assert_eq!(group, ["Bath", "Study"]);
        let all: Vec<String> = names(state.by_name());
        assert_eq!(all.last().unwrap(), "Study");
    }

    #[test]
    fn the_viewer_is_logged_in() {
        let state = state();
        let viewer = |chosen: &str| {
            state
                .viewer(Some(&chosen.parse().unwrap()))
                .unwrap()
                .as_str()
        };
        assert_eq!(viewer("sam"), "sam");
        assert_eq!(viewer("alex"), "kids");
        assert_eq!(state.viewer(None).unwrap().as_str(), "kids");
        assert_eq!(State::default().viewer(None), None);
    }

    #[test]
    fn one_room_is_enough_to_be_playing() {
        let state = state();
        assert!(!state.is_playing());
        let with = |status| {
            let mut output = state.outputs()[&id("bath")].clone();
            output.playback.status = status;
            state.clone().apply(Event::OutputChanged { output })
        };
        assert!(with(Status::Playing).is_playing());
        assert!(!with(Status::Stalled).is_playing());
        assert!(!with(Status::Paused).is_playing());
    }

    #[test]
    fn a_followed_room_stays_once_it_was_used() {
        let plays = |state: State, room: &str, status| {
            let mut output = state.outputs()[&id(room)].clone();
            output.playback.status = status;
            state.apply(Event::OutputChanged { output })
        };
        let state = plays(state(), "bath", Status::Playing);
        let followed = Followed::default().follow(&state);
        assert_eq!(followed.room, Some(id("bath")));
        let state = plays(state, "bath", Status::Paused);
        let used = Followed {
            is_used: true,
            ..followed.clone()
        };
        assert_eq!(used.clone().follow(&state), used);
        assert_eq!(followed.follow(&state), Followed::default());
    }

    #[test]
    fn a_room_with_an_owner_decides_whose_account_plays() {
        let state = state();
        let sam: ProfileId = "sam".parse().unwrap();
        let place = state.place(&id("Study"), Some(&sam)).unwrap();
        assert_eq!(place.profile, Some(sam.clone()));
        let mut bath = state.outputs()[&id("Bath")].clone();
        bath.default_profile = Some("kids".parse().unwrap());
        let state = state.apply(Event::OutputChanged { output: bath });
        assert_eq!(
            state.place(&id("Study"), Some(&sam)).unwrap().profile,
            None,
            "the leader's owner counts"
        );
        assert_eq!(state.place(&OutputId::Local, None), None);
    }
}
