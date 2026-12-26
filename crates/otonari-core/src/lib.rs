//! What every part of Otonari agrees on: outputs, profiles, media, commands and state. No I/O, so it
//! also compiles to WebAssembly.

pub mod api;
pub mod catalog;
pub mod client;
pub mod command;
pub mod local;
pub mod media;
pub mod output;
pub mod playback;
pub mod profile;
pub mod searches;
pub mod state;
pub mod volume;

pub use catalog::{
    Answer, Edit, Entry, InvalidPlaylistName, Mood, Order, Page, Period, PlaylistChange,
    PlaylistName, Query, Queue, SearchResults, Step,
};
pub use command::{Action, Command, InvalidCommand, MediaList, PlayMode, Within};
pub use local::{LocalPlayer, LocalStage};
pub use media::{MediaKind, MediaUri};
pub use output::{DeviceId, InvalidOutputId, Output, OutputId};
pub use playback::{Cause, Item, Playback, Repeat, Status, Trouble};
pub use profile::{InvalidProfileId, Profile, ProfileId};
pub use searches::Searches;
pub use state::{Event, State};
pub use volume::{InvalidVolume, Volume};
