import type { SshConnection } from './ssh';
import type { RecordOperation, RecordResult } from './workspaceExtension';
import type { ActiveWork } from './agentActivity';
import { native } from './native';
import { setRemoteToken, transport, type RequestOptions } from './transport';
import type {
  Agent,
  AgentGroup,
  AgentMemoryOverview,
  AgentTemplate,
  AgentTurnTrace,
  MemoryConsolidationReport,
  AccountQuota,
  ApiUsageRow,
  AppUpdateInfo,
  ApplyUpdateResult,
  BmadTask,
  BmadHistory,
  BmadUpdate,
  BmadAction,
  CreateRoomInput,
  FeishuConfig,
  FeishuStatus,
  GitAction,
  GitDiffFile,
  GitHistory,
  GitCommitFiles,
  GitMergeResult,
  GitStatusResponse,
  GlobalConfig,
  Message,
  ModelOption,
  ProjectDirectory,
  ProjectEntry,
  ProjectFilePreview,
  RemoteDirListing,
  RemoteServerStatus,
  Room,
  RuntimeEvent,
  SearchHit,
  SendImageInput,
  SerialPortInfo,
  SerialSessionStatus,
  RoleChange,
  RoleSkills,
  SkillFile,
  SkillLibrary,
  SkillRequest,
  TerminalStatus,
  UpdateCheckResult,
  UploadProjectFileInput,
  UpsertAgentInput,
  WorkspaceActivity,
  WorkspaceInfo,
  WorkspaceSnapshot,
} from './types';

export { ApiError, getRemoteToken, setRemoteToken, onRemoteAuthRequired } from './transport';

// Every backend call is an HTTP-style request; the transport decides how it
// travels (in-process IPC, SSH tunnel or fetch).
const get = <T,>(path: string, opts?: RequestOptions) => transport.request<T>('GET', path, undefined, opts);
const post = <T,>(path: string, body: unknown = {}, opts?: RequestOptions) =>
  transport.request<T>('POST', path, body, opts);
const put = <T,>(path: string, body: unknown) => transport.request<T>('PUT', path, body);
const del = <T,>(path: string) => transport.request<T>('DELETE', path);

const enc = encodeURIComponent;
const ws = (workspaceId: string) => `/api/workspaces/${enc(workspaceId)}`;
const room = (workspaceId: string, roomId: string) => `${ws(workspaceId)}/rooms/${enc(roomId)}`;

function qs(params: Record<string, string | number | null | undefined>): string {
  const sp = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== '') {
      sp.set(k, String(v));
    }
  }
  const s = sp.toString();
  return s ? `?${s}` : '';
}

function skillRequest<T>(request: SkillRequest | { action: 'read'; id: string }
  | { action: 'role_skills'; language: string; changes: RoleChange[] }) {
  return post<T>('/api/skills', request);
}

type UpdateParams = {
  repository?: string;
  mirror_prefix?: string;
  include_prereleases?: boolean;
};

export const api = {
  listPlugins: () => get<import('./extensions').PluginInfo[]>('/api/plugins'),
  panelRequest: <T,>(id: string, request: {
    generation: string; workspaceId: string | null; roomId: string | null; method: string; args: unknown[];
  }) => post<T>(`/api/plugins/${enc(id)}/request`, request),
  pickPluginFile: native.pickPluginFile,
  managePlugin: <T,>(id: string, action: string, data?: string) =>
    transport.request<T>('POST', `/api/plugins/${enc(id)}/${enc(action)}`, data || undefined),

  getInitialWorkspaces: () => get<WorkspaceInfo[]>('/api/workspaces'),
  getStartupWorkspaceId: () => get<string | null>('/api/startup_workspace_id'),
  openWorkspace: (path: string) => post<WorkspaceSnapshot>('/api/workspaces/open', { path }),
  getWorkspaceSnapshot: (workspaceId: string) => get<WorkspaceSnapshot>(`${ws(workspaceId)}/snapshot`),
  listRooms: (workspaceId: string) => get<Room[]>(`${ws(workspaceId)}/rooms`),
  activeWork: () => get<ActiveWork>('/api/active_work', { signal: AbortSignal.timeout(10000) }),
  getWorkspaceActivity: (workspaceId: string) =>
    get<WorkspaceActivity>(`${ws(workspaceId)}/activity`, { signal: AbortSignal.timeout(10000) }),

  pickHardwareFile: native.pickHardwareFile,
  hardwareQuery: <T,>(workspaceId: string, roomId: string | null, request: Record<string, unknown>) =>
    post<T>(`${ws(workspaceId)}/hardware`, { room_id: roomId, request }),

  listProjectDirectory: (workspaceId: string, path = '', roomId?: string | null) =>
    get<ProjectDirectory>(`${ws(workspaceId)}/project${qs({ path, room_id: roomId })}`),
  openInFileManager: native.openInFileManager,
  readProjectFile: (workspaceId: string, path: string, roomId?: string | null) =>
    get<ProjectFilePreview>(`${ws(workspaceId)}/project/file${qs({ path, room_id: roomId })}`),
  /** Copy paths from the user's machine; only allowed when it is the host. */
  importProjectPaths: (workspaceId: string, targetDir: string, sourcePaths: string[], roomId?: string | null) =>
    post<string[]>(`${ws(workspaceId)}/project/import`, {
      room_id: roomId ?? null, target_dir: targetDir, source_paths: sourcePaths,
    }),
  uploadProjectFiles: (workspaceId: string, targetDir: string, files: UploadProjectFileInput[], roomId?: string | null) =>
    post<string[]>(`${ws(workspaceId)}/project/upload`, { room_id: roomId ?? null, target_dir: targetDir, files }),
  createProjectEntry: (workspaceId: string, parentDir: string, name: string, isDir: boolean, roomId?: string | null) =>
    post<ProjectEntry>(`${ws(workspaceId)}/project/entry`, {
      room_id: roomId ?? null, parent_dir: parentDir, name, is_dir: isDir,
    }),
  renameProjectEntry: (workspaceId: string, path: string, newName: string, roomId?: string | null) =>
    post<ProjectEntry>(`${ws(workspaceId)}/project/rename`, { room_id: roomId ?? null, path, new_name: newName }),
  deleteProjectEntry: (workspaceId: string, path: string, roomId?: string | null) =>
    del<void>(`${ws(workspaceId)}/project/entry${qs({ path, room_id: roomId })}`),

  removeWorkspace: (workspaceId: string) => del<void>(ws(workspaceId)),
  setWorkspaceColor: (workspaceId: string, color: string) => post<WorkspaceInfo>(`${ws(workspaceId)}/color`, { color }),
  reorderWorkspaces: (orderedIds: string[]) =>
    post<WorkspaceInfo[]>('/api/workspaces/reorder', { ordered_ids: orderedIds }),

  roleSkills: (language: string, changes: RoleChange[] = []) =>
    skillRequest<RoleSkills[]>({ action: 'role_skills', language, changes }),
  readSkill: (id: string) => skillRequest<SkillFile>({ action: 'read', id }),
  manageSkills: (request: SkillRequest) => skillRequest<SkillLibrary>(request),

  getAgentTemplates: (language: string) => get<AgentTemplate[]>(`/api/agent-templates${qs({ language })}`),
  accountQuota: (providerId: string) => get<AccountQuota>(`/api/providers/${enc(providerId)}/quota`),
  listProviderModels: (providerId: string) => get<ModelOption[]>(`/api/providers/${enc(providerId)}/models`),

  getGlobalConfig: () => get<GlobalConfig>('/api/config'),
  saveGlobalConfig: (config: GlobalConfig) => post<void>('/api/config', config),

  activeBmadUpdates: () => get<BmadUpdate[]>('/api/active_bmad_updates'),
  bmadTasks: (workspaceId: string, roomId: string) => get<BmadTask[]>(`${room(workspaceId, roomId)}/bmad`),
  bmadHistory: (workspaceId: string, roomId: string, before: string) =>
    get<BmadHistory>(`${room(workspaceId, roomId)}/bmad?before=${enc(before)}`),
  bmadArchivedTask: (workspaceId: string, roomId: string, id: string) =>
    get<BmadTask>(`${room(workspaceId, roomId)}/bmad?archived=${enc(id)}`),
  bmadCommand: (workspaceId: string, roomId: string, command: BmadAction & { id?: string; version?: number }) =>
    post<void>(`${room(workspaceId, roomId)}/bmad`, command),

  listMessages: (workspaceId: string, roomId: string, limit = 100, anchor?: string) =>
    get<Message[]>(`${room(workspaceId, roomId)}/messages${qs({ limit, anchor })}`),
  listInputHistory: (workspaceId: string, roomId: string, before: string) =>
    get<[string, string][]>(`${room(workspaceId, roomId)}/input-history${qs({ before })}`),
  sendMessage: (
    workspaceId: string,
    roomId: string,
    content: string,
    replyToId: string | null = null,
    images: SendImageInput[] = [],
  ) => post<Message>(`${room(workspaceId, roomId)}/messages`, { content, reply_to_id: replyToId, images }),

  upsertAgent: (workspaceId: string, input: UpsertAgentInput) => post<Agent>(`${ws(workspaceId)}/agents`, input),
  deleteAgent: (workspaceId: string, agentId: string) => del<void>(`${ws(workspaceId)}/agents/${enc(agentId)}`),
  createAgentGroup: (workspaceId: string, name: string) => post<AgentGroup>(`${ws(workspaceId)}/agent-groups`, { name }),
  renameAgentGroup: (workspaceId: string, groupId: string, name: string) =>
    put<AgentGroup>(`${ws(workspaceId)}/agent-groups/${enc(groupId)}`, { name }),
  deleteAgentGroup: (workspaceId: string, groupId: string) =>
    del<void>(`${ws(workspaceId)}/agent-groups/${enc(groupId)}`),
  assignAgentToGroup: (workspaceId: string, agentId: string, groupId: string | null, beforeId: string | null) =>
    post<Agent>(`${ws(workspaceId)}/agents/${enc(agentId)}/group`, { group_id: groupId, before_id: beforeId }),

  createRoom: (workspaceId: string, input: CreateRoomInput) => post<Room>(`${ws(workspaceId)}/rooms`, input),
  updateRoom: (workspaceId: string, value: Room) => put<Room>(`${ws(workspaceId)}/rooms`, value),
  deleteRoom: (workspaceId: string, roomId: string) => del<void>(room(workspaceId, roomId)),
  setRoomPaused: (workspaceId: string, roomId: string, paused: boolean) =>
    post<Room>(`${room(workspaceId, roomId)}/paused`, { paused }),
  cancelRoom: (workspaceId: string, roomId: string) =>
    post<{ canceled: boolean }>(`${room(workspaceId, roomId)}/cancel`).then((res) => res.canceled),

  bindRoomWorktree: (workspaceId: string, roomId: string, branchName: string | null = null) =>
    post<Room>(`${room(workspaceId, roomId)}/worktree/bind`, { branch_name: branchName }),
  unbindRoomWorktree: (workspaceId: string, roomId: string, removeFiles = true, force = false) =>
    post<Room>(`${room(workspaceId, roomId)}/worktree/unbind`, { remove_files: removeFiles, force }),
  mergeRoomWorktree: (workspaceId: string, roomId: string, commitMessage: string | null = null) =>
    post<GitMergeResult>(`${room(workspaceId, roomId)}/worktree/merge`, { commit_message: commitMessage }),

  gitPanel: (workspaceId: string, roomId: string | null, repo: string) => {
    const run = <T,>(request: GitAction | { action: 'repositories' | 'status' }
      | { action: 'history'; offset: number; head: string | null }
      | { action: 'commit_files'; hash: string }
      | { action: 'commit_diff'; hash: string; path: string }
      | { action: 'diff'; path: string; staged: boolean }) =>
      post<T>(`${ws(workspaceId)}/git/action`, { room_id: roomId, repo, request });
    return {
      repositories: () => run<string[]>({ action: 'repositories' }),
      status: () => run<GitStatusResponse>({ action: 'status' }),
      history: (offset: number, head: string | null) => run<GitHistory>({ action: 'history', offset, head }),
      commitFiles: (hash: string) => run<GitCommitFiles>({ action: 'commit_files', hash }),
      commitDiff: (hash: string, path: string) => run<GitDiffFile>({ action: 'commit_diff', hash, path }),
      diff: (path: string, staged: boolean) => run<GitDiffFile>({ action: 'diff', path, staged }),
      execute: (request: GitAction) => run<string>(request),
    };
  },
  getGitStatus: (workspaceId: string, roomId?: string | null) =>
    get<GitStatusResponse>(`${ws(workspaceId)}/git/status${qs({ room_id: roomId })}`),

  resolveInteraction: (
    workspaceId: string,
    approvalId: string,
    approved: boolean,
    selectedOption: string | null = null,
  ) => post<void>(`${ws(workspaceId)}/interactions/${enc(approvalId)}`, { approved, selected_option: selectedOption }),

  searchRoomMessages: (workspaceId: string, roomId: string, query: string, limit: number, before?: string) =>
    get<SearchHit[]>(`${room(workspaceId, roomId)}/search${qs({ query, limit, before })}`),
  searchMessages: (workspaceId: string | null, query: string, limit = 30) =>
    get<SearchHit[]>(`/api/search${qs({ workspace_id: workspaceId, query, limit })}`),

  extensionRecords: (workspaceId: string, plugin_id: string, generation: string, operation: RecordOperation) =>
    post<RecordResult>(`${ws(workspaceId)}/extension-records`, { plugin_id, generation, operation }),
  apiUsage: (workspaceId: string, since: number) => get<ApiUsageRow[]>(`${ws(workspaceId)}/usage${qs({ since })}`),
  apiUsage24h: (workspaceId: string) => get<ApiUsageRow[]>(`${ws(workspaceId)}/usage/24h`),

  listAgentTraces: (workspaceId: string, agentId: string, roomId: string | null = null, limit = 20) =>
    get<AgentTurnTrace[]>(`${ws(workspaceId)}/agents/${enc(agentId)}/traces${qs({ room_id: roomId, limit })}`),
  cancelAgentTrace: (workspaceId: string, agentId: string, traceId: string) =>
    post<{ canceled: boolean }>(`${ws(workspaceId)}/agents/${enc(agentId)}/traces/${enc(traceId)}/cancel`)
      .then((res) => res.canceled),
  clearAgentTraces: (workspaceId: string, agentId: string, traceId: string | null = null) =>
    del<{ deleted: number }>(`${ws(workspaceId)}/agents/${enc(agentId)}/traces${qs({ trace_id: traceId })}`)
      .then((res) => res.deleted),

  getAgentMemory: (workspaceId: string, agentId: string, query = '', limit = 100) =>
    get<AgentMemoryOverview>(`${ws(workspaceId)}/agents/${enc(agentId)}/memory${qs({ query, limit })}`),
  readAgentMemoryFile: (workspaceId: string, agentId: string, path: string) =>
    get<{ path: string; content: string }>(
      `${ws(workspaceId)}/agents/${enc(agentId)}/memory/file${qs({ path })}`,
    ),
  writeAgentMemoryFile: (workspaceId: string, agentId: string, path: string, content: string) =>
    put<{ path: string; bytes: number }>(`${ws(workspaceId)}/agents/${enc(agentId)}/memory/file`, {
      path,
      content,
    }),
  deleteAgentMemoryFile: (workspaceId: string, agentId: string, path: string) =>
    del<{ ok: boolean; path: string }>(
      `${ws(workspaceId)}/agents/${enc(agentId)}/memory/file${qs({ path })}`,
    ),
  createAgentMemoryNote: (
    workspaceId: string,
    agentId: string,
    input: { title: string; content: string; kind?: string; source_message_ids?: string[] },
  ) => post<{ path: string }>(`${ws(workspaceId)}/agents/${enc(agentId)}/memory/notes`, input),
  consolidateAgentMemory: (
    workspaceId: string,
    agentId: string,
    mode: 'auto' | 'rule' | 'llm' = 'auto',
  ) =>
    post<MemoryConsolidationReport>(
      `${ws(workspaceId)}/agents/${enc(agentId)}/memory/consolidate`,
      { mode },
    ),
  resetAgentMemorySessions: (workspaceId: string, agentId: string, roomId?: string | null) =>
    del<{ cleared: number; flushed_episodes: string[] }>(
      `${ws(workspaceId)}/agents/${enc(agentId)}/memory/sessions${qs({ room_id: roomId ?? undefined })}`,
    ),

  listSerialPorts: () => get<SerialPortInfo[]>('/api/serial/ports'),
  serialMonitorSupported: () => get<boolean>('/api/serial/monitor_supported'),
  startSerialMonitor: (workspaceId: string, portName: string, baudRate: number) =>
    post<SerialSessionStatus>(`${ws(workspaceId)}/serial/monitor/start`, { port_name: portName, baud_rate: baudRate }),
  stopSerialMonitor: (workspaceId: string, sessionId: string) =>
    post<void>(`${ws(workspaceId)}/serial/monitor/stop`, { session_id: sessionId }),
  openSerialPort: (workspaceId: string, portName: string, baudRate: number) =>
    post<SerialSessionStatus>(`${ws(workspaceId)}/serial/open`, { port_name: portName, baud_rate: baudRate }),
  closeSerialPort: (workspaceId: string) => post<void>(`${ws(workspaceId)}/serial/close`),
  writeSerialPort: (workspaceId: string, data: string, hexMode: boolean, appendNewline: boolean) =>
    post<number>(`${ws(workspaceId)}/serial/write`, { data, hex_mode: hexMode, append_newline: appendNewline }),
  setSerialControlLines: (workspaceId: string, dtr: boolean | null, rts: boolean | null) =>
    post<void>(`${ws(workspaceId)}/serial/control_lines`, { dtr, rts }),

  getTerminalStatus: (workspaceId: string, roomId?: string | null) =>
    get<TerminalStatus>(`${ws(workspaceId)}/terminal/status${qs({ room_id: roomId })}`),
  startTerminal: (workspaceId: string, cols = 80, rows = 24, roomId?: string | null) =>
    post<TerminalStatus>(`${ws(workspaceId)}/terminal/start`, { room_id: roomId ?? null, cols, rows }),
  writeTerminal: (workspaceId: string, data: string) => post<void>(`${ws(workspaceId)}/terminal/write`, { data }),
  resizeTerminal: (workspaceId: string, cols: number, rows: number) =>
    post<void>(`${ws(workspaceId)}/terminal/resize`, { cols, rows }),
  closeTerminal: (workspaceId: string, roomId?: string | null) =>
    post<TerminalStatus>(`${ws(workspaceId)}/terminal/close${qs({ room_id: roomId })}`),

  // Feishu / Lark connector management
  getFeishuStatuses: () => get<FeishuStatus[]>('/api/connectors/feishu/statuses'),
  testFeishuConnection: (config: FeishuConfig) => post<FeishuStatus>('/api/connectors/feishu/test', config),

  // Remote access server of the desktop app (local window only)
  getRemoteStatus: () => get<RemoteServerStatus>('/api/remote-access'),
  configureRemoteAccess: (enabled: boolean, bindAddr: string, token: string | null, regenerateToken: boolean) =>
    post<RemoteServerStatus>('/api/remote-access', {
      enabled, bind_addr: bindAddr, token, regenerate_token: regenerateToken,
    }),

  // Browser remote helpers
  verifyRemoteToken: async (token: string): Promise<boolean> => {
    try {
      await get<{ ok: boolean }>('/api/auth/verify', { token });
      setRemoteToken(token);
      return true;
    } catch {
      return false;
    }
  },
  browseRemoteDirs: (path?: string, includeHidden = false) =>
    get<RemoteDirListing>(`/api/fs/list${qs({ path, hidden: includeHidden ? 1 : undefined })}`),

  pickDirectory: (title = 'Select local project directory as workspace') => native.pickDirectory(title),

  listenEvents: (
    handler: (ev: RuntimeEvent) => void,
    onConnected?: (connection?: SshConnection) => void,
    onDisconnected?: (reason: string) => void,
  ) => transport.subscribe(handler, onConnected, onDisconnected),

  listenWorkspaceSwitch: native.listenWorkspaceSwitch,
  listenDragDrop: native.listenDragDrop,
  requestNotificationPermission: native.requestNotificationPermission,
  syncUnreadBadge: native.syncUnreadBadge,
  sendDesktopNotification: native.sendNotification,

  getUpdateInfo: () => get<AppUpdateInfo>('/api/update/info'),
  checkForUpdates: (params?: UpdateParams) => post<UpdateCheckResult>('/api/update/check', params ?? {}),
  applyUpdate: (params?: UpdateParams) => post<ApplyUpdateResult>('/api/update/apply', params ?? {}),
  /** The host restarts itself; the desktop app also stops its remote server first. */
  restartApp: () => post<{ restarting: boolean }>('/api/update/restart').then(() => {}),
};
