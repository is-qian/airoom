export type ProviderKind = 'open_ai_compatible' | 'codex_cli' | 'claude_cli' | 'agy_cli' | 'mock';

export type ReasoningEffort = 'none' | 'minimal' | 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export interface ModelOption {
  id: string;
  name: string;
}

export interface ProviderConfig {
  id: string;
  name: string;
  kind: ProviderKind;
  base_url: string;
  api_key: string;
  default_model: string;
  cli_args: string;
}

export interface AgentTemplate {
  id: string;
  name: string;
  role: string;
  avatar: string;
  color: string;
  system_prompt: string;
  skill_ids: string[];
  provider_id: string;
  model: string;
  extra_cli_args: string;
  can_use_fs: boolean;
  can_use_shell: boolean;
  can_use_serial: boolean;
  require_approval_for_write: boolean;
}

export interface RoleSkills extends Pick<AgentTemplate, 'id' | 'name' | 'role' | 'avatar' | 'skill_ids'> {
  default_skill_ids: string[];
}

export interface RoleChange {
  id: string;
  previous: string[];
  skill_ids: string[];
}

export type SkillSource = 'built_in' | 'global' | 'external';

export interface SkillFile {
  id: string;
  raw: string;
}

export interface SkillBinding {
  workspace_id: string;
  workspace_name: string;
  agent_id: string;
  agent_name: string;
}

export type SkillRequest =
  | { action: 'list' }
  | { action: 'save'; raw: string; previous?: SkillFile }
  | { action: 'prepare_delete'; previous: SkillFile }
  | { action: 'delete'; previous: SkillFile; unbind: SkillBinding[] }
  | { action: 'import'; path: string; replace?: SkillFile }
  | { action: 'add_root' | 'remove_root'; path: string }
  | { action: 'export'; id: string; path: string };

export interface SkillLibrary {
  skills: SkillDefinition[];
  roots: string[];
  external: Record<string, string>;
  bindings: Record<string, SkillBinding[]>;
  conflict: SkillFile | null;
  warnings: string[];
  selected: string | null;
}

export interface SkillDefinition {
  id: string;
  description: string;
  source: SkillSource;
  error: string | null;
}

export interface RemoteAccessConfig {
  enabled: boolean;
  bind_addr: string;
  token: string;
}

export interface RemoteServerStatus {
  running: boolean;
  enabled: boolean;
  bind_addr: string;
  token: string;
  urls: string[];
}

export interface RemoteDirListing {
  path: string;
  parent: string | null;
  dirs: string[];
}

export interface ProjectEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

export interface ProjectDirectory {
  path: string;
  parent: string | null;
  entries: ProjectEntry[];
}

export interface ProjectFilePreview {
  path: string;
  name: string;
  size: number;
  is_binary: boolean;
  mime_type: string;
  content: string;
  truncated: boolean;
}

export interface UploadProjectFileInput {
  name: string;
  data_base64: string;
}

export interface UpdateConfig {
  repository: string;
  mirror_prefix: string;
  include_prereleases: boolean;
}

export interface AppUpdateInfo {
  current_version: string;
  binary_kind: string;
  target_platform: string;
  repository: string;
  mirror_prefix: string;
  include_prereleases: boolean;
  executable_path: string;
  can_self_replace: boolean;
}

export interface UpdateCheckResult {
  current_version: string;
  binary_kind: string;
  target_platform: string;
  repository: string;
  latest_version: string | null;
  latest_tag: string | null;
  has_update: boolean;
  release_url: string | null;
  published_at: string | null;
  release_notes: string | null;
  asset_name: string | null;
  download_url: string | null;
  asset_size: number | null;
  sha256: string | null;
  executable_path: string;
  can_self_replace: boolean;
}

export interface ApplyUpdateResult {
  updated: boolean;
  installed_version: string;
  executable_path: string;
  backup_path: string | null;
  needs_restart: boolean;
  sha256_verified: boolean;
}

export interface FeishuChatBinding {
  chat_id: string;
  workspace_id: string;
  room_id: string;
  label: string;
}

export interface FeishuConfig {
  enabled: boolean;
  domain: string;
  mode: 'websocket' | 'webhook';
  app_id: string;
  app_secret: string;
  verification_token: string;
  encrypt_key: string;
  default_workspace_id: string | null;
  default_room_id: string | null;
  bindings: FeishuChatBinding[];
  subscriptions?: FeishuChatBinding[];
  forward_user_messages?: boolean;
  forward_agent_replies?: boolean;
  forward_progress?: boolean;
  forward_errors?: boolean;
  forward_approvals: boolean;
  auto_reply_group_mentions_only: boolean;
}

export interface FeishuStatus {
  app_id: string;
  enabled: boolean;
  mode: string;
  connected: boolean;
  domain: string;
  bot_name: string | null;
  bot_open_id: string | null;
  last_error: string | null;
  last_event_at: string | null;
  active_bindings: number;
  temporary_bindings?: FeishuChatBinding[];
  fixed_bindings?: FeishuChatBinding[];
}

export interface GlobalConfig {
  language?: string;
  remote_access?: RemoteAccessConfig;
  update?: UpdateConfig;
  feishu?: FeishuConfig;
  additional_feishu_bots?: FeishuConfig[];
  feishu_bindings_revision?: number;
  providers: ProviderConfig[];
  agent_templates: AgentTemplate[];
  default_max_auto_turns: number;
}

export interface WorkspaceInfo {
  id: string;
  name: string;
  path: string;
  created_at: string;
  last_opened_at: string;
  color?: string | null;
  default_serial_port: string | null;
  default_baud_rate: number;
}

export interface Agent {
  id: string;
  name: string;
  role: string;
  avatar: string;
  color: string;
  system_prompt: string;
  skill_ids: string[];
  provider_id: string;
  model: string;
  extra_cli_args: string;
  reasoning_effort?: ReasoningEffort | '';
  can_use_fs: boolean;
  can_use_shell: boolean;
  can_use_serial: boolean;
  require_approval_for_write: boolean;
  dm_room_id: string;
  created_at: string;
  group_id?: string | null;
}

export interface AgentGroup {
  id: string;
  name: string;
  sort_order: number;
  created_at: string;
}

export interface UpsertAgentInput {
  id?: string | null;
  group_id?: string;
  name: string;
  role: string;
  avatar: string;
  color: string;
  system_prompt: string;
  skill_ids: string[];
  provider_id: string;
  model: string;
  extra_cli_args: string;
  reasoning_effort?: ReasoningEffort | '';
  can_use_fs: boolean;
  can_use_shell: boolean;
  can_use_serial: boolean;
  require_approval_for_write: boolean;
}

export type RoomKind = 'group' | 'dm';
export type RoutingMode = 'mentions_only' | 'round_robin' | 'auto_respond';

export interface Room {
  id: string;
  kind: RoomKind;
  name: string;
  topic: string;
  member_ids: string[];
  routing_mode: RoutingMode;
  max_auto_turns: number;
  is_paused: boolean;
  worktree_path?: string | null;
  worktree_branch?: string | null;
  created_at: string;
}

export interface CreateRoomInput {
  name: string;
  topic: string;
  member_ids: string[];
  routing_mode: RoutingMode;
  max_auto_turns?: number;
  create_worktree?: boolean;
  worktree_branch?: string | null;
}

export type GitAction =
  | { action: 'stage' | 'unstage'; paths: string[] }
  | { action: 'commit'; message: string }
  | { action: 'pull' | 'push' }
  | { action: 'switch'; branch: string; remote: boolean };

export interface GitCommit {
  hash: string;
  author: string;
  committed_at: string;
  message: string;
}

export interface GitHistory {
  branch: string | null;
  offset: number;
  commits: GitCommit[];
  has_more: boolean;
}

export interface GitRepoInfo {
  is_git_repo: boolean;
  repo_root: string | null;
  current_branch: string | null;
  base_branch: string | null;
  effective_path: string;
  is_worktree: boolean;
  worktree_branch: string | null;
  worktree_exists: boolean;
}

export interface GitCommitFile {
  path: string;
  old_path: string | null;
  status: string;
  additions: number;
  deletions: number;
}

export interface GitCommitFiles {
  files: GitCommitFile[];
  truncated: boolean;
}

export interface GitFileChange extends GitCommitFile {
  staged: boolean;
  size_bytes: number;
}

export interface GitStatusResponse {
  repo: GitRepoInfo;
  changes: GitFileChange[];
  branches: string[];
  remote_branches: string[];
  upstream: string | null;
  detached: boolean;
  ahead: number;
  behind: number;
}

export interface GitDiffLine {
  kind: 'hunk' | 'context' | 'add' | 'del' | 'meta';
  old_line: number | null;
  new_line: number | null;
  content: string;
}

export interface GitDiffFile {
  path: string;
  status: string;
  is_binary: boolean;
  truncated: boolean;
  lines: GitDiffLine[];
}

export interface GitMergeResult {
  ok: boolean;
  summary: string;
  conflicts: string[];
}

export interface DiffAnnotation {
  id: string;
  filePath: string;
  lineNumber: number | null;
  lineKind: string;
  codeSnippet: string;
  comment: string;
}

export type SenderKind = 'user' | 'agent' | 'system';

export interface ToolCallRecord {
  id: string;
  name: string;
  arguments: Record<string, unknown>;
  result: string | null;
  status: string;
}

export interface Attachment {
  id: string;
  kind: string;
  name: string;
  mime_type: string;
  rel_path: string;
  size_bytes: number;
  data_url?: string | null;
}

export interface SendImageInput {
  name: string;
  mime_type: string;
  data_base64: string;
}

export interface Message {
  id: string;
  room_id: string;
  sender_kind: SenderKind;
  sender_id: string | null;
  sender_name: string;
  content: string;
  tool_calls: ToolCallRecord[];
  attachments?: Attachment[];
  reply_to_id: string | null;
  created_at: string;
}

export type ApprovalStatus = 'pending' | 'approved' | 'rejected';

export interface PromptOption {
  id: string;
  label: string;
  description: string;
}

export interface ApprovalRequest {
  id: string;
  workspace_id: string;
  room_id: string;
  message_id: string;
  agent_id: string;
  agent_name: string;
  tool_name: string;
  arguments: Record<string, unknown>;
  description: string;
  kind?: 'approval' | 'choice' | string;
  options?: PromptOption[];
  selected_option?: string | null;
  status: ApprovalStatus;
  created_at: string;
}

export interface SerialPortInfo {
  port_name: string;
  usage?: { workspace_id: string; monitoring: boolean };
  port_type: string;
  description: string | null;
  manufacturer: string | null;
  serial_number: string | null;
  vid: number | null;
  pid: number | null;
}

export interface SerialLogEntry {
  sequence: number;
  hex?: string;
  timestamp: string;
  direction: 'rx' | 'tx' | 'sys' | string;
  data: string;
}

export interface SerialSessionStatus {
  session_id: string;
  virtual_port: string | null;
  workspace_id: string;
  port_name: string;
  baud_rate: number;
  connected: boolean;
  disconnect_error?: { timed_out: boolean; message: string };
  owner_agent_id: string | null;
  recent_logs: SerialLogEntry[];
}

export interface SearchHit {
  workspace_id: string;
  workspace_name: string;
  room_id: string;
  room_name: string;
  message_id: string;
  sender_name: string;
  snippet: string;
  created_at: string;
}

export interface QuotaWindow {
  group: string;
  label: string;
  minutes: number | null;
  remaining_percent: number;
  resets_at: number | null;
}

export type AccountQuota =
  | { status: 'signed_out' | 'api_key' }
  | { status: 'available'; plan: string | null; credits: string | null; windows: QuotaWindow[] };

export interface ApiUsageRow {
  agent_id: string;
  provider_kind: string;
  model: string;
  is_estimated: boolean;
  turns: number;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  total_tokens: number;
  cost_usd: number | null;
  priced_turns: number;
}

export interface TokenUsage {
  last_context_tokens?: number | null;
  cost_usd?: number | null;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  total_tokens: number;
  context_window: number;
  is_estimated: boolean;
}

export interface ContextMessageSnapshot {
  role: string;
  content: string;
  tool_calls_summary?: string | null;
  image_names: string[];
  estimated_tokens: number;
}

export interface TraceStep {
  timestamp: string;
  kind: string;
  title: string;
  detail: string;
  status: string;
}

export interface AgentTurnTrace {
  id: string;
  room_id: string;
  agent_id: string;
  message_id: string | null;
  provider_kind: string;
  model: string;
  cli_command?: string | null;
  status: string;
  duration_ms: number;
  usage: TokenUsage;
  context_messages: ContextMessageSnapshot[];
  steps: TraceStep[];
  stderr_log: string;
  created_at: string;
}

export interface RoomAgentStats {
  room_id: string;
  agent_id: string;
  last_context_tokens: number;
  context_window: number;
  total_tokens_consumed: number;
  turn_count: number;
  is_estimated: boolean;
  updated_at: string;
}

export interface AgentMemoryEntry {
  path: string;
  category: 'index' | 'note' | 'episode' | 'other' | string;
  title: string;
  summary?: string;
  snippet?: string;
  kind?: string | null;
  sources?: string[];
  superseded_by?: string | null;
  size_bytes?: number;
  modified_at: string;
  consolidated?: boolean;
}

export interface AgentMemorySession {
  agent_id: string;
  room_id: string;
  room_name?: string;
  provider_kind: string;
  session_id: string;
  fingerprint: string;
  last_message_id?: string | null;
  last_reply_id?: string | null;
  context_tokens: number;
  context_window: number;
  started_at: string;
  last_used_at: string;
  turns: number;
}

export interface MemoryConsolidationRecord {
  id: string;
  agent_id: string;
  mode: string;
  episodes: string[];
  notes: string[];
  summary: string;
  created_at: string;
}

export interface AgentMemoryOverview {
  dir: string;
  index_chars: number;
  index_budget: number;
  entries: AgentMemoryEntry[];
  pending_episodes: string[];
  sessions: AgentMemorySession[];
  consolidations: MemoryConsolidationRecord[];
  llm_available: boolean;
}

export interface MemoryConsolidationReport {
  ran: boolean;
  mode: string;
  episodes_processed: string[];
  notes_written: string[];
  obsolete_marked: string[];
  summary: string;
  fallback_reason?: string | null;
  consolidation_id?: string | null;
}

export interface TerminalStatus {
  workspace_id: string;
  running: boolean;
  shell: string;
  cwd: string;
  recent_output: string;
}

export interface AgentActivity {
  trace_id?: string;
  agent_id: string;
  room_id: string;
  status: string;
}

export interface WorkspaceActivity {
  pending_approvals: ApprovalRequest[];
  agent_activity?: AgentActivity[];
}

export interface WorkspaceSnapshot extends WorkspaceActivity {
  workspace: WorkspaceInfo;
  agents: Agent[];
  agent_groups?: AgentGroup[];
  available_skills?: SkillDefinition[];
  rooms: Room[];
  serial_status: SerialSessionStatus | null;
  room_agent_stats?: RoomAgentStats[];
}

export interface BmadUpdate {
  workspace_id: string;
  room_id: string;
  task_id: string;
  version: number;
  status: BmadTask['status'];
}

export type RuntimeEvent =
  | { type: 'workspace_plugin_event'; plugin_id: string; generation: string; workspace_id: string; name: string; data: unknown }
  | { type: 'plugin_event'; plugin_id: string; generation: string; name: string; data: unknown }
  | ({ type: 'bmad_changed' } & BmadUpdate)
  | { type: 'workspace_opened'; workspace: WorkspaceInfo }
  | { type: 'message_created'; workspace_id: string; message: Message }
  | { type: 'message_delta'; workspace_id: string; room_id: string; message_id: string; delta: string }
  | { type: 'message_updated'; workspace_id: string; message: Message }
  | { type: 'message_completed'; workspace_id: string; message: Message; bmad?: boolean }
  | { type: 'agent_status_changed'; workspace_id: string; trace_id?: string; agent_id: string; status: string; room_id: string | null }
  | { type: 'agent_usage_updated'; workspace_id: string; stats: RoomAgentStats }
  | { type: 'approval_requested'; approval: ApprovalRequest }
  | { type: 'approval_resolved'; workspace_id: string; approval_id: string; status: ApprovalStatus }
  | { type: 'room_updated'; workspace_id: string; room: Room }
  | { type: 'serial_log'; session_id: string; workspace_id: string; port_name: string; entry: SerialLogEntry }
  | { type: 'serial_status_changed'; status: SerialSessionStatus }
  | { type: 'terminal_output'; workspace_id: string; data: string }
  | { type: 'terminal_status_changed'; status: TerminalStatus }
  | { type: 'workspace_unread'; workspace_id: string; unread_count: number }
  | { type: 'error'; workspace_id: string | null; room_id: string | null; message: string };

export type BmadFlow = 'feature' | 'fix' | 'review';
export type ExtraStage = 'business' | 'product' | 'ui_design' | 'breakdown';
export type BmadStage = ExtraStage | 'analyze' | 'design' | 'build' | 'test' | 'review';
export type PluginStageId = `${string}:${string}`;
export interface PluginStage {
  title: string;
  titleZh: string;
  description: string;
  flows: BmadFlow[];
  review?: boolean;
  skills: string[];
}
export type StageCatalog = Record<string, PluginStage>;
export type BmadStep = BmadStage | { specialist: number } | { plugin: number };
export interface BmadLink {
  plugin: string;
  path: string;
  revision: string;
  inputs: string;
  checks: string[];
  propose: boolean;
  planning_access: boolean;
}
export interface BmadRecord {
  task_revision: number;
  round: number;
  stage: BmadStep;
  member: string;
  plugin: string;
  version: string;
  path: string;
  revision: string;
  checks: string[];
  outcome: 'clear' | 'findings' | 'incomplete' | 'unavailable' | 'published';
  result: {
    project?: string;
    revision?: string;
    checkedAt?: string;
    contextId?: string;
    checks?: [string, string, number?][];
    rows?: unknown[][];
  };
}
export interface BmadDuty {
  role: string;
  task: string;
  candidates?: string[];
}
export interface BmadSpec {
  duties?: (BmadDuty | null)[];
  plugin_stages?: { id: PluginStageId; position: number; definition?: PluginStage }[];
  extension?: BmadLink;
  specialist_roles?: string[];
  specialist_positions?: number[];
  extras?: ExtraStage[];
  extra_positions?: number[];
  preview_before_build?: boolean;
  build_serial?: boolean;
  test_serial?: boolean;
  goal: string;
  criteria: string[];
  flow: BmadFlow;
  members: string[];
  auto_fix_limit: number;
}
export type BmadTestWait = 'serial_access' | 'serial_not_opened' | 'serial_error' | 'device_evidence' | 'repeated';
export interface BmadHistory {
  entries: { id: string; goal: string; status: 'done' | 'dropped'; demo: boolean }[];
  more: boolean;
}

export interface BmadTask {
  extension_state?: {
    revision: string;
    path: string;
    round: number;
    pending?: { plan: object; preview?: { id: string; generation: string } };
  };
  extension_records?: BmadRecord[];
  id: string;
  room_id: string;
  spec: BmadSpec;
  retries: number;
  revision: number;
  version: number;
  step: number;
  status: 'ready' | 'running' | 'confirm' | 'awaiting_user' | 'paused' | 'blocked' | 'changes' | 'acceptance' | 'done' | 'dropped';
  demo: boolean;
  demo_steps?: number[];
  evidence: string[];
  error: string;
  reports: { revision: number; stage: BmadStep; role?: string; author: string; content: string; decision?: boolean; test_wait?: BmadTestWait }[];
}
export type BmadAction =
  | { action: 'create' | 'edit'; spec: BmadSpec }
  | { action: 'start' | 'confirm' | 'pause' | 'accept' | 'drop' }
  | { action: 'set_build_serial' | 'set_test_serial'; enabled: boolean }
  | { action: 'save'; evidence: string[] }
  | { action: 'respond'; approved: boolean; note: string }
  | { action: 'split'; developer: string; tester: string; reviewer: string }
  | { action: 'rework'; reason: string };
