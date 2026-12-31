import type { ComponentType, ReactNode } from 'react';

type Fields = Record<string, string>;
export type RecordOperation =
  | { action: 'list'; query: string; offset?: number }
  | { action: 'read'; id: string }
  | { action: 'create'; fields: Fields; message_id?: string }
  | { action: 'update'; id: string; revision: number; fields: Fields }
  | { action: 'delete'; id: string; revision: number };

export interface RecordSummary {
  id: string;
  revision: number;
  fields: Fields;
  updated_at: number;
  message_id: string | null;
  room_id: string | null;
  room_name: string | null;
  sender: string | null;
}

export type RecordResult =
  | { kind: 'list'; records: RecordSummary[]; more: boolean }
  | { kind: 'detail'; fields: Fields; revision: number }
  | { kind: 'saved' | 'conflict' };

export interface WorkspaceHost {
  records: (operation: RecordOperation) => Promise<RecordResult>;
  openMessage: (roomId: string, messageId: string) => void;
  openDialog: (render: (close: () => void) => ReactNode) => void;
  refreshPanel: (reveal?: boolean) => void;
  copyText: (text: string, container?: HTMLElement) => Promise<boolean>;
}

export interface MessageAction {
  id: string;
  label: string;
  selectionLabel?: string;
  multiLabel?: string;
  run: (host: WorkspaceHost, messages: { id: string; sender_name: string; content: string }[], selection?: string) => void;
}

export interface WorkspaceExtension {
  title: string;
  description: string;
  Icon?: ComponentType<{ size?: number; className?: string }>;
  fullHeight?: boolean;
  scroll?: boolean;
  resident?: boolean;
  sidebar?: boolean;
  roomScoped?: boolean;
  activity?: boolean;
  workIntervalMs?: number;
  messageDecorations?: (message: ChatMessage) => { label: string; detail: string; target: unknown }[];
  promptContribution?: (roleId: string, prompt: string) => { label: string; text: string } | undefined;
  messageActions?: MessageAction[];
}

export type ChatMessage = { id: string; sender_kind: string; sender_name: string; content: string };
export type Turn = { trace_id?: string; agent_id: string; room_id: string; status: string };
export type Approval = { id: string; workspace_id: string; room_id: string; agent_id: string; status: string };
export type ActivityEvent =
  | { type: 'agent_status_changed'; workspace_id: string; trace_id?: string; agent_id: string; status: string; room_id: string | null }
  | { type: 'approval_requested'; approval: Approval }
  | { type: 'approval_resolved'; workspace_id: string; approval_id: string };
export type ProjectActivity = {
  workspace: { id: string };
  agents: { id: string; name: string; role: string; group_id?: string | null; dm_room_id: string }[];
  agent_groups?: { id: string; name: string }[];
  rooms: { id: string; kind: string; name: string; member_ids: string[] }[];
  agent_activity?: Turn[];
  pending_approvals: Approval[];
};
export type PanelActivity = {
  project: ProjectActivity | null;
  statuses: Record<string, string>;
  unread: Record<string, Record<string, { chats: number; total: number; kind?: 'dm' | 'group' }>>;
  work: Record<string, { agent_activity: Turn[]; pending_ids: string[] }>;
  tasks: number;
  bmadActions?: { roomId: string; roomName: string; label: string; open: () => void }[];
  errors: number;
  openChat: (id: string) => void;
};

export interface PluginSession {
  request<T>(method: string, ...args: unknown[]): Promise<T>;
  subscribe<T>(event: string, listener: (data: T) => void): () => void;
  setIndicator: (on: boolean) => void;
}
export interface PanelProps {
  lang: string;
  active: boolean;
  localDesktop: boolean;
  workspaceId: string | null;
  workspacePath: string;
  roomId: string | null;
  refresh: number;
  host?: WorkspaceHost;
  query: (params: object) => Promise<unknown>;
  session: PluginSession;
  activity?: PanelActivity;
  messages: ChatMessage[];
  completed?: string;
  target?: unknown;
  onInsert: (text: string) => void;
}
export interface PanelModule {
  Panel: ComponentType<PanelProps>;
  workspaceExtension?: (lang: string) => WorkspaceExtension;
  panelStyles?: string;
}
