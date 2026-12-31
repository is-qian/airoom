use super::*;
use crate::bmad::{invalid, Flow, Stage, Status, Task};
use crate::plugins::workflow::{review_page, root_id, Outcome, Preview};
use serde_json::json;

pub(crate) struct ScopedQuery<'a> {
    pub host: &'a RoomOrchestrator,
    pub task: &'a Task,
    pub agent: &'a Agent,
}

impl ScopedQuery<'_> {
    fn current_root(&self) -> Result<PathBuf> {
        let task = self.task;
        let (_, state) = task.binding()?;
        let room = self
            .host
            .db
            .get_room(&task.room_id)?
            .ok_or_else(|| invalid("Room removed"))?;
        let current = self
            .host
            .db
            .get_agent(&self.agent.id)?
            .ok_or_else(|| invalid("Member removed"))?;
        let root = self.host.extension_root(&room)?;
        if state.generation != self.host.plugins.active_profile(task)?.generation
            || !current.can_use_fs
            || current.provider_id != self.agent.provider_id
            || !room.member_ids.contains(&current.id)
            || task.spec.members[task.step] != current.id
            || root_id(&root)? != state.root_id
            || room.is_paused
            || !self
                .host
                .db
                .bmad_tasks(&task.room_id)?
                .first()
                .is_some_and(|t| {
                    t.id == task.id
                        && t.version == task.version
                        && t.status == Status::Running
                        && t.step == task.step
                })
        {
            return Err(invalid(
                "任务或授权已变化 / Task context or permission changed",
            ));
        }
        Ok(root)
    }

    pub(crate) async fn query(&self, args: &Value) -> Result<String> {
        let request = self.task.scoped_request(args)?;
        let (link, state) = self.task.binding()?;
        let root = self.current_root()?;
        let plugins = &self.host.plugins;
        let output = if request["action"] == "review" {
            if let Some(record) = self.task.last_check(self.task.stage()) {
                let inspect = json!({"action":"inspect","path":state.path,"revision":state.revision});
                plugins.scoped_call::<String>(&link.plugin, &state.generation, "agent",
                    json!({"root":root,"request":inspect})).await?;
                review_page(&record.result, &request)?
            } else {
                let report = plugins.scoped_call(&link.plugin, &state.generation, "query",
                    json!({"root":root,"room":self.task.room_id,"request":request})).await?;
                review_page(&report, &request)?
            }
        } else {
            plugins.scoped_call(&link.plugin, &state.generation, "agent",
                json!({"root":root,"request":request})).await?
        };
        self.current_root()?;
        Ok(output)
    }
}

impl RoomOrchestrator {
    pub(crate) fn extension_root(&self, room: &Room) -> Result<PathBuf> {
        let path = room
            .worktree_path
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_root.clone());
        if !path.is_dir() || path != resolve_room_effective_path(&self.workspace_root, Some(room)) {
            return Err(invalid("工作树不可用 / Worktree unavailable"));
        }
        Ok(path)
    }

    pub(super) fn check_extension_member(
        &self,
        task: &Task,
        stage: Stage,
        agent: &Agent,
        kind: &ProviderKind,
    ) -> Result<()> {
        if task.spec.extension.is_none() {
            return Ok(());
        }
        if !matches!(
            kind,
            ProviderKind::OpenAiCompatible | ProviderKind::CodexCli | ProviderKind::ClaudeCli
        ) {
            return Err(invalid(
                "关联任务需要 API、Codex 或 Claude / Use API, Codex or Claude",
            ));
        }
        if matches!(stage, Stage::Test | Stage::Review | Stage::Build) && !agent.can_use_fs {
            return Err(invalid(
                "开发、测试和审查需要文件权限 / Build, test and review need file access",
            ));
        }
        if matches!(kind, ProviderKind::ClaudeCli)
            && stage == Stage::Build
            && task.spec.extension.as_ref().is_some_and(|l| l.propose)
            && !self.plugins.active_profile(task)?.scoped_mcp
        {
            return Err(invalid(
                "请升级插件或使用 API、Codex / Preview requires scoped MCP, API or Codex",
            ));
        }
        Ok(())
    }

    pub(super) fn check_extension_team(&self, task: &Task) -> Result<()> {
        let cfg = self.config_store.load_global_config()?;
        let stages = task.spec.stages();
        for (stage, id) in stages.iter().zip(&task.spec.members) {
            // New optional members inherit the design lead's provider in save_bmad_team.
            if id.starts_with("new:") {
                continue;
            }
            let agent = self
                .db
                .get_agent(id.strip_prefix("invite:").unwrap_or(id))?
                .ok_or_else(|| invalid("成员已移除 / Member removed"))?;
            let provider = cfg
                .providers
                .iter()
                .find(|p| p.id == agent.provider_id)
                .ok_or_else(|| {
                    invalid("请先配置成员的模型提供商 / Configure the provider first")
                })?;
            self.check_extension_member(task, *stage, &agent, &provider.kind)?;
        }
        Ok(())
    }

    pub(super) async fn before_extension_turn(
        &self,
        task: &mut Task,
        room: &Room,
        agent: &Agent,
    ) -> Result<()> {
        if task.spec.extension.is_none() {
            return Ok(());
        }
        let config = self.config_store.load_global_config()?;
        let kind = &config
            .providers
            .iter()
            .find(|p| p.id == agent.provider_id)
            .ok_or_else(|| invalid("Provider removed"))?
            .kind;
        self.check_extension_member(task, task.stage(), agent, kind)?;
        let host = self.plugins.clone();
        let root = self.extension_root(room)?;
        let snapshot = task.clone();
        let (generation, record) = tokio::task::spawn_blocking(move || {
            let p = host.check_design(&snapshot, &root)?;
            let check = matches!(snapshot.stage(), Stage::Test | Stage::Review);
            let record = check
                .then(|| host.run_checks(&snapshot, &root, &p))
                .transpose()?;
            Ok::<_, crate::error::AiRoomError>((p.generation, record))
        })
        .await
        .map_err(|_| invalid("Verification interrupted"))??;
        task.extension_state.as_mut().unwrap().generation = generation;
        if let Some(record) = record {
            let unavailable = record.outcome == Outcome::Unavailable;
            task.extension_records.push(record);
            if unavailable {
                return Err(invalid(
                    "必检项缺失、未执行或失败 / Required checks missing, not applicable or failed",
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn after_extension_turn(&self, task: &Task, agent: &Agent) -> Result<()> {
        if task.spec.extension.is_none() {
            return Ok(());
        }
        let room = self
            .db
            .get_room(&task.room_id)?
            .ok_or_else(|| invalid("Room removed"))?;
        let current = self
            .db
            .get_agent(&agent.id)?
            .ok_or_else(|| invalid("Member removed"))?;
        if !room.member_ids.contains(&agent.id)
            || current.provider_id != agent.provider_id
            || current.can_use_fs != agent.can_use_fs
            || room.is_paused
        {
            return Err(invalid("Room or member changed"));
        }
        let root = self.extension_root(&room)?;
        let snapshot = task.clone();
        let host = self.plugins.clone();
        tokio::task::spawn_blocking(move || {
            if host.check_design(&snapshot, &root)?.generation != snapshot.binding()?.1.generation {
                return Err(invalid("Extension changed. Retry this stage"));
            }
            Ok(())
        })
        .await
        .map_err(|_| invalid("Verification interrupted"))?
    }

    pub(super) fn finish_stage(&self, task: &mut Task, msg: Message) {
        let stage = task.stage();
        let mut content = msg.content;
        let mut pending = None;
        let mut error = None;
        if task.spec.extension.is_some()
            && content.trim_end().lines().last().map(str::trim) == Some("[BMAD_OK]")
        {
            if task.proposal_enabled() {
                match task.delivery_plan(&msg.tool_calls) {
                    Ok(plan) => pending = Some(plan),
                    Err(e) => error = Some(e.to_string()),
                }
            } else if matches!(stage, Stage::Test | Stage::Review) && task.spec.flow != Flow::Review
            {
                match task.last_check(stage).map(|r| r.outcome) {
                    Some(Outcome::Clear) => (),
                    Some(Outcome::Findings) => {
                        content = format!(
                            "{}\n\n宿主复验发现必检问题，需返工。\n[BMAD_FIX]",
                            content.trim_end().trim_end_matches("[BMAD_OK]").trim_end()
                        );
                    }
                    _ => {
                        error =
                            Some("必检证据不完整 / Required verification incomplete".to_string())
                    }
                }
            }
        }
        let step = task.step;
        task.finish_with_tools(msg.sender_name, &content, &msg.tool_calls);
        if let Some(reason) = error {
            task.step = step;
            task.status = Status::Blocked;
            task.error = reason;
        } else if let Some(plan) = pending.filter(|_| task.status != Status::Blocked) {
            task.step = step;
            task.status = Status::AwaitingUser;
            task.extension_state.as_mut().unwrap().pending = Some(plan);
        }
    }
}

impl RoomOrchestrator {
    pub(crate) fn proposal_action(&self, plugin: &str, generation: &str, room_id: &str, req: &Value) -> Result<Value> {
        let stale = || invalid("预览已失效，请刷新 / Preview expired. Refresh the task");
        let load = || {
            self.db
                .bmad_tasks(room_id)?
                .into_iter()
                .next()
                .filter(|t| {
                    req["task"] == t.id
                        && req["version"] == t.version
                        && t.status == Status::AwaitingUser
                        && t.proposal_enabled()
                })
                .ok_or_else(stale)
        };
        let task = load()?;
        let _guard = self.task_lock(&task)?.ok_or_else(stale)?;
        let mut task = load()?;
        let (link, state) = task.binding()?;
        if link.plugin != plugin || self.plugins.project_generation(plugin)? != generation {
            return Err(stale());
        }
        let placement = link.checks.iter().any(|c| c == "Placement");
        let pending = state.pending.as_ref().ok_or_else(stale)?;
        let room = self.db.get_room(room_id)?.ok_or_else(stale)?;
        if room.is_paused {
            return Err(stale());
        }
        task.spec.validate(&room.member_ids)?;
        let root = self.extension_root(&room)?;
        let profile = self.plugins.check_design(&task, &root)?;
        let scope = format!("bmad:{}:{}:{}", task.id, task.revision, state.round);
        let response = match req["action"].as_str() {
            Some("bmad_preview") => {
                let mut request = json!({"action":"native","path":state.path,"revision":state.revision,"plan":pending.plan});
                if placement {
                    request["regeneratePlacement"] = json!(true);
                }
                let preview: Value = self.plugins.call_generation(
                    plugin, Some(generation),
                    "query",
                    json!({"root":root,"room":scope,"request":request}),
                )?;
                if preview["status"] != "preview"
                    || preview["revision"] != state.revision
                    || preview["partialViews"] == true
                    || preview["truncated"] == true
                    || preview["views"].as_array().is_none_or(Vec::is_empty)
                    || self.plugins.check_design(&task, &root)?.generation != profile.generation
                {
                    return Err(stale());
                }
                let hash = |v: &Value| {
                    v.as_str()
                        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(String::from)
                };
                let copy_revision = hash(&preview["copyRevision"]);
                let placement_sha256 = hash(&preview["placement"]["sha256"]);
                if placement
                    && (preview["placement"]["regenerated"] != true
                        || placement_sha256.is_none()
                        || copy_revision.is_none())
                {
                    return Err(invalid(
                        "缺少新贴装表或副本摘要 / Missing regenerated placement or copy revision",
                    ));
                }
                let info = Preview {
                    id: preview["proposal"].as_str().ok_or_else(stale)?.into(),
                    project: preview["project"].as_str().ok_or_else(stale)?.into(),
                    generation: profile.generation,
                    copy_revision,
                    placement_sha256,
                };
                task.extension_state
                    .as_mut()
                    .unwrap()
                    .pending
                    .as_mut()
                    .unwrap()
                    .preview = Some(info);
                preview
            }
            Some("bmad_publish") => {
                let info = pending
                    .preview
                    .clone()
                    .filter(|info| {
                        req["proposal"] == info.id
                            && info.generation == profile.generation
                            && (!placement
                                || (info.placement_sha256.is_some()
                                    && info.copy_revision.is_some()))
                    })
                    .ok_or_else(stale)?;
                let request = json!({"action":"publish","proposal":info.id});
                let result: Value = self.plugins.call_generation(
                    plugin, Some(generation),
                    "query",
                    json!({"root":root,"room":scope,"request":request}),
                )?;
                let folder = result["folder"].as_str().ok_or_else(stale)?;
                if result["published"] != true || !info.project.starts_with(&format!("{folder}/")) {
                    return Err(stale());
                }
                let snapshot: Value = self.plugins.call_generation(
                    plugin, Some(generation),
                    "query",
                    json!({"root":root,"room":room_id,
                    "request":{"action":"inspect","path":info.project}}),
                )?;
                let revision = snapshot["revision"]
                    .as_str()
                    .filter(|s| s.len() == 64)
                    .ok_or_else(stale)?;
                if info
                    .copy_revision
                    .as_deref()
                    .is_some_and(|expected| expected != revision)
                {
                    return Err(invalid("另存副本与预览不一致，请核对后重新关联 / Saved copy differs from preview. Rebind after inspection"));
                }
                let mut receipt = json!({"project":info.project,"revision":revision,"proposal":info.id,
                    "call":pending.call,"plan":pending.plan,"approvedAt":Utc::now().to_rfc3339()});
                if let Some(hash) = info.placement_sha256 {
                    receipt["placementSha256"] = json!(hash);
                }
                let record =
                    self.plugins
                        .record(&task, &profile, Outcome::Published, receipt.clone())?;
                let state = task.extension_state.as_mut().unwrap();
                state.path = info.project.clone();
                state.revision = revision.into();
                state.pending = None;
                task.extension_records.push(record);
                task.advance();
                task.status = Status::Ready;
                receipt
            }
            _ => return Err(stale()),
        };
        self.db.save_bmad_task(&mut task)?;
        self.task_changed(&task);
        Ok(json!({"version":task.version,"result":response}))
    }
}
