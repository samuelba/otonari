//! Lets music that is being prepared follow what people choose meanwhile.

use std::future::{Future, pending};

/// Whoever has music start, and may change their mind while it is being prepared.
pub trait Cue: Send + Sync {
    /// Whether it may be heard.
    fn is_wanted(&self) -> bool;
    /// Whether other music was chosen since. The rest of this one is then left out.
    fn is_replaced(&self) -> bool {
        false
    }
    /// Until `is_replaced`.
    fn replaced(&self) -> impl Future<Output = ()> + Send {
        pending()
    }
    /// The music plays, or would if it was still wanted.
    fn started(&mut self);
}

/// Always wanted.
impl Cue for () {
    fn is_wanted(&self) -> bool {
        true
    }

    fn started(&mut self) {}
}
