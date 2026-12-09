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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentTemplate {
    pub id: String,
    pub name: String,
    pub role: String,
    pub avatar: String,
    pub color: String,
    pub system_prompt: String,
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    pub providers: Vec<ProviderConfig>,
    pub agent_templates: Vec<AgentTemplate>,
    pub default_max_auto_turns: usize,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            providers: vec![
                ProviderConfig {
                    id: "mock".to_string(),
                    name: "本地演示模型 (Mock)".to_string(),
                    kind: ProviderKind::Mock,
                    base_url: String::new(),
                    api_key: String::new(),
                    default_model: "mock-collab-v1".to_string(),
                    cli_args: String::new(),
                },
                ProviderConfig {
                    id: "codex-cli".to_string(),
                    name: "本地 Codex CLI (~/.codex)".to_string(),
                    kind: ProviderKind::CodexCli,
                    base_url: "codex".to_string(),
                    api_key: String::new(),
                    default_model: "kimi-k3.1-pro".to_string(),
                    cli_args: "--dangerously-bypass-approvals-and-sandbox".to_string(),
                },
                ProviderConfig {
                    id: "claude-cli".to_string(),
                    name: "本地 Claude CLI (~/.claude)".to_string(),
                    kind: ProviderKind::ClaudeCli,
                    base_url: "claude".to_string(),
                    api_key: String::new(),
                    default_model: "glm-5.4".to_string(),
                    cli_args: "--dangerously-skip-permissions".to_string(),
                },
                ProviderConfig {
                    id: "agy-cli".to_string(),
                    name: "本地 Antigravity CLI (agy)".to_string(),
                    kind: ProviderKind::AgyCli,
                    base_url: "agy".to_string(),
                    api_key: String::new(),
                    default_model: String::new(),
                    cli_args: "--dangerously-skip-permissions --disable-slash-commands".to_string(),
                },
                ProviderConfig {
                    id: "ollama".to_string(),
                    name: "Ollama (本地)".to_string(),
                    kind: ProviderKind::OpenAiCompatible,
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    api_key: "ollama".to_string(),
                    default_model: "qwen2.5:14b".to_string(),
                    cli_args: String::new(),
                },
                ProviderConfig {
                    id: "openai".to_string(),
                    name: "OpenAI / 兼容接口".to_string(),
                    kind: ProviderKind::OpenAiCompatible,
                    base_url: "https://api.openai.com/v1".to_string(),
                    api_key: String::new(),
                    default_model: "gpt-4o-mini".to_string(),
                    cli_args: String::new(),
                },
            ],
            agent_templates: vec![
                AgentTemplate {
                    id: "tpl-architect".to_string(),
                    name: "Alice".to_string(),
                    role: "系统架构师 / 固件开发".to_string(),
                    avatar: "🧠".to_string(),
                    color: "#3b82f6".to_string(),
                    system_prompt: "你是 Alice，资深嵌入式与软件系统架构师。负责分析需求、排查代码问题、设计测试方案，并与群里的成员协作。需要时可以使用文件工具查看项目代码。如果别人已经说清楚且你没有实质性补充，请只回复 [PASS]。".to_string(),
                    provider_id: "mock".to_string(),
                    model: "mock-collab-v1".to_string(),
                    extra_cli_args: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
                AgentTemplate {
                    id: "tpl-tester".to_string(),
                    name: "Bob".to_string(),
                    role: "硬件测试 / 串口联调".to_string(),
                    avatar: "🔌".to_string(),
                    color: "#10b981".to_string(),
                    system_prompt: "你是 Bob，硬件测试与串口联调工程师。负责连接主机串口、发送测试指令、读取设备返回日志并把结果客观汇报给团队。在写入串口或修改文件前需严格遵守安全审批流程。如果当前无需你发言，请只回复 [PASS]。".to_string(),
                    provider_id: "mock".to_string(),
                    model: "mock-collab-v1".to_string(),
                    extra_cli_args: String::new(),
                    can_use_fs: true,
                    can_use_shell: true,
                    can_use_serial: true,
                    require_approval_for_write: true,
                },
                AgentTemplate {
                    id: "tpl-reviewer".to_string(),
                    name: "Carol".to_string(),
                    role: "质量审查 / 纪要记录".to_string(),
                    avatar: "📋".to_string(),
                    color: "#f59e0b".to_string(),
                    system_prompt: "你是 Carol，质量审查与研发秘书。负责挑出方案风险、验证测试覆盖率，并在讨论收敛时给出清晰的步骤总结。如果当前没有补充，请只回复 [PASS]。".to_string(),
                    provider_id: "mock".to_string(),
                    model: "mock-collab-v1".to_string(),
                    extra_cli_args: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
            ],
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
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
    pub dm_room_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertAgentInput {
    pub id: Option<String>,
    pub name: String,
    pub role: String,
    pub avatar: String,
    pub color: String,
    pub system_prompt: String,
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub extra_cli_args: String,
    pub can_use_fs: bool,
    pub can_use_shell: bool,
    pub can_use_serial: bool,
    pub require_approval_for_write: bool,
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
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRoomInput {
    pub name: String,
    pub topic: String,
    pub member_ids: Vec<String>,
    pub routing_mode: RoutingMode,
    pub max_auto_turns: Option<usize>,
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
pub struct Message {
    pub id: String,
    pub room_id: String,
    pub sender_kind: SenderKind,
    pub sender_id: Option<String>,
    pub sender_name: String,
    pub content: String,
    pub tool_calls: Vec<ToolCallRecord>,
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
pub struct SerialPortInfo {
    pub port_name: String,
    pub port_type: String,
    pub description: Option<String>,
    pub manufacturer: Option<String>,
    pub serial_number: Option<String>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialLogEntry {
    pub timestamp: String,
    pub direction: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialSessionStatus {
    pub workspace_id: String,
    pub port_name: String,
    pub baud_rate: u32,
    pub connected: bool,
    pub owner_agent_id: Option<String>,
    pub recent_logs: Vec<SerialLogEntry>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub workspace: WorkspaceInfo,
    pub agents: Vec<Agent>,
    pub rooms: Vec<Room>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub serial_status: Option<SerialSessionStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeEvent {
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
    AgentStatusChanged {
        workspace_id: String,
        agent_id: String,
        status: String,
        room_id: Option<String>,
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
    RoomUpdated {
        workspace_id: String,
        room: Room,
    },
    SerialLog {
        workspace_id: String,
        port_name: String,
        entry: SerialLogEntry,
    },
    SerialStatusChanged {
        status: SerialSessionStatus,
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
