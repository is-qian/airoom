import React from 'react';
import {
  FolderOpen,
  GitBranch,
  Hash,
  MessageSquarePlus,
  PauseCircle,
  Search,
  Settings2,
  UserPlus,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type { Agent, Room, RoomAgentStats, SearchHit, WorkspaceInfo } from '../types';
import { aggregateAgentStats, formatTokenCount } from './AgentInspectorModal';
import { highlightMatches } from './MarkdownText';
import { resolveWorkspaceColor } from './WorkspaceRail';

interface SidebarProps {
  lang: Lang;
  width: number;
  workspace: WorkspaceInfo | null;
  rooms: Room[];
  agents: Agent[];
  activeRoomId: string | null;
  agentStatuses: Record<string, string>;
  roomAgentStats: RoomAgentStats[];
  unreadByRoom: Record<string, number>;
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
  onOpenAddAgent: () => void;
  onEditAgent: (agent: Agent) => void;
}

export const Sidebar: React.FC<SidebarProps> = ({
  lang,
  width,
  workspace,
  rooms,
  agents,
  activeRoomId,
  agentStatuses,
  roomAgentStats,
  unreadByRoom,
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
}) => {
  const t = getT(lang);
  const groupRooms = rooms.filter((r) => r.kind === 'group');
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
            <div className="space-y-0.5">
              {groupRooms.map((room) => {
                const active = room.id === activeRoomId;
                const unread = unreadByRoom[room.id] ?? 0;
                const pendingCnt = pendingApprovalRoomIds[room.id] ?? 0;
                return (
                  <button
                    key={room.id}
                    type="button"
                    onClick={() => onSelectRoom(room.id)}
                    className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-xs transition-colors cursor-pointer ${
                      active
                        ? 'bg-blue-600/20 text-blue-300 font-medium border border-blue-500/30'
                        : unread > 0 || pendingCnt > 0
                          ? 'text-white font-medium bg-slate-800/40 hover:bg-slate-800/80'
                          : 'text-slate-300 hover:bg-slate-800/70'
                    }`}
                  >
                    <span className="flex items-center gap-1.5 min-w-0 flex-1 text-left">
                      <Hash className="w-3.5 h-3.5 shrink-0 text-slate-400" />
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
                      {unread > 0 && !active && (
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

          {/* Direct Message Agents */}
          <div>
            <div className="flex items-center justify-between px-2 mb-1.5">
              <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-300">
                {t.aiAgentsDm(agents.length)}
              </span>
              <button
                type="button"
                onClick={onOpenAddAgent}
                title={t.addAgent}
                className="text-slate-400 hover:text-white p-0.5 rounded hover:bg-slate-800 cursor-pointer"
              >
                <UserPlus className="w-3.5 h-3.5" />
              </button>
            </div>
            <div className="space-y-1">
              {agents.map((agent) => {
                const active = agent.dm_room_id === activeRoomId;
                const status = agentStatuses[agent.id] ?? 'idle';
                const unread = unreadByRoom[agent.dm_room_id] ?? 0;
                const pendingCnt = pendingApprovalRoomIds[agent.dm_room_id] ?? 0;
                const dmStats = aggregateAgentStats(
                  roomAgentStats,
                  agent.id,
                  agent.dm_room_id,
                );
                return (
                  <div
                    key={agent.id}
                    className={`group flex items-center justify-between px-2 py-1.5 rounded-lg transition-colors ${
                      active
                        ? 'bg-blue-600/20 border border-blue-500/30'
                        : unread > 0 || pendingCnt > 0
                          ? 'bg-slate-800/40 hover:bg-slate-800/80'
                          : 'hover:bg-slate-800/70'
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => onSelectRoom(agent.dm_room_id)}
                      className="flex-1 flex items-center gap-2 text-left min-w-0 cursor-pointer"
                    >
                      <span
                        className="w-7 h-7 rounded-lg flex items-center justify-center text-sm shrink-0 relative"
                        style={{ backgroundColor: `${agent.color}25`, border: `1px solid ${agent.color}55` }}
                      >
                        {agent.avatar}
                        <span
                          className={`absolute -bottom-0.5 -right-0.5 w-2.5 h-2.5 rounded-full border-2 border-slate-900 ${
                            status === 'thinking'
                              ? 'bg-amber-400 animate-pulse'
                              : status === 'waiting_approval'
                                ? 'bg-rose-500 animate-pulse'
                                : 'bg-emerald-400'
                          }`}
                        />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="text-xs font-medium text-slate-100 truncate">
                          {agent.name}
                        </div>
                        <div className="text-[10px] text-slate-300 truncate">
                          {status === 'thinking'
                            ? t.statusThinking
                            : status === 'waiting_approval'
                              ? t.statusWaitingApproval
                              : agent.role}
                        </div>
                        {dmStats && (
                          <div
                            className="text-[10px] text-slate-400 font-mono truncate mt-0.5"
                            title={`Context: ${dmStats.last_context_tokens.toLocaleString()} / ${dmStats.context_window.toLocaleString()} · Consumed (all rooms): ${dmStats.total_tokens_consumed.toLocaleString()} tok (${dmStats.turn_count} turns)`}
                          >
                            {dmStats.is_estimated ? '~' : ''}ctx{' '}
                            {formatTokenCount(dmStats.last_context_tokens)}/
                            {formatTokenCount(dmStats.context_window)} (
                            {dmStats.context_window > 0
                              ? Math.min(
                                  100,
                                  Math.round(
                                    (dmStats.last_context_tokens / dmStats.context_window) * 100,
                                  ),
                                )
                              : 0}
                            %) · {formatTokenCount(dmStats.total_tokens_consumed)} tok
                          </div>
                        )}
                      </div>
                      {(unread > 0 || pendingCnt > 0) && !active && (
                        <span className="flex items-center gap-1 shrink-0 mr-1">
                          {pendingCnt > 0 && (
                            <span
                              title={t.pendingApprovalsTitle(pendingCnt)}
                              className="w-2 h-2 rounded-full bg-amber-400 animate-pulse"
                            />
                          )}
                          {unread > 0 && (
                            <span className="min-w-[18px] h-[18px] px-1.5 rounded-full bg-rose-500 text-white text-[10px] font-bold flex items-center justify-center shadow">
                              {unread > 99 ? '99+' : unread}
                            </span>
                          )}
                        </span>
                      )}
                    </button>
                    <button
                      type="button"
                      onClick={() => onEditAgent(agent)}
                      title={t.configureAgent}
                      className="opacity-0 group-hover:opacity-100 text-slate-400 hover:text-white p-1 rounded hover:bg-slate-700/60 transition-opacity cursor-pointer"
                    >
                      <Settings2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </aside>
  );
};
