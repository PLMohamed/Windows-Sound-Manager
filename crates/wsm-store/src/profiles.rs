//! Routing profiles.

use serde::{Deserialize, Serialize};

use wsm_core::{ProfileId, Route};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub routes: Vec<Route>,
    /// Automatically apply this profile when it matches a connected device set.
    pub auto_apply: bool,
}

impl Profile {
    #[must_use]
    pub fn new(id: ProfileId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            routes: Vec::new(),
            auto_apply: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileCollection {
    pub profiles: Vec<Profile>,
    pub active: Option<ProfileId>,
}

impl ProfileCollection {
    #[must_use]
    pub fn active(&self) -> Option<&Profile> {
        let active = self.active?;
        self.profiles.iter().find(|profile| profile.id == active)
    }

    pub fn upsert(&mut self, profile: Profile) {
        if let Some(existing) = self
            .profiles
            .iter_mut()
            .find(|existing| existing.id == profile.id)
        {
            *existing = profile;
        } else {
            self.profiles.push(profile);
        }
    }
}
