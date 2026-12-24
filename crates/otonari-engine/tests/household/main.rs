//! Runs the engine in a fake household: two rooms, two Spotify accounts, a phone and a
//! computer.

mod computer;
#[path = "../../../otonari-soloist/tests/fake/mod.rs"]
mod fake;
mod limits;
mod phones;
mod restarts;
mod rooms;
mod timing;
mod world;
