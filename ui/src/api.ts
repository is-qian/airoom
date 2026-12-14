import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import type {
  Agent,
  AgentTurnTrace,
  AppUpdateInfo,
  ApplyUpdateResult,
  CreateRoomInput,
  GlobalConfig,
  Message,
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
  TerminalStatus,
  UpdateCheckResult,
  UploadProjectFileInput,
  UpsertAgentInput,
  WorkspaceInfo,
  WorkspaceSnapshot,
} from './types';

export function isTauriEnv(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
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

export const api = {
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

  listProjectDirectory: (workspaceId: string, path = '') =>
    isTauriEnv()
      ? invoke<ProjectDirectory>('list_project_directory', { workspaceId, path })
      : apiFetch<ProjectDirectory>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project${qs({ path })}`,
        ),

  readProjectFile: (workspaceId: string, path: string) =>
    isTauriEnv()
      ? invoke<ProjectFilePreview>('read_project_file', { workspaceId, path })
      : apiFetch<ProjectFilePreview>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/file${qs({ path })}`,
        ),

  importProjectPaths: (
    workspaceId: string,
    targetDir: string,
    sourcePaths: string[],
  ) =>
    invoke<string[]>('import_project_paths', {
      workspaceId,
      targetDir,
      sourcePaths,
    }),

  uploadProjectFiles: (
    workspaceId: string,
    targetDir: string,
    files: UploadProjectFileInput[],
  ) =>
    isTauriEnv()
      ? invoke<string[]>('upload_project_files', {
          workspaceId,
          targetDir,
          files,
        })
      : apiFetch<string[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/upload`,
          {
            method: 'POST',
            body: JSON.stringify({ target_dir: targetDir, files }),
          },
        ),

  createProjectEntry: (
    workspaceId: string,
    parentDir: string,
    name: string,
    isDir: boolean,
  ) =>
    isTauriEnv()
      ? invoke<ProjectEntry>('create_project_entry', {
          workspaceId,
          parentDir,
          name,
          isDir,
        })
      : apiFetch<ProjectEntry>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/entry`,
          {
            method: 'POST',
            body: JSON.stringify({ parent_dir: parentDir, name, is_dir: isDir }),
          },
        ),

  renameProjectEntry: (workspaceId: string, path: string, newName: string) =>
    isTauriEnv()
      ? invoke<ProjectEntry>('rename_project_entry', {
          workspaceId,
          path,
          newName,
        })
      : apiFetch<ProjectEntry>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/rename`,
          {
            method: 'POST',
            body: JSON.stringify({ path, new_name: newName }),
          },
        ),

  deleteProjectEntry: (workspaceId: string, path: string) =>
    isTauriEnv()
      ? invoke<void>('delete_project_entry', { workspaceId, path })
      : apiFetch<void>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/project/entry${qs({ path })}`,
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

  listMessages: (workspaceId: string, roomId: string, limit = 100) =>
    isTauriEnv()
      ? invoke<Message[]>('list_messages', { workspaceId, roomId, limit })
      : apiFetch<Message[]>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/rooms/${encodeURIComponent(roomId)}/messages${qs({ limit })}`,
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

  searchMessages: (workspaceId: string | null, query: string, limit = 30) =>
    isTauriEnv()
      ? invoke<SearchHit[]>('search_messages', { workspaceId, query, limit })
      : apiFetch<SearchHit[]>(`/api/search${qs({ workspace_id: workspaceId, query, limit })}`),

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

  listSerialPorts: () =>
    isTauriEnv()
      ? invoke<SerialPortInfo[]>('list_serial_ports')
      : apiFetch<SerialPortInfo[]>('/api/serial/ports'),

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

  getTerminalStatus: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('get_terminal_status', { workspaceId })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/status`,
        ),

  startTerminal: (workspaceId: string, cols = 80, rows = 24) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('start_terminal', { workspaceId, cols, rows })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/start`,
          {
            method: 'POST',
            body: JSON.stringify({ cols, rows }),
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

  closeTerminal: (workspaceId: string) =>
    isTauriEnv()
      ? invoke<TerminalStatus>('close_terminal', { workspaceId })
      : apiFetch<TerminalStatus>(
          `/api/workspaces/${encodeURIComponent(workspaceId)}/terminal/close`,
          {
            method: 'POST',
            body: '{}',
          },
        ),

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
  browseRemoteDirs: (path?: string) =>
    apiFetch<RemoteDirListing>(`/api/fs/list${qs({ path })}`),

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

  listenEvents: async (handler: (ev: RuntimeEvent) => void): Promise<UnlistenFn> => {
    if (isTauriEnv()) {
      return listen<RuntimeEvent>('airoom://event', (event) => {
        handler(event.payload);
      });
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
