use super::*;
use crate::bmad::{Flow, Stage, Task};
use serde::{Deserialize, Serialize};

mod hardware;
pub(crate) use hardware::review_page;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub plugin: String,
    pub path: String,
    pub revision: String,
    pub checks: Vec<String>,
    #[serde(default)]
    pub inputs: String,
    #[serde(default)]
    pub propose: bool,
    #[serde(default)]
    pub planning_access: bool,
}

impl Link {
    pub(crate) fn allows(&self, stage: Stage) -> bool {
        matches!(stage, Stage::Build | Stage::Test | Stage::Review)
            || self.planning_access
                && matches!(stage, Stage::Analyze | Stage::Specialist(_) | Stage::Plugin(_) | Stage::Design)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Binding {
    #[serde(skip)]
    pub generation: String,
    pub root_id: String,
    pub package: String,
    pub path: String,
    pub revision: String,
    pub batch: Option<String>,
    pub round: usize,
    pub pending: Option<Pending>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub plan: Value,
    pub call: String,
    pub preview: Option<Preview>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preview {
    pub id: String,
    pub project: String,
    pub generation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub task_revision: u64,
    pub round: usize,
    pub stage: Stage,
    pub member: String,
    pub plugin: String,
    pub version: String,
    pub package: String,
    pub generation: String,
    pub root_id: String,
    pub path: String,
    pub revision: String,
    pub inputs: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input_snapshot: String,
    pub checks: Vec<String>,
    pub outcome: Outcome,
    pub result: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Clear,
    Findings,
    Incomplete,
    Unavailable,
    Published,
}

pub(crate) fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn root_id(root: &Path) -> Result<String> {
    if !root.is_dir() {
        return Err(invalid("工作树不可用 / Worktree unavailable"));
    }
    let path = root.canonicalize()?;
    let mut key = path.as_os_str().as_encoded_bytes().to_vec();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = path.metadata()?;
        key.extend(meta.dev().to_le_bytes());
        key.extend(meta.ino().to_le_bytes());
    }
    Ok(digest(key))
}

impl Task {
    pub(crate) fn binding(&self) -> Result<(&Link, &Binding)> {
        self.spec
            .extension
            .as_ref()
            .zip(self.extension_state.as_ref())
            .ok_or_else(|| invalid("Missing task extension binding"))
    }

    pub(crate) fn last_check(&self, stage: Stage) -> Option<&Record> {
        let (link, state) = self.binding().ok()?;
        let index = self.spec.stages().iter().position(|s| *s == stage)?;
        let member = self.spec.members.get(index)?;
        self.extension_records.iter().rev().find(|r| {
            r.task_revision == self.revision
                && r.round == state.round
                && r.stage == stage
                && r.member == *member
                && r.plugin == link.plugin
                && r.package == state.package
                && r.path == state.path
                && r.revision == state.revision
                && r.root_id == state.root_id
                && r.inputs == digest(&link.inputs)
                && r.checks == link.checks
        })
    }

    pub(crate) fn verify_delivery(&self) -> Result<()> {
        let (link, state) = self.binding()?;
        if link.propose
            && !self.extension_records.iter().any(|r| {
                r.task_revision == self.revision
                    && r.round == state.round
                    && r.outcome == Outcome::Published
                    && r.package == state.package
                    && r.root_id == state.root_id
                    && r.result["project"] == state.path
                    && r.result["revision"] == state.revision
            })
        {
            return Err(invalid("Missing approved design copy"));
        }
        for stage in [Stage::Test, Stage::Review] {
            if stage == Stage::Test && self.spec.flow == Flow::Review {
                continue;
            }
            if !self.last_check(stage).is_some_and(|r| {
                r.outcome == Outcome::Clear
                    || (self.spec.flow == Flow::Review && r.outcome != Outcome::Unavailable)
            }) {
                return Err(invalid(
                    "缺少本轮有效复验 / Required verification missing for this revision",
                ));
            }
        }
        Ok(())
    }
}
