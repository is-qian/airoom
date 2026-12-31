use super::*;
use crate::bmad::{invalid, Action, Command, Stage, Status, Task};
use std::fs::{File, TryLockError};

pub(super) fn check_serial_access(agent: &Agent, kind: &ProviderKind) -> Result<()> {
    if !agent.can_use_serial {
        return Err(invalid(
            "请先为该阶段成员开启串口权限，或关闭该阶段的串口授权",
        ));
    }
    if !matches!(
        kind,
        ProviderKind::OpenAiCompatible | ProviderKind::CodexCli
    ) {
        return Err(invalid("串口测试需要使用支持工具的 API 或 Codex CLI"));
    }
    Ok(())
}

impl RoomOrchestrator {
    // Desktop and standalone servers may have the same workspace open.
    pub(super) fn task_lock(&self, task: &Task) -> Result<Option<File>> {
        let id = Uuid::parse_str(&task.id).map_err(|_| invalid("Invalid task ID"))?;
        let path = self
            .workspace_root
            .join(".airoom")
            .join(format!("bmad-{id}.lock"));
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    pub(super) fn task_changed(&self, task: &Task) {
        let _ = self.event_tx.send(RuntimeEvent::BmadChanged {
            update: task.update(&self.workspace_id),
        });
    }

    pub fn bmad_tasks(&self, room_id: &str) -> Result<Vec<Task>> {
        let mut tasks = self.db.bmad_tasks(room_id)?;
        if let Some(task) = tasks.first_mut() {
            task.restore_legacy_block();
            task.restore_test_wait();
        }
        if let Some(task) = tasks.first_mut().filter(|t| t.status == Status::Running) {
            if let Some(_lock) = self.task_lock(task)? {
                task.status = Status::Paused;
                task.error = "上次运行中断，请检查已产生的变更后再重试当前阶段。".into();
                self.db.save_bmad_task(task)?;
                self.task_changed(task);
            }
        }
        Ok(tasks)
    }

    pub fn bmad_command(self: &Arc<Self>, room_id: &str, cmd: Command) -> Result<()> {
        let room = self
            .db
            .get_room(room_id)?
            .ok_or_else(|| invalid("Room not found"))?;
        if let Action::Create { spec } | Action::Edit { spec } = &cmd.action {
            if room.kind == RoomKind::Group && spec.legacy() {
                return Err(invalid("请刷新页面并为测试验收选择独立成员"));
            }
        }
        let configuring = matches!(cmd.action, Action::Create { .. } | Action::Edit { .. });
        let enabling_serial = match cmd.action {
            Action::SetBuildSerial { enabled: true } => Some(Stage::Build),
            Action::SetTestSerial { enabled: true } => Some(Stage::Test),
            _ => None,
        };
        let mut guard = None;
        let mut task = match cmd.action {
            Action::Create { .. } if room.kind != RoomKind::Group => {
                return Err(invalid("请在群聊中创建 BMAD 任务"));
            }
            Action::Create { spec } => Task::new(room_id, spec),
            action => {
                let mut task = self
                    .bmad_tasks(room_id)?
                    .into_iter()
                    .next()
                    .filter(|t| t.id == cmd.id && t.version == cmd.version)
                    .ok_or_else(|| invalid("任务已更新，请检查最新进度"))?;
                if matches!(action, Action::Pause) {
                    let token = self
                        .bmad_cancels
                        .get(&task.id)
                        .ok_or_else(|| invalid("请在启动任务的实例中暂停"))?;
                    if task.status != Status::Running {
                        return Err(invalid("任务已停止"));
                    }
                    token.cancel();
                    if self
                        .active_cancels
                        .get(room_id)
                        .is_some_and(|active| Arc::ptr_eq(&active, &token))
                    {
                        self.cancel_room(room_id);
                    }
                    return Ok(());
                }
                if task.spec.extension.is_some() {
                    guard = self.task_lock(&task)?;
                    if guard.is_none() {
                        return Err(invalid("任务正在执行 / Task busy"));
                    }
                }
                task.apply(action)?;
                task
            }
        };
        if configuring || task.status == Status::Running {
            self.plugins.resolve_stages(&mut task.spec, configuring)?;
        }
        if task.spec.extension.is_some() {
            if configuring {
                self.check_extension_team(&task)?;
                self.plugins
                    .bind_design(&mut task, &self.extension_root(&room)?)?;
            } else if matches!(task.status, Status::Running | Status::Done) {
                self.plugins
                    .check_design(&task, &self.extension_root(&room)?)?;
                if task.status == Status::Done {
                    task.verify_delivery()?;
                }
            }
        }
        if (configuring && (task.spec.build_serial || task.spec.test_serial))
            || enabling_serial.is_some()
        {
            let cfg = self.config_store.load_global_config()?;
            for (i, stage) in task.spec.stages().into_iter().enumerate() {
                if !task.spec.serial_enabled(stage)
                    || (!configuring && enabling_serial != Some(stage))
                {
                    continue;
                }
                let id = task
                    .spec
                    .members
                    .get(i)
                    .filter(|id| room.member_ids.contains(id))
                    .ok_or_else(|| invalid("请为串口调试或测试选择群内成员"))?;
                let agent = self
                    .db
                    .get_agent(id)?
                    .ok_or_else(|| invalid("成员已移除"))?;
                let provider = cfg
                    .providers
                    .iter()
                    .find(|p| p.id == agent.provider_id)
                    .ok_or_else(|| invalid("请先配置成员的模型提供商"))?;
                check_serial_access(&agent, &provider.kind)?;
            }
        }
        if configuring
            && task
                .spec
                .members
                .iter()
                .any(|id| id.starts_with("new:") || id.starts_with("invite:"))
        {
            let cfg = self.config_store.load_global_config()?;
            let templates = crate::skills::roles::templates(self.config_store.global_dir(), &cfg.language)?;
            let room = self.db.save_bmad_team(&mut task, &templates)?;
            let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
                workspace_id: self.workspace_id.clone(),
                room,
            });
            self.task_changed(&task);
            return Ok(());
        }
        if !task.closed() {
            task.spec.validate(&room.member_ids)?;
        }
        if task.status != Status::Running {
            self.db.save_bmad_task(&mut task)?;
            self.task_changed(&task);
            return Ok(());
        }
        if room.is_paused {
            return Err(invalid("会话已暂停，请先恢复会话"));
        }
        let cfg = self.config_store.load_global_config()?;
        let mut mocks = 0;
        let stages = task.spec.stages();
        for (i, id) in task.spec.members.iter().enumerate() {
            let agent = self
                .db
                .get_agent(id)?
                .ok_or_else(|| invalid("成员已移除"))?;
            let provider = cfg
                .providers
                .iter()
                .find(|p| p.id == agent.provider_id)
                .ok_or_else(|| invalid("请先配置成员的模型提供商"))?;
            if i >= task.step {
                self.check_extension_member(&task, stages[i], &agent, &provider.kind)?;
            }
            if task.spec.serial_enabled(stages[i]) && i >= task.step {
                check_serial_access(&agent, &provider.kind)?;
            }
            if matches!(provider.kind, ProviderKind::Mock) {
                mocks += 1;
            }
        }
        if mocks != 0 && mocks != task.spec.members.len() {
            return Err(invalid("演示模型不能与真实模型混用，请修改分工或成员模型"));
        }
        if task.step > 0 && task.demo != (mocks != 0) {
            return Err(invalid("模型模式已变更，请修改任务后重新开始"));
        }
        task.demo = mocks != 0;
        let lock = match guard {
            Some(lock) => lock,
            None => self
                .task_lock(&task)?
                .ok_or_else(|| invalid("任务正在执行"))?,
        };
        let cancel = Arc::new(CancellationToken::new());
        match self.active_cancels.entry(room_id.to_string()) {
            dashmap::mapref::entry::Entry::Occupied(_) => {
                return Err(invalid("会话正在执行，请等待或停止当前对话"))
            }
            dashmap::mapref::entry::Entry::Vacant(entry) => {
                self.db.save_bmad_task(&mut task)?;
                entry.insert(cancel.clone());
            }
        }
        self.bmad_cancels.insert(task.id.clone(), cancel.clone());
        self.task_changed(&task);
        let orch = self.clone();
        tokio::spawn(async move {
            let result = orch.run_bmad(&mut task, &cancel).await;
            orch.bmad_cancels.remove(&task.id);
            orch.active_cancels
                .remove_if(&task.room_id, |_, active| Arc::ptr_eq(active, &cancel));
            drop(lock);
            if result.is_ok() {
                orch.task_changed(&task);
            }
            if let Err(err) = result {
                let _ = orch.event_tx.send(RuntimeEvent::Error {
                    workspace_id: Some(orch.workspace_id.clone()),
                    room_id: Some(task.room_id),
                    message: err.to_string(),
                });
            }
        });
        Ok(())
    }

    async fn run_bmad(&self, task: &mut Task, cancel: &CancellationToken) -> Result<()> {
        while task.status == Status::Running {
            let result = self.bmad_turn(task, cancel).await;
            if cancel.is_cancelled() {
                task.apply(Action::Pause)?;
            } else {
                match result {
                    Ok(Some(msg)) if msg.tool_calls.iter().any(|t| t.status == "rejected") => {
                        task.status = Status::Blocked;
                        task.error = "工具操作被拒绝，请检查后再继续。".into();
                    }
                    Ok(Some(msg)) => self.finish_stage(task, msg),
                    Ok(None) => {
                        task.status = Status::Blocked;
                        task.error = "成员未交付报告或本轮被取消，请检查后重试。".into();
                    }
                    Err(err) => {
                        task.status = Status::Blocked;
                        task.error = if task.spec.extension.is_some() || !task.spec.plugin_stages.is_empty() {
                            err.to_string().chars().take(1000).collect()
                        } else {
                            "执行失败，请检查成员配置和执行轨迹后重试。".into()
                        };
                        let _ = self.event_tx.send(RuntimeEvent::Error {
                            workspace_id: Some(self.workspace_id.clone()),
                            room_id: Some(task.room_id.clone()),
                            message: err.to_string(),
                        });
                    }
                }
            }
            self.db.save_bmad_task(task)?;
            if task.status == Status::Running {
                self.task_changed(task);
            }
        }
        Ok(())
    }

    async fn bmad_turn(
        &self,
        task: &mut Task,
        cancel: &CancellationToken,
    ) -> Result<Option<Message>> {
        let room = self
            .db
            .get_room(&task.room_id)?
            .ok_or_else(|| invalid("Room not found"))?;
        self.plugins.resolve_stages(&mut task.spec, false)?;
        task.spec.validate(&room.member_ids)?;
        if room.is_paused || cancel.is_cancelled() {
            return Ok(None);
        }
        let mut agent = self
            .db
            .get_agent(&task.spec.members[task.step])?
            .ok_or_else(|| invalid("成员已移除"))?;
        let stage = task.stage();
        if stage == Stage::Build && task.spec.preview_before_build && !task.preview_approved() {
            return Err(invalid(
                "请先确认本版界面预览 / Approve the UI preview before Build",
            ));
        }
        if task.spec.serial_enabled(stage) {
            if !agent.can_use_serial {
                return Err(invalid("当前成员没有串口权限"));
            }
            if stage == Stage::Test {
                agent.require_approval_for_write = true;
            }
        } else {
            agent.can_use_serial = false;
        }
        if task.spec.extension.is_some() || !matches!(stage, Stage::Build | Stage::Test) {
            agent.can_use_shell = false;
            agent.require_approval_for_write = true;
        }
        self.before_extension_turn(task, &room, &agent).await?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let msg = self
            .run_single_agent_turn(&room, &agent, cancel, Some(task))
            .await?;
        self.after_extension_turn(task, &agent).await?;
        if matches!(stage, Stage::Plugin(_)) {
            self.plugins.resolve_stages(&mut task.spec, false)?;
        }
        Ok(msg)
    }
}
