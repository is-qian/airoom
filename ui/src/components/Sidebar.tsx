import React from 'react';
import {
  FolderOpen,
  GitBranch,
  Hash,
  MessageSquarePlus,
  PauseCircle,
  Search,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type { Agent, AgentGroup, Room, RoomAgentStats, SearchHit, WorkspaceInfo } from '../types';
import { useListOrder } from './useListOrder';
import { AgentList } from './AgentList';
import { highlightMatches } from './MarkdownText';
import { resolveWorkspaceColor } from './WorkspaceRail';

interface SidebarProps {
  lang: Lang;
  width: number;
  workspace: WorkspaceInfo | null;
  rooms: Room[];
  agents: Agent[];
  agentGroups: AgentGroup[];
  activeRoomId: string | null;
  agentStatuses: Record<string, string>;
  roomAgentStats: RoomAgentStats[];
  unreadByRoom: Record<string, number>;
  bmadPending: Set<string>;
  pendingApprovalRoomIds: Record<string, number>;
  searchQuery: string;
  searchAllWorkspaces: boolean;
  searchHits: SearchHit[];
  isSearching: boolean;
  onSearchQueryChange: (q: string) => void;
  onToggleSearchScope: (all: boolean) => void;
  onSelectSearchHit: (hit: SearchHit) => void;
  onSelectRoom: (roomId: string) => void;
  onOpenCreateGroup: () => void;
  onOpenAddAgent: (group?: AgentGroup) => void;
  onEditAgent: (agent: Agent) => void;
  onOpenMemory?: (agent: Agent) => void;
  onCreateAgentGroup: (name: string) => Promise<void>;
  onRenameAgentGroup: (groupId: string, name: string) => Promise<void>;
  onDeleteAgentGroup: (groupId: string) => Promise<void>;
  onAssignAgentToGroup: (agentId: string, groupId: string | null, beforeId: string | null) => Promise<void>;
}

export const Sidebar: React.FC<SidebarProps> = ({
  lang,
  width,
  workspace,
  rooms,
  agents,
  agentGroups,
  activeRoomId,
  agentStatuses,
  roomAgentStats,
  unreadByRoom,
  bmadPending,
  pendingApprovalRoomIds,
  searchQuery,
  searchAllWorkspaces,
  searchHits,
  isSearching,
  onSearchQueryChange,
  onToggleSearchScope,
  onSelectSearchHit,
  onSelectRoom,
  onOpenCreateGroup,
  onOpenAddAgent,
  onEditAgent,
  onOpenMemory,
  onCreateAgentGroup,
  onRenameAgentGroup,
  onDeleteAgentGroup,
  onAssignAgentToGroup,
}) => {
  const t = getT(lang);
  const groupRooms = useListOrder(
    `airoom_group_rooms_${workspace?.id}`,
    rooms.filter(room => room.kind === 'group'),
    room => room.id,
    room => onSelectRoom(room.id),
  );
  const wsColor = resolveWorkspaceColor(workspace);

  return (
    <aside
      style={{ width }}
      className="shrink-0 min-w-0 bg-slate-900/95 border-r border-slate-800/80 flex flex-col overflow-hidden"
    >
      {/* Current workspace header */}
      <div
        className="px-3.5 py-3 border-b border-slate-800/80 border-t-2"
        style={{ borderTopColor: wsColor }}
      >
        <div className="flex items-center gap-2 text-sm font-semibold text-white truncate">
          <span
            className="w-2.5 h-2.5 rounded-full shrink-0"
            style={{ backgroundColor: wsColor, boxShadow: `0 0 8px ${wsColor}` }}
          />
          <FolderOpen className="w-4 h-4 shrink-0" style={{ color: wsColor }} />
          <span className="truncate">{workspace?.name ?? t.noWorkspace}</span>
        </div>
        {workspace && (
          <p className="text-[11px] text-slate-300 truncate mt-0.5" title={workspace.path}>
            {workspace.path}
          </p>
        )}
      </div>

      {/* Search bar */}
      <div className="p-2.5 border-b border-slate-800/70 space-y-1.5">
        <div className="relative">
          <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-2.5" />
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => onSearchQueryChange(e.target.value)}
            aria-label={t.searchPlaceholder}
            placeholder={t.searchPlaceholder}
            className="w-full bg-slate-950/90 border border-slate-700 focus:border-blue-500 rounded-lg pl-8 pr-2.5 py-1.5 text-xs text-white placeholder-slate-400 outline-none"
          />
        </div>
        {searchQuery.trim().length > 0 && (
          <div className="flex items-center justify-between text-[11px] text-slate-400 px-0.5">
            <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
              <input
                type="checkbox"
                checked={searchAllWorkspaces}
                onChange={(e) => onToggleSearchScope(e.target.checked)}
                className="rounded border-slate-700 bg-slate-900 text-blue-500"
              />
              <span>{t.searchAllProjects}</span>
            </label>
            <span>{isSearching ? t.searching : t.hitsCount(searchHits.length)}</span>
          </div>
        )}
      </div>

      {/* Search Results OR Channels & DMs */}
      {searchQuery.trim().length > 0 ? (
        <div className="flex-1 overflow-y-auto p-2 space-y-1.5">
          {searchHits.length === 0 && !isSearching ? (
            <div className="text-xs text-slate-500 text-center py-6">{t.noSearchResults}</div>
          ) : (
            searchHits.map((hit) => (
              <button
                key={`${hit.workspace_id}:${hit.message_id}`}
                type="button"
                onClick={() => onSelectSearchHit(hit)}
                className="w-full text-left p-2 rounded-lg bg-slate-950/70 hover:bg-slate-800/80 border border-slate-800/70 transition-colors cursor-pointer"
              >
                <div className="flex items-center justify-between gap-1 text-[11px] text-blue-400 font-medium">
                  <span className="truncate">
                    {hit.workspace_name} / {hit.room_name}
                  </span>
                </div>
                <div className="text-[11px] text-slate-300 font-medium mt-0.5">
                  {highlightMatches(hit.sender_name, searchQuery.trim())}
                </div>
                <div className="text-xs text-slate-400 line-clamp-2 mt-0.5 break-words">
                  {highlightMatches(hit.snippet, searchQuery.trim())}
                </div>
              </button>
            ))
          )}
        </div>
      ) : (
        <div className="flex-1 overflow-y-auto px-2 py-2.5 space-y-5">
          {/* Group Channels */}
          <div>
            <div className="flex items-center justify-between px-2 mb-1.5">
              <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-300">
                {t.groupChannels(groupRooms.length)}
              </span>
              <button
                type="button"
                onClick={onOpenCreateGroup}
                title={t.createGroup}
                className="text-slate-400 hover:text-white p-0.5 rounded hover:bg-slate-800 cursor-pointer"
              >
                <MessageSquarePlus className="w-3.5 h-3.5" />
              </button>
            </div>
            <div data-order-list className="space-y-0.5">
              {groupRooms.map(({ item: room, handlers, rowClass, handleClass }) => {
                const active = room.id === activeRoomId;
                const unread = unreadByRoom[room.id] ?? 0;
                const pendingCnt = pendingApprovalRoomIds[room.id] ?? 0;
                return (
                  <button
                    key={room.id}
                    type="button"
                    {...handlers}
                    aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                    className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-xs transition-colors ${rowClass} ${handleClass} ${
                      active
                        ? 'bg-blue-600/20 text-blue-300 font-medium border border-blue-500/30'
                        : unread > 0 || pendingCnt > 0
                          ? 'text-white font-medium bg-slate-800/40 hover:bg-slate-800/80'
                          : 'text-slate-300 hover:bg-slate-800/70'
                    }`}
                  >
                    <span className="flex items-center gap-1.5 min-w-0 flex-1 text-left">
                      <Hash className="touch-none w-3.5 h-3.5 shrink-0 text-slate-400" />
                      <span className="truncate">{room.name}</span>
                      {room.worktree_branch && (
                        <span
                          title={`Worktree: ${room.worktree_branch}`}
                          className="shrink-0 text-violet-400"
                        >
                          <GitBranch className="w-3 h-3" />
                        </span>
                      )}
                    </span>
                    <span className="flex items-center gap-1.5 shrink-0">
                      {room.is_paused && (
                        <PauseCircle className="w-3.5 h-3.5 text-amber-400 shrink-0" />
                      )}
                      {pendingCnt > 0 && !active && (
                        <span
                          title={t.pendingApprovalsTitle(pendingCnt)}
                          className="w-2 h-2 rounded-full bg-amber-400 animate-pulse"
                        />
                      )}
                      {unread > 0 && (!active || bmadPending.has(room.id)) && (
                        <span className="min-w-[18px] h-[18px] px-1.5 rounded-full bg-rose-500 text-white text-[10px] font-bold flex items-center justify-center shadow">
                          {unread > 99 ? '99+' : unread}
                        </span>
                      )}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          <AgentList
            lang={lang}
            workspaceId={workspace?.id ?? null}
            agents={agents}
            groups={agentGroups}
            activeRoomId={activeRoomId}
            agentStatuses={agentStatuses}
            roomAgentStats={roomAgentStats}
            unreadByRoom={unreadByRoom}
            pendingApprovalRoomIds={pendingApprovalRoomIds}
            onSelectRoom={onSelectRoom}
            onOpenAddAgent={onOpenAddAgent}
            onEditAgent={onEditAgent}
            onOpenMemory={onOpenMemory}
            onCreateGroup={onCreateAgentGroup}
            onRenameGroup={onRenameAgentGroup}
            onDeleteGroup={onDeleteAgentGroup}
            onAssignAgent={onAssignAgentToGroup}
          />
        </div>
      )}
    </aside>
  );
};
