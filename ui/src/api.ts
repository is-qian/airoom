import { desktop, listenSsh, sshRequest, sshWindow, type SshConnection } from './ssh';
import type { RecordOperation, RecordResult } from './workspaceExtension';
import type { ActiveWork } from './agentActivity';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import type {
  Agent,
  AgentGroup,
  AgentTemplate,
  AgentTurnTrace,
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

export function isTauriEnv(): boolean {
  return desktop && !sshWindow;
}

const REMOTE_TOKEN_KEY = 'airoom_remote_token';
const authListeners = new Set<() => void>();

export function getRemoteToken(): string {
  if (typeof window === 'undefined') return '';
  return window.localStorage.getItem(REMOTE_TOKEN_KEY) ?? '';
}

export function setRemoteToken(token: string): void {
  if (typeof window === 'undefined') return;
  if (token.trim()) {
    window.localStorage.setItem(REMOTE_TOKEN_KEY, token.trim());
  } else {
    window.localStorage.removeItem(REMOTE_TOKEN_KEY);
  }
}

export function onRemoteAuthRequired(cb: () => void): () => void {
  authListeners.add(cb);
  return () => {
    authListeners.delete(cb);
  };
}

function notifyAuthRequired(): void {
  authListeners.forEach((cb) => cb());
}

async function apiFetch<T>(
  path: string,
  init: RequestInit = {},
  overrideToken?: string,
): Promise<T> {
  if (sshWindow) return sshRequest<T>(path, init);
  const token = overrideToken ?? getRemoteToken();
  const headers = new Headers(init.headers ?? {});
  if (token) {
    headers.set('Authorization', `Bearer ${token}`);
  }
  if (init.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  const resp = await fetch(path, { ...init, headers });
  if (resp.status === 401) {
    notifyAuthRequired();
    throw new Error('Unauthorized: invalid or missing remote access token');
  }
  const text = await resp.text();
  if (!resp.ok) {
    try {
      const parsed = JSON.parse(text) as { error?: string };
      throw new Error(parsed.error || `HTTP ${resp.status}`);
    } catch (e) {
      if (e instanceof Error && e.message !== `HTTP ${resp.status}`) {
        throw e;
      }
      throw new Error(text || `HTTP ${resp.status}`);
    }
  }
  return (text ? JSON.parse(text) : undefined) as T;
}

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
  return isTauriEnv()
    ? invoke<T>('manage_skills', { request })
    : apiFetch<T>('/api/skills', { method: 'POST', body: JSON.stringify(request) });
}

export const api = {
  listPlugins: () => isTauriEnv()
    ? invoke<import('./extensions').PluginInfo[]>('list_plugins')
    : apiFetch<import('./extensions').PluginInfo[]>('/api/plugins'),
  panelRequest: <T,>(id: string, request: {
    generation: string; workspaceId: string | null; roomId: string | null; method: string; args: unknown[];
  }) => isTauriEnv()
    ? invoke<T>('panel_request', { id, request })
    : apiFetch<T>(`/api/plugins/${encodeURIComponent(id)}/request`, { method: 'POST', body: JSON.stringify(request) }),
  pickPluginFile: isTauriEnv()
    ? (id: string, generation: string, workspaceId: string, roomId: string | null) =>
        invoke<{ name: string; source: string } | null>('pick_plugin_file', { id, generation, workspaceId, roomId })
    : undefined,
  managePlugin: <T,>(id: string, action: string, data?: string) => isTauriEnv()
    ? invoke<T>('manage_plugin', {id, action, package: data ?? null})
    : apiFetch<T>(`/api/plugins/${encodeURIComponent(id)}/${encodeURIComponent(action)}`, { method: 'POST', body: data && JSON.stringify(data) }),
  getInitialWorkspaces: () =>
    isTauriEnv()
      ? invoke<WorkspaceInfo[]>('get_workspaces')
      : apiFetch<WorkspaceInfo[]>('/api/workspaces'),

  getStartupWorkspaceId: () =>
    isTauriEnv()
      ? invoke<string | null>('get_startup_workspace_id')
      : apiFetch<string | null>('/api/startup_workspace_id'),

  openWorkspace: (path: string) =>
    isTauriEnv()
      ? invoke<WorkspaceSnapshot>('open_workspace', { path })
      : apiFetch<WorkspaceSnapshot>('/api/workspaces/open', {
          method: 'POST',
          body: JSON.stringify({ path }),
        }),

  getWorkspaceSnapshot: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<WorkspaceSnapshot>('get_workspace_snapshot', { workspaceId })
      : apiFetch<WorkspaceSnapshot>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/snapshot`,
        ),

  listRooms: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<Room[]>('list_rooms', { workspaceId })
      : apiFetch<Room[]>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms`),

  activeWork: () =>
    isTauriEnv()
      ? invoke<ActiveWork>('active_work')
      : apiFetch<ActiveWork>('/api/active_work', { signal: AbortSignal.timeout(10000) }),

  getWorkspaceActivity: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<WorkspaceActivity>('get_workspace_activity', { workspaceId })
      : apiFetch<WorkspaceActivity>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/activity`,
          { signal: AbortSignal.timeout(10000) },
        ),

  pickHardwareFile: isTauriEnv()
    ? (workspaceId: string, roomId: string | null) =>
        invoke<{ name: string; source: string } | null>('pick_hardware_file', { workspaceId, roomId })
    : undefined,

  hardwareQuery: <T,>(workspaceId: string, roomId: string | null, request: Record<string, unknown>) =>
    isTauriEnv()
      ? invoke<T>('hardware_query', { workspaceId, roomId, request })
      : apiFetch<T>(`/api/workspaces/${encodeURIComponent(workspaceId)}/hardware`, {
          method: 'POST', body: JSON.stringify({ room_id: roomId, request }),
        }),

  listProjectDirectory: (workspaceId: string, path = '', roomId?: string | null) =>
    isTauriEnv()
      ? invoke<ProjectDirectory>('list_project_directory', {
          workspaceId,
          roomId: roomId ?? null,
          path,
        })
      : apiFetch<ProjectDirectory>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project${qs({ path, room_id: roomId })}`,
        ),

  openInFileManager: (workspaceId: string, path: string, roomId?: string | null) =>
    invoke<void>('open_in_file_manager', { workspaceId, roomId: roomId ?? null, path }),

  readProjectFile: (workspaceId: string, path: string, roomId?: string | null) =>
    isTauriEnv()
      ? invoke<ProjectFilePreview>('read_project_file', {
          workspaceId,
          roomId: roomId ?? null,
          path,
        })
      : apiFetch<ProjectFilePreview>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/file${qs({ path, room_id: roomId })}`,
        ),

  importProjectPaths: (
    workspaceId: string,
    targetDir: string,
    sourcePaths: string[],
    roomId?: string | null,
  ) =>
    invoke<string[]>('import_project_paths', {
      workspaceId,
      roomId: roomId ?? null,
      targetDir,
      sourcePaths,
    }),

  uploadProjectFiles: (
    workspaceId: string,
    targetDir: string,
    files: UploadProjectFileInput[],
    roomId?: string | null,
  ) =>
    isTauriEnv()
      ? invoke<string[]>('upload_project_files', {
          workspaceId,
          roomId: roomId ?? null,
          targetDir,
          files,
        })
      : apiFetch<string[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/upload`,
          {
            method: 'POST',
            body: JSON.stringify({
              room_id: roomId ?? null,
              target_dir: targetDir,
              files,
            }),
          },
        ),

  createProjectEntry: (
    workspaceId: string,
    parentDir: string,
    name: string,
    isDir: boolean,
    roomId?: string | null,
  ) =>
    isTauriEnv()
      ? invoke<ProjectEntry>('create_project_entry', {
          workspaceId,
          roomId: roomId ?? null,
          parentDir,
          name,
          isDir,
        })
      : apiFetch<ProjectEntry>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/entry`,
          {
            method: 'POST',
            body: JSON.stringify({
              room_id: roomId ?? null,
              parent_dir: parentDir,
              name,
              is_dir: isDir,
            }),
          },
        ),

  renameProjectEntry: (
    workspaceId: string,
    path: string,
    newName: string,
    roomId?: string | null,
  ) =>
    isTauriEnv()
      ? invoke<ProjectEntry>('rename_project_entry', {
          workspaceId,
          roomId: roomId ?? null,
          path,
          newName,
        })
      : apiFetch<ProjectEntry>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/rename`,
          {
            method: 'POST',
            body: JSON.stringify({
              room_id: roomId ?? null,
              path,
              new_name: newName,
            }),
          },
        ),

  deleteProjectEntry: (workspaceId: string, path: string, roomId?: string | null) =>
    isTauriEnv()
      ? invoke<void>('delete_project_entry', {
          workspaceId,
          roomId: roomId ?? null,
          path,
        })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/entry${qs({ path, room_id: roomId })}`,
          { method: 'DELETE' },
        ),

  removeWorkspace: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<void>('remove_workspace', { workspaceId })
      : apiFetch<void>(`/api/workspaces/${encodeURIComponent(workspaceId)}`, {
          method: 'DELETE',
        }),

  setWorkspaceColor: (workspaceId: string, color: string) =>
    isTauriEnv()
      ? invoke<WorkspaceInfo>('set_workspace_color', { workspaceId, color })
      : apiFetch<WorkspaceInfo>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/color`,
          {
            method: 'POST',
            body: JSON.stringify({ color }),
          },
        ),

  reorderWorkspaces: (orderedIds: string[]) =>
    isTauriEnv()
      ? invoke<WorkspaceInfo[]>('reorder_workspaces', { orderedIds })
      : apiFetch<WorkspaceInfo[]>('/api/workspaces/reorder', {
          method: 'POST',
          body: JSON.stringify({ ordered_ids: orderedIds }),
        }),

  roleSkills: (language: string, changes: RoleChange[] = []) =>
    skillRequest<RoleSkills[]>({ action: 'role_skills', language, changes }),
  readSkill: (id: string) => skillRequest<SkillFile>({ action: 'read', id }),
  manageSkills: (request: SkillRequest) => skillRequest<SkillLibrary>(request),

  getAgentTemplates: (language: string) =>
    isTauriEnv()
      ? invoke<AgentTemplate[]>('get_agent_templates', { language })
      : apiFetch<AgentTemplate[]>(`/api/agent-templates${qs({ language })}`),

  accountQuota: (providerId: string) =>
    isTauriEnv()
      ? invoke<AccountQuota>('account_quota', { providerId })
      : apiFetch<AccountQuota>(`/api/providers/${encodeURIComponent(providerId)}/quota`, { cache: 'no-store' }),

  listProviderModels: (providerId: string) =>
    isTauriEnv()
      ? invoke<ModelOption[]>('list_provider_models', { providerId })
      : apiFetch<ModelOption[]>(`/api/providers/${encodeURIComponent(providerId)}/models`, { cache: 'no-store' }),

  getGlobalConfig: () =>
    isTauriEnv()
      ? invoke<GlobalConfig>('get_global_config')
      : apiFetch<GlobalConfig>('/api/config'),

  saveGlobalConfig: (config: GlobalConfig) =>
    isTauriEnv()
      ? invoke<void>('save_global_config', { config })
      : apiFetch<void>('/api/config', {
          method: 'POST',
          body: JSON.stringify(config),
        }),

  activeBmadUpdates: () =>
    isTauriEnv()
      ? invoke<BmadUpdate[]>('active_bmad_updates')
      : apiFetch<BmadUpdate[]>('/api/active_bmad_updates'),

  bmadTasks: (workspaceId: string, roomId: string) =>
    isTauriEnv()
      ? invoke<BmadTask[]>('bmad_tasks', { workspaceId, roomId })
      : apiFetch<BmadTask[]>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/bmad`),

  bmadHistory: (workspaceId: string, roomId: string, before: string) =>
    isTauriEnv()
      ? invoke<BmadHistory>('bmad_history', { workspaceId, roomId, before })
      : apiFetch<BmadHistory>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/bmad?before=${encodeURIComponent(before)}`),

  bmadArchivedTask: (workspaceId: string, roomId: string, id: string) =>
    isTauriEnv()
      ? invoke<BmadTask>('bmad_archived_task', { workspaceId, roomId, id })
      : apiFetch<BmadTask>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/bmad?archived=${encodeURIComponent(id)}`),

  bmadCommand: (workspaceId: string, roomId: string, command: BmadAction & { id?: string; version?: number }) =>
    isTauriEnv()
      ? invoke<void>('bmad_command', { workspaceId, roomId, command })
      : apiFetch<void>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/bmad`, {
          method: 'POST', body: JSON.stringify(command),
        }),

  listMessages: (workspaceId: string, roomId: string, limit = 100, anchor?: string) =>
    isTauriEnv()
      ? invoke<Message[]>('list_messages', { workspaceId, roomId, limit, anchor })
      : apiFetch<Message[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/messages${qs({ limit, anchor })}`,
        ),

  listInputHistory: (workspaceId: string, roomId: string, before: string) =>
    isTauriEnv()
      ? invoke<[string, string][]>('list_input_history', { workspaceId, roomId, before })
      : apiFetch<[string, string][]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/input-history${qs({ before })}`,
        ),

  sendMessage: (
    workspaceId: string,
    roomId: string,
    content: string,
    replyToId: string | null = null,
    images: SendImageInput[] = [],
  ) =>
    isTauriEnv()
      ? invoke<Message>('send_message', { workspaceId, roomId, content, replyToId, images })
      : apiFetch<Message>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/messages`,
          {
            method: 'POST',
            body: JSON.stringify({ content, reply_to_id: replyToId, images }),
          },
        ),

  upsertAgent: (workspaceId: string, input: UpsertAgentInput) =>
    isTauriEnv()
      ? invoke<Agent>('upsert_agent', { workspaceId, input })
      : apiFetch<Agent>(`/api/workspaces/${encodeURIComponent(workspaceId)}/agents`, {
          method: 'POST',
          body: JSON.stringify(input),
        }),

  deleteAgent: (workspaceId: string, agentId: string) =>
    isTauriEnv()
      ? invoke<void>('delete_agent', { workspaceId, agentId })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agents/${encodeURIComponent(agentId)}`,
          { method: 'DELETE' },
        ),

  createAgentGroup: (workspaceId: string, name: string) =>
    isTauriEnv()
      ? invoke<AgentGroup>('create_agent_group', { workspaceId, name })
      : apiFetch<AgentGroup>(`/api/workspaces/${encodeURIComponent(workspaceId)}/agent-groups`, {
          method: 'POST',
          body: JSON.stringify({ name }),
        }),

  renameAgentGroup: (workspaceId: string, groupId: string, name: string) =>
    isTauriEnv()
      ? invoke<AgentGroup>('rename_agent_group', { workspaceId, groupId, name })
      : apiFetch<AgentGroup>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agent-groups/${encodeURIComponent(groupId)}`,
          { method: 'PUT', body: JSON.stringify({ name }) },
        ),

  deleteAgentGroup: (workspaceId: string, groupId: string) =>
    isTauriEnv()
      ? invoke<void>('delete_agent_group', { workspaceId, groupId })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agent-groups/${encodeURIComponent(groupId)}`,
          { method: 'DELETE' },
        ),

  assignAgentToGroup: (
    workspaceId: string,
    agentId: string,
    groupId: string | null,
    beforeId: string | null,
  ) =>
    isTauriEnv()
      ? invoke<Agent>('assign_agent_to_group', { workspaceId, agentId, groupId, beforeId })
      : apiFetch<Agent>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agents/${encodeURIComponent(agentId)}/group`,
          { method: 'POST', body: JSON.stringify({ group_id: groupId, before_id: beforeId }) },
        ),

  createRoom: (workspaceId: string, input: CreateRoomInput) =>
    isTauriEnv()
      ? invoke<Room>('create_room', { workspaceId, input })
      : apiFetch<Room>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms`, {
          method: 'POST',
          body: JSON.stringify(input),
        }),

  updateRoom: (workspaceId: string, room: Room) =>
    isTauriEnv()
      ? invoke<Room>('update_room', { workspaceId, room })
      : apiFetch<Room>(`/api/workspaces/${encodeURIComponent(workspaceId)}/rooms`, {
          method: 'PUT',
          body: JSON.stringify(room),
        }),

  deleteRoom: (workspaceId: string, roomId: string) =>
    isTauriEnv()
      ? invoke<void>('delete_room', { workspaceId, roomId })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}`,
          { method: 'DELETE' },
        ),

  setRoomPaused: (workspaceId: string, roomId: string, paused: boolean) =>
    isTauriEnv()
      ? invoke<Room>('set_room_paused', { workspaceId, roomId, paused })
      : apiFetch<Room>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/paused`,
          {
            method: 'POST',
            body: JSON.stringify({ paused }),
          },
        ),

  cancelRoom: (workspaceId: string, roomId: string) =>
    isTauriEnv()
      ? invoke<boolean>('cancel_room', { workspaceId, roomId })
      : apiFetch<{ canceled: boolean }>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/cancel`,
          {
            method: 'POST',
            body: '{}',
          },
        ).then((res) => res.canceled),

  bindRoomWorktree: (
    workspaceId: string,
    roomId: string,
    branchName: string | null = null,
  ) =>
    isTauriEnv()
      ? invoke<Room>('bind_room_worktree', { workspaceId, roomId, branchName })
      : apiFetch<Room>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/worktree/bind`,
          {
            method: 'POST',
            body: JSON.stringify({ branch_name: branchName }),
          },
        ),

  unbindRoomWorktree: (
    workspaceId: string,
    roomId: string,
    removeFiles = true,
    force = false,
  ) =>
    isTauriEnv()
      ? invoke<Room>('unbind_room_worktree', {
          workspaceId,
          roomId,
          removeFiles,
          force,
        })
      : apiFetch<Room>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/worktree/unbind`,
          {
            method: 'POST',
            body: JSON.stringify({ remove_files: removeFiles, force }),
          },
        ),

  mergeRoomWorktree: (
    workspaceId: string,
    roomId: string,
    commitMessage: string | null = null,
  ) =>
    isTauriEnv()
      ? invoke<GitMergeResult>('merge_room_worktree', {
          workspaceId,
          roomId,
          commitMessage,
        })
      : apiFetch<GitMergeResult>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/worktree/merge`,
          {
            method: 'POST',
            body: JSON.stringify({ commit_message: commitMessage }),
          },
        ),

  gitPanel: (workspaceId: string, roomId: string | null, repo: string) => {
    const run = <T,>(request: GitAction | { action: 'repositories' | 'status' }
      | { action: 'history'; offset: number; head: string | null }
      | { action: 'commit_files'; hash: string }
      | { action: 'commit_diff'; hash: string; path: string }
      | { action: 'diff'; path: string; staged: boolean }) =>
      isTauriEnv()
        ? invoke<T>('git_action', { workspaceId, roomId, repo, request })
        : apiFetch<T>(`/api/workspaces/${encodeURIComponent(workspaceId)}/git/action`, {
            method: 'POST',
            body: JSON.stringify({ room_id: roomId, repo, request }),
          });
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
    isTauriEnv()
      ? invoke<GitStatusResponse>('get_git_status', {
          workspaceId,
          roomId: roomId ?? null,
        })
      : apiFetch<GitStatusResponse>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/git/status${qs({ room_id: roomId })}`,
        ),

  resolveApproval: (workspaceId: string, approvalId: string, approved: boolean) =>
    isTauriEnv()
      ? invoke<void>('resolve_approval', { workspaceId, approvalId, approved })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/interactions/${encodeURIComponent(approvalId)}`,
          {
            method: 'POST',
            body: JSON.stringify({ approved, selected_option: null }),
          },
        ),

  resolveInteraction: (
    workspaceId: string,
    approvalId: string,
    approved: boolean,
    selectedOption: string | null = null,
  ) =>
    isTauriEnv()
      ? invoke<void>('resolve_interaction', {
          workspaceId,
          approvalId,
          approved,
          selectedOption,
        })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/interactions/${encodeURIComponent(approvalId)}`,
          {
            method: 'POST',
            body: JSON.stringify({ approved, selected_option: selectedOption }),
          },
        ),

  searchRoomMessages: (workspaceId: string, roomId: string, query: string, limit: number, before?: string) =>
    isTauriEnv()
      ? invoke<SearchHit[]>('search_room_messages', { workspaceId, roomId, query, limit, before })
      : apiFetch<SearchHit[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/search${qs({ query, limit, before })}`,
        ),

  searchMessages: (workspaceId: string | null, query: string, limit = 30) =>
    isTauriEnv()
      ? invoke<SearchHit[]>('search_messages', { workspaceId, query, limit })
      : apiFetch<SearchHit[]>(`/api/search${qs({ workspace_id: workspaceId, query, limit })}`),

  extensionRecords: (workspaceId: string, plugin_id: string, generation: string, operation: RecordOperation) => {
    const request = { plugin_id, generation, operation };
    return isTauriEnv()
      ? invoke<RecordResult>('extension_records', { workspaceId, request })
      : apiFetch<RecordResult>(`/api/workspaces/${encodeURIComponent(workspaceId)}/extension-records`, {
          method: 'POST', body: JSON.stringify(request),
        });
  },

  apiUsage: (workspaceId: string, since: number) =>
    isTauriEnv()
      ? invoke<ApiUsageRow[]>('api_usage', { workspaceId, since })
      : apiFetch<ApiUsageRow[]>(`/api/workspaces/${encodeURIComponent(workspaceId)}/usage${qs({ since })}`),

  apiUsage24h: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<ApiUsageRow[]>('api_usage_24h', { workspaceId })
      : apiFetch<ApiUsageRow[]>(`/api/workspaces/${encodeURIComponent(workspaceId)}/usage/24h`),

  listAgentTraces: (
    workspaceId: string,
    agentId: string,
    roomId: string | null = null,
    limit = 20,
  ) =>
    isTauriEnv()
      ? invoke<AgentTurnTrace[]>('list_agent_traces', { workspaceId, agentId, roomId, limit })
      : apiFetch<AgentTurnTrace[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agents/${encodeURIComponent(agentId)}/traces${qs({ room_id: roomId, limit })}`,
        ),

  cancelAgentTrace: (workspaceId: string, agentId: string, traceId: string) =>
    isTauriEnv()
      ? invoke<boolean>('cancel_agent_trace', { workspaceId, traceId })
      : apiFetch<{ canceled: boolean }>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agents/${encodeURIComponent(agentId)}/traces/${encodeURIComponent(traceId)}/cancel`,
          {
            method: 'POST',
            body: '{}',
          },
        ).then((res) => res.canceled),

  clearAgentTraces: (
    workspaceId: string,
    agentId: string,
    traceId: string | null = null,
  ) =>
    isTauriEnv()
      ? invoke<number>('clear_agent_traces', { workspaceId, agentId, traceId })
      : apiFetch<{ deleted: number }>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/agents/${encodeURIComponent(agentId)}/traces${qs({ trace_id: traceId })}`,
          { method: 'DELETE' },
        ).then((res) => res.deleted),

  listSerialPorts: () =>
    isTauriEnv()
      ? invoke<SerialPortInfo[]>('list_serial_ports')
      : apiFetch<SerialPortInfo[]>('/api/serial/ports'),

  serialMonitorSupported: () =>
    isTauriEnv()
      ? invoke<boolean>('serial_monitor_supported')
      : apiFetch<boolean>('/api/serial/monitor_supported'),

  startSerialMonitor: (workspaceId: string, portName: string, baudRate: number) =>
    isTauriEnv()
      ? invoke<SerialSessionStatus>('start_serial_monitor', { workspaceId, portName, baudRate })
      : apiFetch<SerialSessionStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/serial/monitor/start`,
          {
            method: 'POST',
            body: JSON.stringify({ port_name: portName, baud_rate: baudRate }),
          },
        ),

  stopSerialMonitor: (workspaceId: string, sessionId: string) =>
    isTauriEnv()
      ? invoke<void>('stop_serial_monitor', { workspaceId, sessionId })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/serial/monitor/stop`,
          { method: 'POST', body: JSON.stringify({ session_id: sessionId }) },
        ),

  openSerialPort: (workspaceId: string, portName: string, baudRate: number) =>
    isTauriEnv()
      ? invoke<SerialSessionStatus>('open_serial_port', { workspaceId, portName, baudRate })
      : apiFetch<SerialSessionStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/serial/open`,
          {
            method: 'POST',
            body: JSON.stringify({ port_name: portName, baud_rate: baudRate }),
          },
        ),

  closeSerialPort: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<void>('close_serial_port', { workspaceId })
      : apiFetch<void>(`/api/workspaces/${encodeURIComponent(workspaceId)}/serial/close`, {
          method: 'POST',
          body: '{}',
        }),

  writeSerialPort: (
    workspaceId: string,
    data: string,
    hexMode: boolean,
    appendNewline: boolean,
  ) =>
    isTauriEnv()
      ? invoke<number>('write_serial_port', { workspaceId, data, hexMode, appendNewline })
      : apiFetch<number>(`/api/workspaces/${encodeURIComponent(workspaceId)}/serial/write`, {
          method: 'POST',
          body: JSON.stringify({ data, hex_mode: hexMode, append_newline: appendNewline }),
        }),

  setSerialControlLines: (workspaceId: string, dtr: boolean | null, rts: boolean | null) =>
    isTauriEnv()
      ? invoke<void>('set_serial_control_lines', { workspaceId, dtr, rts })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/serial/control_lines`,
          {
            method: 'POST',
            body: JSON.stringify({ dtr, rts }),
          },
        ),

  getTerminalStatus: (workspaceId: string, roomId?: string | null) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('get_terminal_status', {
          workspaceId,
          roomId: roomId ?? null,
        })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/status${qs({ room_id: roomId })}`,
        ),

  startTerminal: (
    workspaceId: string,
    cols = 80,
    rows = 24,
    roomId?: string | null,
  ) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('start_terminal', {
          workspaceId,
          roomId: roomId ?? null,
          cols,
          rows,
        })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/start`,
          {
            method: 'POST',
            body: JSON.stringify({ room_id: roomId ?? null, cols, rows }),
          },
        ),

  writeTerminal: (workspaceId: string, data: string) =>
    isTauriEnv()
      ? invoke<void>('write_terminal', { workspaceId, data })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/write`,
          {
            method: 'POST',
            body: JSON.stringify({ data }),
          },
        ),

  resizeTerminal: (workspaceId: string, cols: number, rows: number) =>
    isTauriEnv()
      ? invoke<void>('resize_terminal', { workspaceId, cols, rows })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/resize`,
          {
            method: 'POST',
            body: JSON.stringify({ cols, rows }),
          },
        ),

  closeTerminal: (workspaceId: string, roomId?: string | null) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('close_terminal', {
          workspaceId,
          roomId: roomId ?? null,
        })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/close${qs({ room_id: roomId })}`,
          {
            method: 'POST',
            body: '{}',
          },
        ),

  // Feishu / Lark connector management
  getFeishuStatuses: () =>
    isTauriEnv()
      ? invoke<FeishuStatus[]>('get_feishu_statuses')
      : apiFetch<FeishuStatus[]>('/api/connectors/feishu/statuses'),

  testFeishuConnection: (config: FeishuConfig) =>
    isTauriEnv()
      ? invoke<FeishuStatus>('test_feishu_connection', { config })
      : apiFetch<FeishuStatus>('/api/connectors/feishu/test', {
          method: 'POST',
          body: JSON.stringify(config),
        }),

  // Desktop remote access management
  getRemoteStatus: () => invoke<RemoteServerStatus>('get_remote_status'),
  configureRemoteAccess: (
    enabled: boolean,
    bindAddr: string,
    token: string | null,
    regenerateToken: boolean,
  ) =>
    invoke<RemoteServerStatus>('configure_remote_access', {
      enabled,
      bindAddr,
      token,
      regenerateToken,
    }),

  // Browser remote helpers
  verifyRemoteToken: async (token: string): Promise<boolean> => {
    try {
      await apiFetch<{ ok: boolean }>('/api/auth/verify', {}, token);
      setRemoteToken(token);
      return true;
    } catch {
      return false;
    }
  },
  browseRemoteDirs: (path?: string, includeHidden = false) =>
    apiFetch<RemoteDirListing>(`/api/fs/list${qs({ path, hidden: includeHidden ? 1 : undefined })}`),

  pickDirectory: async (
    title = 'Select local project directory as workspace',
  ): Promise<string | null> => {
    if (!isTauriEnv()) return null;
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title,
    });
    return typeof selected === 'string' ? selected : null;
  },

  listenEvents: async (
    handler: (ev: RuntimeEvent) => void,
    onConnected?: (connection?: SshConnection) => void,
    onDisconnected?: (reason: string) => void,
  ): Promise<UnlistenFn> => {
    if (sshWindow) return listenSsh(handler, onConnected, onDisconnected);
    if (isTauriEnv()) {
      const unlisten = await listen<RuntimeEvent>('airoom://event', (event) => {
        handler(event.payload);
      });
      onConnected?.();
      return unlisten;
    }

    const controller = new AbortController();
    let stopped = false;

    const pump = async () => {
      while (!stopped) {
        const token = getRemoteToken();
        if (!token) {
          await new Promise((r) => setTimeout(r, 1000));
          continue;
        }
        try {
          const resp = await fetch('/api/events', {
            headers: { Authorization: `Bearer ${token}` },
            signal: controller.signal,
          });
          if (resp.status === 401) {
            notifyAuthRequired();
            await new Promise((r) => setTimeout(r, 2000));
            continue;
          }
          if (!resp.ok || !resp.body) {
            await new Promise((r) => setTimeout(r, 1500));
            continue;
          }
          onConnected?.();
          const reader = resp.body.getReader();
          const decoder = new TextDecoder();
          let buf = '';
          while (!stopped) {
            const { value, done } = await reader.read();
            if (done) break;
            buf += decoder.decode(value, { stream: true });
            let idx = buf.indexOf('\n\n');
            while (idx !== -1) {
              const block = buf.slice(0, idx);
              buf = buf.slice(idx + 2);
              for (const line of block.split('\n')) {
                if (line.startsWith('data:')) {
                  const jsonStr = line.slice(5).trim();
                  if (jsonStr) {
                    try {
                      handler(JSON.parse(jsonStr) as RuntimeEvent);
                    } catch {
                      // ignore malformed event
                    }
                  }
                }
              }
              idx = buf.indexOf('\n\n');
            }
          }
        } catch {
          if (stopped) break;
          await new Promise((r) => setTimeout(r, 1500));
        }
      }
    };
    void pump();

    return () => {
      stopped = true;
      controller.abort();
    };
  },

  listenWorkspaceSwitch: (handler: (workspaceId: string) => void): Promise<UnlistenFn> => {
    if (!isTauriEnv()) {
      return Promise.resolve(() => {});
    }
    return listen<string>('airoom://switch-workspace', (event) => {
      handler(event.payload);
    });
  },

  listenDragDrop: (handler: (event: {
    type: 'enter' | 'over' | 'drop' | 'leave';
    paths?: string[];
    position?: { x: number; y: number };
  }) => void): Promise<UnlistenFn> => {
    if (!isTauriEnv()) {
      return Promise.resolve(() => {});
    }
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    const register = async () => {
      type DragPayload = { paths?: string[]; position: { x: number; y: number } };
      const fns = await Promise.all([
        listen<DragPayload>('tauri://drag-enter', (ev) =>
          handler({ type: 'enter', paths: ev.payload.paths, position: ev.payload.position }),
        ),
        listen<DragPayload>('tauri://drag-over', (ev) =>
          handler({ type: 'over', position: ev.payload.position }),
        ),
        listen<DragPayload>('tauri://drag-drop', (ev) =>
          handler({ type: 'drop', paths: ev.payload.paths, position: ev.payload.position }),
        ),
        listen<unknown>('tauri://drag-leave', () => handler({ type: 'leave' })),
      ]);
      if (disposed) {
        fns.forEach((fn) => fn());
      } else {
        unlisteners.push(...fns);
      }
    };
    void register();
    return Promise.resolve(() => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    });
  },

  requestNotificationPermission: () => {
    if (!isTauriEnv() && typeof window !== 'undefined' && 'Notification' in window &&
        window.Notification.permission === 'default') {
      void window.Notification.requestPermission().catch(() => {});
    }
  },

  syncUnreadBadge: async (count: number): Promise<void> => {
    if (!isTauriEnv()) return;
    await invoke<void>('set_unread_badge', { count });
  },

  sendDesktopNotification: async (title: string, body: string): Promise<void> => {
    if (isTauriEnv()) {
      await invoke<void>('send_system_notification', { title, body });
      return;
    }
    if (
      typeof window !== 'undefined' &&
      'Notification' in window &&
      window.Notification.permission === 'granted'
    ) {
      new window.Notification(title, { body });
    }
  },

  getUpdateInfo: async (): Promise<AppUpdateInfo> => {
    if (isTauriEnv()) {
      return invoke<AppUpdateInfo>('get_update_info');
    }
    return apiFetch<AppUpdateInfo>('/api/update/info');
  },

  checkForUpdates: async (params?: {
    repository?: string;
    mirror_prefix?: string;
    include_prereleases?: boolean;
  }): Promise<UpdateCheckResult> => {
    if (isTauriEnv()) {
      return invoke<UpdateCheckResult>('check_for_updates', {
        repository: params?.repository ?? null,
        mirrorPrefix: params?.mirror_prefix ?? null,
        includePrereleases: params?.include_prereleases ?? null,
      });
    }
    return apiFetch<UpdateCheckResult>('/api/update/check', {
      method: 'POST',
      body: JSON.stringify(params ?? {}),
    });
  },

  applyUpdate: async (params?: {
    repository?: string;
    mirror_prefix?: string;
    include_prereleases?: boolean;
  }): Promise<ApplyUpdateResult> => {
    if (isTauriEnv()) {
      return invoke<ApplyUpdateResult>('apply_update', {
        repository: params?.repository ?? null,
        mirrorPrefix: params?.mirror_prefix ?? null,
        includePrereleases: params?.include_prereleases ?? null,
      });
    }
    return apiFetch<ApplyUpdateResult>('/api/update/apply', {
      method: 'POST',
      body: JSON.stringify(params ?? {}),
    });
  },

  restartApp: async (): Promise<void> => {
    if (isTauriEnv()) {
      await invoke<void>('restart_app');
      return;
    }
    await apiFetch<{ restarting: boolean }>('/api/update/restart', {
      method: 'POST',
      body: JSON.stringify({}),
    });
  },
};
