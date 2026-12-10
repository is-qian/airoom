import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, isTauriEnv } from './api';
import { getNextLang, getT, normalizeLang } from './i18n';
import {
  DEMO_DM_MESSAGES,
  DEMO_GLOBAL_CONFIG,
  DEMO_GROUP_MESSAGES,
  DEMO_SEARCH_HITS,
  DEMO_SERIAL_PORTS,
  DEMO_SERIAL_STATUS,
  DEMO_SNAPSHOT,
  DEMO_WORKSPACES,
  getDemoScene,
} from './demoData';
import { AgentInspectorModal } from './components/AgentInspectorModal';
import { ChatArea } from './components/ChatArea';
import { AgentModal, GroupModal, SettingsModal } from './components/Modals';
import { RightPanel } from './components/RightPanel';
import { Sidebar } from './components/Sidebar';
import { WorkspaceRail } from './components/WorkspaceRail';
import type {
  Agent,
  ApprovalRequest,
  CreateRoomInput,
  GlobalConfig,
  Message,
  Room,
  RoutingMode,
  RuntimeEvent,
  SearchHit,
  SendImageInput,
  SerialPortInfo,
  SerialSessionStatus,
  UpsertAgentInput,
  WorkspaceInfo,
  WorkspaceSnapshot,
} from './types';

export const App: React.FC = () => {
  const [workspaces, setWorkspaces] = useState<WorkspaceInfo[]>([]);
  const [activeWorkspaceId, setActiveWorkspaceId] = useState<string | null>(null);
  const [snapshot, setSnapshot] = useState<WorkspaceSnapshot | null>(null);
  const [activeRoomId, setActiveRoomId] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  const [globalConfig, setGlobalConfig] = useState<GlobalConfig | null>(null);
  const [serialPorts, setSerialPorts] = useState<SerialPortInfo[]>([]);
  const [serialStatus, setSerialStatus] = useState<SerialSessionStatus | null>(null);

  const [agentStatuses, setAgentStatuses] = useState<Record<string, string>>({});
  const [unreadByWsAndRoom, setUnreadByWsAndRoom] = useState<
    Record<string, Record<string, number>>
  >({});
  const [toastError, setToastError] = useState<string | null>(null);

  // Search state
  const [searchQuery, setSearchQuery] = useState('');
  const [searchAllWorkspaces, setSearchAllWorkspaces] = useState(false);
  const [searchHits, setSearchHits] = useState<SearchHit[]>([]);
  const [isSearching, setIsSearching] = useState(false);
  const [highlightedMessageId, setHighlightedMessageId] = useState<string | null>(null);

  // Modals
  const [editingAgent, setEditingAgent] = useState<Agent | null | undefined>(undefined); // undefined=closed, null=new
  const [editingGroup, setEditingGroup] = useState<Room | null | undefined>(undefined); // undefined=closed, null=new
  const [showSettings, setShowSettings] = useState(false);
  const [inspecting, setInspecting] = useState<{
    agent: Agent;
    focusMessageId?: string | null;
  } | null>(null);

  const activeWsRef = useRef(activeWorkspaceId);
  const activeRoomRef = useRef(activeRoomId);
  activeWsRef.current = activeWorkspaceId;
  activeRoomRef.current = activeRoomId;

  const clearRoomUnread = useCallback((wsId: string, roomId: string) => {
    setUnreadByWsAndRoom((prev) => {
      const wsMap = prev[wsId];
      if (!wsMap || !wsMap[roomId]) return prev;
      const nextWs = { ...wsMap };
      delete nextWs[roomId];
      return { ...prev, [wsId]: nextWs };
    });
  }, []);

  const bumpRoomUnread = useCallback((wsId: string, roomId: string) => {
    setUnreadByWsAndRoom((prev) => {
      const wsMap = prev[wsId] ?? {};
      return {
        ...prev,
        [wsId]: {
          ...wsMap,
          [roomId]: (wsMap[roomId] ?? 0) + 1,
        },
      };
    });
  }, []);

  const loadWorkspace = useCallback(async (wsId: string, preferredRoomId?: string) => {
    const snap = await api.getWorkspaceSnapshot(wsId);
    setSnapshot(snap);
    setActiveWorkspaceId(wsId);
    setSerialStatus(snap.serial_status);

    const nextRoomId =
      preferredRoomId && snap.rooms.some((r) => r.id === preferredRoomId)
        ? preferredRoomId
        : snap.rooms.find((r) => r.kind === 'group')?.id ?? snap.rooms[0]?.id ?? null;

    setActiveRoomId(nextRoomId);
    if (nextRoomId) {
      clearRoomUnread(wsId, nextRoomId);
      const msgs = await api.listMessages(wsId, nextRoomId, 120);
      setMessages(msgs);
    } else {
      setMessages([]);
    }
  }, [clearRoomUnread]);

  const refreshPorts = useCallback(async () => {
    try {
      const ports = await api.listSerialPorts();
      setSerialPorts(ports);
    } catch {
      // Ignore enumeration issues on systems without serial ports
    }
  }, []);

  useEffect(() => {
    const demoScene = !isTauriEnv() ? getDemoScene() : null;
    if (demoScene) {
      setGlobalConfig(DEMO_GLOBAL_CONFIG);
      setWorkspaces(DEMO_WORKSPACES);
      setSnapshot(DEMO_SNAPSHOT);
      setActiveWorkspaceId(DEMO_WORKSPACES[0].id);
      setSerialPorts(DEMO_SERIAL_PORTS);
      setSerialStatus(DEMO_SERIAL_STATUS);
      setAgentStatuses({
        'ag-alice': 'idle',
        'ag-bob': 'waiting_approval',
        'ag-codex': 'waiting_approval',
        'ag-carol': 'idle',
      });
      setUnreadByWsAndRoom({
        'ws-esp32': demoScene === 'dm' ? { 'rm-group-all': 3, 'rm-group-uart': 1 } : { 'rm-group-uart': 2 },
        'ws-motor': { 'rm-motor-1': 4 },
      });

      if (demoScene === 'dm') {
        setActiveRoomId('rm-dm-bob');
        setMessages(DEMO_DM_MESSAGES);
      } else {
        setActiveRoomId('rm-group-all');
        setMessages(DEMO_GROUP_MESSAGES);
      }

      if (demoScene === 'agent-modal') {
        setEditingAgent(null);
      } else if (demoScene === 'search') {
        setSearchQuery('CRC');
        setSearchAllWorkspaces(true);
        setSearchHits(DEMO_SEARCH_HITS);
      }
      return;
    }

    if (!isTauriEnv()) return;

    const init = async () => {
      const [cfg, wsList, startupWsId] = await Promise.all([
        api.getGlobalConfig(),
        api.getInitialWorkspaces(),
        api.getStartupWorkspaceId(),
      ]);
      setGlobalConfig(cfg);
      setWorkspaces(wsList);
      await refreshPorts();

      const targetId = startupWsId ?? wsList[0]?.id ?? null;
      if (targetId) {
        await loadWorkspace(targetId);
      }
    };
    void init();

    let unlistenEvents: (() => void) | undefined;
    let unlistenSwitch: (() => void) | undefined;

    void api
      .listenEvents((ev: RuntimeEvent) => {
        if (ev.type === 'workspace_opened') {
          setWorkspaces((prev) => {
            const exists = prev.some((w) => w.id === ev.workspace.id);
            return exists
              ? prev.map((w) => (w.id === ev.workspace.id ? ev.workspace : w))
              : [ev.workspace, ...prev];
          });
          return;
        }

        if (ev.type === 'error') {
          setToastError(ev.message);
          setTimeout(() => setToastError(null), 5000);
          return;
        }

        if (ev.type === 'serial_status_changed') {
          if (ev.status.workspace_id === activeWsRef.current) {
            setSerialStatus(ev.status.connected ? ev.status : null);
          }
          return;
        }

        if (ev.type === 'serial_log') {
          if (ev.workspace_id === activeWsRef.current) {
            setSerialStatus((prev) =>
              prev
                ? { ...prev, recent_logs: [...prev.recent_logs.slice(-299), ev.entry] }
                : prev,
            );
          }
          return;
        }

        // Workspace-scoped unread handling for inactive workspaces
        if (ev.type === 'approval_requested' && ev.approval.workspace_id !== activeWsRef.current) {
          bumpRoomUnread(ev.approval.workspace_id, ev.approval.room_id);
          return;
        }

        if ('workspace_id' in ev && ev.workspace_id !== activeWsRef.current) {
          if (ev.type === 'message_created' && ev.message.sender_kind !== 'user') {
            bumpRoomUnread(ev.workspace_id, ev.message.room_id);
          }
          return;
        }

        switch (ev.type) {
          case 'message_created': {
            if (ev.message.room_id === activeRoomRef.current) {
              setMessages((prev) =>
                prev.some((m) => m.id === ev.message.id) ? prev : [...prev, ev.message],
              );
            } else if (ev.message.sender_kind !== 'user') {
              bumpRoomUnread(ev.workspace_id, ev.message.room_id);
            }
            break;
          }
          case 'message_delta': {
            if (ev.room_id === activeRoomRef.current) {
              setMessages((prev) =>
                prev.map((m) =>
                  m.id === ev.message_id ? { ...m, content: m.content + ev.delta } : m,
                ),
              );
            }
            break;
          }
          case 'message_updated': {
            if (ev.message.room_id === activeRoomRef.current) {
              setMessages((prev) =>
                prev.map((m) => (m.id === ev.message.id ? ev.message : m)),
              );
            }
            break;
          }
          case 'agent_status_changed': {
            setAgentStatuses((prev) => ({ ...prev, [ev.agent_id]: ev.status }));
            break;
          }
          case 'approval_requested': {
            if (ev.approval.workspace_id === activeWsRef.current) {
              setSnapshot((prev) =>
                prev
                  ? {
                      ...prev,
                      pending_approvals: [
                        ...prev.pending_approvals.filter((a) => a.id !== ev.approval.id),
                        ev.approval,
                      ],
                    }
                  : prev,
              );
              if (ev.approval.room_id !== activeRoomRef.current) {
                bumpRoomUnread(ev.approval.workspace_id, ev.approval.room_id);
              }
            }
            break;
          }
          case 'approval_resolved': {
            setSnapshot((prev) =>
              prev
                ? {
                    ...prev,
                    pending_approvals: prev.pending_approvals.filter(
                      (a) => a.id !== ev.approval_id,
                    ),
                  }
                : prev,
            );
            break;
          }
          case 'room_updated': {
            setSnapshot((prev) =>
              prev
                ? {
                    ...prev,
                    rooms: prev.rooms.some((r) => r.id === ev.room.id)
                      ? prev.rooms.map((r) => (r.id === ev.room.id ? ev.room : r))
                      : [...prev.rooms, ev.room],
                  }
                : prev,
            );
            break;
          }
          case 'agent_usage_updated': {
            if (ev.workspace_id === activeWsRef.current) {
              setSnapshot((prev) => {
                if (!prev) return prev;
                const existing = prev.room_agent_stats ?? [];
                const next = existing.some(
                  (s) =>
                    s.room_id === ev.stats.room_id && s.agent_id === ev.stats.agent_id,
                )
                  ? existing.map((s) =>
                      s.room_id === ev.stats.room_id && s.agent_id === ev.stats.agent_id
                        ? ev.stats
                        : s,
                    )
                  : [...existing, ev.stats];
                return { ...prev, room_agent_stats: next };
              });
            }
            break;
          }
        }
      })
      .then((fn) => {
        unlistenEvents = fn;
      });

    void api
      .listenWorkspaceSwitch((wsId) => {
        void (async () => {
          const wsList = await api.getInitialWorkspaces();
          setWorkspaces(wsList);
          await loadWorkspace(wsId);
        })();
      })
      .then((fn) => {
        unlistenSwitch = fn;
      });

    return () => {
      unlistenEvents?.();
      unlistenSwitch?.();
    };
  }, [loadWorkspace, refreshPorts, bumpRoomUnread]);

  // Search debounce
  useEffect(() => {
    const q = searchQuery.trim();
    if (!q || !isTauriEnv()) {
      if (!getDemoScene()) setSearchHits([]);
      return;
    }
    const timer = setTimeout(() => {
      setIsSearching(true);
      void api
        .searchMessages(searchAllWorkspaces ? null : activeWorkspaceId, q, 40)
        .then((hits) => setSearchHits(hits))
        .finally(() => setIsSearching(false));
    }, 200);
    return () => clearTimeout(timer);
  }, [searchQuery, searchAllWorkspaces, activeWorkspaceId]);

  const activeRoom: Room | null = useMemo(() => {
    if (!snapshot || !activeRoomId) return null;
    return snapshot.rooms.find((r) => r.id === activeRoomId) ?? null;
  }, [snapshot, activeRoomId]);

  const handleSelectRoom = async (roomId: string) => {
    if (!activeWorkspaceId) return;
    setHighlightedMessageId(null);
    setActiveRoomId(roomId);
    clearRoomUnread(activeWorkspaceId, roomId);
    const msgs = await api.listMessages(activeWorkspaceId, roomId, 120);
    setMessages(msgs);
  };

  const handleAddWorkspace = async () => {
    const dir = await api.pickDirectory(t.addWorkspace);
    if (!dir) return;
    const snap = await api.openWorkspace(dir);
    const wsList = await api.getInitialWorkspaces();
    setWorkspaces(wsList);
    await loadWorkspace(snap.workspace.id);
  };

  const handleRemoveWorkspace = async (wsId: string) => {
    await api.removeWorkspace(wsId);
    const next = await api.getInitialWorkspaces();
    setWorkspaces(next);
    if (activeWorkspaceId === wsId && next[0]) {
      await loadWorkspace(next[0].id);
    }
  };

  const handleCycleWorkspaceColor = async (wsId: string, nextColor: string) => {
    const updated = await api.setWorkspaceColor(wsId, nextColor);
    setWorkspaces((prev) => prev.map((w) => (w.id === wsId ? updated : w)));
    if (activeWorkspaceId === wsId) {
      setSnapshot((prev) => (prev ? { ...prev, workspace: updated } : prev));
    }
  };

  const handleReorderWorkspaces = async (orderedIds: string[]) => {
    setWorkspaces((prev) => {
      const map = new Map(prev.map((w) => [w.id, w]));
      const next: WorkspaceInfo[] = [];
      for (const id of orderedIds) {
        const item = map.get(id);
        if (item) {
          next.push(item);
          map.delete(id);
        }
      }
      return [...next, ...map.values()];
    });
    if (isTauriEnv()) {
      try {
        const persisted = await api.reorderWorkspaces(orderedIds);
        setWorkspaces(persisted);
      } catch (err) {
        setToastError(String(err));
      }
    }
  };

  const handleSelectSearchHit = async (hit: SearchHit) => {
    if (hit.workspace_id !== activeWorkspaceId) {
      await loadWorkspace(hit.workspace_id, hit.room_id);
    } else if (hit.room_id !== activeRoomId) {
      await handleSelectRoom(hit.room_id);
    }
    setHighlightedMessageId(hit.message_id);
  };

  const handleSendMessage = async (content: string, images: SendImageInput[] = []) => {
    if (!activeWorkspaceId || !activeRoomId) return;
    setHighlightedMessageId(null);
    await api.sendMessage(activeWorkspaceId, activeRoomId, content, null, images);
  };

  const handleTogglePause = async (paused: boolean) => {
    if (!activeWorkspaceId || !activeRoomId) return;
    const updated = await api.setRoomPaused(activeWorkspaceId, activeRoomId, paused);
    setSnapshot((prev) =>
      prev
        ? { ...prev, rooms: prev.rooms.map((r) => (r.id === updated.id ? updated : r)) }
        : prev,
    );
  };

  const handleChangeRoutingMode = async (mode: RoutingMode) => {
    if (!activeWorkspaceId || !activeRoom) return;
    const updated = await api.updateRoom(activeWorkspaceId, {
      ...activeRoom,
      routing_mode: mode,
    });
    setSnapshot((prev) =>
      prev
        ? { ...prev, rooms: prev.rooms.map((r) => (r.id === updated.id ? updated : r)) }
        : prev,
    );
  };

  const handleDeleteRoom = async (roomId: string) => {
    if (!activeWorkspaceId) return;
    await api.deleteRoom(activeWorkspaceId, roomId);
    await loadWorkspace(activeWorkspaceId);
  };

  const handleResolveApproval = async (
    approvalId: string,
    approved: boolean,
    selectedOption: string | null = null,
  ) => {
    if (!activeWorkspaceId) return;
    await api.resolveInteraction(activeWorkspaceId, approvalId, approved, selectedOption);
  };

  const handleSaveAgent = async (input: UpsertAgentInput) => {
    if (!activeWorkspaceId) return;
    const isNew = !input.id;
    const saved = await api.upsertAgent(activeWorkspaceId, input);
    const snap = await api.getWorkspaceSnapshot(activeWorkspaceId);
    setSnapshot(snap);
    if (isNew) {
      await handleSelectRoom(saved.dm_room_id);
    }
  };

  const handleDeleteAgent = async (agentId: string) => {
    if (!activeWorkspaceId) return;
    await api.deleteAgent(activeWorkspaceId, agentId);
    await loadWorkspace(activeWorkspaceId);
  };

  const handleSaveGroup = async (input: CreateRoomInput, existingRoom?: Room | null) => {
    if (!activeWorkspaceId) return;
    if (existingRoom) {
      const updated = await api.updateRoom(activeWorkspaceId, {
        ...existingRoom,
        name: input.name,
        topic: input.topic,
        member_ids: input.member_ids,
        routing_mode: input.routing_mode,
        max_auto_turns: input.max_auto_turns ?? existingRoom.max_auto_turns,
      });
      const snap = await api.getWorkspaceSnapshot(activeWorkspaceId);
      setSnapshot(snap);
      await handleSelectRoom(updated.id);
    } else {
      const room = await api.createRoom(activeWorkspaceId, input);
      const snap = await api.getWorkspaceSnapshot(activeWorkspaceId);
      setSnapshot(snap);
      await handleSelectRoom(room.id);
    }
  };

  const lang = useMemo(() => normalizeLang(globalConfig?.language), [globalConfig?.language]);
  const t = getT(lang);

  const handleSaveSettings = async (cfg: GlobalConfig) => {
    if (isTauriEnv()) {
      await api.saveGlobalConfig(cfg);
    }
    setGlobalConfig(cfg);
  };

  const handleToggleLanguage = async () => {
    if (!globalConfig) return;
    const nextLang = getNextLang(lang);
    await handleSaveSettings({ ...globalConfig, language: nextLang });
  };

  if (!isTauriEnv() && !getDemoScene()) {
    return (
      <div className="h-screen w-screen flex items-center justify-center bg-slate-950 text-slate-200 p-6">
        <div className="max-w-md text-center space-y-2">
          <h1 className="text-lg font-bold">{t.desktopOnlyTitle}</h1>
          <p className="text-sm text-slate-400">
            {t.desktopOnlyPrefix}
            <code className="text-blue-400">airoom</code>
            {t.desktopOnlyMid}
            <code className="text-blue-400">cargo tauri dev</code>
            {t.desktopOnlySuffix}
          </p>
        </div>
      </div>
    );
  }

  const pendingApprovalRoomIds = useMemo(() => {
    const map: Record<string, number> = {};
    for (const app of snapshot?.pending_approvals ?? []) {
      if (app.status === 'pending') {
        map[app.room_id] = (map[app.room_id] ?? 0) + 1;
      }
    }
    return map;
  }, [snapshot?.pending_approvals]);

  const unreadByWorkspace = useMemo(() => {
    const map: Record<string, number> = {};
    for (const [wsId, roomsMap] of Object.entries(unreadByWsAndRoom)) {
      const sum = Object.values(roomsMap).reduce((a, b) => a + b, 0);
      if (sum > 0) map[wsId] = sum;
    }
    return map;
  }, [unreadByWsAndRoom]);

  const unreadByRoom = useMemo(() => {
    if (!activeWorkspaceId) return {};
    return unreadByWsAndRoom[activeWorkspaceId] ?? {};
  }, [unreadByWsAndRoom, activeWorkspaceId]);

  const totalUnread = useMemo(() => {
    return Object.values(unreadByWorkspace).reduce((a, b) => a + b, 0);
  }, [unreadByWorkspace]);

  useEffect(() => {
    document.documentElement.lang = lang;
    const wsName = snapshot?.workspace.name ?? 'airoom';
    document.title =
      totalUnread > 0 ? `(${totalUnread}) airoom - ${wsName}` : `airoom - ${wsName}`;
  }, [totalUnread, snapshot?.workspace.name, lang]);

  return (
    <div className="h-screen w-screen flex bg-slate-950 text-slate-100 overflow-hidden relative">
      {toastError && (
        <div className="fixed top-3 right-3 z-50 max-w-sm px-3.5 py-2 rounded-xl bg-rose-950/90 border border-rose-500/50 text-xs text-rose-200 shadow-xl">
          {toastError}
        </div>
      )}

      <WorkspaceRail
        lang={lang}
        workspaces={workspaces}
        activeWorkspaceId={activeWorkspaceId}
        unreadByWorkspace={unreadByWorkspace}
        onSelectWorkspace={(id) => void loadWorkspace(id)}
        onAddWorkspace={() => void handleAddWorkspace()}
        onRemoveWorkspace={(id) => void handleRemoveWorkspace(id)}
        onCycleWorkspaceColor={(id, color) => void handleCycleWorkspaceColor(id, color)}
        onReorderWorkspaces={(ids) => void handleReorderWorkspaces(ids)}
        onToggleLanguage={() => void handleToggleLanguage()}
        onOpenSettings={() => setShowSettings(true)}
      />

      <Sidebar
        lang={lang}
        workspace={snapshot?.workspace ?? null}
        rooms={snapshot?.rooms ?? []}
        agents={snapshot?.agents ?? []}
        activeRoomId={activeRoomId}
        agentStatuses={agentStatuses}
        roomAgentStats={snapshot?.room_agent_stats ?? []}
        unreadByRoom={unreadByRoom}
        pendingApprovalRoomIds={pendingApprovalRoomIds}
        searchQuery={searchQuery}
        searchAllWorkspaces={searchAllWorkspaces}
        searchHits={searchHits}
        isSearching={isSearching}
        onSearchQueryChange={setSearchQuery}
        onToggleSearchScope={setSearchAllWorkspaces}
        onSelectSearchHit={(hit) => void handleSelectSearchHit(hit)}
        onSelectRoom={(id) => void handleSelectRoom(id)}
        onOpenCreateGroup={() => setEditingGroup(null)}
        onOpenAddAgent={() => setEditingAgent(null)}
        onEditAgent={(agent) => setEditingAgent(agent)}
      />

      <ChatArea
        lang={lang}
        room={activeRoom}
        agents={snapshot?.agents ?? []}
        messages={messages}
        pendingApprovals={(snapshot?.pending_approvals ?? []) as ApprovalRequest[]}
        roomAgentStats={snapshot?.room_agent_stats ?? []}
        highlightedMessageId={highlightedMessageId}
        onSendMessage={handleSendMessage}
        onTogglePause={(paused) => void handleTogglePause(paused)}
        onChangeRoutingMode={(mode) => void handleChangeRoutingMode(mode)}
        onEditRoom={(room) => setEditingGroup(room)}
        onDeleteRoom={(id) => void handleDeleteRoom(id)}
        onResolveApproval={(id, ok, opt) => void handleResolveApproval(id, ok, opt ?? null)}
        onSelectDmAgent={(agent) => void handleSelectRoom(agent.dm_room_id)}
        onInspectAgent={(agent, focusMsgId) =>
          setInspecting({ agent, focusMessageId: focusMsgId ?? null })
        }
      />

      <RightPanel
        lang={lang}
        workspaceId={activeWorkspaceId}
        defaultPort={snapshot?.workspace.default_serial_port ?? null}
        defaultBaudRate={snapshot?.workspace.default_baud_rate ?? 115200}
        serialPorts={serialPorts}
        serialStatus={serialStatus}
        room={activeRoom}
        agents={snapshot?.agents ?? []}
        onRefreshPorts={() => void refreshPorts()}
        onOpenPort={async (port, baud) => {
          if (!activeWorkspaceId) return;
          const st = await api.openSerialPort(activeWorkspaceId, port, baud);
          setSerialStatus(st);
        }}
        onClosePort={async () => {
          if (!activeWorkspaceId) return;
          await api.closeSerialPort(activeWorkspaceId);
          setSerialStatus(null);
        }}
        onWriteSerial={async (data, hex, nl) => {
          if (!activeWorkspaceId) return;
          await api.writeSerialPort(activeWorkspaceId, data, hex, nl);
        }}
        onSetControlLines={async (dtr, rts) => {
          if (!activeWorkspaceId) return;
          await api.setSerialControlLines(activeWorkspaceId, dtr, rts);
        }}
      />

      {editingAgent !== undefined && globalConfig && (
        <AgentModal
          lang={lang}
          initialAgent={editingAgent}
          providers={globalConfig.providers}
          onClose={() => setEditingAgent(undefined)}
          onSave={handleSaveAgent}
          onDelete={editingAgent ? handleDeleteAgent : undefined}
        />
      )}

      {editingGroup !== undefined && snapshot && (
        <GroupModal
          lang={lang}
          initialRoom={editingGroup}
          agents={snapshot.agents}
          onClose={() => setEditingGroup(undefined)}
          onSave={handleSaveGroup}
        />
      )}

      {showSettings && globalConfig && (
        <SettingsModal
          lang={lang}
          config={globalConfig}
          onClose={() => setShowSettings(false)}
          onSave={handleSaveSettings}
        />
      )}

      {inspecting && activeWorkspaceId && snapshot && (
        <AgentInspectorModal
          lang={lang}
          workspaceId={activeWorkspaceId}
          agent={inspecting.agent}
          rooms={snapshot.rooms}
          currentRoomId={activeRoomId}
          focusMessageId={inspecting.focusMessageId}
          roomStats={snapshot.room_agent_stats?.find(
            (s) =>
              s.room_id === inspecting.agent.dm_room_id &&
              s.agent_id === inspecting.agent.id,
          )}
          onClose={() => setInspecting(null)}
        />
      )}
    </div>
  );
};
