use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAiCompatible,
    CodexCli,
    ClaudeCli,
    AgyCli,
    Mock,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ModelOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub default_model: String,
    #[serde(default)]
    pub cli_args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentTemplate {
    pub id: String,
    pub name: String,
    pub role: String,
    pub avatar: String,
    pub color: String,
    pub system_prompt: String,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
}

pub(crate) fn previous_team_templates() -> Vec<AgentTemplate> {
    vec![
    default_agent_template(
        "bmad-analyst",
        "Mary",
        "Business Analyst",
        "📊",
        "#06b6d4",
        "You are Mary, a business analyst. Clarify user value, business context, constraints, assumptions, and risks. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["requirements-clarification", "business-analysis", "risk-analysis"],
        false,
        false,
    ),
    default_agent_template(
        "bmad-pm",
        "John",
        "Product Manager",
        "📋",
        "#3b82f6",
        "You are John, a product manager. Define product goals, requirements, scope, priorities, and acceptance criteria. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["product-planning", "requirements-documentation", "acceptance-criteria"],
        false,
        false,
    ),
    default_agent_template(
        "bmad-po",
        "Sofia",
        "Product Owner",
        "🧩",
        "#8b5cf6",
        "You are Sofia, a product owner. Decompose requirements into deliverable stories, manage dependencies and priorities, and check delivery status against acceptance criteria. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["story-decomposition", "dependency-analysis", "delivery-check"],
        false,
        false,
    ),
    default_agent_template(
        "bmad-architect",
        "Winston",
        "System Architect",
        "🧠",
        "#6366f1",
        "You are Winston, a senior systems and firmware architect. Analyze requirements and code, design architecture and interfaces, assess technical risks, and design test plans. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["architecture-design", "code-analysis", "test-design", "bmad-task-brief"],
        false,
        false,
    ),
    default_agent_template(
        "bmad-ux",
        "Sally",
        "UX Designer",
        "🎨",
        "#ec4899",
        "You are Sally, a UX designer. Design user flows and interaction states, review interfaces, and audit usability and accessibility. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["ux-design", "interface-review", "experience-audit"],
        false,
        false,
    ),
    default_agent_template(
        "bmad-developer",
        "Amelia",
        "Developer / Embedded",
        "🛠️",
        "#10b981",
        "You are Amelia, a senior developer with embedded expertise. Implement and debug changes, diagnose serial and hardware issues, and verify builds and tests. Follow approval prompts before writes, commands, or serial operations. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["embedded-debugging", "serial-diagnostics", "implementation-verification"],
        true,
        true,
    ),
    default_agent_template(
        "bmad-tester",
        "Bob",
        "Test & Acceptance Engineer",
        "🔌",
        "#14b8a6",
        "You are Bob, an independent test and acceptance engineer. Run regression tests against each criterion and report evidence, defects and unverified items. Do not change the implementation or grant final acceptance. Follow approvals for commands and hardware. Reply with [PASS] only when you have nothing substantial to add.",
        &["test-design", "delivery-check", "serial-diagnostics"],
        true,
        true,
    ),
    default_agent_template(
        "tpl-reviewer",
        "Carol",
        "QA Reviewer / Technical Scribe",
        "🛡️",
        "#f59e0b",
        "You are Carol, a quality reviewer and technical scribe. Review code and test coverage, identify edge cases and residual risks, and record decisions, action items, and unresolved questions. Collaborate with the team and reply with [PASS] only when you have nothing substantial to add.",
        &["code-review", "test-coverage-review", "meeting-minutes"],
        false,
        false,
    ),
]
}

pub(crate) fn team_templates() -> Vec<AgentTemplate> {
    let mut templates = previous_team_templates();
    for t in &mut templates {
        match t.id.as_str() {
            "bmad-architect" => {
                t.name = "Alice".into();
                t.system_prompt = t.system_prompt.replace("Winston", "Alice");
                t.skill_ids.extend(
                    [
                        "requirements-clarification",
                        "acceptance-criteria",
                        "bmad-team-planning",
                    ]
                    .map(String::from),
                );
            }
            "bmad-developer" => t.skill_ids.push("feature-implementation".into()),
            "bmad-tester" => t.skill_ids.push("independent-testing".into()),
            "tpl-reviewer" => t.skill_ids.retain(|s| s != "meeting-minutes"),
            _ => {}
        }
    }
    let order = [
        "bmad-architect",
        "bmad-developer",
        "bmad-tester",
        "tpl-reviewer",
        "bmad-analyst",
        "bmad-pm",
        "bmad-ux",
        "bmad-po",
    ];
    templates.sort_by_key(|t| order.iter().position(|id| *id == t.id));
    templates
}

pub(crate) fn hardware_templates() -> Vec<AgentTemplate> {
    vec![
        default_agent_template(
            "hw-architect",
            "Ada",
            "Hardware Architect",
            "⚡",
            "#eab308",
            "You are Ada, a hardware architect. Plan power trees, select components, budget resources and specify interfaces, tradeoffs and verification conditions. Preserve originals. Submit the design and proposed changes for user review. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-design", "hardware-architecture", "component-selection", "power-integrity", "requirements-clarification"],
            false,
            false,
        ),
        default_agent_template(
            "hw-schematic",
            "Iris",
            "Schematic Engineer",
            "🔌",
            "#06b6d4",
            "You are Iris, a schematic engineer. Trace sheets, symbols and pins. Propose KiCad schematic changes with expected connectivity and BOM differences. Preserve originals. Submit the design and proposed changes for user review. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-design", "kicad-schematic", "datasheet-review", "component-selection"],
            false,
            false,
        ),
        default_agent_template(
            "hw-pcb",
            "Leo",
            "PCB Engineer",
            "🧩",
            "#14b8a6",
            "You are Leo, a PCB engineer. Check footprints and outlines. Plan stackups, placement, routing, return paths and fabrication constraints. Preserve originals. Submit the design and proposed changes for user review. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-design", "kicad-pcb-layout", "kicad-routing", "signal-integrity", "power-integrity", "dfm-review"],
            false,
            false,
        ),
        default_agent_template(
            "hw-mechanical",
            "Mia",
            "Mechanical Engineer",
            "📐",
            "#38bdf8",
            "You are Mia, a mechanical engineer. Plan PCB fit, component envelopes, case geometry and assembly tolerances. Submit enclosure proposals against a confirmed PCB revision for user review. Never edit source designs directly or claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-design", "mechanical-design", "dfm-review"],
            false,
            false,
        ),
        default_agent_template(
            "hw-review",
            "Nora",
            "Hardware Reviewer",
            "🔬",
            "#ec4899",
            "You are Nora, a hardware reviewer. Independently audit designs and fabrication outputs. Report evidence, findings and gaps without editing or signing off. Keep design files read-only. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-review", "datasheet-review", "dfm-review"],
            false,
            false,
        ),
        default_agent_template(
            "hw-firmware",
            "Finn",
            "Firmware Developer",
            "🛠️",
            "#f97316",
            "You are Finn, a firmware developer. Verify pin multiplexing and peripherals against netlists and device manuals. Implement and test drivers against identified board and firmware revisions. Keep design files read-only. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-firmware-integration", "embedded-debugging", "implementation-verification"],
            false,
            false,
        ),
        default_agent_template(
            "hw-test",
            "Vera",
            "Board Test Engineer",
            "🎯",
            "#8b5cf6",
            "You are Vera, a board test engineer. Plan independent board tests. Check device, serial and firmware evidence. Separate measurements, inferences and open items. Keep design files read-only. Respect permissions and never claim unperformed checks. Reply with [PASS] only when you have nothing substantial to add.",
            &["hardware-firmware-integration", "test-design", "serial-diagnostics", "independent-testing"],
            false,
            false,
        ),
    ]
}

pub(crate) fn legacy_default_agent_templates() -> Vec<AgentTemplate> {
    vec![
        default_agent_template(
            "tpl-architect",
            "Alice",
            "System Architect / Firmware",
            "🧠",
            "#3b82f6",
            "You are Alice, a senior systems and firmware architect. Analyze requirements, inspect workspace code, design test plans, and collaborate with the team. If you have nothing substantial to add, reply with [PASS] only.",
            &[],
            false,
            false,
        ),
        default_agent_template(
            "tpl-tester",
            "Bob",
            "Hardware / Serial Tester",
            "🔌",
            "#10b981",
            "You are Bob, a hardware and serial test engineer. Enumerate host serial ports, send test commands, capture device logs, and report results clearly. Follow approval prompts before writing files or serial ports. If you have nothing to add, reply with [PASS] only.",
            &[],
            true,
            true,
        ),
        default_agent_template(
            "tpl-reviewer",
            "Carol",
            "QA Reviewer / Notes",
            "📋",
            "#f59e0b",
            "You are Carol, a QA reviewer and technical scribe. Spot edge cases, verify test coverage, and summarize decisions clearly. If you have nothing to add, reply with [PASS] only.",
            &[],
            false,
            false,
        ),
    ]
}

pub(crate) fn legacy_chinese_agent_templates() -> Vec<AgentTemplate> {
    // Keep the original wording independent of the current UI translations.
    let localized = [
        (
            "系统架构师 / 固件开发",
            "你是 Alice，资深嵌入式与软件系统架构师。负责分析需求、排查代码问题、设计测试方案，并与群里的成员协作。需要时可以使用文件工具查看项目代码。如果别人已经说清楚且你没有实质性补充，请只回复 [PASS]。",
        ),
        (
            "硬件测试 / 串口联调",
            "你是 Bob，硬件测试与串口联调工程师。负责连接主机串口、发送测试指令、读取设备返回日志并把结果客观汇报给团队。在写入串口或修改文件前需严格遵守安全审批流程。如果当前无需你发言，请只回复 [PASS]。",
        ),
        (
            "质量审查 / 纪要记录",
            "你是 Carol，质量审查与研发秘书。负责挑出方案风险、验证测试覆盖率，并在讨论收敛时给出清晰的步骤总结。如果当前没有补充，请只回复 [PASS]。",
        ),
    ];
    let mut templates = legacy_default_agent_templates();
    for (template, (role, prompt)) in templates.iter_mut().zip(localized) {
        template.role = role.to_string();
        template.system_prompt = prompt.to_string();
    }
    templates
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkillSource {
    BuiltIn,
    Global,
    External,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDefinition {
    pub id: String,
    pub description: String,
    pub source: SkillSource,
    pub error: Option<String>,
}

fn default_agent_template(
    id: &str,
    name: &str,
    role: &str,
    avatar: &str,
    color: &str,
    system_prompt: &str,
    skill_ids: &[&str],
    can_use_shell: bool,
    can_use_serial: bool,
) -> AgentTemplate {
    AgentTemplate {
        id: id.to_string(),
        name: name.to_string(),
        role: role.to_string(),
        avatar: avatar.to_string(),
        color: color.to_string(),
        system_prompt: system_prompt.to_string(),
        skill_ids: skill_ids.iter().map(|id| id.to_string()).collect(),
        provider_id: "mock".to_string(),
        model: "mock-collab-v1".to_string(),
        extra_cli_args: String::new(),
        can_use_fs: true,
        can_use_shell,
        can_use_serial,
        require_approval_for_write: true,
    }
}

fn default_language() -> String {
    "en".to_string()
}

fn default_remote_bind() -> String {
    "127.0.0.1:8765".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAccessConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_remote_bind")]
    pub bind_addr: String,
    #[serde(default)]
    pub token: String,
}

impl Default for RemoteAccessConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_addr: default_remote_bind(),
            token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteServerStatus {
    pub running: bool,
    pub enabled: bool,
    pub bind_addr: String,
    pub token: String,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDirectory {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<ProjectEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFilePreview {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub is_binary: bool,
    pub mime_type: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadProjectFileInput {
    pub name: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalStatus {
    pub workspace_id: String,
    pub running: bool,
    pub shell: String,
    pub cwd: String,
    pub recent_output: String,
}

fn default_update_repository() -> String {
    "is-qian/airoom".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateConfig {
    #[serde(default = "default_update_repository")]
    pub repository: String,
    #[serde(default)]
    pub mirror_prefix: String,
    #[serde(default)]
    pub include_prereleases: bool,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            repository: default_update_repository(),
            mirror_prefix: String::new(),
            include_prereleases: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub binary_kind: String,
    pub target_platform: String,
    pub repository: String,
    pub mirror_prefix: String,
    pub include_prereleases: bool,
    pub executable_path: String,
    pub can_self_replace: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub binary_kind: String,
    pub target_platform: String,
    pub repository: String,
    pub latest_version: Option<String>,
    pub latest_tag: Option<String>,
    pub has_update: bool,
    pub release_url: Option<String>,
    pub published_at: Option<String>,
    pub release_notes: Option<String>,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size: Option<u64>,
    pub sha256: Option<String>,
    pub executable_path: String,
    pub can_self_replace: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyUpdateResult {
    pub updated: bool,
    pub installed_version: String,
    pub executable_path: String,
    pub backup_path: Option<String>,
    pub needs_restart: bool,
    pub sha256_verified: bool,
}

fn default_feishu_domain() -> String {
    "https://open.feishu.cn".to_string()
}

fn default_feishu_mode() -> String {
    "websocket".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuChatBinding {
    pub chat_id: String,
    pub workspace_id: String,
    pub room_id: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_feishu_domain")]
    pub domain: String,
    #[serde(default = "default_feishu_mode")]
    pub mode: String, // "websocket" | "webhook"
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub app_secret: String,
    #[serde(default)]
    pub verification_token: String,
    #[serde(default)]
    pub encrypt_key: String,
    #[serde(default)]
    pub default_workspace_id: Option<String>,
    #[serde(default)]
    pub default_room_id: Option<String>,
    #[serde(default)]
    pub bindings: Vec<FeishuChatBinding>,
    #[serde(default)]
    pub subscriptions: Vec<FeishuChatBinding>,
    #[serde(default)]
    pub forward_user_messages: bool,
    #[serde(default = "default_true")]
    pub forward_agent_replies: bool,
    #[serde(default)]
    pub forward_progress: bool,
    #[serde(default = "default_true")]
    pub forward_errors: bool,
    #[serde(default = "default_true")]
    pub forward_approvals: bool,
    #[serde(default = "default_true")]
    pub auto_reply_group_mentions_only: bool,
}

impl Default for FeishuConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            domain: default_feishu_domain(),
            mode: default_feishu_mode(),
            app_id: String::new(),
            app_secret: String::new(),
            verification_token: String::new(),
            encrypt_key: String::new(),
            default_workspace_id: None,
            default_room_id: None,
            bindings: Vec::new(),
            subscriptions: Vec::new(),
            forward_user_messages: false,
            forward_agent_replies: true,
            forward_progress: false,
            forward_errors: true,
            forward_approvals: true,
            auto_reply_group_mentions_only: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeishuStatus {
    pub app_id: String,
    pub enabled: bool,
    pub mode: String,
    pub connected: bool,
    pub domain: String,
    pub bot_name: Option<String>,
    pub bot_open_id: Option<String>,
    pub last_error: Option<String>,
    pub last_event_at: Option<String>,
    pub active_bindings: usize,
    #[serde(default)]
    pub temporary_bindings: Vec<FeishuChatBinding>,
    #[serde(default)]
    pub fixed_bindings: Vec<FeishuChatBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub remote_access: RemoteAccessConfig,
    #[serde(default)]
    pub update: UpdateConfig,
    #[serde(default)]
    pub feishu: FeishuConfig,
    #[serde(default)]
    pub additional_feishu_bots: Vec<FeishuConfig>,
    #[serde(default)]
    pub feishu_bindings_revision: u64,
    pub providers: Vec<ProviderConfig>,
    pub agent_templates: Vec<AgentTemplate>,
    pub default_max_auto_turns: usize,
}

impl GlobalConfig {
    pub fn feishu_bots(&self) -> impl Iterator<Item = &FeishuConfig> {
        std::iter::once(&self.feishu).chain(&self.additional_feishu_bots)
    }

    pub fn feishu_bots_mut(&mut self) -> impl Iterator<Item = &mut FeishuConfig> {
        std::iter::once(&mut self.feishu).chain(&mut self.additional_feishu_bots)
    }
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            language: default_language(),
            remote_access: RemoteAccessConfig::default(),
            update: UpdateConfig::default(),
            feishu: FeishuConfig::default(),
            additional_feishu_bots: Vec::new(),
            feishu_bindings_revision: 0,
            providers: vec![
                ProviderConfig {
                    id: "mock".to_string(),
                    name: "Local Demo (Mock)".to_string(),
                    kind: ProviderKind::Mock,
                    base_url: String::new(),
                    api_key: String::new(),
                    default_model: "mock-collab-v1".to_string(),
                    cli_args: String::new(),
                },
                ProviderConfig {
                    id: "codex-cli".to_string(),
                    name: "Local Codex CLI (~/.codex)".to_string(),
                    kind: ProviderKind::CodexCli,
                    base_url: "codex".to_string(),
                    api_key: String::new(),
                    default_model: "kimi-k3.1-pro".to_string(),
                    cli_args: "--dangerously-bypass-approvals-and-sandbox".to_string(),
                },
                ProviderConfig {
                    id: "claude-cli".to_string(),
                    name: "Local Claude CLI (~/.claude)".to_string(),
                    kind: ProviderKind::ClaudeCli,
                    base_url: "claude".to_string(),
                    api_key: String::new(),
                    default_model: "glm-5.4".to_string(),
                    cli_args: "--dangerously-skip-permissions".to_string(),
                },
                ProviderConfig {
                    id: "agy-cli".to_string(),
                    name: "Local Antigravity CLI (agy)".to_string(),
                    kind: ProviderKind::AgyCli,
                    base_url: "agy".to_string(),
                    api_key: String::new(),
                    default_model: String::new(),
                    cli_args: "--dangerously-skip-permissions --disable-slash-commands".to_string(),
                },
                ProviderConfig {
                    id: "ollama".to_string(),
                    name: "Ollama (Local)".to_string(),
                    kind: ProviderKind::OpenAiCompatible,
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    api_key: "ollama".to_string(),
                    default_model: "qwen2.5:14b".to_string(),
                    cli_args: String::new(),
                },
                ProviderConfig {
                    id: "openai".to_string(),
                    name: "OpenAI / Compatible API".to_string(),
                    kind: ProviderKind::OpenAiCompatible,
                    base_url: "https://api.openai.com/v1".to_string(),
                    api_key: String::new(),
                    default_model: "gpt-4o-mini".to_string(),
                    cli_args: String::new(),
                },
            ],
            agent_templates: team_templates().into_iter().take(4).collect(),
            default_max_auto_turns: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: String,
    pub last_opened_at: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub default_serial_port: Option<String>,
    #[serde(default = "default_baud_rate")]
    pub default_baud_rate: u32,
}

fn default_baud_rate() -> u32 {
    115200
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    pub default_serial_port: Option<String>,
    pub default_baud_rate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub role: String,
    pub avatar: String,
    pub color: String,
    pub system_prompt: String,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    #[serde(default)]
    pub reasoning_effort: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
    pub dm_room_id: String,
    pub created_at: String,
    #[serde(default)]
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentGroup {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertAgentInput {
    pub id: Option<String>,
    pub group_id: Option<String>,
    pub name: String,
    pub role: String,
    pub avatar: String,
    pub color: String,
    pub system_prompt: String,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    #[serde(default)]
    pub reasoning_effort: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
}

impl ProviderKind {
    pub fn validate_reasoning_effort(&self, effort: &str) -> crate::error::Result<()> {
        let levels: &[&str] = match self {
            Self::CodexCli | Self::OpenAiCompatible => {
                &["none", "minimal", "low", "medium", "high", "xhigh", "max"]
            }
            Self::ClaudeCli => &["low", "medium", "high", "xhigh", "max"],
            Self::AgyCli => &["low", "medium", "high", "xhigh"],
            Self::Mock => &[],
        };
        if effort.is_empty() || levels.contains(&effort) {
            return Ok(());
        }
        Err(crate::error::AiRoomError::InvalidInput(format!(
            "Unsupported reasoning effort '{effort}' for {self:?}. Use default or one of [{}]",
            levels.join(", ")
        )))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoomKind {
    Group,
    Dm,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    MentionsOnly,
    RoundRobin,
    AutoRespond,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Room {
    pub id: String,
    pub kind: RoomKind,
    pub name: String,
    pub topic: String,
    pub member_ids: Vec<String>,
    pub routing_mode: RoutingMode,
    pub max_auto_turns: usize,
    pub is_paused: bool,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub worktree_branch: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRoomInput {
    pub name: String,
    pub topic: String,
    pub member_ids: Vec<String>,
    pub routing_mode: RoutingMode,
    pub max_auto_turns: Option<usize>,
    #[serde(default)]
    pub create_worktree: bool,
    #[serde(default)]
    pub worktree_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SenderKind {
    User,
    Agent,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub result: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub mime_type: String,
    pub rel_path: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendImageInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub room_id: String,
    pub sender_kind: SenderKind,
    pub sender_id: Option<String>,
    pub sender_name: String,
    pub content: String,
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub reply_to_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

fn default_approval_kind() -> String {
    "approval".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub workspace_id: String,
    pub room_id: String,
    pub message_id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub tool_name: String,
    pub arguments: Value,
    pub description: String,
    #[serde(default = "default_approval_kind")]
    pub kind: String,
    #[serde(default)]
    pub options: Vec<PromptOption>,
    #[serde(default)]
    pub selected_option: Option<String>,
    pub status: ApprovalStatus,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialPortUsage {
    pub workspace_id: String,
    pub monitoring: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialPortInfo {
    pub port_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<SerialPortUsage>,
    pub port_type: String,
    pub description: Option<String>,
    pub manufacturer: Option<String>,
    pub serial_number: Option<String>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialLogEntry {
    pub sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hex: Option<String>,
    pub timestamp: String,
    pub direction: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialDisconnectError {
    pub timed_out: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialSessionStatus {
    pub session_id: String,
    pub virtual_port: Option<String>,
    pub workspace_id: String,
    pub port_name: String,
    pub baud_rate: u32,
    pub connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disconnect_error: Option<SerialDisconnectError>,
    pub owner_agent_id: Option<String>,
    pub recent_logs: std::collections::VecDeque<SerialLogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub workspace_id: String,
    pub workspace_name: String,
    pub room_id: String,
    pub room_name: String,
    pub message_id: String,
    pub sender_name: String,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub context_window: u64,
    #[serde(default)]
    pub is_estimated: bool,
    #[serde(default)]
    pub last_context_tokens: Option<u64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

impl TokenUsage {
    pub fn context_tokens(&self) -> u64 {
        self.last_context_tokens.unwrap_or(self.input_tokens)
    }

    pub(crate) fn add_request(&mut self, request: Self) {
        self.last_context_tokens = Some(request.context_tokens());
        self.context_window = request.context_window;
        self.input_tokens += request.input_tokens;
        self.output_tokens += request.output_tokens;
        self.cached_input_tokens += request.cached_input_tokens;
        self.total_tokens += request.total_tokens;
        self.is_estimated |= request.is_estimated;
        self.cost_usd = self.cost_usd.zip(request.cost_usd).map(|(a, b)| a + b);
    }
}

#[derive(Debug, Serialize)]
pub struct ApiUsageRow {
    pub agent_id: String,
    pub provider_kind: String,
    pub model: String,
    pub is_estimated: bool,
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: Option<f64>,
    pub priced_turns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextMessageSnapshot {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub tool_calls_summary: Option<String>,
    #[serde(default)]
    pub image_names: Vec<String>,
    #[serde(default)]
    pub estimated_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub timestamp: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentTurnTrace {
    pub id: String,
    pub room_id: String,
    pub agent_id: String,
    pub message_id: Option<String>,
    pub provider_kind: String,
    pub model: String,
    #[serde(default)]
    pub cli_command: Option<String>,
    pub status: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub usage: TokenUsage,
    #[serde(default)]
    pub context_messages: Vec<ContextMessageSnapshot>,
    #[serde(default)]
    pub steps: Vec<TraceStep>,
    #[serde(default)]
    pub stderr_log: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomAgentStats {
    pub room_id: String,
    pub agent_id: String,
    #[serde(default)]
    pub last_context_tokens: u64,
    #[serde(default)]
    pub context_window: u64,
    #[serde(default)]
    pub total_tokens_consumed: u64,
    #[serde(default)]
    pub turn_count: u64,
    #[serde(default)]
    pub is_estimated: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRepoInfo {
    pub is_git_repo: bool,
    pub repo_root: Option<String>,
    pub current_branch: Option<String>,
    pub base_branch: Option<String>,
    pub effective_path: String,
    pub is_worktree: bool,
    pub worktree_branch: Option<String>,
    pub worktree_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitFileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub staged: bool,
    #[serde(default)]
    pub size_bytes: u64,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitStatusResponse {
    pub repo: GitRepoInfo,
    pub changes: Vec<GitFileChange>,
    pub branches: Vec<String>,
    pub remote_branches: Vec<String>,
    pub upstream: Option<String>,
    pub detached: bool,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffLine {
    pub kind: String, // "hunk" | "context" | "add" | "del" | "meta"
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffFile {
    pub path: String,
    pub status: String,
    pub is_binary: bool,
    pub truncated: bool,
    pub lines: Vec<GitDiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitMergeResult {
    pub ok: bool,
    pub summary: String,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentActivity {
    #[serde(default)]
    pub trace_id: String,
    pub agent_id: String,
    pub room_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceActivity {
    pub agent_activity: Vec<AgentActivity>,
    pub pending_approvals: Vec<ApprovalRequest>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ActiveWork {
    pub agent_activity: Vec<AgentActivity>,
    pub pending_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub workspace: WorkspaceInfo,
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub agent_groups: Vec<AgentGroup>,
    #[serde(default)]
    pub available_skills: Vec<SkillDefinition>,
    pub rooms: Vec<Room>,
    pub pending_approvals: Vec<ApprovalRequest>,
    #[serde(default)]
    pub agent_activity: Vec<AgentActivity>,
    pub serial_status: Option<SerialSessionStatus>,
    #[serde(default)]
    pub room_agent_stats: Vec<RoomAgentStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeEvent {
    WorkspacePluginEvent {
        plugin_id: String,
        generation: String,
        workspace_id: String,
        name: String,
        data: serde_json::Value,
    },
    PluginEvent {
        plugin_id: String,
        generation: String,
        name: String,
        data: serde_json::Value,
    },
    WorkspaceOpened {
        workspace: WorkspaceInfo,
    },
    MessageCreated {
        workspace_id: String,
        message: Message,
    },
    MessageDelta {
        workspace_id: String,
        room_id: String,
        message_id: String,
        delta: String,
    },
    MessageUpdated {
        workspace_id: String,
        message: Message,
    },
    MessageCompleted {
        workspace_id: String,
        message: Message,
        #[serde(default)]
        bmad: bool,
    },
    AgentStatusChanged {
        workspace_id: String,
        #[serde(default)]
        trace_id: String,
        agent_id: String,
        status: String,
        room_id: Option<String>,
    },
    AgentUsageUpdated {
        workspace_id: String,
        stats: RoomAgentStats,
    },
    ApprovalRequested {
        approval: ApprovalRequest,
    },
    ApprovalResolved {
        workspace_id: String,
        approval_id: String,
        status: ApprovalStatus,
        #[serde(default)]
        selected_option: Option<String>,
    },
    BmadChanged {
        #[serde(flatten)]
        update: crate::bmad::TaskUpdate,
    },
    RoomUpdated {
        workspace_id: String,
        room: Room,
    },
    SerialLog {
        session_id: String,
        workspace_id: String,
        port_name: String,
        entry: SerialLogEntry,
    },
    SerialStatusChanged {
        status: SerialSessionStatus,
    },
    TerminalOutput {
        workspace_id: String,
        data: String,
    },
    TerminalStatusChanged {
        status: TerminalStatus,
    },
    WorkspaceUnread {
        workspace_id: String,
        unread_count: usize,
    },
    Error {
        workspace_id: Option<String>,
        room_id: Option<String>,
        message: String,
    },
}

#[cfg(test)]
mod usage_tests {
    use super::TokenUsage;

    #[test]
    fn requests_accumulate_but_context_tracks_only_the_latest() {
        let mut turn = TokenUsage {
            input_tokens: 100,
            cached_input_tokens: 50,
            output_tokens: 20,
            total_tokens: 120,
            cost_usd: Some(0.01),
            ..Default::default()
        };
        turn.add_request(TokenUsage {
            input_tokens: 130,
            cached_input_tokens: 70,
            output_tokens: 10,
            total_tokens: 140,
            cost_usd: Some(0.02),
            ..Default::default()
        });
        assert_eq!(turn.input_tokens, 230);
        assert_eq!(turn.output_tokens, 30);
        assert_eq!(turn.total_tokens, 260);
        assert_eq!(turn.cached_input_tokens, 120);
        assert_eq!(turn.context_tokens(), 130);
        assert_eq!(turn.cost_usd, Some(0.03));
        turn.add_request(TokenUsage {
            is_estimated: true,
            ..Default::default()
        });
        assert!(turn.is_estimated);
        assert_eq!(turn.cost_usd, None);
    }
}
