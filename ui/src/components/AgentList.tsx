import React, { useEffect, useState } from 'react';
import {
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Folder,
  FolderPlus,
  Pencil,
  Plus,
  Settings2,
  Trash2,
  UserPlus,
  X,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type { Agent, AgentGroup, RoomAgentStats } from '../types';
import { useListOrder } from './useListOrder';
import { aggregateAgentStats, formatTokenCount } from './AgentInspectorModal';

const agentDragType = 'application/x-airoom-agent';

interface DropTarget {
  groupId: string | null;
  beforeId: string | null;
}

function insertionPoint(event: React.DragEvent): string | null {
  const list = (event.target as Element).closest('[data-agent-rows]');
  if (!list) return null;
  for (const row of list.querySelectorAll<HTMLElement>('[data-agent-id]')) {
    const { top, height } = row.getBoundingClientRect();
    if (event.clientY < top + height / 2) return row.dataset.agentId!;
  }
  return null;
}

interface AgentListProps {
  lang: Lang;
  workspaceId: string | null;
  agents: Agent[];
  groups: AgentGroup[];
  activeRoomId: string | null;
  agentStatuses: Record<string, string>;
  roomAgentStats: RoomAgentStats[];
  unreadByRoom: Record<string, number>;
  pendingApprovalRoomIds: Record<string, number>;
  onSelectRoom: (roomId: string) => void;
  onOpenAddAgent: (group?: AgentGroup) => void;
  onEditAgent: (agent: Agent) => void;
  onOpenMemory?: (agent: Agent) => void;
  onCreateGroup: (name: string) => Promise<void>;
  onRenameGroup: (groupId: string, name: string) => Promise<void>;
  onDeleteGroup: (groupId: string) => Promise<void>;
  onAssignAgent: (agentId: string, groupId: string | null, beforeId: string | null) => Promise<void>;
}

export const AgentList: React.FC<AgentListProps> = ({
  lang,
  workspaceId,
  agents,
  groups,
  activeRoomId,
  agentStatuses,
  roomAgentStats,
  unreadByRoom,
  pendingApprovalRoomIds,
  onSelectRoom,
  onOpenAddAgent,
  onEditAgent,
  onOpenMemory,
  onCreateGroup,
  onRenameGroup,
  onDeleteGroup,
  onAssignAgent,
}) => {
  const t = getT(lang);
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setCreating(false);
    setDropTarget(null);
    setEditingId(null);
    setName('');
    setError(null);
  }, [workspaceId]);

  const run = async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
      return true;
    } catch (err) {
      setError(String(err));
      return false;
    }
  };

  const submitGroup = async (groupId?: string) => {
    const trimmed = name.trim();
    if (!trimmed) return;
    const saved = await run(async () => {
      if (groupId) {
        await onRenameGroup(groupId, trimmed);
      } else {
        await onCreateGroup(trimmed);
      }
    });
    if (saved) {
      setName('');
      setCreating(false);
      setEditingId(null);
    }
  };

  const dropProps = (groupId: string | null, members: Agent[]) => ({
    onDragOver: (event: React.DragEvent) => {
      if (!event.dataTransfer.types.includes(agentDragType)) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      const beforeId = insertionPoint(event);
      if (dropTarget?.groupId !== groupId || dropTarget.beforeId !== beforeId) {
        setDropTarget({ groupId, beforeId });
      }
    },
    onDragLeave: (event: React.DragEvent) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
        setDropTarget((current) => (current?.groupId === groupId ? null : current));
      }
    },
    onDrop: (event: React.DragEvent) => {
      if (!event.dataTransfer.types.includes(agentDragType)) return;
      event.preventDefault();
      setDropTarget(null);
      const agentId = event.dataTransfer.getData(agentDragType);
      const beforeId = insertionPoint(event);
      if (agentId === beforeId || !agents.some((agent) => agent.id === agentId)) return;
      const index = members.findIndex((agent) => agent.id === agentId);
      if (index >= 0 && (members[index + 1]?.id ?? null) === beforeId) return;
      void run(() => onAssignAgent(agentId, groupId, beforeId));
    },
  });

  const agentUnread = (agent: Agent) =>
    agent.dm_room_id === activeRoomId ? 0 : (unreadByRoom[agent.dm_room_id] ?? 0);

  const renderUnreadBadge = (count: number) =>
    count > 0 ? (
      <span
        title={t.unreadMessagesTitle(count)}
        className="shrink-0 min-w-[18px] h-[18px] px-1.5 rounded-full bg-rose-500 text-white text-[10px] font-bold flex items-center justify-center shadow"
      >
        {count > 99 ? '99+' : count}
      </span>
    ) : null;

  const renderGroupUnread = (members: Agent[]) =>
    renderUnreadBadge(members.reduce((sum, agent) => sum + agentUnread(agent), 0));

  const renderAgent = (agent: Agent, index: number, members: Agent[]) => {
    const showBefore = dropTarget?.beforeId === agent.id;
    const showAfter =
      dropTarget?.groupId === (agent.group_id ?? null) &&
      dropTarget.beforeId === null &&
      index === members.length - 1;
    const active = agent.dm_room_id === activeRoomId;
    const status = agentStatuses[agent.id] ?? 'idle';
    const role = agent.role.trim();
    const unread = agentUnread(agent);
    const pendingCnt = pendingApprovalRoomIds[agent.dm_room_id] ?? 0;
    const dmStats = aggregateAgentStats(roomAgentStats, agent.id, agent.dm_room_id);
    return (
      <div
        key={agent.id}
        data-agent-id={agent.id}
        draggable
        onDragStart={(event) => {
          event.dataTransfer.setData(agentDragType, agent.id);
          event.dataTransfer.effectAllowed = 'move';
        }}
        onDragEnd={() => setDropTarget(null)}
        className={`group/agent relative flex items-center justify-between px-2 py-1.5 rounded-lg transition-colors cursor-grab active:cursor-grabbing ${
          active
            ? 'bg-blue-600/20 border border-blue-500/30'
            : unread > 0 || pendingCnt > 0
              ? 'bg-slate-800/40 hover:bg-slate-800/80'
              : 'hover:bg-slate-800/70'
        }`}
      >
        {(showBefore || showAfter) && (
          <span
            className={`pointer-events-none absolute inset-x-1 h-0.5 rounded-full bg-blue-400 ${showBefore ? '-top-0.5' : '-bottom-0.5'}`}
          />
        )}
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
            <div className="text-xs font-medium text-slate-100 truncate">{agent.name}</div>
            {role && (
              <div className="text-[11px] text-slate-300 truncate" title={role}>
                {role}
              </div>
            )}
            {status === 'thinking' && (
              <div className="text-[10px] text-amber-300 truncate">{t.statusThinking}</div>
            )}
            {status === 'waiting_approval' && (
              <div className="text-[10px] text-rose-300 truncate">{t.statusWaitingApproval}</div>
            )}
            {dmStats && (
              <div
                className="text-[10px] text-slate-400 font-mono truncate mt-0.5"
                title={`Context: ${dmStats.last_context_tokens.toLocaleString()} / ${dmStats.context_window.toLocaleString()} · Consumed (all rooms): ${dmStats.total_tokens_consumed.toLocaleString()} tok (${dmStats.turn_count} turns)`}
              >
                {dmStats.is_estimated ? '~' : ''}ctx {formatTokenCount(dmStats.last_context_tokens)}/
                {formatTokenCount(dmStats.context_window)} (
                {dmStats.context_window > 0
                  ? Math.min(
                      100,
                      Math.round((dmStats.last_context_tokens / dmStats.context_window) * 100),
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
              {renderUnreadBadge(unread)}
            </span>
          )}
        </button>
        {onOpenMemory && (
          <button
            type="button"
            onClick={() => onOpenMemory(agent)}
            title={t.memoryTitle(agent.name)}
            aria-label={t.memoryTitle(agent.name)}
            className="opacity-0 group-hover/agent:opacity-100 text-slate-400 hover:text-violet-300 p-1 rounded hover:bg-slate-700/60 transition-opacity cursor-pointer"
          >
            <Brain className="w-3.5 h-3.5" />
          </button>
        )}
        <button
          type="button"
          onClick={() => onEditAgent(agent)}
          title={t.configureAgent}
          className="opacity-0 group-hover/agent:opacity-100 text-slate-400 hover:text-white p-1 rounded hover:bg-slate-700/60 transition-opacity cursor-pointer"
        >
          <Settings2 className="w-3.5 h-3.5" />
        </button>
      </div>
    );
  };

  const orderedGroups = useListOrder(
    `airoom_agent_groups_${workspaceId}`,
    groups,
    group => group.id,
    ({ id }) => setCollapsed(current => ({ ...current, [id]: !current[id] })),
  );
  const knownGroupIds = new Set(groups.map((group) => group.id));
  const ungrouped = agents.filter((agent) => !agent.group_id || !knownGroupIds.has(agent.group_id));

  return (
    <div>
      <div className="flex items-center justify-between px-2 mb-1.5">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-slate-300">
          {t.aiAgentsDm(agents.length)}
        </span>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => {
              setCreating(true);
              setEditingId(null);
              setName('');
            }}
            title={t.createAgentGroup}
            className="text-slate-400 hover:text-white p-0.5 rounded hover:bg-slate-800 cursor-pointer"
          >
            <FolderPlus className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={() => onOpenAddAgent()}
            title={t.addAgent}
            className="text-slate-400 hover:text-white p-0.5 rounded hover:bg-slate-800 cursor-pointer"
          >
            <UserPlus className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {creating && (
        <form
          className="flex items-center gap-1 px-1 mb-2"
          onSubmit={(event) => {
            event.preventDefault();
            void submitGroup();
          }}
        >
          <input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={t.agentGroupNamePlaceholder}
            className="min-w-0 flex-1 bg-slate-950 border border-slate-700 focus:border-blue-500 rounded px-2 py-1 text-xs text-white outline-none"
          />
          <button type="submit" title={t.save} className="text-blue-400 p-1 cursor-pointer">
            <Check className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            title={t.cancel}
            onClick={() => setCreating(false)}
            className="text-slate-400 p-1 cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </form>
      )}

      {error && <div className="px-2 pb-2 text-[11px] text-rose-300 break-words">{error}</div>}

      {groups.length === 0 ? (
        <div data-agent-rows {...dropProps(null, agents)} className="space-y-1">
          {agents.map(renderAgent)}
        </div>
      ) : (
        <div data-order-list className="space-y-2">
          {orderedGroups.map(({ item: group, handlers, rowClass, handleClass }) => {
            const members = agents.filter((agent) => agent.group_id === group.id);
            const isCollapsed = collapsed[group.id] ?? false;
            return (
              <section
                key={group.id}
                {...dropProps(group.id, members)}
                className={`rounded-lg py-0.5 transition-colors ${rowClass} ${
                  dropTarget?.groupId === group.id ? 'bg-blue-500/15 ring-1 ring-blue-500/50' : ''
                }`}
              >
                <div className="group/header flex items-center px-1 min-h-6">
                  {editingId === group.id ? (
                    <form
                      className="flex items-center gap-1 flex-1 min-w-0"
                      onSubmit={(event) => {
                        event.preventDefault();
                        void submitGroup(group.id);
                      }}
                    >
                      <input
                        autoFocus
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        className="min-w-0 flex-1 bg-slate-950 border border-blue-500 rounded px-1.5 py-0.5 text-xs text-white outline-none"
                      />
                      <button type="submit" title={t.save} className="text-blue-400 p-0.5">
                        <Check className="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        title={t.cancel}
                        onClick={() => setEditingId(null)}
                        className="text-slate-400 p-0.5"
                      >
                        <X className="w-3.5 h-3.5" />
                      </button>
                    </form>
                  ) : (
                    <>
                      <button
                        type="button"
                        aria-expanded={!isCollapsed}
                        {...handlers}
                        aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                        className={`flex items-center gap-1.5 min-w-0 flex-1 text-left text-[11px] text-slate-300 hover:text-white py-1 ${handleClass}`}
                      >
                        {isCollapsed ? (
                          <ChevronRight className="w-3 h-3 shrink-0" />
                        ) : (
                          <ChevronDown className="w-3 h-3 shrink-0" />
                        )}
                        <Folder className="touch-none w-3.5 h-3.5 text-slate-400 shrink-0" />
                        <span className="truncate">{group.name}</span>
                        {isCollapsed && renderGroupUnread(members)}
                        <span className="text-slate-500 shrink-0">{members.length}</span>
                      </button>
                      <button
                        type="button"
                        title={`${t.addAgent} · ${group.name}`}
                        onClick={() => onOpenAddAgent(group)}
                        className="opacity-0 group-hover/header:opacity-100 text-slate-400 hover:text-white p-1 cursor-pointer"
                      >
                        <Plus className="w-3 h-3" />
                      </button>
                      <button
                        type="button"
                        title={t.renameAgentGroup}
                        onClick={() => {
                          setEditingId(group.id);
                          setCreating(false);
                          setName(group.name);
                        }}
                        className="opacity-0 group-hover/header:opacity-100 text-slate-400 hover:text-white p-1 cursor-pointer"
                      >
                        <Pencil className="w-3 h-3" />
                      </button>
                      <button
                        type="button"
                        title={t.deleteAgentGroup}
                        onClick={() => void run(() => onDeleteGroup(group.id))}
                        className="opacity-0 group-hover/header:opacity-100 text-slate-400 hover:text-rose-300 p-1 cursor-pointer"
                      >
                        <Trash2 className="w-3 h-3" />
                      </button>
                    </>
                  )}
                </div>
                {!isCollapsed && (
                  <div data-agent-rows className="space-y-1 mt-0.5">
                    {members.length > 0 ? (
                      members.map(renderAgent)
                    ) : (
                      <div className="px-7 py-1.5 text-[10px] text-slate-500">
                        {t.emptyAgentGroup}
                      </div>
                    )}
                  </div>
                )}
              </section>
            );
          })}

          <section
            {...dropProps(null, ungrouped)}
            className={`rounded-lg py-0.5 transition-colors ${
              dropTarget?.groupId === null ? 'bg-blue-500/15 ring-1 ring-blue-500/50' : ''
            }`}
          >
            <button
              type="button"
              aria-expanded={!collapsed.ungrouped}
              onClick={() =>
                setCollapsed((current) => ({ ...current, ungrouped: !current.ungrouped }))
              }
              className="w-full flex items-center gap-1.5 px-1 py-1 text-left text-[11px] text-slate-400 hover:text-white cursor-pointer"
            >
              {collapsed.ungrouped ? (
                <ChevronRight className="w-3 h-3" />
              ) : (
                <ChevronDown className="w-3 h-3" />
              )}
              <span>{t.ungroupedAgents}</span>
              {collapsed.ungrouped && renderGroupUnread(ungrouped)}
              <span className="text-slate-500">{ungrouped.length}</span>
            </button>
            {!collapsed.ungrouped && (
              <div data-agent-rows className="space-y-1">{ungrouped.map(renderAgent)}</div>
            )}
          </section>
        </div>
      )}
    </div>
  );
};
