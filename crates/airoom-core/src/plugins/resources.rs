use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Exclusive {
    pub acquire: String,
    pub key: String,
    pub release: String,
}

impl Exclusive {
    pub fn valid(&self, caps: &Capabilities) -> bool {
        caps.release.is_some()
            && self.acquire != self.release
            && caps
                .methods
                .get(&self.acquire)
                .is_some_and(|fields| fields.contains(&self.key))
            && caps.methods.get(&self.release).is_some_and(Vec::is_empty)
    }
}

pub(super) enum Change {
    Acquire(String, String),
    Release(String),
}

// All changes are serialized with the worker RPC and committed only on success.
#[derive(Default)]
pub(super) struct Resources {
    policy: Option<Exclusive>,
    keys: BTreeMap<String, String>,
}

impl Resources {
    pub fn new(policy: Option<Exclusive>) -> Self {
        Self {
            policy,
            keys: BTreeMap::new(),
        }
    }

    pub fn check(&self, method: &str, params: &Value) -> Result<Option<Change>> {
        let Some(policy) = self.policy.as_ref() else {
            return Ok(None);
        };
        if method != policy.acquire && method != policy.release {
            return Ok(None);
        }
        let ws = params["workspace"]
            .as_str()
            .ok_or_else(|| invalid("Missing resource owner"))?;
        if method == policy.release {
            return Ok(Some(Change::Release(ws.into())));
        }
        let key = params[&policy.key]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 512)
            .ok_or_else(|| invalid("Missing resource key"))?;
        if self.keys.get(ws).is_some_and(|current| current != key)
            || self
                .keys
                .iter()
                .any(|(owner, value)| owner != ws && value == key)
        {
            return Err(invalid("Resource busy. Release the current resource first"));
        }
        Ok(Some(Change::Acquire(ws.into(), key.into())))
    }

    pub fn commit(&mut self, change: Change) {
        match change {
            Change::Acquire(ws, key) => {
                self.keys.insert(ws, key);
            }
            Change::Release(ws) => {
                self.keys.remove(&ws);
            }
        }
    }
}
