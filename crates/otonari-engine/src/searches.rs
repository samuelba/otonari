//! What was searched for, so that every device can offer it again.

use otonari_core::{Event, ProfileId, Searches};

use crate::EngineError;
use crate::engine::{Engine, Shared, lock};

impl Engine {
    pub fn keep_search(&self, profile: &ProfileId, text: &str) -> Result<(), EngineError> {
        self.shared.change_searches(|searches| {
            self.shared.person(profile)?;
            Ok(searches.remember(profile, text))
        })
    }

    pub fn forget_search(&self, profile: &ProfileId, text: &str) -> Result<(), EngineError> {
        self.shared.change_searches(|searches| {
            self.shared.person(profile)?;
            Ok(searches.remove(profile, text))
        })
    }
}

impl Shared {
    /// Saves changed searches, and tells everybody only if that worked. `change` returns whether it
    /// did anything.
    pub fn change_searches(
        &self,
        change: impl FnOnce(&mut Searches) -> Result<bool, EngineError>,
    ) -> Result<(), EngineError> {
        let mut searches = lock(&self.searches);
        let mut new = searches.clone();
        if change(&mut new)? {
            self.store.save_searches(&new)?;
            searches.clone_from(&new);
            self.publish(|_| vec![Event::SearchesChanged { searches: new }]);
        }
        Ok(())
    }
}
