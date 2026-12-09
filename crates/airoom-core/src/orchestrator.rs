use crate::cli_protocols::{
    run_bidirectional_cli_turn, CliInteractionRequest, CliTurnContext, InteractionDecision,
};
use crate::config::ConfigStore;
use crate::db::WorkspaceDb;
use crate::error::Result;
use crate::llm::{complete_chat, LlmImage, LlmMessage};
use crate::media::{load_attachment_base64, save_image_attachment};
use crate::models::{
    Agent, ApprovalRequest, ApprovalStatus, Message, ProviderConfig, ProviderKind, Room, RoomKind,
    RoutingMode, RuntimeEvent, SendImageInput, SenderKind, ToolCallRecord,
};
use crate::tools;
use crate::tools::serial::SerialManager;
use chrono::Utc;
use dashmap::DashMap;
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone)]
pub struct RoomOrchestrator {
    workspace_id: String,
    workspace_root: PathBuf,
    db: WorkspaceDb,
    config_store: ConfigStore,
    serial_manager: SerialManager,
    event_tx: broadcast::Sender<RuntimeEvent>,
    active_cancels: Arc<DashMap<String, CancellationToken>>,
    pending_interactions: Arc<DashMap<String, oneshot::Sender<InteractionDecision>>>,
}

impl RoomOrchestrator {
    pub fn new(
        workspace_id: String,
        workspace_root: PathBuf,
        db: WorkspaceDb,
        config_store: ConfigStore,
        serial_manager: SerialManager,
        event_tx: broadcast::Sender<RuntimeEvent>,
    ) -> Self {
        Self {
            workspace_id,
            workspace_root,
            db,
            config_store,
            serial_manager,
            event_tx,
            active_cancels: Arc::new(DashMap::new()),
            pending_interactions: Arc::new(DashMap::new()),
        }
    }

    pub fn cancel_room(&self, room_id: &str) {
        if let Some((_, tok)) = self.active_cancels.remove(room_id) {
            tok.cancel();
        }
    }

    pub fn resolve_approval(&self, approval_id: &str, approved: bool) -> Result<()> {
        self.resolve_interaction(approval_id, approved, None)
    }

    pub fn resolve_interaction(
        &self,
        approval_id: &str,
        approved: bool,
        selected_option: Option<String>,
    ) -> Result<()> {
        let status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        self.db
            .update_approval_status(approval_id, status.clone(), selected_option.as_deref())?;
        let _ = self.event_tx.send(RuntimeEvent::ApprovalResolved {
            workspace_id: self.workspace_id.clone(),
            approval_id: approval_id.to_string(),
            status,
            selected_option: selected_option.clone(),
        });
        if let Some((_, tx)) = self.pending_interactions.remove(approval_id) {
            let _ = tx.send(InteractionDecision {
                approved,
                selected_option,
            });
        }
        Ok(())
    }

    pub async fn handle_user_message(
        self: &Arc<Self>,
        room_id: &str,
        content: &str,
        reply_to_id: Option<String>,
    ) -> Result<Message> {
        self.handle_user_message_with_images(room_id, content, Vec::new(), reply_to_id)
            .await
    }

    pub async fn handle_user_message_with_images(
        self: &Arc<Self>,
        room_id: &str,
        content: &str,
        images: Vec<SendImageInput>,
        reply_to_id: Option<String>,
    ) -> Result<Message> {
        let room = self
            .db
            .get_room(room_id)?
            .ok_or_else(|| crate::error::AiRoomError::NotFound(format!("Room {room_id}")))?;

        if content.trim().is_empty() && images.is_empty() {
            return Err(crate::error::AiRoomError::InvalidInput(
                "Message cannot be empty".into(),
            ));
        }

        let mut attachments = Vec::with_capacity(images.len());
        for img in &images {
            attachments.push(save_image_attachment(&self.workspace_root, img)?);
        }

        // Live User Intervention: cancel any in-flight agent loop in this room
        self.cancel_room(room_id);

        let user_msg = Message {
            id: Uuid::new_v4().to_string(),
            room_id: room_id.to_string(),
            sender_kind: SenderKind::User,
            sender_id: None,
            sender_name: "You".to_string(),
            content: content.to_string(),
            tool_calls: Vec::new(),
            attachments: attachments.clone(),
            reply_to_id,
            created_at: Utc::now().to_rfc3339(),
        };
        self.db.insert_message(&user_msg)?;
        let _ = self.event_tx.send(RuntimeEvent::MessageCreated {
            workspace_id: self.workspace_id.clone(),
            message: user_msg.clone(),
        });

        if !room.is_paused {
            let orch = Arc::clone(self);
            let room_id_owned = room_id.to_string();
            let initial_text = if content.trim().is_empty() {
                attachments
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                content.to_string()
            };
            tokio::spawn(async move {
                if let Err(e) = orch.run_room_loop(&room_id_owned, &initial_text).await {
                    let _ = orch.event_tx.send(RuntimeEvent::Error {
                        workspace_id: Some(orch.workspace_id.clone()),
                        room_id: Some(room_id_owned),
                        message: e.to_string(),
                    });
                }
            });
        }

        Ok(user_msg)
    }

    pub fn trigger_resume_if_unpaused(self: &Arc<Self>, room_id: &str) -> Result<()> {
        let room = self
            .db
            .get_room(room_id)?
            .ok_or_else(|| crate::error::AiRoomError::NotFound(format!("Room {room_id}")))?;
        if room.is_paused {
            return Ok(());
        }
        let msgs = self.db.list_messages(room_id, 1)?;
        let last_text = msgs.last().map(|m| m.content.clone()).unwrap_or_default();
        let orch = Arc::clone(self);
        let room_id_owned = room_id.to_string();
        tokio::spawn(async move {
            let _ = orch.run_room_loop(&room_id_owned, &last_text).await;
        });
        Ok(())
    }

    async fn run_room_loop(&self, room_id: &str, trigger_text: &str) -> Result<()> {
        let cancel = CancellationToken::new();
        self.active_cancels.insert(room_id.to_string(), cancel.clone());

        let result = self.run_room_loop_inner(room_id, trigger_text, &cancel).await;

        self.active_cancels.remove(room_id);
        result
    }

    async fn run_room_loop_inner(
        &self,
        room_id: &str,
        trigger_text: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let room = match self.db.get_room(room_id)? {
            Some(r) => r,
            None => return Ok(()),
        };
        if room.is_paused {
            return Ok(());
        }

        let all_agents = self.db.list_agents()?;
        let members: Vec<Agent> = room
            .member_ids
            .iter()
            .filter_map(|id| all_agents.iter().find(|a| &a.id == id).cloned())
            .collect();

        if members.is_empty() {
            return Ok(());
        }

        // In DM rooms, only the single AI replies once
        if room.kind == RoomKind::Dm {
            if let Some(agent) = members.first() {
                self.run_single_agent_turn(&room, agent, cancel).await?;
            }
            return Ok(());
        }

        let max_turns = room.max_auto_turns.max(1);
        let mut turns_done = 0usize;
        let mut latest_text = trigger_text.to_string();
        let mut last_speaker_id: Option<String> = None;

        while turns_done < max_turns {
            if cancel.is_cancelled() {
                break;
            }
            if let Some(latest_room) = self.db.get_room(room_id)? {
                if latest_room.is_paused {
                    break;
                }
            }

            let candidates = select_speakers(
                &room.routing_mode,
                &members,
                &latest_text,
                last_speaker_id.as_deref(),
                turns_done,
            );
            if candidates.is_empty() {
                break;
            }

            let mut someone_spoke = false;
            for agent in candidates {
                if cancel.is_cancelled() || turns_done >= max_turns {
                    break;
                }
                if let Some(latest_room) = self.db.get_room(room_id)? {
                    if latest_room.is_paused {
                        return Ok(());
                    }
                }
                if let Some(msg) = self.run_single_agent_turn(&room, &agent, cancel).await? {
                    someone_spoke = true;
                    turns_done += 1;
                    last_speaker_id = Some(agent.id.clone());
                    latest_text = msg.content;
                    // If this message explicitly @mentions another member, break inner batch to follow the new mention immediately
                    let next_mentions = extract_mentions(&latest_text, &members);
                    if !next_mentions.is_empty() {
                        break;
                    }
                }
            }

            if !someone_spoke || room.routing_mode == RoutingMode::MentionsOnly && extract_mentions(&latest_text, &members).is_empty() {
                break;
            }
        }

        Ok(())
    }

    async fn run_single_agent_turn(
        &self,
        room: &Room,
        agent: &Agent,
        cancel: &CancellationToken,
    ) -> Result<Option<Message>> {
        let _ = self.event_tx.send(RuntimeEvent::AgentStatusChanged {
            workspace_id: self.workspace_id.clone(),
            agent_id: agent.id.clone(),
            status: "thinking".to_string(),
            room_id: Some(room.id.clone()),
        });

        let res = self.execute_agent_with_tools(room, agent, cancel).await;

        let _ = self.event_tx.send(RuntimeEvent::AgentStatusChanged {
            workspace_id: self.workspace_id.clone(),
            agent_id: agent.id.clone(),
            status: "idle".to_string(),
            room_id: None,
        });

        res
    }

    async fn execute_agent_with_tools(
        &self,
        room: &Room,
        agent: &Agent,
        cancel: &CancellationToken,
    ) -> Result<Option<Message>> {
        let global_cfg = self.config_store.load_global_config()?;
        let provider = global_cfg
            .providers
            .iter()
            .find(|p| p.id == agent.provider_id)
            .cloned()
            .unwrap_or_else(|| ProviderConfig {
                id: "mock".to_string(),
                name: "Mock".to_string(),
                kind: crate::models::ProviderKind::Mock,
                base_url: String::new(),
                api_key: String::new(),
                default_model: "mock".to_string(),
                cli_args: String::new(),
            });

        let all_agents = self.db.list_agents()?;
        let history = self.db.list_messages(&room.id, 40)?;
        let mut llm_messages = build_llm_messages(
            room,
            agent,
            &all_agents,
            &history,
            &self.workspace_root.to_string_lossy(),
        );
        let tool_defs = if matches!(
            provider.kind,
            ProviderKind::CodexCli | ProviderKind::ClaudeCli | ProviderKind::AgyCli
        ) {
            Vec::new()
        } else {
            tools::tool_definitions_for_agent(agent)
        };

        let mut placeholder_msg: Option<Message> = None;
        let mut accumulated_tool_records: Vec<ToolCallRecord> = Vec::new();

        if matches!(
            provider.kind,
            ProviderKind::CodexCli | ProviderKind::ClaudeCli | ProviderKind::AgyCli
        ) {
            return self
                .execute_cli_protocol_agent(
                    room,
                    agent,
                    &provider,
                    &llm_messages,
                    cancel,
                )
                .await;
        }

        for _step in 0..6 {
            if cancel.is_cancelled() {
                return Ok(placeholder_msg);
            }

            let (delta_tx, mut delta_rx) = mpsc::unbounded_channel::<String>();
            let msg_id_for_stream = placeholder_msg
                .as_ref()
                .map(|m| m.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string());

            let ws_id = self.workspace_id.clone();
            let rm_id = room.id.clone();
            let ev_tx = self.event_tx.clone();
            let db_clone = self.db.clone();
            let agent_clone = agent.clone();
            let existing_placeholder = placeholder_msg.is_some();
            let stream_msg_id = msg_id_for_stream.clone();

            let stream_forwarder = tokio::spawn(async move {
                let mut created = existing_placeholder;
                let mut buf = String::new();
                while let Some(delta) = delta_rx.recv().await {
                    buf.push_str(&delta);
                    if !created && !buf.trim().starts_with("[PASS") {
                        created = true;
                        let init_msg = Message {
                            id: stream_msg_id.clone(),
                            room_id: rm_id.clone(),
                            sender_kind: SenderKind::Agent,
                            sender_id: Some(agent_clone.id.clone()),
                            sender_name: agent_clone.name.clone(),
                            content: String::new(),
                            tool_calls: Vec::new(),
                            attachments: Vec::new(),
                            reply_to_id: None,
                            created_at: Utc::now().to_rfc3339(),
                        };
                        let _ = db_clone.insert_message(&init_msg);
                        let _ = ev_tx.send(RuntimeEvent::MessageCreated {
                            workspace_id: ws_id.clone(),
                            message: init_msg,
                        });
                    }
                    if created {
                        let _ = ev_tx.send(RuntimeEvent::MessageDelta {
                            workspace_id: ws_id.clone(),
                            room_id: rm_id.clone(),
                            message_id: stream_msg_id.clone(),
                            delta,
                        });
                    }
                }
                created
            });

            let completion = complete_chat(
                &provider,
                &agent.model,
                &agent.extra_cli_args,
                &self.workspace_root,
                &llm_messages,
                &tool_defs,
                delta_tx,
                cancel.clone(),
            )
            .await?;

            let stream_created = stream_forwarder.await.unwrap_or(false);
            let trimmed = completion.content.trim();

            if trimmed == "[PASS]" && completion.tool_calls.is_empty() {
                return Ok(placeholder_msg);
            }

            let mut msg = if let Some(mut m) = placeholder_msg.take() {
                if !trimmed.is_empty() {
                    if !m.content.is_empty() {
                        m.content.push_str("\n\n");
                    }
                    m.content.push_str(trimmed);
                }
                m.tool_calls = accumulated_tool_records.clone();
                self.db.update_message(&m)?;
                m
            } else {
                let m = Message {
                    id: msg_id_for_stream.clone(),
                    room_id: room.id.clone(),
                    sender_kind: SenderKind::Agent,
                    sender_id: Some(agent.id.clone()),
                    sender_name: agent.name.clone(),
                    content: completion.content.clone(),
                    tool_calls: accumulated_tool_records.clone(),
                    attachments: Vec::new(),
                    reply_to_id: None,
                    created_at: Utc::now().to_rfc3339(),
                };
                if stream_created {
                    self.db.update_message(&m)?;
                } else {
                    self.db.insert_message(&m)?;
                    let _ = self.event_tx.send(RuntimeEvent::MessageCreated {
                        workspace_id: self.workspace_id.clone(),
                        message: m.clone(),
                    });
                }
                m
            };

            let _ = self.event_tx.send(RuntimeEvent::MessageUpdated {
                workspace_id: self.workspace_id.clone(),
                message: msg.clone(),
            });

            if completion.tool_calls.is_empty() {
                return Ok(Some(msg));
            }

            // Record assistant message with tool_calls for the next LLM step
            llm_messages.push(LlmMessage {
                role: "assistant".to_string(),
                content: if completion.content.is_empty() {
                    None
                } else {
                    Some(completion.content.clone())
                },
                tool_calls: Some(completion.tool_calls.clone()),
                tool_call_id: None,
                name: None,
                images: Vec::new(),
            });

            // Execute each tool call (with approval gate when required)
            for tc in &completion.tool_calls {
                let args: Value =
                    serde_json::from_str(&tc.function.arguments).unwrap_or(Value::Object(Default::default()));
                let mut record = ToolCallRecord {
                    id: tc.id.clone(),
                    name: tc.function.name.clone(),
                    arguments: args.clone(),
                    result: None,
                    status: "running".to_string(),
                };

                let approved = if tools::requires_approval(agent, &tc.function.name) {
                    let approval_id = Uuid::new_v4().to_string();
                    let req = ApprovalRequest {
                        id: approval_id.clone(),
                        workspace_id: self.workspace_id.clone(),
                        room_id: room.id.clone(),
                        message_id: msg.id.clone(),
                        agent_id: agent.id.clone(),
                        agent_name: agent.name.clone(),
                        tool_name: tc.function.name.clone(),
                        arguments: args.clone(),
                        description: tools::describe_tool_call(&tc.function.name, &args),
                        kind: "approval".to_string(),
                        options: Vec::new(),
                        selected_option: None,
                        status: ApprovalStatus::Pending,
                        created_at: Utc::now().to_rfc3339(),
                    };
                    self.db.insert_approval(&req)?;

                    let (tx, rx) = oneshot::channel();
                    self.pending_interactions.insert(approval_id.clone(), tx);

                    record.status = "pending_approval".to_string();
                    accumulated_tool_records.push(record.clone());
                    msg.tool_calls = accumulated_tool_records.clone();
                    self.db.update_message(&msg)?;
                    let _ = self.event_tx.send(RuntimeEvent::MessageUpdated {
                        workspace_id: self.workspace_id.clone(),
                        message: msg.clone(),
                    });
                    let _ = self.event_tx.send(RuntimeEvent::ApprovalRequested {
                        approval: req,
                    });

                    let _ = self.event_tx.send(RuntimeEvent::AgentStatusChanged {
                        workspace_id: self.workspace_id.clone(),
                        agent_id: agent.id.clone(),
                        status: "waiting_approval".to_string(),
                        room_id: Some(room.id.clone()),
                    });

                    let decision = tokio::select! {
                        _ = cancel.cancelled() => false,
                        res = rx => res.map(|d| d.approved).unwrap_or(false),
                    };

                    let _ = self.event_tx.send(RuntimeEvent::AgentStatusChanged {
                        workspace_id: self.workspace_id.clone(),
                        agent_id: agent.id.clone(),
                        status: "thinking".to_string(),
                        room_id: Some(room.id.clone()),
                    });

                    decision
                } else {
                    accumulated_tool_records.push(record.clone());
                    true
                };

                let tool_output = if !approved {
                    if let Some(last) = accumulated_tool_records.last_mut() {
                        last.status = "rejected".to_string();
                        last.result = Some("用户拒绝了此次操作".to_string());
                    }
                    "Error: User rejected this tool call.".to_string()
                } else {
                    match tools::execute_tool(
                        &self.workspace_id,
                        &self.workspace_root,
                        agent,
                        &self.serial_manager,
                        &tc.function.name,
                        &args,
                    )
                    .await
                    {
                        Ok(out) => {
                            if let Some(last) = accumulated_tool_records.last_mut() {
                                last.status = "completed".to_string();
                                last.result = Some(out.clone());
                            }
                            out
                        }
                        Err(e) => {
                            let err_str = format!("Error: {e}");
                            if let Some(last) = accumulated_tool_records.last_mut() {
                                last.status = "error".to_string();
                                last.result = Some(err_str.clone());
                            }
                            err_str
                        }
                    }
                };

                msg.tool_calls = accumulated_tool_records.clone();
                self.db.update_message(&msg)?;
                let _ = self.event_tx.send(RuntimeEvent::MessageUpdated {
                    workspace_id: self.workspace_id.clone(),
                    message: msg.clone(),
                });

                llm_messages.push(LlmMessage {
                    role: "tool".to_string(),
                    content: Some(tool_output),
                    tool_calls: None,
                    tool_call_id: Some(tc.id.clone()),
                    name: Some(tc.function.name.clone()),
                    images: Vec::new(),
                });
            }

            placeholder_msg = Some(msg);
        }

        Ok(placeholder_msg)
    }

    async fn execute_cli_protocol_agent(
        &self,
        room: &Room,
        agent: &Agent,
        provider: &ProviderConfig,
        llm_messages: &[LlmMessage],
        cancel: &CancellationToken,
    ) -> Result<Option<Message>> {
        let (delta_tx, mut delta_rx) = mpsc::unbounded_channel::<String>();
        let (tool_tx, mut tool_rx) = mpsc::unbounded_channel::<ToolCallRecord>();
        let (interaction_tx, mut interaction_rx) =
            mpsc::unbounded_channel::<CliInteractionRequest>();

        let msg_id = Uuid::new_v4().to_string();
        let ws_id = self.workspace_id.clone();
        let rm_id = room.id.clone();
        let ev_tx = self.event_tx.clone();
        let db_clone = self.db.clone();
        let agent_clone = agent.clone();
        let pending_map = Arc::clone(&self.pending_interactions);
        let stream_msg_id = msg_id.clone();

        let forwarder = tokio::spawn(async move {
            let mut created = false;
            let mut msg = Message {
                id: stream_msg_id.clone(),
                room_id: rm_id.clone(),
                sender_kind: SenderKind::Agent,
                sender_id: Some(agent_clone.id.clone()),
                sender_name: agent_clone.name.clone(),
                content: String::new(),
                tool_calls: Vec::new(),
                attachments: Vec::new(),
                reply_to_id: None,
                created_at: Utc::now().to_rfc3339(),
            };

            let ensure_created = |created: &mut bool, msg: &Message| {
                if !*created {
                    *created = true;
                    let _ = db_clone.insert_message(msg);
                    let _ = ev_tx.send(RuntimeEvent::MessageCreated {
                        workspace_id: ws_id.clone(),
                        message: msg.clone(),
                    });
                }
            };

            loop {
                tokio::select! {
                    maybe_delta = delta_rx.recv() => {
                        let Some(delta) = maybe_delta else { break; };
                        msg.content.push_str(&delta);
                        if !created && !msg.content.trim().starts_with("[PASS") {
                            created = true;
                            let init_msg = Message {
                                content: String::new(),
                                ..msg.clone()
                            };
                            let _ = db_clone.insert_message(&init_msg);
                            let _ = ev_tx.send(RuntimeEvent::MessageCreated {
                                workspace_id: ws_id.clone(),
                                message: init_msg,
                            });
                        }
                        if created {
                            let _ = ev_tx.send(RuntimeEvent::MessageDelta {
                                workspace_id: ws_id.clone(),
                                room_id: rm_id.clone(),
                                message_id: stream_msg_id.clone(),
                                delta,
                            });
                        }
                    }
                    maybe_tool = tool_rx.recv() => {
                        let Some(tc) = maybe_tool else { continue; };
                        ensure_created(&mut created, &msg);
                        if let Some(existing) = msg.tool_calls.iter_mut().find(|t| t.id == tc.id) {
                            *existing = tc;
                        } else {
                            msg.tool_calls.push(tc);
                        }
                        let _ = db_clone.update_message(&msg);
                        let _ = ev_tx.send(RuntimeEvent::MessageUpdated {
                            workspace_id: ws_id.clone(),
                            message: msg.clone(),
                        });
                    }
                    maybe_ireq = interaction_rx.recv() => {
                        let Some(ireq) = maybe_ireq else { continue; };
                        ensure_created(&mut created, &msg);
                        let approval_id = Uuid::new_v4().to_string();
                        let req = ApprovalRequest {
                            id: approval_id.clone(),
                            workspace_id: ws_id.clone(),
                            room_id: rm_id.clone(),
                            message_id: msg.id.clone(),
                            agent_id: agent_clone.id.clone(),
                            agent_name: agent_clone.name.clone(),
                            tool_name: ireq.tool_name,
                            arguments: ireq.arguments,
                            description: ireq.description,
                            kind: ireq.kind,
                            options: ireq.options,
                            selected_option: None,
                            status: ApprovalStatus::Pending,
                            created_at: Utc::now().to_rfc3339(),
                        };
                        let _ = db_clone.insert_approval(&req);
                        pending_map.insert(approval_id, ireq.reply);
                        let _ = ev_tx.send(RuntimeEvent::ApprovalRequested { approval: req });
                        let _ = ev_tx.send(RuntimeEvent::AgentStatusChanged {
                            workspace_id: ws_id.clone(),
                            agent_id: agent_clone.id.clone(),
                            status: "waiting_approval".to_string(),
                            room_id: Some(rm_id.clone()),
                        });
                    }
                }
            }
            (created, msg)
        });

        let completion = run_bidirectional_cli_turn(CliTurnContext {
            provider,
            model: &agent.model,
            extra_cli_args: &agent.extra_cli_args,
            workspace_root: &self.workspace_root,
            messages: llm_messages,
            delta_tx,
            tool_tx,
            interaction_tx,
            cancel: cancel.clone(),
        })
        .await?;

        let (stream_created, mut msg) = forwarder.await.map_err(|e| {
            crate::error::AiRoomError::Other(format!("CLI stream forwarder failed: {e}"))
        })?;

        let trimmed = completion.content.trim();
        if trimmed == "[PASS]" && completion.tool_calls.is_empty() && msg.tool_calls.is_empty() {
            return Ok(None);
        }

        msg.content = completion.content;
        if !completion.tool_calls.is_empty() {
            msg.tool_calls = completion.tool_calls;
        }
        if stream_created {
            self.db.update_message(&msg)?;
        } else {
            self.db.insert_message(&msg)?;
            let _ = self.event_tx.send(RuntimeEvent::MessageCreated {
                workspace_id: self.workspace_id.clone(),
                message: msg.clone(),
            });
        }
        let _ = self.event_tx.send(RuntimeEvent::MessageUpdated {
            workspace_id: self.workspace_id.clone(),
            message: msg.clone(),
        });

        Ok(Some(msg))
    }
}

fn select_speakers(
    mode: &RoutingMode,
    members: &[Agent],
    latest_text: &str,
    last_speaker_id: Option<&str>,
    turns_done: usize,
) -> Vec<Agent> {
    let mentioned = extract_mentions(latest_text, members);
    if !mentioned.is_empty() {
        return mentioned;
    }

    match mode {
        RoutingMode::MentionsOnly => {
            if last_speaker_id.is_none() && turns_done == 0 {
                // If user didn't @ anyone in MentionsOnly, let the first member respond once
                members.first().cloned().into_iter().collect()
            } else {
                Vec::new()
            }
        }
        RoutingMode::RoundRobin => {
            let next_idx = if let Some(last_id) = last_speaker_id {
                members
                    .iter()
                    .position(|a| a.id == last_id)
                    .map(|idx| (idx + 1) % members.len())
                    .unwrap_or(0)
            } else {
                0
            };
            members.get(next_idx).cloned().into_iter().collect()
        }
        RoutingMode::AutoRespond => {
            if last_speaker_id.is_none() {
                // On user's initial message without @, let all members evaluate (they can [PASS])
                members.to_vec()
            } else {
                // After an agent spoke without @mention, only give others a chance once in round-robin
                let next_idx = members
                    .iter()
                    .position(|a| Some(a.id.as_str()) == last_speaker_id)
                    .map(|idx| (idx + 1) % members.len())
                    .unwrap_or(0);
                let candidate = &members[next_idx];
                if Some(candidate.id.as_str()) == last_speaker_id {
                    Vec::new()
                } else {
                    vec![candidate.clone()]
                }
            }
        }
    }
}

pub fn extract_mentions(text: &str, members: &[Agent]) -> Vec<Agent> {
    let lower = text.to_lowercase();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for agent in members {
        let needle = format!("@{}", agent.name.to_lowercase());
        if lower.contains(&needle) && seen.insert(agent.id.clone()) {
            result.push(agent.clone());
        }
    }
    result
}

fn build_llm_messages(
    room: &Room,
    agent: &Agent,
    all_agents: &[Agent],
    history: &[Message],
    workspace_path: &str,
) -> Vec<LlmMessage> {
    let member_summary = room
        .member_ids
        .iter()
        .filter_map(|id| all_agents.iter().find(|a| &a.id == id))
        .map(|a| format!("- @{} ({})", a.name, a.role))
        .collect::<Vec<_>>()
        .join("\n");

    let room_context = match room.kind {
        RoomKind::Dm => format!(
            "当前是 1v1 私聊窗口，只有人类监督者和你（{}）。",
            agent.name
        ),
        RoomKind::Group => format!(
            "当前在群聊「{}」（主题：{}）。群成员：\n{}\n你可以用 @名字 呼叫其他成员协作。如果当前内容不需要你补充，请只输出 [PASS]。",
            room.name, room.topic, member_summary
        ),
    };

    let sys_content = format!(
        "{}\n\n[工作区信息]\n当前项目目录: {}\n{}\n注意：不要冒充其他成员发言，直接输出你的内容即可，不要在开头加 [{}]: 前缀。",
        agent.system_prompt, workspace_path, room_context, agent.name
    );

    let mut messages = vec![LlmMessage {
        role: "system".to_string(),
        content: Some(sys_content),
        tool_calls: None,
        tool_call_id: None,
        name: None,
        images: Vec::new(),
    }];

    // Attach binary/base64 image payloads for the most recent 3 messages that contain images (max 6 images)
    let mut image_msg_indices: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.attachments.is_empty())
        .map(|(idx, _)| idx)
        .collect();
    if image_msg_indices.len() > 3 {
        image_msg_indices = image_msg_indices.split_off(image_msg_indices.len() - 3);
    }
    let attach_set: HashSet<usize> = image_msg_indices.into_iter().collect();
    let ws_root_path = std::path::Path::new(workspace_path);
    let mut total_attached_images = 0usize;

    for (idx, msg) in history.iter().enumerate() {
        if msg.sender_kind == SenderKind::System {
            continue;
        }
        let mut msg_images = Vec::new();
        let mut att_notes = Vec::new();
        for att in &msg.attachments {
            if att.kind == "image" {
                att_notes.push(format!("[Attached image: {} ({})]", att.rel_path, att.name));
                if attach_set.contains(&idx) && total_attached_images < 6 {
                    if let Some((abs_path, data_base64)) = load_attachment_base64(ws_root_path, att) {
                        msg_images.push(LlmImage {
                            name: att.name.clone(),
                            mime_type: att.mime_type.clone(),
                            abs_path,
                            data_base64,
                        });
                        total_attached_images += 1;
                    }
                }
            }
        }
        let combined_content = if att_notes.is_empty() {
            msg.content.clone()
        } else if msg.content.trim().is_empty() {
            att_notes.join("\n")
        } else {
            format!("{}\n\n{}", msg.content, att_notes.join("\n"))
        };

        if msg.sender_id.as_deref() == Some(&agent.id) {
            messages.push(LlmMessage {
                role: "assistant".to_string(),
                content: Some(combined_content),
                tool_calls: None,
                tool_call_id: None,
                name: None,
                images: msg_images,
            });
        } else {
            let formatted = match msg.sender_kind {
                SenderKind::User => format!("[Human Supervisor]: {}", combined_content),
                SenderKind::Agent => format!("[{}]: {}", msg.sender_name, combined_content),
                SenderKind::System => combined_content,
            };
            messages.push(LlmMessage {
                role: "user".to_string(),
                content: Some(formatted),
                tool_calls: None,
                tool_call_id: None,
                name: None,
                images: msg_images,
            });
        }
    }

    messages
}
