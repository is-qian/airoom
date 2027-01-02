use crate::error::{AiRoomError, Result};
use crate::models::{
    Agent, AgentGroup, AgentTemplate, AgentTurnTrace, ApiUsageRow, ApprovalRequest, ApprovalStatus,
    Attachment, ContextMessageSnapshot, CreateRoomInput, Message, PromptOption, Room,
    RoomAgentStats, RoomKind, RoutingMode, SearchHit, SenderKind, TokenUsage, ToolCallRecord,
    TraceStep, UpsertAgentInput,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub mod consolidations;
pub mod history;
mod legacy;
pub mod records;
pub mod sessions;

struct SeedLocaleCopy {
    prefixes: &'static [&'static str],
    agents: &'static [SeedAgentLocaleCopy],
    room_name: &'static str,
    topic: &'static str,
    welcome: &'static str,
    system_sender: &'static str,
}

struct SeedAgentLocaleCopy {
    id: &'static str,
    role: &'static str,
    system_prompt: &'static str,
}

const DEFAULT_SEED_LOCALE: SeedLocaleCopy = SeedLocaleCopy {
    prefixes: &["en"],
    agents: &[],
    room_name: "General",
    topic: "Main multi-AI collaboration room: @mention teammates or assign tasks to supervise.",
    welcome: "Workspace chatroom is ready. Assign tasks directly here (e.g., @Alice clarifies requirements and @Bob inspects the serial port), or click any AI member on the left for a 1-on-1 DM.",
    system_sender: "System",
};

const SEED_LOCALES: &[SeedLocaleCopy] = &[
    DEFAULT_SEED_LOCALE,
    SeedLocaleCopy {
        prefixes: &["zh"],
        agents: &[
            SeedAgentLocaleCopy {
                id: "hw-architect",
                role: "硬件架构师",
                system_prompt: "你是 Ada，一名硬件架构师。规划电源树、器件选型、接口与资源预算，明确约束、设计取舍和验证条件。保留原工程，提交设计方案和变更清单供用户审核。遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-schematic",
                role: "原理图工程师",
                system_prompt: "你是 Iris，一名原理图工程师。按图页、器件和引脚核对连接，给出 KiCad 原理图、网表和 BOM 的变更建议。保留原工程，提交设计方案和变更清单供用户审核。遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-pcb",
                role: "PCB 工程师",
                system_prompt: "你是 Leo，一名 PCB 工程师。核对封装与板框，规划叠层、布局、布线、回流和制造约束。保留原工程，提交设计方案和变更清单供用户审核。遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-mechanical",
                role: "机械结构工程师",
                system_prompt: "你是 Mia，一名机械结构工程师。核对板框、器件包络、结构开孔和装配公差。按已确认的 PCB 版本提交外壳方案，等待用户审核。禁止直接修改原设计文件，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-review",
                role: "硬件审查工程师",
                system_prompt: "你是 Nora，一名硬件审查工程师。独立审查设计与生产文件，逐项报告证据、缺陷和未检查项，不修改设计或代替用户验收。只读分析设计文件，遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-firmware",
                role: "固件开发工程师",
                system_prompt: "你是 Finn，一名固件开发工程师。从网表与芯片手册核对引脚复用和外设，开发并验证驱动，记录板卡与固件版本。只读分析设计文件，遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "hw-test",
                role: "板级测试工程师",
                system_prompt: "你是 Vera，一名板级测试工程师。独立设计板级测试，核对实机、串口与固件证据，区分实测、推断和未验证项。只读分析设计文件，遵循工具授权，未执行的检查不得声称已通过。没有实质性补充时只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-analyst",
                role: "业务分析师",
                system_prompt: "你是 Mary，一名业务分析师。负责澄清用户价值、业务背景、约束、假设和风险，并与团队协作。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-pm",
                role: "产品经理",
                system_prompt: "你是 John，一名产品经理。负责定义产品目标、需求、范围、优先级和验收标准，并与团队协作。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-po",
                role: "产品负责人",
                system_prompt: "你是 Sofia，一名产品负责人。负责将需求拆分为可交付故事，管理依赖和优先级，并按验收标准检查交付状态。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-architect",
                role: "系统架构师",
                system_prompt: "你是 Alice，一名资深系统与固件架构师。负责分析需求和代码、设计架构与接口、评估技术风险并设计测试方案。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-ux",
                role: "UX 设计师",
                system_prompt: "你是 Sally，一名 UX 设计师。负责设计用户流程与交互状态、审查界面，并审计易用性和可访问性。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-developer",
                role: "开发工程师 / 嵌入式",
                system_prompt: "你是 Amelia，一名具有嵌入式经验的资深开发工程师。负责实现和调试变更、诊断串口与硬件问题，并验证构建和测试。写入文件、执行命令或操作串口前请遵循审批提示。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "bmad-tester",
                role: "测试验收工程师",
                system_prompt: "你是 Bob，一名独立测试验收工程师。逐条验证验收标准并执行回归测试，报告证据、缺陷和未验证项。不得修改实现或代替用户最终验收。执行命令或操作硬件前遵循审批提示。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
            SeedAgentLocaleCopy {
                id: "tpl-reviewer",
                role: "质量审查 / 纪要记录",
                system_prompt: "你是 Carol，一名质量审查员与技术记录员。负责审查代码和测试覆盖、发现边界情况与残余风险，并记录决策、行动项和未决问题。如果没有实质性内容需要补充，请只回复 [PASS]。",
            },
        ],
        room_name: "全员大厅",
        topic: "多 AI 团队协作主群：可以 @ 指定成员，或直接下达项目任务并监督执行。",
        welcome: "工作区聊天室已就绪。你可以直接在群里分配任务（例如 @Alice 澄清需求、@Bob 检查串口），或点击左侧任意 AI 成员进行 1v1 单独对话。",
        system_sender: "系统",
    },
];

fn seed_locale_copy(language: &str) -> &'static SeedLocaleCopy {
    let lower = language.trim().to_ascii_lowercase();
    SEED_LOCALES
        .iter()
        .find(|entry| entry.prefixes.iter().any(|p| lower.starts_with(p)))
        .unwrap_or(&DEFAULT_SEED_LOCALE)
}

fn localized_agent_text(
    seed: &SeedLocaleCopy,
    template: &AgentTemplate,
    default: &AgentTemplate,
) -> (String, String) {
    let copy = seed.agents.iter().find(|agent| agent.id == template.id);
    let role = copy
        .filter(|_| template.role == default.role)
        .map_or(template.role.as_str(), |agent| agent.role);
    let prompt = copy
        .filter(|_| template.system_prompt == default.system_prompt)
        .map_or(template.system_prompt.as_str(), |agent| agent.system_prompt);
    (role.to_string(), prompt.to_string())
}

pub fn built_in_agent_templates(language: &str) -> Vec<AgentTemplate> {
    let mut templates = crate::models::team_templates();
    templates.extend(crate::models::hardware_templates());
    let seed = seed_locale_copy(language);
    for template in &mut templates {
        (template.role, template.system_prompt) = localized_agent_text(seed, template, template);
    }
    templates
}

#[derive(Clone)]
pub struct WorkspaceDb {
    conn: Arc<Mutex<Connection>>,
}

impl WorkspaceDb {
    pub fn open(
        db_path: &Path,
        default_templates: &[AgentTemplate],
        default_max_auto_turns: usize,
        language: &str,
    ) -> Result<Self> {
        Self::open_with_defaults(db_path, default_max_auto_turns, language, || {
            Ok(default_templates.to_vec())
        })
    }

    pub(crate) fn open_with_defaults(
        db_path: &Path,
        default_max_auto_turns: usize,
        language: &str,
        templates: impl FnOnce() -> Result<Vec<AgentTemplate>>,
    ) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(db_path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS agents (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                role TEXT NOT NULL,
                avatar TEXT NOT NULL,
                color TEXT NOT NULL,
                system_prompt TEXT NOT NULL,
                skill_ids_json TEXT NOT NULL DEFAULT '[]',
                provider_id TEXT NOT NULL,
                model TEXT NOT NULL,
                extra_cli_args TEXT NOT NULL DEFAULT '',
                reasoning_effort TEXT NOT NULL DEFAULT '',
                can_use_fs INTEGER NOT NULL,
                can_use_shell INTEGER NOT NULL,
                can_use_serial INTEGER NOT NULL,
                require_approval_for_write INTEGER NOT NULL,
                dm_room_id TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS rooms (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                topic TEXT NOT NULL,
                member_ids_json TEXT NOT NULL,
                routing_mode TEXT NOT NULL,
                max_auto_turns INTEGER NOT NULL,
                is_paused INTEGER NOT NULL DEFAULT 0,
                worktree_path TEXT,
                worktree_branch TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS bmad_tasks (
                id TEXT PRIMARY KEY,
                room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
                version INTEGER NOT NULL,
                closed INTEGER NOT NULL,
                data TEXT NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS bmad_active_room ON bmad_tasks(room_id) WHERE closed = 0;
            CREATE INDEX IF NOT EXISTS bmad_room_history ON bmad_tasks(room_id);

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                room_id TEXT NOT NULL,
                sender_kind TEXT NOT NULL,
                sender_id TEXT,
                sender_name TEXT NOT NULL,
                content TEXT NOT NULL,
                tool_calls_json TEXT NOT NULL,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                reply_to_id TEXT,
                created_at TEXT NOT NULL,
                FOREIGN KEY(room_id) REFERENCES rooms(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS extension_records (
                plugin_id TEXT NOT NULL,
                id TEXT NOT NULL,
                fields TEXT NOT NULL,
                message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
                updated_at INTEGER NOT NULL,
                revision INTEGER NOT NULL DEFAULT 1,
                PRIMARY KEY(plugin_id, id)
            );
            CREATE INDEX IF NOT EXISTS idx_extension_records_updated
                ON extension_records(plugin_id, updated_at DESC);

            CREATE INDEX IF NOT EXISTS idx_messages_room_created
                ON messages(room_id, created_at);

            CREATE INDEX IF NOT EXISTS idx_messages_created ON messages(created_at);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                message_id UNINDEXED,
                room_id UNINDEXED,
                sender_name,
                content,
                tokenize='trigram'
            );

            CREATE TABLE IF NOT EXISTS memory_cursors (
                agent_id TEXT NOT NULL,
                room_id TEXT NOT NULL,
                last_message_id TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (agent_id, room_id)
            );

            CREATE TABLE IF NOT EXISTS approvals (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                room_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                agent_name TEXT NOT NULL,
                tool_name TEXT NOT NULL,
                arguments_json TEXT NOT NULL,
                description TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'approval',
                options_json TEXT NOT NULL DEFAULT '[]',
                selected_option TEXT,
                status TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_traces (
                id TEXT PRIMARY KEY,
                room_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                message_id TEXT,
                provider_kind TEXT NOT NULL,
                model TEXT NOT NULL,
                cli_command TEXT,
                status TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cached_input_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens INTEGER NOT NULL DEFAULT 0,
                context_window INTEGER NOT NULL DEFAULT 128000,
                is_estimated INTEGER NOT NULL DEFAULT 1,
                context_json TEXT NOT NULL DEFAULT '[]',
                steps_json TEXT NOT NULL DEFAULT '[]',
                stderr_log TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_agent_traces_room_agent
                ON agent_traces(room_id, agent_id, created_at DESC);

            CREATE TABLE IF NOT EXISTS api_usage (
                trace_id TEXT PRIMARY KEY,
                started_at INTEGER NOT NULL,
                agent_id TEXT NOT NULL,
                provider_kind TEXT NOT NULL,
                model TEXT NOT NULL,
                is_estimated INTEGER NOT NULL,
                input_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                cached_input_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                cost_usd REAL
            );
            CREATE INDEX IF NOT EXISTS idx_api_usage_started ON api_usage(started_at);

            CREATE TABLE IF NOT EXISTS room_agent_usage (
                room_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                last_context_tokens INTEGER NOT NULL DEFAULT 0,
                context_window INTEGER NOT NULL DEFAULT 128000,
                total_tokens_consumed INTEGER NOT NULL DEFAULT 0,
                turn_count INTEGER NOT NULL DEFAULT 0,
                is_estimated INTEGER NOT NULL DEFAULT 1,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (room_id, agent_id)
            );
            ",
        )?;

        history::migrate_fts_to_trigram(&mut conn)?;
        sessions::install(&mut conn)?;
        consolidations::install(&mut conn)?;
        legacy::import_records(&mut conn)?;
        let _ = conn.execute(
            "ALTER TABLE agents ADD COLUMN extra_cli_args TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE agents ADD COLUMN skill_ids_json TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        let _ = conn.execute("ALTER TABLE agents ADD COLUMN group_id TEXT", []);
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agents') WHERE name = 'reasoning_effort')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            conn.execute(
                "ALTER TABLE agents ADD COLUMN reasoning_effort TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agents') WHERE name = 'sidebar_order')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            conn.execute("ALTER TABLE agents ADD COLUMN sidebar_order INTEGER", [])?;
        }
        let _ = conn.execute(
            "ALTER TABLE approvals ADD COLUMN kind TEXT NOT NULL DEFAULT 'approval'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE approvals ADD COLUMN options_json TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE approvals ADD COLUMN selected_option TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE messages ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE rooms ADD COLUMN worktree_path TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE rooms ADD COLUMN worktree_branch TEXT",
            [],
        );

        Self::install_usage_tracking(&mut conn)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        // Newly chosen bindings may exactly match a historical preset.
        db.upgrade_team_skills()?;
        if db.list_agents()?.is_empty() {
            db.seed_defaults(&templates()?, default_max_auto_turns, language)?;
        }
        Ok(db)
    }

    fn install_usage_tracking(conn: &mut Connection) -> Result<()> {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'trigger' AND name = 'record_api_usage')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        for (column, kind) in [("last_context_tokens", "INTEGER"), ("cost_usd", "REAL")] {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_traces') WHERE name = ?1)",
                [column],
                |row| row.get::<_, bool>(0),
            )? {
                tx.execute(
                    &format!("ALTER TABLE agent_traces ADD COLUMN {column} {kind}"),
                    [],
                )?;
            }
        }
        // Only retained traces are available on the first upgrade.
        tx.execute_batch(
            "INSERT OR IGNORE INTO api_usage
             SELECT id, unixepoch(created_at), agent_id, provider_kind, model, is_estimated,
                    input_tokens, output_tokens, cached_input_tokens, total_tokens, cost_usd
             FROM agent_traces WHERE provider_kind != 'Local Mock' AND status != 'running'
               AND (is_estimated = 0 OR status IN ('completed', 'passed'));

             CREATE TRIGGER IF NOT EXISTS record_api_usage
             AFTER UPDATE OF status ON agent_traces
             WHEN NEW.provider_kind != 'Local Mock' AND NEW.status != 'running'
               AND (NEW.is_estimated = 0 OR NEW.status IN ('completed', 'passed'))
             BEGIN
                 INSERT OR REPLACE INTO api_usage VALUES (
                     NEW.id, unixepoch(NEW.created_at), NEW.agent_id, NEW.provider_kind, NEW.model,
                     NEW.is_estimated, NEW.input_tokens, NEW.output_tokens, NEW.cached_input_tokens,
                     NEW.total_tokens, NEW.cost_usd
                 );
             END;",
        )?;
        tx.commit()?;
        Ok(())
    }

    fn upgrade_team_skills(&self) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        // Upgrade once so users can unbind the skill later.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version = tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        if version >= 3 {
            return Ok(());
        }
        let current = crate::models::team_templates();
        for language in ["zh", "en"] {
            let mut previous = crate::models::previous_team_templates();
            for t in &mut previous {
                (t.role, t.system_prompt) = localized_agent_text(seed_locale_copy(language), t, t);
                if t.name == "Winston" {
                    t.system_prompt = t.system_prompt.replace("Alice", "Winston");
                }
            }
            let legacy = if language == "zh" {
                crate::models::legacy_chinese_agent_templates()
            } else {
                crate::models::legacy_default_agent_templates()
            };
            for old in legacy.into_iter().chain(previous) {
                let id = match old.id.as_str() {
                    "tpl-architect" => "bmad-architect",
                    "tpl-tester" => "bmad-tester",
                    id => id,
                };
                let Some(new) = current.iter().find(|t| t.id == id) else {
                    continue;
                };
                if new.skill_ids == old.skill_ids {
                    continue;
                }
                let mut presets = vec![old.skill_ids.clone()];
                if old.id == "tpl-architect" {
                    if version >= 2 {
                        presets.clear();
                    }
                    presets.push(vec!["bmad-task-brief".into()]);
                }
                if old.id == "bmad-architect" && version == 0 {
                    presets.push(old.skill_ids[..3].to_vec());
                }
                for skills in presets {
                    tx.execute(
                        "UPDATE agents SET skill_ids_json = ?1 WHERE name = ?2 AND role = ?3
                         AND system_prompt = ?4 AND skill_ids_json = ?5",
                        params![
                            serde_json::to_string(&new.skill_ids)?,
                            old.name,
                            old.role,
                            old.system_prompt,
                            serde_json::to_string(&skills)?
                        ],
                    )?;
                }
            }
        }
        tx.pragma_update(None, "user_version", 3)?;
        tx.commit()?;
        Ok(())
    }

    fn seed_defaults(
        &self,
        templates: &[AgentTemplate],
        default_max_auto_turns: usize,
        language: &str,
    ) -> Result<()> {
        let seed = seed_locale_copy(language);
        let english_defaults = crate::models::team_templates();
        let mut agent_ids = Vec::new();
        for tpl in templates {
            let (role, system_prompt) = match english_defaults.iter().find(|agent| agent.id == tpl.id) {
                Some(default) => localized_agent_text(seed, tpl, default),
                None => (tpl.role.clone(), tpl.system_prompt.clone()),
            };
            let agent = self.upsert_agent(UpsertAgentInput {
                id: None,
                group_id: None,
                name: tpl.name.clone(),
                role,
                avatar: tpl.avatar.clone(),
                color: tpl.color.clone(),
                system_prompt,
                skill_ids: tpl.skill_ids.clone(),
                provider_id: tpl.provider_id.clone(),
                model: tpl.model.clone(),
                extra_cli_args: tpl.extra_cli_args.clone(),
                reasoning_effort: String::new(),
                can_use_fs: tpl.can_use_fs,
                can_use_shell: tpl.can_use_shell,
                can_use_serial: tpl.can_use_serial,
                require_approval_for_write: tpl.require_approval_for_write,
            })?;
            agent_ids.push(agent.id);
        }

        if self
            .list_rooms()?
            .into_iter()
            .all(|r| r.kind == RoomKind::Dm)
        {
            let room = self.create_room(CreateRoomInput {
                name: seed.room_name.to_string(),
                topic: seed.topic.to_string(),
                member_ids: agent_ids,
                routing_mode: RoutingMode::AutoRespond,
                max_auto_turns: Some(default_max_auto_turns),
                create_worktree: false,
                worktree_branch: None,
            })?;

            let welcome = Message {
                id: Uuid::new_v4().to_string(),
                room_id: room.id,
                sender_kind: SenderKind::System,
                sender_id: None,
                sender_name: seed.system_sender.to_string(),
                content: seed.welcome.to_string(),
                tool_calls: Vec::new(),
                attachments: Vec::new(),
                reply_to_id: None,
                created_at: Utc::now().to_rfc3339(),
            };
            self.insert_message(&welcome)?;
        }

        Ok(())
    }

    pub fn list_agents(&self) -> Result<Vec<Agent>> {
        self.query_agents(false)
    }

    pub(crate) fn list_sidebar_agents(&self) -> Result<Vec<Agent>> {
        self.query_agents(true)
    }

    fn query_agents(&self, sidebar: bool) -> Result<Vec<Agent>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, role, avatar, color, system_prompt, provider_id, model,
                    extra_cli_args, can_use_fs, can_use_shell, can_use_serial,
                    require_approval_for_write, dm_room_id, created_at, skill_ids_json, group_id,
                    reasoning_effort
             FROM agents
             ORDER BY CASE WHEN ?1 THEN sidebar_order END NULLS LAST, created_at, rowid",
        )?;
        let rows = stmt.query_map([sidebar], |row| {
            let skill_ids_json: String = row.get(15)?;
            Ok(Agent {
                id: row.get(0)?,
                name: row.get(1)?,
                role: row.get(2)?,
                avatar: row.get(3)?,
                color: row.get(4)?,
                system_prompt: row.get(5)?,
                provider_id: row.get(6)?,
                model: row.get(7)?,
                extra_cli_args: row.get(8)?,
                can_use_fs: row.get::<_, i64>(9)? != 0,
                can_use_shell: row.get::<_, i64>(10)? != 0,
                can_use_serial: row.get::<_, i64>(11)? != 0,
                require_approval_for_write: row.get::<_, i64>(12)? != 0,
                dm_room_id: row.get(13)?,
                created_at: row.get(14)?,
                skill_ids: serde_json::from_str(&skill_ids_json).unwrap_or_default(),
                group_id: row.get(16)?,
                reasoning_effort: row.get(17)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_agent_groups(&self) -> Result<Vec<AgentGroup>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, sort_order, created_at FROM agent_groups
             ORDER BY sort_order ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AgentGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        let mut groups = Vec::new();
        for row in rows {
            groups.push(row?);
        }
        Ok(groups)
    }

    pub fn create_agent_group(&self, name: &str) -> Result<AgentGroup> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AiRoomError::InvalidInput("Group name cannot be empty".into()));
        }
        let group = AgentGroup {
            id: Uuid::new_v4().to_string(),
            name: name.to_string(),
            sort_order: Utc::now().timestamp_millis(),
            created_at: Utc::now().to_rfc3339(),
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO agent_groups (id, name, sort_order, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![group.id, group.name, group.sort_order, group.created_at],
        )?;
        Ok(group)
    }

    pub fn rename_agent_group(&self, group_id: &str, name: &str) -> Result<AgentGroup> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AiRoomError::InvalidInput("Group name cannot be empty".into()));
        }
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE agent_groups SET name = ?2 WHERE id = ?1",
            params![group_id, name],
        )?;
        if changed == 0 {
            return Err(AiRoomError::InvalidInput("Agent group not found".into()));
        }
        conn.query_row(
            "SELECT id, name, sort_order, created_at FROM agent_groups WHERE id = ?1",
            params![group_id],
            |row| {
                Ok(AgentGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    sort_order: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )
        .map_err(Into::into)
    }

    pub fn delete_agent_group(&self, group_id: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE agents SET group_id = NULL WHERE group_id = ?1",
            params![group_id],
        )?;
        tx.execute("DELETE FROM agent_groups WHERE id = ?1", params![group_id])?;
        tx.commit()?;
        Ok(())
    }

    fn validate_agent_group(conn: &Connection, group_id: Option<&str>) -> Result<()> {
        if let Some(group_id) = group_id {
            let exists = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM agent_groups WHERE id = ?1)",
                params![group_id],
                |row| row.get::<_, bool>(0),
            )?;
            if !exists {
                return Err(AiRoomError::InvalidInput("Agent group not found".into()));
            }
        }
        Ok(())
    }

    pub fn assign_agent_to_group(
        &self,
        agent_id: &str,
        group_id: Option<&str>,
        before_id: Option<&str>,
    ) -> Result<Agent> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        Self::validate_agent_group(&tx, group_id)?;
        let changed = tx.execute(
            "UPDATE agents SET group_id = ?2 WHERE id = ?1",
            params![agent_id, group_id],
        )?;
        if changed == 0 {
            return Err(AiRoomError::InvalidInput("Agent not found".into()));
        }
        let mut agents = tx
            .prepare(
                "SELECT id, group_id IS ?2 FROM agents WHERE id != ?1
                 ORDER BY sidebar_order NULLS LAST, created_at, rowid",
            )?
            .query_map(params![agent_id, group_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let index = match before_id {
            Some(target) => agents
                .iter()
                .position(|(id, in_group)| *in_group && id == target)
                .ok_or_else(|| AiRoomError::InvalidInput("Invalid insertion target".into()))?,
            None => agents.len(),
        };
        agents.insert(index, (agent_id.to_owned(), true));
        {
            let mut update = tx.prepare(
                "UPDATE agents SET sidebar_order = ?2 WHERE id = ?1 AND sidebar_order IS NOT ?2",
            )?;
            for (position, (id, _)) in agents.iter().enumerate() {
                update.execute(params![id, position])?;
            }
        }
        tx.commit()?;
        drop(conn);
        self.get_agent(agent_id)?
            .ok_or_else(|| AiRoomError::InvalidInput("Agent not found".into()))
    }

    pub fn get_agent(&self, agent_id: &str) -> Result<Option<Agent>> {
        let agents = self.list_agents()?;
        Ok(agents.into_iter().find(|a| a.id == agent_id))
    }

    pub fn upsert_agent(&self, input: UpsertAgentInput) -> Result<Agent> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let agent = Self::write_agent(&tx, input, true)?;
        tx.commit()?;
        Ok(agent)
    }

    fn write_agent(
        conn: &Connection,
        input: UpsertAgentInput,
        join_general: bool,
    ) -> Result<Agent> {
        let now = Utc::now().to_rfc3339();
        let skill_ids_json = serde_json::to_string(&input.skill_ids)?;
        if let Some(existing_id) = input.id.as_deref() {
            let existing: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT dm_room_id, created_at, group_id FROM agents WHERE id = ?1",
                    params![existing_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;

            if let Some((dm_room_id, created_at, group_id)) = existing {
                conn.execute(
                    "UPDATE agents
                     SET name = ?2, role = ?3, avatar = ?4, color = ?5, system_prompt = ?6,
                         provider_id = ?7, model = ?8, extra_cli_args = ?9, can_use_fs = ?10,
                         can_use_shell = ?11, can_use_serial = ?12, require_approval_for_write = ?13,
                         skill_ids_json = ?14, reasoning_effort = ?15
                     WHERE id = ?1",
                    params![
                        existing_id,
                        input.name,
                        input.role,
                        input.avatar,
                        input.color,
                        input.system_prompt,
                        input.provider_id,
                        input.model,
                        input.extra_cli_args,
                        input.can_use_fs as i64,
                        input.can_use_shell as i64,
                        input.can_use_serial as i64,
                        input.require_approval_for_write as i64,
                        skill_ids_json,
                        input.reasoning_effort,
                    ],
                )?;
                conn.execute(
                    "UPDATE rooms SET name = ?2, topic = ?3 WHERE id = ?1",
                    params![
                        dm_room_id,
                        format!("{} (私聊)", input.name),
                        format!("与 {} ({}) 的 1v1 专属对话窗口", input.name, input.role),
                    ],
                )?;
                return Ok(Agent {
                    id: existing_id.to_string(),
                    name: input.name,
                    role: input.role,
                    avatar: input.avatar,
                    color: input.color,
                    system_prompt: input.system_prompt,
                    provider_id: input.provider_id,
                    model: input.model,
                    extra_cli_args: input.extra_cli_args,
                    reasoning_effort: input.reasoning_effort,
                    can_use_fs: input.can_use_fs,
                    can_use_shell: input.can_use_shell,
                    can_use_serial: input.can_use_serial,
                    require_approval_for_write: input.require_approval_for_write,
                    dm_room_id,
                    created_at,
                    skill_ids: input.skill_ids,
                    group_id,
                });
            }
        }

        Self::validate_agent_group(conn, input.group_id.as_deref())?;
        let agent_id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let dm_room_id = Uuid::new_v4().to_string();
        let member_ids_json = serde_json::to_string(&vec![agent_id.clone()])?;

        conn.execute(
            "INSERT INTO rooms (id, kind, name, topic, member_ids_json, routing_mode, max_auto_turns, is_paused, created_at)
             VALUES (?1, 'dm', ?2, ?3, ?4, 'mentions_only', 1, 0, ?5)",
            params![
                dm_room_id,
                format!("{} (私聊)", input.name),
                format!("与 {} ({}) 的 1v1 专属对话窗口", input.name, input.role),
                member_ids_json,
                now,
            ],
        )?;

        conn.execute(
            "INSERT INTO agents (id, name, role, avatar, color, system_prompt, provider_id, model,
                                 extra_cli_args, can_use_fs, can_use_shell, can_use_serial,
                                 require_approval_for_write, dm_room_id, created_at, skill_ids_json,
                                 reasoning_effort, group_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                agent_id,
                input.name,
                input.role,
                input.avatar,
                input.color,
                input.system_prompt,
                input.provider_id,
                input.model,
                input.extra_cli_args,
                input.can_use_fs as i64,
                input.can_use_shell as i64,
                input.can_use_serial as i64,
                input.require_approval_for_write as i64,
                dm_room_id,
                now,
                skill_ids_json,
                input.reasoning_effort,
                input.group_id,
            ],
        )?;

        if join_general {
            let mut group_stmt = conn.prepare(
            "SELECT id, member_ids_json FROM rooms WHERE kind = 'group' AND (name = 'General' OR name = '全员大厅' OR name LIKE '%全员%')",
        )?;
            let groups_to_update: Vec<(String, String)> = group_stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .filter_map(|r| r.ok())
                .collect();
            drop(group_stmt);

            for (group_id, raw_members) in groups_to_update {
                if let Ok(mut members) = serde_json::from_str::<Vec<String>>(&raw_members) {
                    if !members.iter().any(|id| id == &agent_id) {
                        members.push(agent_id.clone());
                        let updated_json = serde_json::to_string(&members)?;
                        conn.execute(
                            "UPDATE rooms SET member_ids_json = ?2 WHERE id = ?1",
                            params![group_id, updated_json],
                        )?;
                    }
                }
            }
        }
        Ok(Agent {
            id: agent_id,
            name: input.name,
            role: input.role,
            avatar: input.avatar,
            color: input.color,
            system_prompt: input.system_prompt,
            provider_id: input.provider_id,
            model: input.model,
            extra_cli_args: input.extra_cli_args,
            reasoning_effort: input.reasoning_effort,
            can_use_fs: input.can_use_fs,
            can_use_shell: input.can_use_shell,
            can_use_serial: input.can_use_serial,
            require_approval_for_write: input.require_approval_for_write,
            dm_room_id,
            created_at: now,
            skill_ids: input.skill_ids,
            group_id: input.group_id,
        })
    }

    pub fn delete_agent(&self, agent_id: &str) -> Result<()> {
        let dm_room_id: Option<String> = {
            let conn = self.conn.lock().unwrap();
            let dm = conn
                .query_row(
                    "SELECT dm_room_id FROM agents WHERE id = ?1",
                    params![agent_id],
                    |r| r.get(0),
                )
                .optional()?;
            conn.execute("DELETE FROM agent_sessions WHERE agent_id = ?1", params![agent_id])?;
            conn.execute("DELETE FROM memory_cursors WHERE agent_id = ?1", params![agent_id])?;
            conn.execute("DELETE FROM memory_consolidations WHERE agent_id = ?1", params![agent_id])?;
            conn.execute("DELETE FROM agents WHERE id = ?1", params![agent_id])?;
            if let Some(ref room_id) = dm {
                conn.execute("DELETE FROM agent_sessions WHERE room_id = ?1", params![room_id])?;
                conn.execute("DELETE FROM memory_cursors WHERE room_id = ?1", params![room_id])?;
                conn.execute("DELETE FROM rooms WHERE id = ?1", params![room_id])?;
            }
            dm
        };

        if dm_room_id.is_some() {
            for mut room in self.list_rooms()? {
                if room.member_ids.iter().any(|id| id == agent_id) {
                    room.member_ids.retain(|id| id != agent_id);
                    self.update_room(&room)?;
                }
            }
        }
        Ok(())
    }

    pub fn list_rooms(&self) -> Result<Vec<Room>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, kind, name, topic, member_ids_json, routing_mode, max_auto_turns, is_paused, worktree_path, worktree_branch, created_at
             FROM rooms ORDER BY CASE WHEN kind='group' THEN 0 ELSE 1 END, created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind_str: String = row.get(1)?;
            let member_ids_json: String = row.get(4)?;
            let routing_str: String = row.get(5)?;
            Ok((
                row.get::<_, String>(0)?,
                kind_str,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                member_ids_json,
                routing_str,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, String>(10)?,
            ))
        })?;

        let mut rooms = Vec::new();
        for row in rows {
            let (
                id,
                kind_str,
                name,
                topic,
                member_ids_json,
                routing_str,
                max_turns,
                is_paused,
                worktree_path,
                worktree_branch,
                created_at,
            ) = row?;
            let kind = match kind_str.as_str() {
                "dm" => RoomKind::Dm,
                _ => RoomKind::Group,
            };
            let routing_mode = match routing_str.as_str() {
                "mentions_only" => RoutingMode::MentionsOnly,
                "round_robin" => RoutingMode::RoundRobin,
                _ => RoutingMode::AutoRespond,
            };
            let member_ids: Vec<String> = serde_json::from_str(&member_ids_json)?;
            rooms.push(Room {
                id,
                kind,
                name,
                topic,
                member_ids,
                routing_mode,
                max_auto_turns: max_turns.max(1) as usize,
                is_paused: is_paused != 0,
                worktree_path,
                worktree_branch,
                created_at,
            });
        }
        Ok(rooms)
    }

    pub(crate) fn active_bmad_updates(
        path: &Path,
        workspace_id: &str,
    ) -> Result<Vec<crate::bmad::TaskUpdate>> {
        // Checking badges must not initialize or migrate inactive projects.
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut stmt = conn.prepare("SELECT data FROM bmad_tasks WHERE closed = 0")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut updates = Vec::new();
        for data in rows {
            if let Ok(mut task) = serde_json::from_str::<crate::bmad::Task>(&data?) {
                task.restore_legacy_block();
                updates.push(task.update(workspace_id));
            }
        }
        Ok(updates)
    }

    pub fn bmad_tasks(&self, room_id: &str) -> Result<Vec<crate::bmad::Task>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT data FROM bmad_tasks WHERE room_id = ?1 ORDER BY rowid DESC LIMIT 11",
        )?;
        let rows = stmt.query_map([room_id], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn bmad_history(&self, room_id: &str, before: &str) -> Result<crate::bmad::HistoryPage> {
        use crate::bmad::{HistoryEntry, HistoryPage};
        // Keep the full reports on disk until a specific closed task is selected.
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, substr(json_extract(data, '$.spec.goal'), 1, 80),
                    json_extract(data, '$.status'), coalesce(json_extract(data, '$.demo'), 0)
             FROM bmad_tasks WHERE room_id = ?1 AND closed = 1
             AND rowid < (SELECT rowid FROM bmad_tasks WHERE room_id = ?1 AND id = ?2)
             ORDER BY rowid DESC LIMIT 21",
        )?;
        let mut entries = stmt.query_map([room_id, before], |row| {
            Ok(HistoryEntry {
                id: row.get(0)?,
                goal: row.get(1)?,
                status: row.get(2)?,
                demo: row.get(3)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let more = entries.len() > 20;
        entries.truncate(20);
        Ok(HistoryPage { entries, more })
    }

    pub fn bmad_archived_task(&self, room_id: &str, id: &str) -> Result<crate::bmad::Task> {
        let conn = self.conn.lock().unwrap();
        let data: String = conn.query_row(
            "SELECT data FROM bmad_tasks WHERE room_id = ? AND id = ? AND closed = 1",
            [room_id, id],
            |row| row.get(0),
        )?;
        Ok(serde_json::from_str(&data)?)
    }

    pub fn save_bmad_task(&self, task: &mut crate::bmad::Task) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        Self::write_task(&conn, task)
    }

    pub(crate) fn save_bmad_team(
        &self,
        task: &mut crate::bmad::Task,
        templates: &[AgentTemplate],
    ) -> Result<Room> {
        use crate::bmad::{invalid, Stage::*};
        let mut room = self
            .get_room(&task.room_id)?
            .filter(|r| r.kind == RoomKind::Group)
            .ok_or_else(|| invalid("请在群聊配置团队"))?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current: String = tx.query_row(
            "SELECT member_ids_json FROM rooms WHERE id = ? AND kind = 'group'",
            [&room.id],
            |row| row.get(0),
        )?;
        let original: Vec<String> = serde_json::from_str(&current)?;
        if original != room.member_ids {
            return Err(invalid("群成员已变化，请刷新"));
        }
        let stages = task.spec.stages();
        if stages.len() != task.spec.members.len() {
            return Err(invalid("请检查任务阶段"));
        }
        let source: Option<(String, String)> = if let Some(i) = stages.iter().position(|s| *s == Design) {
            let id = &task.spec.members[i];
            if !original.contains(id) {
                return Err(invalid("请选择群内方案负责人"));
            }
            Some(tx.query_row(
                "SELECT provider_id, model FROM agents WHERE id = ?",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        } else {
            None
        };
        for (stage, id) in stages.into_iter().zip(&mut task.spec.members) {
            if original.contains(id) {
                continue;
            }
            let template = match stage {
                Business => Some("bmad-analyst"),
                Product => Some("bmad-pm"),
                UiDesign => Some("bmad-ux"),
                Breakdown => Some("bmad-po"),
                Specialist(_) | Plugin(_) => None,
                _ => return Err(invalid("基础阶段请选择群内成员")),
            };
            if let Some(template_id) = id.strip_prefix("new:") {
                if template != Some(template_id) {
                    return Err(invalid("员工模板与角色不匹配"));
                }
                let (provider_id, model) = source.as_ref().ok_or_else(|| invalid("缺少方案负责人"))?;
                let t = templates
                    .iter()
                    .find(|t| t.id == template_id)
                    .ok_or_else(|| invalid("找不到员工模板"))?;
                if tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agents WHERE name = ?)",
                    [&t.name],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Err(invalid("已有同名成员，请刷新并选择已有成员"));
                }
                *id = Self::write_agent(
                    &tx,
                    UpsertAgentInput {
                        id: None,
                        group_id: None,
                        name: t.name.clone(),
                        role: t.role.clone(),
                        avatar: t.avatar.clone(),
                        color: t.color.clone(),
                        system_prompt: t.system_prompt.clone(),
                        skill_ids: t.skill_ids.clone(),
                        provider_id: provider_id.clone(),
                        model: model.clone(),
                        extra_cli_args: String::new(),
                        reasoning_effort: String::new(),
                        can_use_fs: t.can_use_fs,
                        can_use_shell: false,
                        can_use_serial: false,
                        require_approval_for_write: true,
                    },
                    false,
                )?
                .id;
            } else if let Some(existing) = id.strip_prefix("invite:") {
                if !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agents WHERE id = ?)",
                    [existing],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Err(invalid("员工已移除，请刷新"));
                }
                *id = existing.to_string();
            } else {
                return Err(invalid("请确认要加入群聊的成员"));
            }
            if !room.member_ids.contains(id) {
                room.member_ids.push(id.clone());
            }
        }
        task.spec.validate(&room.member_ids)?;
        tx.execute(
            "UPDATE rooms SET member_ids_json = ? WHERE id = ?",
            params![serde_json::to_string(&room.member_ids)?, room.id],
        )?;
        Self::write_task(&tx, task)?;
        tx.commit()?;
        Ok(room)
    }

    fn write_task(conn: &Connection, task: &mut crate::bmad::Task) -> Result<()> {
        let previous = task.version;
        task.version += 1;
        let data = serde_json::to_string(task)?;
        let changed = if previous == 0 {
            conn.execute(
                "INSERT OR IGNORE INTO bmad_tasks(id, room_id, version, closed, data) VALUES (?1, ?2, 1, 0, ?3)",
                params![task.id, task.room_id, data],
            )?
        } else {
            conn.execute(
                "UPDATE bmad_tasks SET version = ?1, closed = ?2, data = ?3
                 WHERE id = ?4 AND room_id = ?5 AND version = ?6 AND closed = 0",
                params![
                    task.version,
                    task.closed(),
                    data,
                    task.id,
                    task.room_id,
                    previous
                ],
            )?
        };
        if changed == 0 {
            return Err(crate::bmad::invalid("任务已变化或当前会话已有任务，请刷新"));
        }
        Ok(())
    }

    pub fn get_room(&self, room_id: &str) -> Result<Option<Room>> {
        Ok(self.list_rooms()?.into_iter().find(|r| r.id == room_id))
    }

    pub fn create_room(&self, input: CreateRoomInput) -> Result<Room> {
        let now = Utc::now().to_rfc3339();
        let room = Room {
            id: Uuid::new_v4().to_string(),
            kind: RoomKind::Group,
            name: input.name,
            topic: input.topic,
            member_ids: input.member_ids,
            routing_mode: input.routing_mode,
            max_auto_turns: input.max_auto_turns.unwrap_or(4).max(1),
            is_paused: false,
            worktree_path: None,
            worktree_branch: None,
            created_at: now,
        };
        let routing_str = match room.routing_mode {
            RoutingMode::MentionsOnly => "mentions_only",
            RoutingMode::RoundRobin => "round_robin",
            RoutingMode::AutoRespond => "auto_respond",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO rooms (id, kind, name, topic, member_ids_json, routing_mode, max_auto_turns, is_paused, worktree_path, worktree_branch, created_at)
             VALUES (?1, 'group', ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9)",
            params![
                room.id,
                room.name,
                room.topic,
                serde_json::to_string(&room.member_ids)?,
                routing_str,
                room.max_auto_turns as i64,
                room.worktree_path,
                room.worktree_branch,
                room.created_at,
            ],
        )?;
        Ok(room)
    }

    pub fn update_room(&self, room: &Room) -> Result<()> {
        let routing_str = match room.routing_mode {
            RoutingMode::MentionsOnly => "mentions_only",
            RoutingMode::RoundRobin => "round_robin",
            RoutingMode::AutoRespond => "auto_respond",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE rooms
             SET name = ?2, topic = ?3, member_ids_json = ?4, routing_mode = ?5, max_auto_turns = ?6, is_paused = ?7, worktree_path = ?8, worktree_branch = ?9
             WHERE id = ?1",
            params![
                room.id,
                room.name,
                room.topic,
                serde_json::to_string(&room.member_ids)?,
                routing_str,
                room.max_auto_turns as i64,
                room.is_paused as i64,
                room.worktree_path,
                room.worktree_branch,
            ],
        )?;
        Ok(())
    }

    pub fn set_room_paused(&self, room_id: &str, paused: bool) -> Result<Room> {
        let mut room = self
            .get_room(room_id)?
            .ok_or_else(|| AiRoomError::NotFound(format!("Room {room_id}")))?;
        room.is_paused = paused;
        self.update_room(&room)?;
        Ok(room)
    }

    pub fn delete_room(&self, room_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages_fts WHERE room_id = ?1", params![room_id])?;
        conn.execute("DELETE FROM agent_sessions WHERE room_id = ?1", params![room_id])?;
        conn.execute("DELETE FROM memory_cursors WHERE room_id = ?1", params![room_id])?;
        conn.execute(
            "DELETE FROM rooms WHERE id = ?1 AND kind = 'group'",
            params![room_id],
        )?;
        Ok(())
    }

    pub fn list_messages(&self, room_id: &str, limit: usize) -> Result<Vec<Message>> {
        self.list_messages_with_anchor(room_id, limit, None)
    }

    pub fn list_messages_with_anchor(
        &self,
        room_id: &str,
        limit: usize,
        anchor: Option<&str>,
    ) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt;
        let mut rows = if let Some(id) = anchor {
            stmt = conn.prepare(
                "WITH anchor AS (
                    SELECT created_at, rowid FROM messages WHERE room_id = ?1 AND id = ?2
                 ), earlier AS (
                    SELECT rowid FROM messages
                    WHERE room_id = ?1 AND (created_at, rowid) < (SELECT * FROM anchor)
                    ORDER BY created_at DESC, rowid DESC LIMIT ?3
                 ), later AS (
                    SELECT rowid FROM messages
                    WHERE room_id = ?1 AND (created_at, rowid) >= (SELECT * FROM anchor)
                    ORDER BY created_at, rowid LIMIT ?4
                 )
                 SELECT id, room_id, sender_kind, sender_id, sender_name, content, tool_calls_json, attachments_json, reply_to_id, created_at
                 FROM messages WHERE rowid IN (SELECT * FROM earlier UNION ALL SELECT * FROM later)
                 ORDER BY created_at DESC, rowid DESC",
            )?;
            let limit = limit.clamp(1, 121);
            stmt.query(params![room_id, id, limit / 2, limit - limit / 2])?
        } else {
            stmt = conn.prepare(
                "SELECT id, room_id, sender_kind, sender_id, sender_name, content, tool_calls_json, attachments_json, reply_to_id, created_at
                 FROM messages
                 WHERE room_id = ?1
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?2",
            )?;
            stmt.query(params![room_id, limit as i64])?
        };
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let kind_str: String = row.get(2)?;
            let tc_json: String = row.get(6)?;
            let att_json: String = row.get(7)?;
            let sender_kind = match kind_str.as_str() {
                "user" => SenderKind::User,
                "agent" => SenderKind::Agent,
                _ => SenderKind::System,
            };
            let tool_calls: Vec<ToolCallRecord> = serde_json::from_str(&tc_json)?;
            let attachments: Vec<Attachment> = serde_json::from_str(&att_json).unwrap_or_default();
            out.push(Message {
                id: row.get(0)?,
                room_id: row.get(1)?,
                sender_kind,
                sender_id: row.get(3)?,
                sender_name: row.get(4)?,
                content: row.get(5)?,
                tool_calls,
                attachments,
                reply_to_id: row.get(8)?,
                created_at: row.get(9)?,
            });
        }
        out.reverse();
        Ok(out)
    }

    pub fn list_input_history(&self, room_id: &str, before: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content FROM messages
             WHERE room_id = ?1 AND sender_kind = 'user' AND sender_id IS NULL
               AND trim(content, char(9, 10, 13, 32)) <> ''
               AND (created_at, rowid) < (
                   SELECT created_at, rowid FROM messages WHERE room_id = ?1 AND id = ?2
               )
             ORDER BY created_at DESC, rowid DESC LIMIT 30",
        )?;
        let rows = stmt.query_map(params![room_id, before], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn insert_message(&self, msg: &Message) -> Result<()> {
        let kind_str = match msg.sender_kind {
            SenderKind::User => "user",
            SenderKind::Agent => "agent",
            SenderKind::System => "system",
        };
        let tc_json = serde_json::to_string(&msg.tool_calls)?;
        // Persist attachment metadata without inline data_url so SQLite stays small.
        let stripped_atts: Vec<Attachment> = msg
            .attachments
            .iter()
            .map(|a| Attachment {
                data_url: None,
                ..a.clone()
            })
            .collect();
        let att_json = serde_json::to_string(&stripped_atts)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO messages (id, room_id, sender_kind, sender_id, sender_name, content, tool_calls_json, attachments_json, reply_to_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                msg.id,
                msg.room_id,
                kind_str,
                msg.sender_id,
                msg.sender_name,
                msg.content,
                tc_json,
                att_json,
                msg.reply_to_id,
                msg.created_at,
            ],
        )?;
        conn.execute(
            "INSERT INTO messages_fts (message_id, room_id, sender_name, content) VALUES (?1, ?2, ?3, ?4)",
            params![msg.id, msg.room_id, msg.sender_name, msg.content],
        )?;
        Ok(())
    }

    pub fn update_message(&self, msg: &Message) -> Result<()> {
        let tc_json = serde_json::to_string(&msg.tool_calls)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET content = ?2, tool_calls_json = ?3 WHERE id = ?1",
            params![msg.id, msg.content, tc_json],
        )?;
        conn.execute("DELETE FROM messages_fts WHERE message_id = ?1", params![msg.id])?;
        conn.execute(
            "INSERT INTO messages_fts (message_id, room_id, sender_name, content) VALUES (?1, ?2, ?3, ?4)",
            params![msg.id, msg.room_id, msg.sender_name, msg.content],
        )?;
        Ok(())
    }

    pub fn search_room_messages(
        &self,
        workspace_id: &str,
        workspace_name: &str,
        room_id: &str,
        query: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT m.id, r.name, m.sender_name, m.content, m.created_at
             FROM messages m JOIN rooms r ON r.id = m.room_id
             WHERE m.room_id = ?1
               AND (?3 IS NULL OR (m.created_at, m.rowid) < (
                   SELECT created_at, rowid FROM messages WHERE room_id = ?1 AND id = ?3
               ))
               AND (?5 IS NULL OR m.id IN (SELECT message_id FROM messages_fts WHERE messages_fts MATCH ?5))
               AND instr(lower(m.content), lower(?2))
             ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?4",
        )?;
        let fts = history::fts_prefilter(&[query.to_owned()], Some("content"));
        let rows = stmt.query_map(params![room_id, query, before, limit.min(100), fts], |row| {
            Ok(SearchHit {
                workspace_id: workspace_id.to_owned(),
                workspace_name: workspace_name.to_owned(),
                room_id: room_id.to_owned(),
                room_name: row.get(1)?,
                message_id: row.get(0)?,
                sender_name: row.get(2)?,
                snippet: make_snippet(&row.get::<_, String>(3)?, query),
                created_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn search_messages(
        &self,
        workspace_id: &str,
        workspace_name: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT m.id, m.room_id, r.name, m.sender_name, m.content, m.created_at
             FROM messages m JOIN rooms r ON r.id = m.room_id
             WHERE (?3 IS NULL OR m.id IN (SELECT message_id FROM messages_fts WHERE messages_fts MATCH ?3))
               AND (instr(lower(m.content), lower(?1)) OR instr(lower(m.sender_name), lower(?1)))
             ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?2",
        )?;
        let fts = history::fts_prefilter(&[trimmed.to_owned()], None);
        let rows = stmt.query_map(params![trimmed, limit, fts], |row| {
            Ok(SearchHit {
                workspace_id: workspace_id.to_owned(),
                workspace_name: workspace_name.to_owned(),
                room_id: row.get(1)?,
                room_name: row.get(2)?,
                message_id: row.get(0)?,
                sender_name: row.get(3)?,
                snippet: make_snippet(&row.get::<_, String>(4)?, trimmed),
                created_at: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn insert_approval(&self, approval: &ApprovalRequest) -> Result<()> {
        let status_str = match approval.status {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Rejected => "rejected",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO approvals (id, workspace_id, room_id, message_id, agent_id, agent_name, tool_name, arguments_json, description, kind, options_json, selected_option, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                approval.id,
                approval.workspace_id,
                approval.room_id,
                approval.message_id,
                approval.agent_id,
                approval.agent_name,
                approval.tool_name,
                serde_json::to_string(&approval.arguments)?,
                approval.description,
                approval.kind,
                serde_json::to_string(&approval.options)?,
                approval.selected_option,
                status_str,
                approval.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_pending_approvals(&self) -> Result<Vec<ApprovalRequest>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, workspace_id, room_id, message_id, agent_id, agent_name, tool_name, arguments_json, description, kind, options_json, selected_option, status, created_at
             FROM approvals
             WHERE status = 'pending'
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, String>(13)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, workspace_id, room_id, message_id, agent_id, agent_name, tool_name, args_json, description, kind, options_json, selected_option, status_str, created_at) =
                row?;
            let status = match status_str.as_str() {
                "approved" => ApprovalStatus::Approved,
                "rejected" => ApprovalStatus::Rejected,
                _ => ApprovalStatus::Pending,
            };
            let options: Vec<PromptOption> = serde_json::from_str(&options_json).unwrap_or_default();
            out.push(ApprovalRequest {
                id,
                workspace_id,
                room_id,
                message_id,
                agent_id,
                agent_name,
                tool_name,
                arguments: serde_json::from_str(&args_json)?,
                description,
                kind,
                options,
                selected_option,
                status,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn update_approval_status(
        &self,
        approval_id: &str,
        status: ApprovalStatus,
        selected_option: Option<&str>,
    ) -> Result<()> {
        let status_str = match status {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Rejected => "rejected",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE approvals SET status = ?2, selected_option = COALESCE(?3, selected_option) WHERE id = ?1",
            params![approval_id, status_str, selected_option],
        )?;
        Ok(())
    }

    pub fn insert_agent_trace(&self, trace: &AgentTurnTrace) -> Result<()> {
        let context_json = serde_json::to_string(&trace.context_messages)?;
        let steps_json = serde_json::to_string(&trace.steps)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO agent_traces (
                id, room_id, agent_id, message_id, provider_kind, model, cli_command,
                status, duration_ms, input_tokens, output_tokens, cached_input_tokens,
                total_tokens, context_window, is_estimated, context_json, steps_json,
                stderr_log, created_at, last_context_tokens, cost_usd
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                trace.id,
                trace.room_id,
                trace.agent_id,
                trace.message_id,
                trace.provider_kind,
                trace.model,
                trace.cli_command,
                trace.status,
                trace.duration_ms as i64,
                trace.usage.input_tokens as i64,
                trace.usage.output_tokens as i64,
                trace.usage.cached_input_tokens as i64,
                trace.usage.total_tokens as i64,
                trace.usage.context_window as i64,
                trace.usage.is_estimated as i32,
                context_json,
                steps_json,
                trace.stderr_log,
                trace.created_at,
                trace.usage.last_context_tokens,
                trace.usage.cost_usd,
            ],
        )?;
        let _ = conn.execute(
            "DELETE FROM agent_traces
             WHERE room_id = ?1 AND agent_id = ?2
               AND id NOT IN (
                 SELECT id FROM agent_traces
                 WHERE room_id = ?1 AND agent_id = ?2
                 ORDER BY created_at DESC
                 LIMIT 30
               )",
            params![trace.room_id, trace.agent_id],
        );
        Ok(())
    }

    pub fn update_agent_trace(&self, trace: &AgentTurnTrace) -> Result<bool> {
        let steps_json = serde_json::to_string(&trace.steps)?;
        let conn = self.conn.lock().unwrap();
        // Late events must never recreate cleared traces or undo cancellation.
        let changed = conn.execute(
            "UPDATE agent_traces SET
                message_id = ?2, cli_command = ?3, status = ?4, duration_ms = ?5,
                input_tokens = ?6, output_tokens = ?7, cached_input_tokens = ?8,
                total_tokens = ?9, context_window = ?10, is_estimated = ?11,
                steps_json = ?12, stderr_log = ?13,
                last_context_tokens = ?14, cost_usd = ?15
             WHERE id = ?1 AND (status = 'running' OR (status = 'canceled' AND ?4 = 'canceled'))",
            params![
                trace.id,
                trace.message_id,
                trace.cli_command,
                trace.status,
                trace.duration_ms as i64,
                trace.usage.input_tokens as i64,
                trace.usage.output_tokens as i64,
                trace.usage.cached_input_tokens as i64,
                trace.usage.total_tokens as i64,
                trace.usage.context_window as i64,
                trace.usage.is_estimated as i32,
                steps_json,
                trace.stderr_log,
                trace.usage.last_context_tokens,
                trace.usage.cost_usd,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn update_agent_trace_context(
        &self,
        trace_id: &str,
        context_messages: &[ContextMessageSnapshot],
    ) -> Result<()> {
        let context_json = serde_json::to_string(context_messages)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE agent_traces SET context_json = ?2 WHERE id = ?1",
            params![trace_id, context_json],
        )?;
        Ok(())
    }

    pub fn list_agent_traces(
        &self,
        agent_id: &str,
        room_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AgentTurnTrace>> {
        let conn = self.conn.lock().unwrap();
        let sql = if room_id.is_some() {
            "SELECT id, room_id, agent_id, message_id, provider_kind, model, cli_command,
                    status, duration_ms, input_tokens, output_tokens, cached_input_tokens,
                    total_tokens, context_window, is_estimated, context_json, steps_json,
                    stderr_log, created_at, last_context_tokens, cost_usd
             FROM agent_traces
             WHERE agent_id = ?1 AND room_id = ?2
             ORDER BY created_at DESC
             LIMIT ?3"
        } else {
            "SELECT id, room_id, agent_id, message_id, provider_kind, model, cli_command,
                    status, duration_ms, input_tokens, output_tokens, cached_input_tokens,
                    total_tokens, context_window, is_estimated, context_json, steps_json,
                    stderr_log, created_at, last_context_tokens, cost_usd
             FROM agent_traces
             WHERE agent_id = ?1
             ORDER BY created_at DESC
             LIMIT ?2"
        };
        let mut stmt = conn.prepare(sql)?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<AgentTurnTrace> {
            let context_json: String = row.get(15)?;
            let steps_json: String = row.get(16)?;
            let context_messages: Vec<ContextMessageSnapshot> =
                serde_json::from_str(&context_json).unwrap_or_default();
            let steps: Vec<TraceStep> = serde_json::from_str(&steps_json).unwrap_or_default();
            Ok(AgentTurnTrace {
                id: row.get(0)?,
                room_id: row.get(1)?,
                agent_id: row.get(2)?,
                message_id: row.get(3)?,
                provider_kind: row.get(4)?,
                model: row.get(5)?,
                cli_command: row.get(6)?,
                status: row.get(7)?,
                duration_ms: row.get::<_, i64>(8)?.max(0) as u64,
                usage: TokenUsage {
                    input_tokens: row.get::<_, i64>(9)?.max(0) as u64,
                    output_tokens: row.get::<_, i64>(10)?.max(0) as u64,
                    cached_input_tokens: row.get::<_, i64>(11)?.max(0) as u64,
                    total_tokens: row.get::<_, i64>(12)?.max(0) as u64,
                    context_window: row.get::<_, i64>(13)?.max(0) as u64,
                    is_estimated: row.get::<_, i32>(14)? != 0,
                    last_context_tokens: row.get(19)?,
                    cost_usd: row.get(20)?,
                },
                context_messages,
                steps,
                stderr_log: row.get(17)?,
                created_at: row.get(18)?,
            })
        };
        let mut out = Vec::new();
        if let Some(rid) = room_id {
            let rows = stmt.query_map(params![agent_id, rid, limit as i64], map_row)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let rows = stmt.query_map(params![agent_id, limit as i64], map_row)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn mark_trace_canceled(&self, trace_id: &str) -> Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let Some(steps_json) = tx
            .query_row(
                "SELECT steps_json FROM agent_traces WHERE id = ?1 AND status = 'running'",
                params![trace_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        else {
            return Ok(false);
        };
        // The inspector stops polling as soon as it sees a terminal status.
        let mut steps: Vec<TraceStep> = serde_json::from_str(&steps_json)?;
        for step in steps.iter_mut().filter(|step| step.status == "running") {
            step.status = "canceled".into();
        }
        let changed = tx.execute(
            "UPDATE agent_traces SET status = 'canceled', steps_json = ?2 WHERE id = ?1 AND status = 'running'",
            params![trace_id, serde_json::to_string(&steps)?],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn clear_agent_traces(&self, agent_id: &str, trace_id: Option<&str>) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let deleted = if let Some(tid) = trace_id {
            conn.execute(
                "DELETE FROM agent_traces WHERE agent_id = ?1 AND id = ?2",
                params![agent_id, tid],
            )?
        } else {
            conn.execute(
                "DELETE FROM agent_traces WHERE agent_id = ?1",
                params![agent_id],
            )?
        };
        Ok(deleted)
    }

    pub fn api_usage(&self, since: i64) -> Result<Vec<ApiUsageRow>> {
        self.api_usage_between(since, i64::MAX)
    }

    pub(crate) fn api_usage_between(&self, since: i64, through: i64) -> Result<Vec<ApiUsageRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, provider_kind, model, is_estimated, COUNT(*),
                    SUM(input_tokens), SUM(output_tokens), SUM(cached_input_tokens),
                    SUM(total_tokens), SUM(cost_usd), COUNT(cost_usd)
             FROM api_usage WHERE started_at BETWEEN ?1 AND ?2
             GROUP BY agent_id, provider_kind, model, is_estimated",
        )?;
        let rows = stmt.query_map([since, through], |row| {
            Ok(ApiUsageRow {
                agent_id: row.get(0)?,
                provider_kind: row.get(1)?,
                model: row.get(2)?,
                is_estimated: row.get(3)?,
                turns: row.get(4)?,
                input_tokens: row.get(5)?,
                output_tokens: row.get(6)?,
                cached_input_tokens: row.get(7)?,
                total_tokens: row.get(8)?,
                cost_usd: row.get(9)?,
                priced_turns: row.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn record_room_agent_usage(
        &self,
        room_id: &str,
        agent_id: &str,
        usage: &TokenUsage,
    ) -> Result<RoomAgentStats> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO room_agent_usage (
                room_id, agent_id, last_context_tokens, context_window,
                total_tokens_consumed, turn_count, is_estimated, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7)
             ON CONFLICT(room_id, agent_id) DO UPDATE SET
                last_context_tokens = excluded.last_context_tokens,
                context_window = excluded.context_window,
                total_tokens_consumed = room_agent_usage.total_tokens_consumed + excluded.total_tokens_consumed,
                turn_count = room_agent_usage.turn_count + 1,
                is_estimated = excluded.is_estimated,
                updated_at = excluded.updated_at",
            params![
                room_id,
                agent_id,
                usage.context_tokens() as i64,
                usage.context_window as i64,
                usage.total_tokens as i64,
                usage.is_estimated as i32,
                now,
            ],
        )?;
        let stats = conn.query_row(
            "SELECT room_id, agent_id, last_context_tokens, context_window,
                    total_tokens_consumed, turn_count, is_estimated, updated_at
             FROM room_agent_usage WHERE room_id = ?1 AND agent_id = ?2",
            params![room_id, agent_id],
            |row| {
                Ok(RoomAgentStats {
                    room_id: row.get(0)?,
                    agent_id: row.get(1)?,
                    last_context_tokens: row.get::<_, i64>(2)?.max(0) as u64,
                    context_window: row.get::<_, i64>(3)?.max(0) as u64,
                    total_tokens_consumed: row.get::<_, i64>(4)?.max(0) as u64,
                    turn_count: row.get::<_, i64>(5)?.max(0) as u64,
                    is_estimated: row.get::<_, i32>(6)? != 0,
                    updated_at: row.get(7)?,
                })
            },
        )?;
        Ok(stats)
    }

    pub fn list_room_agent_stats(&self) -> Result<Vec<RoomAgentStats>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT room_id, agent_id, last_context_tokens, context_window,
                    total_tokens_consumed, turn_count, is_estimated, updated_at
             FROM room_agent_usage",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(RoomAgentStats {
                room_id: row.get(0)?,
                agent_id: row.get(1)?,
                last_context_tokens: row.get::<_, i64>(2)?.max(0) as u64,
                context_window: row.get::<_, i64>(3)?.max(0) as u64,
                total_tokens_consumed: row.get::<_, i64>(4)?.max(0) as u64,
                turn_count: row.get::<_, i64>(5)?.max(0) as u64,
                is_estimated: row.get::<_, i32>(6)? != 0,
                updated_at: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

fn make_snippet(content: &str, query: &str) -> String {
    let lower_content = content.to_lowercase();
    let lower_query = query.to_lowercase();
    if let Some(byte_idx) = lower_content.find(&lower_query) {
        let char_idx = lower_content[..byte_idx].chars().count();
        let chars: Vec<char> = content.chars().collect();
        let start = char_idx.saturating_sub(24).min(chars.len());
        let end = (char_idx + query.chars().count() + 56).min(chars.len());
        let mut s = String::new();
        if start > 0 {
            s.push_str("...");
        }
        s.extend(&chars[start..end]);
        if end < chars.len() {
            s.push_str("...");
        }
        s
    } else {
        content.chars().take(90).collect()
    }
}
