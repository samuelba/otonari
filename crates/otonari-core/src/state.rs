//! The one picture of the household that every client shows, and the events that change it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{LocalPlayer, Output, OutputId, Playback, Profile, ProfileId, Searches, Volume};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Everything at once, for a client that just connected.
    Snapshot {
        outputs: Vec<Output>,
        profiles: Vec<Profile>,
        /// `None` where Otonari cannot play itself, such as on a server.
        #[serde(default)]
        local: Option<LocalPlayer>,
        #[serde(default)]
        searches: Searches,
        /// The engine's Unix time in milliseconds, for clients whose clock differs.
        now_ms: u64,
    },
    OutputChanged {
        output: Output,
    },
    OutputGone {
        output: OutputId,
    },
    PlaybackChanged {
        output: OutputId,
        playback: Playback,
    },
    VolumeChanged {
        output: OutputId,
        volume: Volume,
        muted: bool,
    },
    ProfilesChanged {
        profiles: Vec<Profile>,
    },
    /// Whoever shows the queue asks for it again.
    QueueChanged {
        output: OutputId,
    },
    LocalChanged {
        local: Option<LocalPlayer>,
    },
    SearchesChanged {
        searches: Searches,
    },
    /// From a newer engine. Changes nothing.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    outputs: BTreeMap<OutputId, Output>,
    profiles: BTreeMap<ProfileId, Profile>,
    local: Option<LocalPlayer>,
    searches: Searches,
}

impl State {
    pub const fn outputs(&self) -> &BTreeMap<OutputId, Output> {
        &self.outputs
    }

    pub const fn profiles(&self) -> &BTreeMap<ProfileId, Profile> {
        &self.profiles
    }

    pub const fn local(&self) -> Option<&LocalPlayer> {
        self.local.as_ref()
    }

    /// What was searched for in the web app, on any device.
    pub const fn searches(&self) -> &Searches {
        &self.searches
    }

    pub fn snapshot(&self, now_ms: u64) -> Event {
        Event::Snapshot {
            outputs: self.outputs.values().cloned().collect(),
            profiles: self.profiles.values().cloned().collect(),
            local: self.local.clone(),
            searches: self.searches.clone(),
            now_ms,
        }
    }

    /// The state after `event`. Events about an output that is not known are ignored: they can
    /// arrive after it is gone.
    #[must_use]
    pub fn apply(self, event: Event) -> Self {
        match event {
            Event::Snapshot {
                outputs,
                profiles,
                local,
                searches,
                ..
            } => Self {
                local,
                searches,
                outputs: outputs
                    .into_iter()
                    .map(|output| (output.id.clone(), output))
                    .collect(),
                profiles: by_id(profiles),
            },
            Event::OutputChanged { output } => {
                let mut outputs = self.outputs;
                outputs.insert(output.id.clone(), output);
                Self { outputs, ..self }
            }
            Event::OutputGone { output } => {
                let mut outputs = self.outputs;
                outputs.remove(&output);
                Self { outputs, ..self }
            }
            Event::PlaybackChanged { output, playback } => {
                self.update(&output, |old| Output { playback, ..old })
            }
            Event::VolumeChanged {
                output,
                volume,
                muted,
            } => self.update(&output, |old| Output {
                volume,
                muted,
                ..old
            }),
            Event::ProfilesChanged { profiles } => Self {
                profiles: by_id(profiles),
                ..self
            },
            Event::LocalChanged { local } => Self { local, ..self },
            Event::SearchesChanged { searches } => Self { searches, ..self },
            Event::QueueChanged { .. } | Event::Unknown => self,
        }
    }

    /// The output that decides what `id` plays: its group's leader, or itself. While rooms are
    /// being regrouped they can point at each other, and then each stands alone.
    pub fn leader(&self, id: &OutputId) -> Option<&Output> {
        let start = self.outputs.get(id)?;
        let mut leader = start;
        for _ in 0..self.outputs.len() {
            match leader.follows.as_ref().and_then(|id| self.outputs.get(id)) {
                Some(next) => leader = next,
                None => return Some(leader),
            }
        }
        Some(start)
    }

    /// The loudest `id` may play: the lower limit of the profile the room belongs to and the
    /// profile that plays there now.
    pub fn volume_cap(&self, id: &OutputId) -> Option<Volume> {
        let room = self.outputs.get(id)?.default_profile.as_ref();
        let playing = self.leader(id)?.playback.profile.as_ref();
        [room, playing]
            .into_iter()
            .flatten()
            .filter_map(|profile| self.profiles.get(profile)?.volume_cap)
            .min()
    }

    fn update(self, id: &OutputId, change: impl FnOnce(Output) -> Output) -> Self {
        let mut outputs = self.outputs;
        if let Some(old) = outputs.remove(id) {
            outputs.insert(id.clone(), change(old));
        }
        Self { outputs, ..self }
    }
}

fn by_id(profiles: Vec<Profile>) -> BTreeMap<ProfileId, Profile> {
    profiles
        .into_iter()
        .map(|profile| (profile.id.clone(), profile))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Status;

    fn room(name: &str) -> OutputId {
        format!("sonos:{name}").parse().unwrap()
    }

    fn household(follows: &[(&str, Option<&str>)]) -> State {
        follows
            .iter()
            .fold(State::default(), |state, (name, leader)| {
                state.apply(Event::OutputChanged {
                    output: Output {
                        follows: leader.map(room),
                        ..Output::new(room(name), *name)
                    },
                })
            })
    }

    fn leader(state: &State, name: &str) -> String {
        state.leader(&room(name)).unwrap().name.clone()
    }

    fn profile(id: &str, cap: Option<u8>) -> Profile {
        Profile {
            id: id.parse().unwrap(),
            name: id.into(),
            has_sonos: true,
            has_spotify: false,
            login_until: None,
            volume_cap: cap.map(Volume::new),
        }
    }

    fn playing(name: &str, profile: &str) -> Event {
        Event::PlaybackChanged {
            output: room(name),
            playback: Playback {
                status: Status::Playing,
                profile: Some(profile.parse().unwrap()),
                ..Playback::default()
            },
        }
    }

    #[test]
    fn events_change_only_their_output() {
        let state = household(&[("office", None), ("kitchen", None)])
            .apply(Event::VolumeChanged {
                output: room("office"),
                volume: Volume::new(30),
                muted: true,
            })
            .apply(playing("office", "sam"));
        let office = &state.outputs()[&room("office")];
        assert_eq!((office.volume, office.muted), (Volume::new(30), true));
        assert_eq!(office.playback.status, Status::Playing);
        assert_eq!(state.outputs()[&room("kitchen")].volume, Volume::default());
    }

    #[test]
    fn a_leader_is_found_in_any_order() {
        let state = household(&[("bath", Some("kitchen")), ("kitchen", Some("office"))]);
        assert_eq!(leader(&state, "bath"), "kitchen");
        let state = state.apply(Event::OutputChanged {
            output: Output::new(room("office"), "office"),
        });
        assert_eq!(leader(&state, "bath"), "office");
        assert_eq!(leader(&state, "office"), "office");
        let state = state.apply(Event::OutputGone {
            output: room("office"),
        });
        assert_eq!(leader(&state, "kitchen"), "kitchen");
    }

    #[test]
    fn rooms_in_a_circle_stand_alone() {
        let state = household(&[("a", Some("b")), ("b", Some("c")), ("c", Some("a"))]);
        for name in ["a", "b", "c"] {
            assert_eq!(leader(&state, name), name);
        }
        assert_eq!(leader(&household(&[("a", Some("a"))]), "a"), "a");
    }

    #[test]
    fn the_lowest_limit_applies_to_the_whole_group() {
        let state = household(&[("office", None), ("kids", Some("office"))]).apply(
            Event::ProfilesChanged {
                profiles: vec![profile("sam", None), profile("kids", Some(25))],
            },
        );
        assert_eq!(state.volume_cap(&room("office")), None);
        let state = state.apply(playing("office", "kids"));
        assert_eq!(state.volume_cap(&room("office")), Some(Volume::new(25)));
        assert_eq!(state.volume_cap(&room("kids")), Some(Volume::new(25)));

        let bedroom = Output {
            default_profile: Some("kids".parse().unwrap()),
            ..Output::new(room("kids"), "kids")
        };
        let state = state
            .apply(Event::OutputChanged { output: bedroom })
            .apply(playing("kids", "sam"));
        assert_eq!(state.volume_cap(&room("kids")), Some(Volume::new(25)));
    }

    #[test]
    fn late_events_are_ignored() {
        let state = household(&[("office", None)]);
        let after = state.clone().apply(playing("attic", "sam"));
        assert_eq!(after, state);
        assert!(after.leader(&room("attic")).is_none());
        assert!(after.volume_cap(&room("attic")).is_none());
    }

    #[test]
    fn a_snapshot_survives_json() {
        let mut searches = Searches::default();
        searches.remember(&"kids".parse().unwrap(), "fox");
        let state = household(&[("office", None), ("kitchen", Some("office"))])
            .apply(Event::ProfilesChanged {
                profiles: vec![profile("kids", Some(25))],
            })
            .apply(Event::SearchesChanged { searches });
        let json = serde_json::to_string(&state.snapshot(1_000)).unwrap();
        assert!(json.contains(r#""event":"snapshot""#));
        assert_eq!(
            State::default().apply(serde_json::from_str(&json).unwrap()),
            state
        );
    }

    #[test]
    fn a_newer_engine_does_not_break_an_older_client() {
        let event = serde_json::from_str(r#"{"event":"lights_changed","color":"red"}"#).unwrap();
        assert_eq!(event, Event::Unknown);
        let state = household(&[("office", None)]);
        assert_eq!(state.clone().apply(event), state);
    }
}
