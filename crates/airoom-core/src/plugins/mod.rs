mod agent_tools;
mod capabilities;
mod dispatcher;
mod legacy_serial;
use capabilities::Capabilities;
pub use dispatcher::PanelRequest;
mod catalog;
pub(crate) mod contributions;
mod package;
mod resources;
mod rpc;
mod services;
mod sources;
use sources::Source;
pub mod workflow;

use crate::error::{AiRoomError, Result};
use crate::models::RuntimeEvent;
use catalog::{valid_id, version, Catalog};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::broadcast;

type Slot = Arc<Mutex<Option<rpc::Worker>>>;

fn invalid(detail: &str) -> AiRoomError {
    AiRoomError::InvalidInput(detail.into())
}

fn files(id: &str, meta: &Value) -> Result<Vec<String>> {
    if meta["panelApi"] != 2 {
        return Err(invalid(
            "Unsupported panel API. Install a panel API 2 package",
        ));
    }
    let mut names = BTreeSet::from([
        "panel.js".to_owned(),
        format!("airoom-plugin-{id}{}", std::env::consts::EXE_SUFFIX),
    ]);
    let assets: Vec<String> = serde_json::from_value(meta["packageAssets"].clone())
        .map_err(|_| invalid("Invalid extension assets"))?;
    if !valid_id(id)
        || assets.len() > 32
        || assets.iter().any(|name| {
            !package::valid_file(name) || name == "plugin.json" || !names.insert(name.clone())
        })
        || !meta["sha256"].as_object().is_some_and(|hashes| {
            hashes.len() == names.len() && names.iter().all(|name| hashes.contains_key(name))
        })
    {
        return Err(invalid("Invalid extension assets"));
    }
    Ok(names.into_iter().collect())
}

fn manifest(dir: &Path, id: &str) -> Result<Value> {
    read_manifest(dir, id, Source::read(dir)?.as_ref())
}

fn read_manifest(dir: &Path, id: &str, source: Option<&Source>) -> Result<Value> {
    verified_manifest(dir, id, source).map(|(meta, _)| meta)
}

fn verified_manifest(
    dir: &Path,
    id: &str,
    source: Option<&Source>,
) -> Result<(Value, Capabilities)> {
    let path = dir.join("plugin.json");
    if !path.symlink_metadata()?.is_file() || path.metadata()?.len() > 65536 {
        return Err(invalid("Invalid plugin metadata"));
    }
    let raw = fs::read(path)?;
    let m: Value = if let Some(source) = source {
        source.verify(id, &raw)?
    } else {
        catalog::signed(&raw)?
    };
    if m["id"] != id || !catalog::compatible(&m) || version(&m).is_err() {
        return Err(invalid("Incompatible extension package"));
    }
    if ["title", "description"]
        .iter()
        .any(|k| !m[*k].is_null() && !m[*k].is_string())
    {
        return Err(invalid("Invalid extension description"));
    }
    files(id, &m)?;
    let caps = Capabilities::parse(id, &m, source.is_none_or(Source::official))?;
    Ok((m, caps))
}

fn verify(dir: &Path, id: &str) -> Result<()> {
    let m = manifest(dir, id)?;
    for name in files(id, &m)? {
        let path = dir.join(&name);
        if !path.symlink_metadata()?.is_file() {
            return Err(invalid("Invalid extension file"));
        }
        let mut file = fs::File::open(&path)?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash)?;
        if m["sha256"][&name] != format!("{:x}", hash.finalize()) {
            return Err(invalid("Extension checksum mismatch"));
        }
    }
    Ok(())
}

fn enabled_dir(root: &Path, id: &str) -> Option<PathBuf> {
    enabled_path(root, id).filter(|dir| manifest(dir, id).is_ok())
}

fn enabled_path(root: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let dir = root.join("plugins").join(id);
    (dir.symlink_metadata().ok()?.is_dir()
        && !dir.join("disabled").exists()
        && dir.join("generation").is_file())
    .then_some(dir)
}

fn checked_asset(dir: &Path, id: &str, name: &str) -> Result<String> {
    let contents = fs::read_to_string(dir.join(name))?;
    if manifest(dir, id)?["sha256"][name] != format!("{:x}", Sha256::digest(contents.as_bytes())) {
        return Err(invalid("Extension resource checksum mismatch"));
    }
    Ok(contents)
}

struct Inner {
    root: PathBuf,
    events: broadcast::Sender<RuntimeEvent>,
    slots: dashmap::DashMap<String, Slot>,
    shutting_down: AtomicBool,
}

#[derive(Clone)]
pub struct PluginHost(Arc<Inner>);
impl PluginHost {
    pub fn new(root: &Path, events: broadcast::Sender<RuntimeEvent>) -> Self {
        let host = Self(Arc::new(Inner {
            root: root.into(),
            events,
            slots: Default::default(),
            shutting_down: AtomicBool::new(false),
        }));
        let weak = Arc::downgrade(&host.0);
        // A desktop and a headless server can share the same extension directory.
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let Some(inner) = weak.upgrade() else { break };
            if inner.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            for entry in inner.slots.iter() {
                let (id, slot) = entry.pair();
                if let Ok(mut guard) = slot.try_lock() {
                    if let Some(worker) = guard.as_ref() {
                        if !enabled_dir(&inner.root, id).is_some_and(|dir| worker.matches(&dir)) {
                            guard.take();
                        }
                    }
                }
            }
        });
        host
    }

    /// Stop all active plugin workers and prevent new ones from starting.
    pub fn shutdown(&self) {
        self.0.shutting_down.store(true, Ordering::SeqCst);
        let slots: Vec<Slot> = self
            .0
            .slots
            .iter()
            .map(|entry| entry.value().clone())
            .collect();
        let mut pending = Vec::new();
        for slot in slots {
            let busy = match slot.try_lock() {
                Ok(mut guard) => {
                    guard.take();
                    false
                }
                Err(std::sync::TryLockError::WouldBlock) => true,
                Err(std::sync::TryLockError::Poisoned(mut err)) => {
                    err.get_mut().take();
                    false
                }
            };
            if busy {
                pending.push(slot);
            }
        }
        if !pending.is_empty() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while !pending.is_empty() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(20));
                pending.retain(|slot| match slot.try_lock() {
                    Ok(mut guard) => {
                        guard.take();
                        false
                    }
                    Err(std::sync::TryLockError::WouldBlock) => true,
                    Err(std::sync::TryLockError::Poisoned(mut err)) => {
                        err.get_mut().take();
                        false
                    }
                });
            }
        }
        self.0.slots.clear();
    }
    fn slot(&self, id: &str) -> Result<Slot> {
        if !valid_id(id) {
            return Err(invalid("Invalid extension id"));
        }
        Ok(self.0.slots.entry(id.to_owned()).or_default().clone())
    }
    pub fn enabled(&self, id: &str) -> bool {
        enabled_dir(&self.0.root, id).is_some()
    }

    pub(crate) fn check_workspace_records(&self, id: &str, generation: &str) -> Result<()> {
        let dir = enabled_dir(&self.0.root, id).ok_or_else(|| invalid("Extension unavailable"))?;
        if fs::read_to_string(dir.join("generation"))? != generation
            || Source::read(&dir)?.is_some_and(|s| !s.allows_workspace_records())
        {
            return Err(invalid("Extension changed or lacks workspace access"));
        }
        Ok(())
    }

    fn local(&self, id: &str) -> Option<Value> {
        read_manifest(&self.0.root.join("plugin-catalog").join(id), id, None).ok()
    }

    fn remote_candidate(&self, id: &str) -> Option<(String, Value)> {
        if !valid_id(id) {
            return None;
        }
        let mut catalog = Catalog::cached(&self.0.root);
        let candidate = catalog.items.remove(id)?;
        if self
            .local(id)
            .is_some_and(|local| version(&local).unwrap() >= version(&candidate).unwrap())
        {
            return None;
        }
        Some((catalog.tag, candidate))
    }

    pub fn list(&self) -> Value {
        let catalog = Catalog::cached(&self.0.root);
        let mut ids = catalog.items.keys().cloned().collect::<BTreeSet<_>>();
        for base in ["plugins", "plugin-catalog"] {
            for entry in fs::read_dir(self.0.root.join(base))
                .into_iter()
                .flatten()
                .flatten()
            {
                let id = entry.file_name().to_string_lossy().into_owned();
                if valid_id(&id)
                    && entry.path().join("plugin.json").is_file()
                    && (base == "plugins" || self.local(&id).is_some())
                {
                    ids.insert(id);
                }
            }
        }
        let rows = ids.into_iter().map(|id| {
            let dir = self.0.root.join("plugins").join(&id);
            let installed = dir.join("plugin.json").exists();
            let current = manifest(&dir, &id).ok();
            let source = Source::read(&dir).ok().flatten();
            let local = self.local(&id).filter(|_| source.is_none());
            let remote = catalog.items.get(&id).filter(|_| source.is_none());
            let latest = local.iter().chain(remote).max_by_key(|v| version(v).ok());
            let meta = latest.or(current.as_ref());
            let displayed = if installed { current.as_ref() } else { latest };
            let upgrade = latest.zip(current.as_ref())
                .is_some_and(|(a,b)| version(a).unwrap() > version(b).unwrap());
            let mut row = json!({
                "id": id, "panelProtocol": 1, "installed": installed, "enabled": self.enabled(&id),
                "available": latest.is_some(), "version": displayed.map(|v| &v["version"]),
                "latest": latest.map(|v| &v["version"]), "upgrade": upgrade,
                "generation": fs::read_to_string(dir.join("generation")).ok(),
                "title": meta.map(|v| &v["title"]), "description": meta.map(|v| &v["description"]),
                "locales": meta.map(|v| &v["locales"]), "icon": meta.map(|v| &v["icon"]),
                "source": source, "remote": remote.is_some(), "incompatible": installed && current.is_none()
            });
            if let Some(p) = self.profile(&id) {
                row["bmad"] = json!({"stages":p.stages, "checks":p.checks, "workflow":p.workflow, "team":p.team, "tracks":p.tracks,
                    "sharedInputs":p.shared_inputs,"regeneratePlacement":p.regenerate_placement,"scopedMcp":p.scoped_mcp,
                    "skills":crate::skills::contribution_info(&id, &p.skills)});
            }
            row
        });
        Value::Array(rows.collect())
    }

    pub fn manage(&self, id: &str, action: &str) -> Result<Value> {
        self.apply(id, action, None, None, None)
    }

    fn apply(
        &self,
        id: &str,
        action: &str,
        archive: Option<Vec<u8>>,
        expected: Option<Value>,
        origin: Option<Source>,
    ) -> Result<Value> {
        if !valid_id(id) {
            return Err(invalid("Invalid plugin id"));
        }
        if self.0.shutting_down.load(Ordering::SeqCst) {
            return Err(invalid("Runtime is shutting down"));
        }
        let root = self.0.root.join("plugins");
        let target = root.join(id);
        if action == "panel" {
            if !self.enabled(id) {
                return Err(invalid("Extension disabled"));
            }
            return Ok(json!({"code":checked_asset(&target,id,"panel.js")?,
                "manifest":fs::read_to_string(target.join("plugin.json"))?}));
        }
        if !target.exists() && action != "install" {
            return Err(invalid("Extension not installed"));
        }
        fs::create_dir_all(&root)?;
        if !root.symlink_metadata()?.is_dir() {
            return Err(invalid("Invalid extension root"));
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("install.lock"))?;
        lock.lock()?;
        if action == "install" && archive.is_none() && self.local(id).is_none() {
            return Err(invalid("No compatible installation source"));
        }
        let slot = self.slot(id)?;
        let mut worker = slot
            .try_lock()
            .map_err(|_| invalid("Extension busy, retry after the current operation"))?;
        match action {
            "install" | "upgrade" => {
                let upgrading = action == "upgrade";
                if target.exists() != upgrading {
                    return Err(invalid("Installed state changed. Refresh extensions"));
                }
                let source = self.0.root.join("plugin-catalog").join(id);
                let stage = tempfile::tempdir_in(&root)?;
                if let Some(bytes) = archive {
                    package::extract(id, &bytes, stage.path())?;
                } else {
                    let meta = read_manifest(&source, id, None)?;
                    for name in files(id, &meta)?.into_iter().chain(["plugin.json".into()]) {
                        let from = source.join(&name);
                        if !from.symlink_metadata()?.is_file() {
                            return Err(invalid("Invalid extension package"));
                        }
                        fs::copy(from, stage.path().join(name))?;
                    }
                }
                let previous = Source::read(&target)?;
                if upgrading && !Source::same_publisher(previous.as_ref(), origin.as_ref()) {
                    return Err(invalid("Extension source or signing key changed. Uninstall before switching sources"));
                }
                if let Some(origin) = &origin {
                    if !upgrading
                        && !origin.official()
                        && (self.local(id).is_some()
                            || Catalog::cached(&self.0.root).items.contains_key(id))
                    {
                        return Err(invalid("This extension ID belongs to the official catalog"));
                    }
                    fs::write(
                        stage.path().join("source.json"),
                        serde_json::to_vec(origin)?,
                    )?;
                }
                let next = manifest(stage.path(), id)?;
                if expected.is_some_and(|item| item["version"] != next["version"]) {
                    return Err(invalid("Catalog version mismatch"));
                }
                if upgrading {
                    if !target.symlink_metadata()?.is_dir()
                        || !target.join("generation").is_file()
                        || version(&next)? <= version(&manifest(&target, id)?)?
                    {
                        return Err(invalid("Upgrade requires a newer compatible version"));
                    }
                    if target.join("disabled").exists() {
                        fs::File::create_new(stage.path().join("disabled"))?;
                    }
                }
                verify(stage.path(), id)?;
                fs::write(
                    stage.path().join("generation"),
                    uuid::Uuid::new_v4().to_string(),
                )?;
                drop(rpc::Worker::launch(
                    stage.path(),
                    id,
                    self.0.events.clone(),
                )?);
                if upgrading {
                    package::exchange(stage.path(), &target)?;
                    worker.take();
                } else {
                    fs::rename(stage.path(), &target)?;
                }
            }
            "enable" => {
                if !target.symlink_metadata()?.is_dir()
                    || !target.join("generation").symlink_metadata()?.is_file()
                    || !target.join("plugin.json").symlink_metadata()?.is_file()
                {
                    return Err(invalid("Invalid extension directory"));
                }
                verify(&target, id)?;
                if target.join("disabled").exists() {
                    fs::write(target.join("generation"), uuid::Uuid::new_v4().to_string())?;
                    drop(rpc::Worker::launch(&target, id, self.0.events.clone())?);
                    fs::remove_file(target.join("disabled"))?;
                }
            }
            "disable" | "uninstall" => {
                if !target.symlink_metadata()?.is_dir()
                    || !target.join("generation").symlink_metadata()?.is_file()
                    || !target.join("plugin.json").symlink_metadata()?.is_file()
                {
                    return Err(invalid("Invalid extension directory"));
                }
                if !target.join("disabled").exists() {
                    fs::File::create_new(target.join("disabled"))?;
                }
                worker.take();
                if action == "uninstall" {
                    let retired = tempfile::tempdir_in(&root)?;
                    fs::rename(&target, retired.path().join(id))?;
                    retired.close()?;
                }
            }
            _ => return Err(invalid("Unsupported extension action")),
        }
        Ok(self.list())
    }

    pub(crate) fn call<T: DeserializeOwned>(
        &self,
        id: &str,
        method: &str,
        params: Value,
    ) -> Result<T> {
        self.call_generation(id, None, method, params)
    }

    pub(crate) fn call_generation<T: DeserializeOwned>(
        &self,
        id: &str,
        generation: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<T> {
        if self.0.shutting_down.load(Ordering::SeqCst) {
            return Err(invalid("Runtime is shutting down"));
        }
        let handle = self.slot(id)?;
        let mut slot = handle
            .lock()
            .map_err(|_| invalid("Extension unavailable"))?;
        let Some(dir) = enabled_dir(&self.0.root, id) else {
            slot.take();
            return Err(invalid(&format!("Enable the {id} extension first")));
        };
        if let Some(expected) = generation {
            if fs::read_to_string(dir.join("generation"))? != expected {
                return Err(invalid("Extension changed. Refresh the panel"));
            }
        }
        if slot
            .as_mut()
            .is_some_and(|w| !w.alive() || !w.matches(&dir))
        {
            slot.take();
        }
        if slot.is_none() {
            verify(&dir, id)?;
            *slot = Some(rpc::Worker::launch(&dir, id, self.0.events.clone())?);
        }
        let worker = slot.as_mut().unwrap();
        if generation.is_some_and(|g| g != worker.generation()) {
            return Err(invalid("Extension generation changed"));
        }
        if method != "query" && method != "agent" {
            if let Some(ws) = params["workspace"].as_str() {
                worker.bind_workspace(ws);
            }
        }
        let change = worker.resources.check(method, &params)?;
        let reply = match worker.call(method, params) {
            Ok(reply) => reply,
            Err(err) => {
                slot.take();
                return Err(err);
            }
        };
        if let Some(err) = reply["error"]["message"].as_str() {
            return Err(if id == "serial" {
                AiRoomError::Serial(err.trim_start_matches("Serial port error: ").into())
            } else {
                AiRoomError::Other(err.into())
            });
        }
        if !reply.is_object() || reply.get("error").is_some() || reply.get("result").is_none() {
            slot.take();
            return Err(invalid("Invalid extension response"));
        }
        if let Some(change) = change {
            worker.resources.commit(change);
        }
        Ok(serde_json::from_value(reply["result"].clone())?)
    }

    async fn request<T: DeserializeOwned + Send + 'static>(
        &self,
        id: &'static str,
        method: &'static str,
        params: Value,
    ) -> Result<T> {
        let host = self.clone();
        tokio::task::spawn_blocking(move || host.call(id, method, params))
            .await
            .map_err(|_| invalid("Extension task failed"))?
    }
}
