import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import type {
  Agent,
  AgentTurnTrace,
  CreateRoomInput,
  GlobalConfig,
  Message,
  Room,
  RuntimeEvent,
  SearchHit,
  SendImageInput,
  SerialPortInfo,
  SerialSessionStatus,
  UpsertAgentInput,
  WorkspaceInfo,
  WorkspaceSnapshot,
} from './types';

export function isTauriEnv(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export const api = {
  getInitialWorkspaces: () => invoke<WorkspaceInfo[]>('get_workspaces'),
  getStartupWorkspaceId: () => invoke<string | null>('get_startup_workspace_id'),
  openWorkspace: (path: string) => invoke<WorkspaceSnapshot>('open_workspace', { path }),
  getWorkspaceSnapshot: (workspaceId: string) =>
    invoke<WorkspaceSnapshot>('get_workspace_snapshot', { workspaceId }),
  removeWorkspace: (workspaceId: string) =>
    invoke<void>('remove_workspace', { workspaceId }),
  setWorkspaceColor: (workspaceId: string, color: string) =>
    invoke<WorkspaceInfo>('set_workspace_color', { workspaceId, color }),
  reorderWorkspaces: (orderedIds: string[]) =>
    invoke<WorkspaceInfo[]>('reorder_workspaces', { orderedIds }),

  getGlobalConfig: () => invoke<GlobalConfig>('get_global_config'),
  saveGlobalConfig: (config: GlobalConfig) =>
    invoke<void>('save_global_config', { config }),

  listMessages: (workspaceId: string, roomId: string, limit = 100) =>
    invoke<Message[]>('list_messages', { workspaceId, roomId, limit }),
  sendMessage: (
    workspaceId: string,
    roomId: string,
    content: string,
    replyToId: string | null = null,
    images: SendImageInput[] = [],
  ) =>
    invoke<Message>('send_message', { workspaceId, roomId, content, replyToId, images }),

  upsertAgent: (workspaceId: string, input: UpsertAgentInput) =>
    invoke<Agent>('upsert_agent', { workspaceId, input }),
  deleteAgent: (workspaceId: string, agentId: string) =>
    invoke<void>('delete_agent', { workspaceId, agentId }),

  createRoom: (workspaceId: string, input: CreateRoomInput) =>
    invoke<Room>('create_room', { workspaceId, input }),
  updateRoom: (workspaceId: string, room: Room) =>
    invoke<Room>('update_room', { workspaceId, room }),
  deleteRoom: (workspaceId: string, roomId: string) =>
    invoke<void>('delete_room', { workspaceId, roomId }),
  setRoomPaused: (workspaceId: string, roomId: string, paused: boolean) =>
    invoke<Room>('set_room_paused', { workspaceId, roomId, paused }),

  resolveApproval: (workspaceId: string, approvalId: string, approved: boolean) =>
    invoke<void>('resolve_approval', { workspaceId, approvalId, approved }),
  resolveInteraction: (
    workspaceId: string,
    approvalId: string,
    approved: boolean,
    selectedOption: string | null = null,
  ) =>
    invoke<void>('resolve_interaction', {
      workspaceId,
      approvalId,
      approved,
      selectedOption,
    }),

  searchMessages: (workspaceId: string | null, query: string, limit = 30) =>
    invoke<SearchHit[]>('search_messages', { workspaceId, query, limit }),
  listAgentTraces: (
    workspaceId: string,
    agentId: string,
    roomId: string | null = null,
    limit = 20,
  ) =>
    invoke<AgentTurnTrace[]>('list_agent_traces', { workspaceId, agentId, roomId, limit }),

  listSerialPorts: () => invoke<SerialPortInfo[]>('list_serial_ports'),
  openSerialPort: (workspaceId: string, portName: string, baudRate: number) =>
    invoke<SerialSessionStatus>('open_serial_port', { workspaceId, portName, baudRate }),
  closeSerialPort: (workspaceId: string) =>
    invoke<void>('close_serial_port', { workspaceId }),
  writeSerialPort: (
    workspaceId: string,
    data: string,
    hexMode: boolean,
    appendNewline: boolean,
  ) =>
    invoke<number>('write_serial_port', { workspaceId, data, hexMode, appendNewline }),
  setSerialControlLines: (workspaceId: string, dtr: boolean | null, rts: boolean | null) =>
    invoke<void>('set_serial_control_lines', { workspaceId, dtr, rts }),

  pickDirectory: async (
    title = 'Select local project directory as workspace',
  ): Promise<string | null> => {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title,
    });
    return typeof selected === 'string' ? selected : null;
  },

  listenEvents: (handler: (ev: RuntimeEvent) => void): Promise<UnlistenFn> =>
    listen<RuntimeEvent>('airoom://event', (event) => {
      handler(event.payload);
    }),

  listenWorkspaceSwitch: (handler: (workspaceId: string) => void): Promise<UnlistenFn> =>
    listen<string>('airoom://switch-workspace', (event) => {
      handler(event.payload);
    }),
};
