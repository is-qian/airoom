import { ExtensionCatalog, ExtensionContext, useExtensionState } from './extensions';
import React, { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react';
import {
  api,
  getRemoteToken,
  isTauriEnv,
  onRemoteAuthRequired,
  setRemoteToken,
} from './api';
import { BmadSync, bmadStatuses, needsBmadAction, withBmadBadges } from './bmadNotifications';
import { addUnread, petNotices, unreadTotals, type UnreadRooms } from './petNotices';
import { projectOffice } from './roomActivity';
import { officeSchedules } from './officeMeetings';
import { ActivitySync, WorkSync, applyActivityEvent, petActivity, summarizeActivity, type ActiveWork } from './agentActivity';
import { appendSerialLogs, SerialSync, type SerialEvent } from './serialSession';
import { ROOM_MESSAGE_LIMIT } from './inputHistory';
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
import {
  AgentInspectorModal,
  aggregateAgentStats,
} from './components/AgentInspectorModal';
import { ChatArea } from './components/ChatArea';
import { AgentModal, GroupModal, RemoteDirModal, SettingsModal } from './components/Modals';
import { MAX_PANEL_WIDTH, MIN_PANEL_WIDTH, panelWidthLimit } from './rightPanelLayout';
import { RightPanel, type RightPanelTab } from './components/RightPanel';
import { resolveSearchTarget, type RoomSearchTarget } from './components/RoomSearch';
import { Sidebar } from './components/Sidebar';
import { SshModal } from './components/SshModal';
import { desktop, passwordDenied, sshWindow, storagePrefix, type SshConnection } from './ssh';
import { WorkspaceRail } from './components/WorkspaceRail';
import { ErrorDialog, ErrorToast } from './components/ErrorNotifications';
import { emptyErrorHistory, errorHistory } from './errorHistory';
import { UsageDialog } from './components/UsageDialog';
import {
  clampNumber,
  loadStoredBool,
  loadStoredNumber,
  saveStoredValue,
  startPointerResize,
} from './layoutDrag';
import {
  type ChatLayoutNode,
  type SplitDirection,
  closePaneNode,
  collectLeaves,
  findLeaf,
  loadWorkspaceLayout,
  makeLeaf,
  sanitizeLayout,
  saveWorkspaceLayout,
  splitPaneNode,
  updateLeafRoom,
  updateSplitRatio,
} from './chatLayout';
import type {
  Agent,
  AgentGroup,
  ApprovalRequest,
  BmadUpdate,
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
  TerminalStatus,
  UpsertAgentInput,
  WorkspaceInfo,
  WorkspaceSnapshot,
} from './types';

const LAST_ROOM_STORAGE_KEY = storagePrefix + 'airoom_last_room_by_ws';
const LAST_WORKSPACE_STORAGE_KEY = storagePrefix + 'airoom_last_workspace_id';

function resolveInitialWorkspaceId(
  wsList: WorkspaceInfo[],
  startupWsId: string | null,
): string | null {
  if (!isTauriEnv() && !getDemoScene()) {
    try {
      const saved = window.localStorage.getItem(LAST_WORKSPACE_STORAGE_KEY);
      if (saved && wsList.some((w) => w.id === saved)) {
        return saved;
      }
    } catch {
      // Ignore storage read errors
    }
  }
  return startupWsId ?? wsList[0]?.id ?? null;
}

function loadSavedRoomMap(): Record<string, string> {
  if (getDemoScene()) return {};
  try {
    const raw = window.localStorage.getItem(LAST_ROOM_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object') {
      const out: Record<string, string> = {};
      for (const [k, v] of Object.entries(parsed)) {
        if (typeof v === 'string' && v.length > 0) {
          out[k] = v;
        }
      }
      return out;
    }
  } catch {
    // Ignore storage read errors
  }
  return {};
}

interface SplitContainerProps {
  direction: SplitDirection;
  ratio: number;
  resizeTitle: string;
  onResizeRatio: (nextRatio: number) => void;
  first: React.ReactNode;
  second: React.ReactNode;
}

const SplitContainer: React.FC<SplitContainerProps> = ({
  direction,
  ratio,
  resizeTitle,
  onResizeRatio,
  first,
  second,
}) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const isHorizontal = direction === 'horizontal';
  const pct = (ratio * 100).toFixed(4);

  return (
    <div
      ref={containerRef}
      className={`flex-1 min-w-0 min-h-0 flex ${isHorizontal ? 'flex-row' : 'flex-col'} overflow-hidden`}
    >
      <div
        className="min-w-0 min-h-0 flex flex-col overflow-hidden"
        style={
          isHorizontal
            ? { width: `calc(${pct}% - 3px)` }
            : { height: `calc(${pct}% - 3px)` }
        }
      >
        {first}
      </div>
      <div
        role="separator"
        aria-orientation={isHorizontal ? 'vertical' : 'horizontal'}
        title={resizeTitle}
        onPointerDown={(e) => {
          const rect = containerRef.current?.getBoundingClientRect();
          const extent = isHorizontal ? (rect?.width ?? 1) : (rect?.height ?? 1);
          const safeExtent = Math.max(extent, 1);
          const startRatio = ratio;
          startPointerResize(
            e,
            isHorizontal ? 'x' : 'y',
            (delta) => {
              const nextRatio = Math.min(0.8, Math.max(0.2, startRatio + delta / safeExtent));
              onResizeRatio(nextRatio);
              return nextRatio;
            },
          );
        }}
        className={
          isHorizontal
            ? 'w-1.5 shrink-0 z-10 cursor-col-resize bg-slate-900 hover:bg-blue-500/60 active:bg-blue-500 transition-colors border-x border-slate-800/80'
            : 'h-1.5 shrink-0 z-10 cursor-row-resize bg-slate-900 hover:bg-blue-500/60 active:bg-blue-500 transition-colors border-y border-slate-800/80'
        }
      />
      <div className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden">{second}</div>
    </div>
  );
};

export const App: React.FC = () => {
  const [workspaces, setWorkspaces] = useState<WorkspaceInfo[]>([]);
  const [activeWorkspaceId, setActiveWorkspaceId] = useState<string | null>(null);
  const [snapshot, setSnapshot] = useState<WorkspaceSnapshot | null>(null);
  const [initialPane] = useState(() => makeLeaf(null));
  const [chatLayout, setChatLayout] = useState<ChatLayoutNode>(initialPane);
  const [focusedPaneId, setFocusedPaneId] = useState<string>(initialPane.paneId);
  const [messagesByRoom, setMessagesByRoom] = useState<Record<string, Message[]>>({});
  const [draftsByPaneRoom, setDraftsByPaneRoom] = useState<Record<string, string>>({});
  const [globalConfig, setGlobalConfig] = useState<GlobalConfig | null>(null);
  const [monitorSupported, setMonitorSupported] = useState<boolean | null>(null);
  const [portsFailed, setPortsFailed] = useState(false);
  const [serialSyncFailed, setSerialSyncFailed] = useState(false);
  const [scanning, setScanning] = useState(false);
  const scanSeq = useRef(0);
  const [serialSync] = useState(() => new SerialSync());
  const [serialPorts, setSerialPorts] = useState<SerialPortInfo[]>([]);
  const [serialStatus, setSerialStatus] = useState<SerialSessionStatus | null>(null);
  const [terminalStatusByWs, setTerminalStatusByWs] = useState<
    Record<string, TerminalStatus>
  >({});
  const [terminalOutputByWs, setTerminalOutputByWs] = useState<Record<string, string>>({});

  const [schedules, updateSchedule] = useReducer(officeSchedules, new Map());
  const [activitySync] = useState(() => new ActivitySync());
  const [unreadByWsAndRoom, setUnreadByWsAndRoom] = useState<UnreadRooms>({});
  const [workSync] = useState(() => new WorkSync());
  const [work, setWork] = useState<ActiveWork>({});
  const knownRooms = useRef(new Map<string, Map<string, Room['kind']>>());
  const snapshotWs = snapshot?.workspace.id;
  const rooms = snapshot?.rooms;
  useEffect(() => {
    if (snapshotWs && rooms) knownRooms.current.set(snapshotWs, new Map(rooms.map(r => [r.id, r.kind])));
  }, [snapshotWs, rooms]);
  const approvals = snapshot?.pending_approvals;
  const turns = snapshot?.agent_activity;
  const agents = snapshot?.agents;
  React.useLayoutEffect(() => {
    if (snapshot) updateSchedule(snapshot);
  }, [snapshotWs, rooms, agents, turns, approvals]);
  useEffect(() => {
    if (!snapshotWs || !approvals) return;
    setWork(workSync.seed(snapshotWs, { agent_activity: turns, pending_approvals: approvals }));
  }, [snapshotWs, turns, approvals, workSync]);
  const [errors, dispatchError] = useReducer(errorHistory, emptyErrorHistory);
  const reportError = useCallback((message: string, source?: string) => {
    dispatchError({ type: 'add', notice: { message, source, time: Date.now() } });
  }, []);
  const openErrors = () => dispatchError({ type: 'open' });
  const [sidebarWidth, setSidebarWidth] = useState(() =>
    loadStoredNumber('airoom_sidebar_width', 256, 200, 480),
  );
  const [windowWidth, setWindowWidth] = useState(() => window.innerWidth);
  useEffect(() => {
    const resize = () => setWindowWidth(window.innerWidth);
    window.addEventListener('resize', resize);
    return () => window.removeEventListener('resize', resize);
  }, []);
  const [preferredPanelWidth, setRightPanelWidth] = useState(() =>
    loadStoredNumber('airoom_right_panel_width', 320, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH),
  );
  const panelLimit = panelWidthLimit(windowWidth, sidebarWidth);
  const rightPanelWidth = Math.min(preferredPanelWidth, panelLimit);
  const [rightPanelCollapsed, setRightPanelCollapsed] = useState(
    () => !loadStoredBool('airoom_right_panel_open', false),
  );

  // Search state
  const [searchQuery, setSearchQuery] = useState('');
  const [searchAllWorkspaces, setSearchAllWorkspaces] = useState(false);
  const [searchHits, setSearchHits] = useState<SearchHit[]>([]);
  const [isSearching, setIsSearching] = useState(false);
  const [sidebarTarget, setSidebarTarget] = useState<
    (RoomSearchTarget & { workspaceId: string; roomId: string }) | null
  >(null);
  const sidebarRequest = useRef(0);
  const clearSidebarTarget = useCallback(() => {
    sidebarRequest.current++;
    setSidebarTarget(null);
  }, []);
  const [insertTextRequest, setInsertTextRequest] = useState<{
    seq: number;
    text: string;
    paneId: string | null;
    roomId: string | null;
  } | null>(null);
  const insertSeqRef = useRef(0);
  const [requestedRightTab, setRequestedRightTab] = useState<{
    seq: number;
    tab: RightPanelTab;
    target?: import('./hardware').HardwareTarget;
    roomId?: string;
    workspaceId?: string;
  } | null>(null);
  const [hardwareCompleted, setHardwareCompleted] = useState<Record<string, string>>({});
  const rightTabSeqRef = useRef(0);
  const [bmadSync] = useState(() => new BmadSync());
  const [bmadUpdates, setBmadUpdates] = useState(bmadSync.rooms);
  const [bmadNotice, setBmadNotice] = useState<BmadUpdate | null>(null);
  const [openBmad, setOpenBmad] = useState<BmadUpdate | null>(null);
  const lang = useMemo(() => normalizeLang(globalConfig?.language), [globalConfig?.language]);
  const langRef = useRef(lang);
  langRef.current = lang;
  const restoreBmad = useCallback(() => {
    void bmadSync.restore(api.activeBmadUpdates).then(rooms => {
      if (rooms) setBmadUpdates(rooms);
    }).catch(() => { /* Keep live events if the snapshot is unavailable. */ });
  }, [bmadSync]);
  useEffect(() => {
    if (!bmadNotice) return;
    const timer = window.setTimeout(() => setBmadNotice(null), 9000);
    return () => window.clearTimeout(timer);
  }, [bmadNotice]);
  const [gitRefreshSignal, setGitRefreshSignal] = useState(0);

  // Modals
  const [agentModal, setAgentModal] = useState<{ agent: Agent | null; group?: AgentGroup } | null>(null);
  const [editingGroup, setEditingGroup] = useState<Room | null | undefined>(undefined); // undefined=closed, null=new
  const [showSettings, setShowSettings] = useState(false);
  const [showUsage, setShowUsage] = useState(false);
  const [showSsh, setShowSsh] = useState(false);
  const [ssh, setSsh] = useState<SshConnection | null>(null);
  const [sshError, setSshError] = useState('');
  const [showRemoteDirModal, setShowRemoteDirModal] = useState(false);
  const [remoteAuthRequired, setRemoteAuthRequired] = useState(
    () => !desktop && !getDemoScene() && !getRemoteToken(),
  );
  const extensions = useExtensionState(!!globalConfig && !remoteAuthRequired && !getDemoScene());
  const activePlugins = useRef(extensions.loaded);
  activePlugins.current = extensions.loaded;
  const refreshWork = useCallback(() => {
    if (!activePlugins.current['desktop-pet']?.Panel) return;
    void workSync.restore(api.activeWork).then(next => {
      if (next) setWork(next);
    }).catch(() => { /* Older hosts still supply workspace snapshots and events. */ });
  }, [workSync]);
  const petLoaded = !!extensions.loaded['desktop-pet']?.Panel;
  useEffect(() => {
    if (!petLoaded || remoteAuthRequired) return;
    refreshWork();
    const timer = window.setInterval(refreshWork, 15000);
    document.addEventListener('visibilitychange', refreshWork);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', refreshWork);
    };
  }, [petLoaded, remoteAuthRequired, refreshWork]);
  const [remoteTokenInput, setRemoteTokenInput] = useState('');
  const [remoteLoginError, setRemoteLoginError] = useState<string | null>(null);
  const [remoteConnecting, setRemoteConnecting] = useState(false);
  const [inspecting, setInspecting] = useState<{
    agent: Agent;
    focusMessageId?: string | null;
  } | null>(null);

  const visibleLeaves = useMemo(() => collectLeaves(chatLayout), [chatLayout]);
  const visibleRoomIds = useMemo(
    () =>
      Array.from(
        new Set(visibleLeaves.map((l) => l.roomId).filter((id): id is string => Boolean(id))),
      ),
    [visibleLeaves],
  );
  const activeRoomId = useMemo(() => {
    const focused = findLeaf(chatLayout, focusedPaneId);
    return focused?.roomId ?? visibleLeaves[0]?.roomId ?? null;
  }, [chatLayout, focusedPaneId, visibleLeaves]);

  const activeWsRef = useRef(activeWorkspaceId);
  const activeRoomRef = useRef(activeRoomId);
  const visibleRoomIdsRef = useRef<Set<string>>(new Set());
  const workspacesRef = useRef(workspaces);
  const snapshotRef = useRef(snapshot);
  const windowFocusedRef = useRef(
    typeof document !== 'undefined' ? document.hasFocus() : true,
  );
  const lastRoomByWsRef = useRef<Record<string, string>>(loadSavedRoomMap());
  const loadSeqRef = useRef(0);
  activeWsRef.current = activeWorkspaceId;
  activeRoomRef.current = activeRoomId;
  visibleRoomIdsRef.current = new Set(visibleRoomIds);
  workspacesRef.current = workspaces;
  snapshotRef.current = snapshot;

  const rememberWorkspaceRoom = useCallback((wsId: string, roomId: string | null) => {
    if (roomId) {
      lastRoomByWsRef.current[wsId] = roomId;
    } else {
      delete lastRoomByWsRef.current[wsId];
    }
    if (!getDemoScene()) {
      try {
        window.localStorage.setItem(
          LAST_ROOM_STORAGE_KEY,
          JSON.stringify(lastRoomByWsRef.current),
        );
      } catch {
        // Ignore storage write errors
      }
    }
  }, []);

  const clearRoomUnread = useCallback((wsId: string, roomId: string) => {
    setUnreadByWsAndRoom((prev) => {
      const wsMap = prev[wsId];
      if (!wsMap || !wsMap[roomId]) return prev;
      const nextWs = { ...wsMap };
      delete nextWs[roomId];
      return { ...prev, [wsId]: nextWs };
    });
  }, []);

  const bumpRoomUnread = useCallback((wsId: string, roomId: string, approval = false) => {
    const snap = snapshotRef.current;
    const kind = snap?.workspace.id === wsId
      ? snap.rooms.find(r => r.id === roomId)?.kind
      : knownRooms.current.get(wsId)?.get(roomId);
    setUnreadByWsAndRoom(prev => addUnread(prev, wsId, roomId, approval ? 'approval' : kind));
  }, []);

  const refreshPorts = useCallback(async () => {
    if (!activePlugins.current.serial) return;
    const seq = ++scanSeq.current;
    setScanning(true);
    const [ports, supported] = await Promise.allSettled([
      api.listSerialPorts(),
      api.serialMonitorSupported(),
    ]);
    if (scanSeq.current !== seq) return;
    setPortsFailed(ports.status === 'rejected');
    setSerialPorts(ports.status === 'fulfilled' ? ports.value : []);
    setMonitorSupported(supported.status === 'fulfilled' ? supported.value : null);
    setScanning(false);
  }, []);

  useEffect(() => {
    if (extensions.loaded.serial) void refreshPorts();
    else {
      scanSeq.current++;
      setScanning(false);
      setSerialPorts([]);
      setSerialStatus(null);
    }
  }, [extensions.loaded.serial, refreshPorts]);
  useEffect(() => {
    if (!extensions.loaded.terminal) {
      setTerminalStatusByWs({});
      setTerminalOutputByWs({});
    }
  }, [extensions.loaded.terminal]);

  const refreshSerial = useCallback(async (wsId: string, request = api.getWorkspaceSnapshot(wsId)) => {
    const read = serialSync.begin(wsId);
    try {
      const snap = await request;
      if (snap.workspace.id !== wsId) {
        serialSync.cancel(read);
        return;
      }
      const status = serialSync.finish(read, activeWsRef.current, snap.serial_status);
      if (status === undefined) return;
      setSerialStatus(status);
      setSerialSyncFailed(false);
    } catch {
      if (serialSync.cancel(read) && activeWsRef.current === wsId) setSerialSyncFailed(true);
    }
  }, [serialSync]);

  const refreshAgentActivity = useCallback(async (reconnected = false) => {
    const wsId = activeWsRef.current;
    if (!wsId || getDemoScene()) return;
    try {
      if (reconnected) {
        const request = api.getWorkspaceSnapshot(wsId);
        void refreshSerial(wsId, request);
        void refreshPorts();
        if (activitySync.isReading(wsId)) return;
        const snap = await activitySync.read(wsId, () => request);
        if (snap) setSnapshot((prev) => prev?.workspace.id === wsId ? snap : prev);
      } else {
        if (activitySync.isReading(wsId)) return;
        const activity = await activitySync.read(wsId, api.getWorkspaceActivity);
        if (activity) {
          setSnapshot((prev) => {
            if (prev?.workspace.id !== wsId) return prev;
            if (
              !prev.agent_activity?.length && !activity.agent_activity?.length &&
              !prev.pending_approvals.length && !activity.pending_approvals.length
            ) return prev;
            return { ...prev, ...activity };
          });
        }
      }
    } catch {
      // Keep the last known state until the next refresh.
    }
  }, [activitySync, refreshPorts, refreshSerial]);

  useEffect(() => {
    if (!activeWorkspaceId || remoteAuthRequired || getDemoScene()) return;
    const refresh = () => {
      if (!document.hidden) void refreshAgentActivity();
    };
    const timer = window.setInterval(refresh, 15000);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', refresh);
    };
  }, [activeWorkspaceId, remoteAuthRequired, refreshAgentActivity]);

  useEffect(() => {
    if (!activeWorkspaceId || getDemoScene()) return;
    saveWorkspaceLayout(activeWorkspaceId, chatLayout, focusedPaneId);
  }, [activeWorkspaceId, chatLayout, focusedPaneId]);

  const loadWorkspace = useCallback(async (wsId: string, preferredRoomId?: string) => {
    const seq = ++loadSeqRef.current;
    clearSidebarTarget();
    const searchSeq = sidebarRequest.current;
    setInsertTextRequest(null);
    const switching = wsId !== activeWsRef.current;
    const read = switching ? serialSync.begin(wsId) : null;
    let snap: WorkspaceSnapshot | undefined;
    try {
      const request = api.getWorkspaceSnapshot(wsId);
      if (!switching) void refreshSerial(wsId, request);
      snap = await activitySync.read(wsId, () => request);
      if (!snap || snap.workspace.id !== wsId || seq !== loadSeqRef.current) return;
      if (preferredRoomId && searchSeq !== sidebarRequest.current) return;

      if (read) {
        void refreshPorts();
        const status = serialSync.finish(read, wsId, snap.serial_status);
        serialSync.invalidate(activeWsRef.current);
        activeWsRef.current = wsId;
        setSerialStatus(status ?? null);
        setSerialSyncFailed(status === undefined);
      }
    } finally {
      if (read) serialSync.cancel(read);
    }
    setSnapshot(snap);
    setActiveWorkspaceId(wsId);
    saveStoredValue(LAST_WORKSPACE_STORAGE_KEY, wsId);

    const savedRoomId = lastRoomByWsRef.current[wsId];
    const candidateRoomId =
      preferredRoomId && snap.rooms.some((r) => r.id === preferredRoomId)
        ? preferredRoomId
        : savedRoomId && snap.rooms.some((r) => r.id === savedRoomId)
          ? savedRoomId
          : null;

    const fallbackRoomId =
      candidateRoomId ??
      snap.rooms.find((r) => r.kind === 'group')?.id ??
      snap.rooms[0]?.id ??
      null;

    const validRoomIds = new Set(snap.rooms.map((r) => r.id));
    const savedLayout = loadWorkspaceLayout(wsId);
    let nextTree: ChatLayoutNode;
    let nextFocusedPaneId: string;
    if (savedLayout) {
      nextTree = sanitizeLayout(savedLayout.tree, validRoomIds, fallbackRoomId);
      nextFocusedPaneId = savedLayout.focusedPaneId;
      if (preferredRoomId && validRoomIds.has(preferredRoomId)) {
        nextTree = updateLeafRoom(nextTree, nextFocusedPaneId, preferredRoomId);
      }
    } else {
      const leaf = makeLeaf(fallbackRoomId);
      nextTree = leaf;
      nextFocusedPaneId = leaf.paneId;
    }

    const leaves = collectLeaves(nextTree);
    const focusedRoomId =
      findLeaf(nextTree, nextFocusedPaneId)?.roomId ?? leaves[0]?.roomId ?? fallbackRoomId;
    setChatLayout(nextTree);
    setFocusedPaneId(nextFocusedPaneId);
    rememberWorkspaceRoom(wsId, focusedRoomId);

    const uniqueRoomIds = Array.from(
      new Set(leaves.map((l) => l.roomId).filter((id): id is string => Boolean(id))),
    );
    if (uniqueRoomIds.length > 0) {
      for (const rid of uniqueRoomIds) {
        clearRoomUnread(wsId, rid);
      }
      const loadedPairs = await Promise.all(
        uniqueRoomIds.map(async (rid) => [rid, await api.listMessages(wsId, rid, ROOM_MESSAGE_LIMIT)] as const),
      );
      if (seq !== loadSeqRef.current) return;
      const nextMap: Record<string, Message[]> = {};
      for (const [rid, list] of loadedPairs) {
        nextMap[rid] = list;
      }
      setMessagesByRoom(nextMap);
      if (preferredRoomId) return nextMap[preferredRoomId];
    } else {
      setMessagesByRoom({});
    }
  }, [clearRoomUnread, rememberWorkspaceRoom, activitySync, clearSidebarTarget, refreshPorts, refreshSerial, serialSync]);

  useEffect(() => {
    const onFocus = () => {
      windowFocusedRef.current = true;
      if (activeWsRef.current) {
        for (const rid of visibleRoomIdsRef.current) {
          clearRoomUnread(activeWsRef.current, rid);
        }
      }
    };
    const onBlur = () => {
      windowFocusedRef.current = false;
    };
    const onVisibility = () => {
      if (!document.hidden && document.hasFocus()) {
        onFocus();
      } else if (document.hidden) {
        windowFocusedRef.current = false;
      }
    };
    window.addEventListener('focus', onFocus);
    window.addEventListener('blur', onBlur);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('blur', onBlur);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [clearRoomUnread]);

  useEffect(() => {
    const demoScene = !desktop ? getDemoScene() : null;
    if (demoScene) {
      setGlobalConfig(DEMO_GLOBAL_CONFIG);
      setWorkspaces(DEMO_WORKSPACES);
      setSnapshot(DEMO_SNAPSHOT);
      setActiveWorkspaceId(DEMO_WORKSPACES[0].id);
      setSerialPorts(DEMO_SERIAL_PORTS);
      setMonitorSupported(false);
      setSerialStatus(DEMO_SERIAL_STATUS);
      const group = (total: number) => ({ total, chats: total, kind: 'group' as const });
      setUnreadByWsAndRoom({
        'ws-esp32': demoScene === 'dm' ? { 'rm-group-all': group(3), 'rm-group-uart': group(1) } : { 'rm-group-uart': group(2) },
        'ws-motor': { 'rm-motor-1': group(4) },
      });

      if (demoScene === 'dm') {
        const leaf = makeLeaf('rm-dm-bob');
        setChatLayout(leaf);
        setFocusedPaneId(leaf.paneId);
        setMessagesByRoom({ 'rm-dm-bob': DEMO_DM_MESSAGES });
      } else {
        const leaf = makeLeaf('rm-group-all');
        setChatLayout(leaf);
        setFocusedPaneId(leaf.paneId);
        setMessagesByRoom({ 'rm-group-all': DEMO_GROUP_MESSAGES });
      }

      if (demoScene === 'agent-modal') {
        setAgentModal({ agent: null });
      } else if (demoScene === 'search') {
        setSearchQuery('CRC');
        setSearchAllWorkspaces(true);
        setSearchHits(DEMO_SEARCH_HITS);
      }
      return;
    }

    const unsubAuth = onRemoteAuthRequired(() => {
      if (!desktop && !getDemoScene()) {
        setRemoteAuthRequired(true);
      }
    });

    if (!desktop && !getRemoteToken()) {
      return () => {
        unsubAuth();
      };
    }

    let disposed = false;
    const init = async () => {
      try {
        const [cfg, wsList, startupWsId] = await Promise.all([
          api.getGlobalConfig(),
          api.getInitialWorkspaces(),
          api.getStartupWorkspaceId(),
        ]);
        if (disposed) return;
        setRemoteAuthRequired(false);
        setGlobalConfig(cfg);
        setWorkspaces(wsList);
        const targetId = resolveInitialWorkspaceId(wsList, startupWsId);
        if (sshWindow && !targetId) setShowRemoteDirModal(true);
        if (targetId) {
          await loadWorkspace(targetId);
        } else {
          void refreshPorts();
        }
      } catch (err) {
        if (!desktop && String(err).includes('Unauthorized')) {
          setRemoteAuthRequired(true);
        } else {
          reportError(String(err));
        }
      }
    };
    if (!sshWindow) void init();

    let logFrame: number | undefined;
    let pendingLogs: SerialEvent[] = [];
    let unlistenEvents: (() => void) | undefined;
    let unlistenSwitch: (() => void) | undefined;

    const notifyBmad = async (update: BmadUpdate) => {
      const { workspace_id: ws, room_id: room, status } = update;
      const known = workspacesRef.current.find(w => w.id === ws);
      const current = snapshotRef.current;
      const channel = current?.workspace.id === ws ? current.rooms.find(r => r.id === room) : undefined;
      const [project, group] = await Promise.all([
        known ?? api.getInitialWorkspaces().then(list => list.find(w => w.id === ws)).catch(() => undefined),
        channel ?? api.listRooms(ws).then(list => list.find(r => r.id === room)).catch(() => undefined),
      ]);
      const latest = bmadSync.rooms[ws]?.[room];
      if (disposed || latest?.task_id !== update.task_id || latest.status !== status) return;
      const title = ['BMAD', project?.name, group?.name].filter(Boolean).join(' · ');
      await api.sendDesktopNotification(title, bmadStatuses(langRef.current)[status]).catch(() => {});
    };

    void api
      .listenEvents((ev: RuntimeEvent) => {
        if (disposed) return;
        if (ev.type === 'workspace_opened') {
          restoreBmad();
          setWorkspaces((prev) => {
            const exists = prev.some((w) => w.id === ev.workspace.id);
            return exists
              ? prev.map((w) => (w.id === ev.workspace.id ? ev.workspace : w))
              : [ev.workspace, ...prev];
          });
          return;
        }

        if (ev.type === 'error') {
          const project = workspacesRef.current.find(w => w.id === ev.workspace_id)?.name;
          const current = snapshotRef.current;
          const room = current && current.workspace.id === ev.workspace_id
            ? current.rooms.find(r => r.id === ev.room_id)?.name : undefined;
          reportError(ev.message, [project, room].filter(Boolean).join(' · '));
          return;
        }

        if ((ev.type === 'serial_status_changed' || ev.type === 'serial_log') && !activePlugins.current.serial) return;
        if ((ev.type === 'terminal_status_changed' || ev.type === 'terminal_output') && !activePlugins.current.terminal) return;
        if (ev.type === 'serial_status_changed') {
          void refreshPorts();
          if (serialSync.statusChanged(ev.status, activeWsRef.current)) {
            setSerialSyncFailed(false);
            setSerialStatus((prev) => {
              if (!ev.status.connected && prev && prev.session_id !== ev.status.session_id) return prev;
              return ev.status;
            });
          }
          return;
        }

        if (ev.type === 'terminal_status_changed') {
          const st = ev.status;
          setTerminalStatusByWs((prev) => ({ ...prev, [st.workspace_id]: st }));
          return;
        }

        if (ev.type === 'terminal_output') {
          setTerminalOutputByWs((prev) => {
            const combined = (prev[ev.workspace_id] ?? '') + ev.data;
            return {
              ...prev,
              [ev.workspace_id]:
                combined.length > 65536 ? combined.slice(-65536) : combined,
            };
          });
          return;
        }

        if (ev.type === 'serial_log') {
          serialSync.record(ev);
          if (ev.workspace_id === activeWsRef.current) {
            pendingLogs.push(ev);
            if (pendingLogs.length > 300) pendingLogs.shift();
            if (logFrame === undefined) {
              logFrame = window.requestAnimationFrame(() => {
                const batch = pendingLogs;
                pendingLogs = [];
                logFrame = undefined;
                setSerialStatus((prev) => appendSerialLogs(prev, batch));
              });
            }
          }
          return;
        }

        const isViewingRoom = (wsId: string, roomId: string) =>
          !document.hidden &&
          windowFocusedRef.current &&
          wsId === activeWsRef.current &&
          visibleRoomIdsRef.current.has(roomId);

        const notifyIncoming = (wsId: string, roomId: string, sender: string, body: string) => {
          const wsName = workspacesRef.current.find((w) => w.id === wsId)?.name;
          const roomName =
            wsId === activeWsRef.current
              ? snapshotRef.current?.rooms.find((r) => r.id === roomId)?.name
              : undefined;
          const title = [
            sender,
            roomName,
            wsId !== activeWsRef.current ? wsName : undefined,
          ]
            .filter(Boolean)
            .join(' · ');
          void api.sendDesktopNotification(title || 'airoom', body);
        };

        const formatMessagePreview = (msg: Message) => {
          const attCount = msg.attachments?.length ?? 0;
          return (
            msg.content.trim() ||
            (attCount > 0
              ? `[Image x${attCount}]`
              : `[Tool calls x${msg.tool_calls.length}]`)
          );
        };

        if (
          ev.type === 'agent_status_changed' ||
          ev.type === 'approval_requested' ||
          ev.type === 'approval_resolved'
        ) {
          const wsId = activitySync.record(ev);
          updateSchedule(ev);
          setWork(workSync.record({ id: wsId, event: ev }));
          if (ev.type === 'approval_resolved') refreshWork();
          setSnapshot((prev) =>
            prev?.workspace.id === wsId ? applyActivityEvent(prev, ev) : prev,
          );
          if (ev.type === 'approval_requested' && !isViewingRoom(wsId, ev.approval.room_id)) {
            bumpRoomUnread(wsId, ev.approval.room_id, true);
            notifyIncoming(
              wsId,
              ev.approval.room_id,
              `${ev.approval.agent_name} · ${ev.approval.tool_name}`,
              ev.approval.description,
            );
          }
          return;
        }

        if (ev.type === 'bmad_changed') {
          const notify = bmadSync.record(ev);
          setBmadUpdates(bmadSync.rooms);
          if (notify) {
            setBmadNotice(ev);
            if (!isViewingRoom(ev.workspace_id, ev.room_id)) {
              void notifyBmad(ev);
            }
          }
          return;
        }

        if ('workspace_id' in ev && ev.workspace_id !== activeWsRef.current) {
          if (ev.type === 'message_completed' && !ev.bmad && ev.message.sender_kind !== 'user') {
            bumpRoomUnread(ev.workspace_id, ev.message.room_id);
            notifyIncoming(
              ev.workspace_id,
              ev.message.room_id,
              ev.message.sender_name,
              formatMessagePreview(ev.message),
            );
          }
          return;
        }

        switch (ev.type) {
          case 'message_created': {
            const rid = ev.message.room_id;
            setMessagesByRoom((prev) => {
              const cur = prev[rid];
              if (!cur && !visibleRoomIdsRef.current.has(rid)) return prev;
              const list = cur ?? [];
              if (list.some((m) => m.id === ev.message.id)) return prev;
              return { ...prev, [rid]: [...list, ev.message] };
            });
            break;
          }
          case 'message_delta': {
            const rid = ev.room_id;
            setMessagesByRoom((prev) => {
              const cur = prev[rid];
              if (!cur) return prev;
              return {
                ...prev,
                [rid]: cur.map((m) =>
                  m.id === ev.message_id ? { ...m, content: m.content + ev.delta } : m,
                ),
              };
            });
            break;
          }
          case 'message_updated': {
            const rid = ev.message.room_id;
            setMessagesByRoom((prev) => {
              const cur = prev[rid];
              if (!cur) return prev;
              return {
                ...prev,
                [rid]: cur.map((m) => (m.id === ev.message.id ? ev.message : m)),
              };
            });
            break;
          }
          case 'message_completed': {
            if (activePlugins.current.hardware && ev.message.sender_kind === 'agent') {
              setHardwareCompleted(prev => ({ ...prev, [ev.message.room_id]: ev.message.id }));
            }
            setGitRefreshSignal((n) => n + 1);
            const rid = ev.message.room_id;
            setMessagesByRoom((prev) => {
              const cur = prev[rid];
              if (!cur && !visibleRoomIdsRef.current.has(rid)) return prev;
              const list = cur ?? [];
              const nextList = list.some((m) => m.id === ev.message.id)
                ? list.map((m) => (m.id === ev.message.id ? ev.message : m))
                : [...list, ev.message];
              return { ...prev, [rid]: nextList };
            });
            if (
              !ev.bmad && ev.message.sender_kind !== 'user' &&
              !isViewingRoom(ev.workspace_id, ev.message.room_id)
            ) {
              bumpRoomUnread(ev.workspace_id, ev.message.room_id);
              notifyIncoming(
                ev.workspace_id,
                ev.message.room_id,
                ev.message.sender_name,
                formatMessagePreview(ev.message),
              );
            }
            break;
          }
          case 'room_updated': {
            if (ev.room.kind === 'group' && ev.room.member_ids.some(id => !snapshotRef.current?.agents.some(a => a.id === id))) {
              void api.getWorkspaceSnapshot(ev.workspace_id).then(snap => {
                setSnapshot(prev => prev?.workspace.id === ev.workspace_id
                  ? { ...prev, agents: snap.agents, rooms: snap.rooms } : prev);
              }).catch(() => {});
            }
            setGitRefreshSignal((n) => n + 1);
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
      }, (connection) => {
        if (disposed) return;
        restoreBmad();
        refreshWork();
        if (connection) {
          setSsh(connection);
          setSshError('');
          void init();
        } else if (!isTauriEnv()) void refreshAgentActivity(true);
      }, (reason) => {
        if (!disposed) setSshError(reason);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlistenEvents = fn;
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
        if (disposed) fn();
        else unlistenSwitch = fn;
      });

    return () => {
      disposed = true;
      unsubAuth();
      if (logFrame !== undefined) window.cancelAnimationFrame(logFrame);
      unlistenEvents?.();
      unlistenSwitch?.();
    };
  }, [loadWorkspace, refreshPorts, bumpRoomUnread, activitySync, refreshAgentActivity, workSync, refreshWork, remoteAuthRequired, serialSync, bmadSync, restoreBmad, reportError]);

  const t = getT(lang);
  const searchWorkspaceId = searchAllWorkspaces ? null : activeWorkspaceId;
  const showHistoryError = useCallback(() => {
    reportError(t.historyLoadFailed);
  }, [reportError, t]);
  useEffect(() => {
    if (getDemoScene()) return;
    const q = searchQuery.trim();
    setSearchHits([]);
    setIsSearching(Boolean(q));
    if (!q) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      void api
        .searchMessages(searchWorkspaceId, q, 40)
        .then((hits) => { if (!cancelled) setSearchHits(hits); })
        .catch(() => { if (!cancelled) showHistoryError(); })
        .finally(() => { if (!cancelled) setIsSearching(false); });
    }, 200);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [searchQuery, searchWorkspaceId, showHistoryError]);

  const activeRoom: Room | null = useMemo(() => {
    if (!snapshot || !activeRoomId) return null;
    return snapshot.rooms.find((r) => r.id === activeRoomId) ?? null;
  }, [snapshot, activeRoomId]);

  const handleSelectRoom = async (roomId: string, targetPaneId?: string) => {
    if (!activeWorkspaceId) return;
    const wsId = activeWorkspaceId;
    const paneId = targetPaneId ?? focusedPaneId;
    clearSidebarTarget();
    setFocusedPaneId(paneId);
    setChatLayout((prev) => updateLeafRoom(prev, paneId, roomId));
    rememberWorkspaceRoom(wsId, roomId);
    clearRoomUnread(wsId, roomId);
    const msgs = await api.listMessages(wsId, roomId, ROOM_MESSAGE_LIMIT);
    if (activeWsRef.current !== wsId) return;
    setMessagesByRoom((prev) => ({ ...prev, [roomId]: msgs }));
    return msgs;
  };

  const handleSplitPane = async (paneId: string, direction: SplitDirection) => {
    const rooms = snapshot?.rooms ?? [];
    const curRoomId = findLeaf(chatLayout, paneId)?.roomId ?? activeRoomId;
    const otherHidden = rooms.find((r) => r.id !== curRoomId && !visibleRoomIds.includes(r.id));
    const otherAny = rooms.find((r) => r.id !== curRoomId);
    const nextRoomId = otherHidden?.id ?? otherAny?.id ?? curRoomId;

    clearSidebarTarget();
    const { tree, newPaneId } = splitPaneNode(chatLayout, paneId, direction, nextRoomId);
    setChatLayout(tree);
    setFocusedPaneId(newPaneId);
    if (activeWorkspaceId && nextRoomId) {
      clearRoomUnread(activeWorkspaceId, nextRoomId);
      if (!messagesByRoom[nextRoomId]) {
        const wsId = activeWorkspaceId;
        const msgs = await api.listMessages(wsId, nextRoomId, ROOM_MESSAGE_LIMIT);
        if (activeWsRef.current === wsId) {
          setMessagesByRoom((prev) => ({ ...prev, [nextRoomId]: msgs }));
        }
      }
    }
  };

  const handleClosePane = (paneId: string) => {
    if (focusedPaneId === paneId) clearSidebarTarget();
    setChatLayout((prev) => {
      const next = closePaneNode(prev, paneId);
      const remaining = collectLeaves(next);
      if (focusedPaneId === paneId && remaining[0]) {
        setFocusedPaneId(remaining[0].paneId);
      }
      return next;
    });
  };

  const openRemoteOrLocalDir = async (dir: string) => {
    const snap = await api.openWorkspace(dir);
    const wsList = await api.getInitialWorkspaces();
    setWorkspaces(wsList);
    await loadWorkspace(snap.workspace.id);
  };

  const handleAddWorkspace = async () => {
    if (!isTauriEnv()) {
      setShowRemoteDirModal(true);
      return;
    }
    const dir = await api.pickDirectory(t.addWorkspace);
    if (!dir) return;
    await openRemoteOrLocalDir(dir);
  };

  const handleRemoveWorkspace = async (wsId: string) => {
    await api.removeWorkspace(wsId);
    knownRooms.current.delete(wsId);
    setUnreadByWsAndRoom(({ [wsId]: _, ...rest }) => rest);
    setWork(workSync.record({ id: wsId, snapshot: null }));
    restoreBmad();
    rememberWorkspaceRoom(wsId, null);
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
    if (!getDemoScene()) {
      try {
        const persisted = await api.reorderWorkspaces(orderedIds);
        setWorkspaces(persisted);
      } catch (err) {
        reportError(String(err));
      }
    }
  };

  const handleSelectSearchHit = async (hit: SearchHit) => {
    clearSidebarTarget();
    const roomMessages = hit.workspace_id !== activeWorkspaceId
      ? loadWorkspace(hit.workspace_id, hit.room_id)
      : hit.room_id !== activeRoomId
        ? handleSelectRoom(hit.room_id)
        : messagesByRoom[hit.room_id];
    const seq = sidebarRequest.current;
    try {
      const latest = await roomMessages;
      if (seq !== sidebarRequest.current) return;
      const target = await resolveSearchTarget(hit, searchQuery.trim(), latest ?? []);
      if (seq === sidebarRequest.current) {
        setSidebarTarget({ ...target, workspaceId: hit.workspace_id, roomId: hit.room_id });
      }
    } catch {
      if (seq === sidebarRequest.current) showHistoryError();
    }
  };

  const handleSendMessage = async (
    roomId: string,
    content: string,
    images: SendImageInput[] = [],
  ) => {
    if (!activeWorkspaceId || !roomId) return;
    api.requestNotificationPermission();
    clearSidebarTarget();
    await api.sendMessage(activeWorkspaceId, roomId, content, null, images);
  };

  const handleTogglePause = async (roomId: string, paused: boolean) => {
    if (!activeWorkspaceId || !roomId) return;
    const updated = await api.setRoomPaused(activeWorkspaceId, roomId, paused);
    setSnapshot((prev) =>
      prev
        ? { ...prev, rooms: prev.rooms.map((r) => (r.id === updated.id ? updated : r)) }
        : prev,
    );
  };

  const handleStopExecution = async (roomId: string) => {
    if (!activeWorkspaceId || !roomId) return;
    await api.cancelRoom(activeWorkspaceId, roomId);
    if (activeWsRef.current === activeWorkspaceId) void refreshAgentActivity();
  };

  const handleChangeRoutingMode = async (
    room: Room,
    mode: RoutingMode,
    maxAutoTurns?: number,
  ) => {
    if (!activeWorkspaceId) return;
    const updated = await api.updateRoom(activeWorkspaceId, {
      ...room,
      routing_mode: mode,
      max_auto_turns: maxAutoTurns ?? room.max_auto_turns,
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
    restoreBmad();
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
    const snap = await activitySync.read(activeWorkspaceId, api.getWorkspaceSnapshot);
    if (!snap || activeWsRef.current !== activeWorkspaceId) return;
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

  const handleCreateAgentGroup = async (name: string) => {
    if (!activeWorkspaceId) return;
    const group = await api.createAgentGroup(activeWorkspaceId, name);
    setSnapshot((prev) =>
      prev ? { ...prev, agent_groups: [...(prev.agent_groups ?? []), group] } : prev,
    );
  };

  const handleRenameAgentGroup = async (groupId: string, name: string) => {
    if (!activeWorkspaceId) return;
    const group = await api.renameAgentGroup(activeWorkspaceId, groupId, name);
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            agent_groups: (prev.agent_groups ?? []).map((item) =>
              item.id === groupId ? group : item,
            ),
          }
        : prev,
    );
  };

  const handleDeleteAgentGroup = async (groupId: string) => {
    if (!activeWorkspaceId) return;
    await api.deleteAgentGroup(activeWorkspaceId, groupId);
    setSnapshot((prev) =>
      prev
        ? {
            ...prev,
            agent_groups: (prev.agent_groups ?? []).filter((group) => group.id !== groupId),
            agents: prev.agents.map((agent) =>
              agent.group_id === groupId ? { ...agent, group_id: null } : agent,
            ),
          }
        : prev,
    );
  };

  const handleAssignAgentToGroup = async (
    agentId: string,
    groupId: string | null,
    beforeId: string | null,
  ) => {
    if (!activeWorkspaceId || snapshot?.workspace.id !== activeWorkspaceId) return;
    const updated = await api.assignAgentToGroup(activeWorkspaceId, agentId, groupId, beforeId);
    setSnapshot((prev) => {
      if (prev?.workspace.id !== activeWorkspaceId) return prev;
      const agents = prev.agents.filter((agent) => agent.id !== agentId);
      if (agents.length === prev.agents.length) return prev;
      const index = agents.findIndex((agent) => agent.id === beforeId);
      agents.splice(index < 0 ? agents.length : index, 0, updated);
      return { ...prev, agents };
    });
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
      const snap = await activitySync.read(activeWorkspaceId, api.getWorkspaceSnapshot);
      if (!snap || activeWsRef.current !== activeWorkspaceId) return;
      setSnapshot(snap);
      await handleSelectRoom(updated.id);
    } else {
      const room = await api.createRoom(activeWorkspaceId, input);
      const snap = await activitySync.read(activeWorkspaceId, api.getWorkspaceSnapshot);
      if (!snap || activeWsRef.current !== activeWorkspaceId) return;
      setSnapshot(snap);
      await handleSelectRoom(room.id);
    }
  };

  const handleSaveSettings = async (cfg: GlobalConfig) => {
    if (!getDemoScene()) {
      await api.saveGlobalConfig(cfg);
    }
    setGlobalConfig(cfg);
  };

  // Feishu /bind commands can change the saved settings while the app is open.
  const withCurrentConfig = async (apply: (cfg: GlobalConfig) => void | Promise<void>) => {
    if (!globalConfig) return;
    try {
      await apply(getDemoScene() ? globalConfig : await api.getGlobalConfig());
    } catch (err) {
      reportError(String(err));
    }
  };

  const handleToggleLanguage = () =>
    withCurrentConfig((cfg) => handleSaveSettings({ ...cfg, language: getNextLang(lang) }));

  const handleRemoteLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    const candidate = remoteTokenInput.trim();
    if (!candidate) return;
    setRemoteConnecting(true);
    setRemoteLoginError(null);
    try {
      const ok = await api.verifyRemoteToken(candidate);
      if (!ok) {
        setRemoteLoginError(t.remoteLoginInvalid);
        return;
      }
      setRemoteToken(candidate);
      setRemoteAuthRequired(false);
    } catch {
      setRemoteLoginError(t.remoteLoginInvalid);
    } finally {
      setRemoteConnecting(false);
    }
  };

  const { agentStatuses, runningRooms } = useMemo(() => summarizeActivity(snapshot), [snapshot]);

  const meetings = snapshotWs ? schedules.get(snapshotWs)?.meetings : undefined;
  const officeUnread = snapshotWs ? unreadByWsAndRoom[snapshotWs] : undefined;
  const office = useMemo(() => projectOffice(snapshot, agentStatuses, meetings, officeUnread),
    [snapshot, agentStatuses, meetings, officeUnread]);

  const pendingApprovalRoomIds = useMemo(() => {
    const map: Record<string, number> = {};
    for (const app of snapshot?.pending_approvals ?? []) {
      if (app.status === 'pending') {
        map[app.room_id] = (map[app.room_id] ?? 0) + 1;
      }
    }
    return map;
  }, [snapshot?.pending_approvals]);

  const badges = useMemo(() => withBmadBadges(unreadTotals(unreadByWsAndRoom), bmadUpdates), [unreadByWsAndRoom, bmadUpdates]);
  const pet = useMemo(() => petActivity(work), [work]);
  const notices = useMemo(() => {
    const tasks = Object.values(bmadUpdates).reduce((n, rooms) =>
      n + Object.values(rooms).filter(u => needsBmadAction(u.status)).length, 0);
    return petNotices(unreadByWsAndRoom, pet.waiting, tasks, errors.unread);
  }, [unreadByWsAndRoom, pet.waiting, bmadUpdates, errors.unread]);
  const bmadPending = useMemo(() => new Set(
    Object.values(bmadUpdates[activeWorkspaceId ?? ''] ?? {}).filter(u => needsBmadAction(u.status)).map(u => u.room_id),
  ), [activeWorkspaceId, bmadUpdates]);
  const unreadByWorkspace = useMemo(() => {
    const map: Record<string, number> = {};
    for (const [wsId, roomsMap] of Object.entries(badges)) {
      const sum = Object.values(roomsMap).reduce((a, b) => a + b, 0);
      if (sum > 0) map[wsId] = sum;
    }
    return map;
  }, [badges]);

  const unreadByRoom = useMemo(() => {
    if (!activeWorkspaceId) return {};
    return badges[activeWorkspaceId] ?? {};
  }, [badges, activeWorkspaceId]);

  const totalUnread = useMemo(() => {
    return Object.values(unreadByWorkspace).reduce((a, b) => a + b, 0);
  }, [unreadByWorkspace]);

  useEffect(() => {
    document.documentElement.lang = lang;
    const wsName = (ssh ? 'SSH · ' + ssh.target.host + ' · ' : '') + (snapshot?.workspace.name ?? 'airoom');
    document.title =
      totalUnread > 0 ? `(${totalUnread}) airoom - ${wsName}` : `airoom - ${wsName}`;
  }, [totalUnread, snapshot?.workspace.name, lang, ssh]);

  useEffect(() => {
    if (!getDemoScene()) {
      void api.syncUnreadBadge(totalUnread);
    }
  }, [totalUnread]);

  if (!desktop && !getDemoScene() && remoteAuthRequired) {
    return (
      <div className="h-screen w-screen flex items-center justify-center bg-slate-950 text-slate-100 p-6">
        <form
          onSubmit={(e) => void handleRemoteLogin(e)}
          className="w-full max-w-md rounded-2xl bg-slate-900 border border-slate-700 p-6 shadow-2xl space-y-4"
        >
          <div className="flex items-center gap-3">
            <div className="w-10 h-10 rounded-xl bg-gradient-to-br from-sky-400 via-blue-600 to-indigo-600 flex items-center justify-center text-white font-bold text-sm shadow-lg shadow-blue-500/20">
              AI
            </div>
            <div>
              <h1 className="text-base font-semibold text-white">{t.remoteLoginTitle}</h1>
              <p className="text-xs text-slate-400">{t.remoteLoginDesc}</p>
            </div>
          </div>

          <input
            type="password"
            value={remoteTokenInput}
            onChange={(e) => setRemoteTokenInput(e.target.value)}
            placeholder={t.remoteLoginPlaceholder}
            autoFocus
            className="w-full bg-slate-950 border border-slate-700 focus:border-blue-500 rounded-xl px-3 py-2 text-sm text-white font-mono outline-none"
          />

          {remoteLoginError && (
            <div className="text-xs text-rose-300 bg-rose-950/50 border border-rose-500/30 rounded-lg px-3 py-2">
              {remoteLoginError}
            </div>
          )}

          <button
            type="submit"
            disabled={remoteConnecting || !remoteTokenInput.trim()}
            className="w-full py-2 rounded-xl bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white text-sm font-medium cursor-pointer transition-colors"
          >
            {remoteConnecting ? t.saving : t.remoteLoginSubmit}
          </button>
        </form>
      </div>
    );
  }

  const allRooms = snapshot?.rooms ?? [];
  const paneCount = visibleLeaves.length;

  const renderChatNode = (node: ChatLayoutNode): React.ReactNode => {
    if (node.type === 'split') {
      return (
        <SplitContainer
          key={node.splitId}
          direction={node.direction}
          ratio={node.ratio}
          resizeTitle={t.resizeSplitPane}
          onResizeRatio={(nextRatio) =>
            setChatLayout((prev) => updateSplitRatio(prev, node.splitId, nextRatio))
          }
          first={renderChatNode(node.first)}
          second={renderChatNode(node.second)}
        />
      );
    }

    const paneRoom =
      (node.roomId ? allRooms.find((r) => r.id === node.roomId) : undefined) ?? null;
    const paneRoomId = paneRoom?.id ?? '';
    const paneDraftKey = activeWorkspaceId
      ? `${activeWorkspaceId}:${node.paneId}:${paneRoomId}`
      : '';
    const isFocusedPane = node.paneId === focusedPaneId || paneCount === 1;
    const paneMessages = paneRoomId ? (messagesByRoom[paneRoomId] ?? []) : [];
    const paneRunning = runningRooms.has(paneRoomId);
    const update = bmadUpdates[activeWorkspaceId ?? '']?.[paneRoomId];

    return (
      <ChatArea
        key={node.paneId}
        workspaceId={activeWorkspaceId}
        lang={lang}
        paneId={node.paneId}
        allRooms={allRooms}
        isFocused={isFocusedPane}
        paneCount={paneCount}
        room={paneRoom}
        agents={snapshot?.agents ?? []}
        providerKinds={Object.fromEntries(globalConfig?.providers.map(p => [p.id, p.kind]) ?? [])}
        serialProviders={!extensions.loaded.serial ? [] : globalConfig?.providers.filter(p => p.kind === 'open_ai_compatible' || p.kind === 'codex_cli').map(p => p.id) ?? []}
        messages={paneMessages}
        pendingApprovals={(snapshot?.pending_approvals ?? []) as ApprovalRequest[]}
        roomAgentStats={snapshot?.room_agent_stats ?? []}
        sidebarTarget={
          isFocusedPane && sidebarTarget?.workspaceId === activeWorkspaceId && sidebarTarget.roomId === paneRoomId
            ? sidebarTarget : null
        }
        draft={paneDraftKey ? (draftsByPaneRoom[paneDraftKey] ?? '') : ''}
        onHistoryError={showHistoryError}
        onDraftChange={(roomId, value) => {
          if (!activeWorkspaceId || !roomId) return;
          const key = `${activeWorkspaceId}:${node.paneId}:${roomId}`;
          setDraftsByPaneRoom((prev) => {
            if (!value) {
              if (!(key in prev)) return prev;
              const next = { ...prev };
              delete next[key];
              return next;
            }
            return { ...prev, [key]: value };
          });
        }}
        insertTextRequest={insertTextRequest}
        onInsertTextHandled={(seq) =>
          setInsertTextRequest((prev) => (prev?.seq === seq ? null : prev))
        }
        bmadUpdate={update && update.task_id + ':' + update.version}
        onOpenBmadHandled={isFocusedPane && openBmad && openBmad.workspace_id === activeWorkspaceId &&
          openBmad.room_id === paneRoomId && openBmad.task_id === update?.task_id
          ? () => setOpenBmad(null) : undefined}
        isRunning={paneRunning}
        onClearSidebarTarget={clearSidebarTarget}
        onFocusPane={() => {
          if (focusedPaneId !== node.paneId) {
            clearSidebarTarget();
            setFocusedPaneId(node.paneId);
          }
          if (activeWorkspaceId && paneRoomId) {
            rememberWorkspaceRoom(activeWorkspaceId, paneRoomId);
            clearRoomUnread(activeWorkspaceId, paneRoomId);
          }
        }}
        onSelectPaneRoom={(roomId) => void handleSelectRoom(roomId, node.paneId)}
        onSplitPane={(dir) => void handleSplitPane(node.paneId, dir)}
        onClosePane={() => handleClosePane(node.paneId)}
        onSendMessage={(content, images) => handleSendMessage(paneRoomId, content, images)}
        onStopExecution={() => void handleStopExecution(paneRoomId)}
        onTogglePause={(paused) => void handleTogglePause(paneRoomId, paused)}
        onChangeRoutingMode={(mode, turns) =>
          paneRoom && void handleChangeRoutingMode(paneRoom, mode, turns)
        }
        onCreateGroup={() => setEditingGroup(null)}
        onEditRoom={(room) => setEditingGroup(room)}
        onDeleteRoom={(id) => void handleDeleteRoom(id)}
        onResolveApproval={(id, ok, opt) => void handleResolveApproval(id, ok, opt ?? null)}
        onSelectDmAgent={(agent) => void handleSelectRoom(agent.dm_room_id, node.paneId)}
        onInspectAgent={(agent, focusMsgId) =>
          setInspecting({ agent, focusMessageId: focusMsgId ?? null })
        }
        onOpenHardware={!extensions.loaded.hardware ? undefined : target => {
          if (!activeWorkspaceId || !paneRoomId) return;
          setFocusedPaneId(node.paneId);
          setRightPanelCollapsed(false);
          saveStoredValue('airoom_right_panel_open', 'true');
          setRequestedRightTab({ seq: ++rightTabSeqRef.current, tab: 'hardware', target,
            roomId: paneRoomId, workspaceId: activeWorkspaceId });
        }}
        onOpenGitChanges={() => {
          setFocusedPaneId(node.paneId);
          setRightPanelCollapsed(false);
          saveStoredValue('airoom_right_panel_open', 'true');
          rightTabSeqRef.current += 1;
          setRequestedRightTab({ seq: rightTabSeqRef.current, tab: 'changes' });
        }}
      />
    );
  };

  return (
    <ExtensionCatalog.Provider value={extensions.items}>
    <ExtensionContext.Provider value={extensions.loaded}>
    <div className="h-screen w-screen flex flex-col bg-slate-950 text-slate-100 overflow-hidden relative">
      {sshWindow && (
        <div className={`flex items-center gap-3 px-4 py-1 text-xs shrink-0 w-full ${sshError ? 'bg-amber-950 text-amber-200' : 'bg-teal-950 text-teal-100'}`}>
          <strong>SSH</strong>
          <span className="truncate">{ssh?.target.host}{ssh?.target.port ? ` · ${ssh.target.port}` : ''}</span>
          {sshError ? (
            passwordDenied(sshError)
              ? <span>{t.sshLoginExpired}</span>
              : <span className="truncate" title={sshError}>{t.sshReconnecting} · {sshError}</span>
          ) : ssh && (
            <span className="truncate opacity-80">{ssh.info.tools.join(' · ') || t.sshNoTools}</span>
          )}
          <button type="button" disabled={!!sshError} onClick={() => setShowRemoteDirModal(true)}
            className="ml-auto cursor-pointer hover:underline shrink-0">{t.remoteDirTitle}</button>
        </div>
      )}
      <div className="flex flex-1 min-h-0">
      {errors.unread > 0 && (
        <ErrorToast key={errors.items[0].id} lang={lang} notice={errors.items[0]} onOpen={openErrors} />
      )}
      {errors.open && (
        <ErrorDialog lang={lang} items={errors.items}
          onClear={() => dispatchError({ type: 'clear' })}
          onClose={() => dispatchError({ type: 'close' })} />
      )}

      {bmadNotice && bmadUpdates[bmadNotice.workspace_id]?.[bmadNotice.room_id]?.task_id === bmadNotice.task_id &&
        bmadUpdates[bmadNotice.workspace_id][bmadNotice.room_id].status === bmadNotice.status && (
        <button type="button" onClick={() => {
          setBmadNotice(null);
          setOpenBmad(bmadNotice);
          if (bmadNotice.workspace_id !== activeWorkspaceId) {
            void loadWorkspace(bmadNotice.workspace_id, bmadNotice.room_id);
          } else if (bmadNotice.room_id !== activeRoomId) {
            void handleSelectRoom(bmadNotice.room_id);
          }
        }} className="fixed top-3 left-1/2 -translate-x-1/2 z-[90] max-w-sm rounded-xl border border-amber-400/50 bg-slate-900 px-4 py-2 text-sm text-amber-200 shadow-xl cursor-pointer hover:bg-slate-800">
          <span role="status" className="block truncate">
            {workspaces.find(ws => ws.id === bmadNotice.workspace_id)?.name} · BMAD · {bmadStatuses(lang)[bmadNotice.status]} →
          </span>
        </button>
      )}

      <WorkspaceRail
        lang={lang}
        workspaces={workspaces}
        activeWorkspaceId={activeWorkspaceId}
        unreadByWorkspace={unreadByWorkspace}
        onSelectWorkspace={(id) => void loadWorkspace(id)}
        onAddWorkspace={() => void handleAddWorkspace()}
        onOpenSsh={isTauriEnv() && !navigator.userAgent.includes('Windows') ? () => setShowSsh(true) : undefined}
        onRemoveWorkspace={(id) => void handleRemoveWorkspace(id)}
        onCycleWorkspaceColor={(id, color) => void handleCycleWorkspaceColor(id, color)}
        onReorderWorkspaces={(ids) => void handleReorderWorkspaces(ids)}
        onToggleLanguage={() => void handleToggleLanguage()}
        unreadErrors={errors.unread}
        onOpenErrors={openErrors}
        onOpenUsage={() => setShowUsage(true)}
        onOpenSettings={() => void withCurrentConfig((cfg) => {
          setGlobalConfig(cfg);
          setShowSettings(true);
        })}
      />

      <Sidebar
        lang={lang}
        width={sidebarWidth}
        workspace={snapshot?.workspace ?? null}
        rooms={snapshot?.rooms ?? []}
        agents={snapshot?.agents ?? []}
        agentGroups={snapshot?.agent_groups ?? []}
        activeRoomId={activeRoomId}
        agentStatuses={agentStatuses}
        roomAgentStats={snapshot?.room_agent_stats ?? []}
        unreadByRoom={unreadByRoom}
        bmadPending={bmadPending}
        pendingApprovalRoomIds={pendingApprovalRoomIds}
        searchQuery={searchQuery}
        searchAllWorkspaces={searchAllWorkspaces}
        searchHits={searchHits}
        isSearching={isSearching}
        onSearchQueryChange={(query) => {
          clearSidebarTarget();
          setSearchQuery(query);
        }}
        onToggleSearchScope={(all) => {
          clearSidebarTarget();
          setSearchAllWorkspaces(all);
        }}
        onSelectSearchHit={(hit) => void handleSelectSearchHit(hit)}
        onSelectRoom={(id) => void handleSelectRoom(id)}
        onOpenCreateGroup={() => setEditingGroup(null)}
        onOpenAddAgent={(group) => setAgentModal({ agent: null, group })}
        onEditAgent={(agent) => setAgentModal({ agent })}
        onCreateAgentGroup={handleCreateAgentGroup}
        onRenameAgentGroup={handleRenameAgentGroup}
        onDeleteAgentGroup={handleDeleteAgentGroup}
        onAssignAgentToGroup={handleAssignAgentToGroup}
      />

      <div
        role="separator"
        aria-orientation="vertical"
        title={t.resizeSidebar}
        onPointerDown={(e) => {
          const startW = sidebarWidth;
          startPointerResize(
            e,
            'x',
            (deltaX) => {
              const next = clampNumber(startW + deltaX, 200, 480);
              setSidebarWidth(next);
              return next;
            },
            (finalW) => saveStoredValue('airoom_sidebar_width', String(finalW)),
          );
        }}
        className="w-1.5 -mx-[3px] z-10 shrink-0 cursor-col-resize hover:bg-blue-500/60 active:bg-blue-500 transition-colors"
      />

      <div className="flex-1 min-w-0 min-h-0 flex overflow-hidden">
        {renderChatNode(chatLayout)}
      </div>

      {!rightPanelCollapsed && (
        <div
          role="separator"
          aria-orientation="vertical"
          title={t.resizeRightPanel}
          onPointerDown={(e) => {
            const startW = rightPanelWidth;
            startPointerResize(
              e,
              'x',
              (deltaX) => {
                const next = clampNumber(startW - deltaX, MIN_PANEL_WIDTH, panelLimit);
                setRightPanelWidth(next);
                return next;
              },
              (finalW) => saveStoredValue('airoom_right_panel_width', String(finalW)),
            );
          }}
          className="w-1.5 -mx-[3px] z-10 shrink-0 cursor-col-resize hover:bg-blue-500/60 active:bg-blue-500 transition-colors"
        />
      )}

      <RightPanel
        extensions={extensions}
        office={office}
        petMood={pet.mood}
        petNotices={notices}
        onOpenChat={id => {
          if (!snapshot || snapshot.workspace.id !== activeWsRef.current) return;
          const member = snapshot.agents.find(a => a.id === id);
          if (member?.dm_room_id) void handleSelectRoom(member.dm_room_id).catch(e => reportError(String(e)));
        }}
        messages={activeRoom ? messagesByRoom[activeRoom.id] ?? [] : []}
        lang={lang}
        width={rightPanelWidth}
        collapsed={rightPanelCollapsed}
        onToggleCollapse={() =>
          setRightPanelCollapsed((prev) => {
            const nextCollapsed = !prev;
            saveStoredValue('airoom_right_panel_open', String(!nextCollapsed));
            return nextCollapsed;
          })
        }
        hardwareCompleted={activeRoom ? hardwareCompleted[activeRoom.id] : undefined}
        requestedTab={requestedRightTab}
        gitRefreshSignal={gitRefreshSignal}
        workspaceId={activeWorkspaceId}
        workspaces={workspaces}
        workspaceName={snapshot?.workspace.name ?? ''}
        workspacePath={snapshot?.workspace.path ?? ''}
        defaultPort={snapshot?.workspace.default_serial_port ?? null}
        defaultBaudRate={snapshot?.workspace.default_baud_rate ?? 115200}
        monitorSupported={monitorSupported}
        scanning={scanning}
        portsFailed={portsFailed}
        serialSyncFailed={serialSyncFailed}
        serialPorts={serialPorts}
        serialStatus={serialStatus}
        terminalStatus={
          activeWorkspaceId ? (terminalStatusByWs[activeWorkspaceId] ?? null) : null
        }
        terminalOutput={
          activeWorkspaceId ? (terminalOutputByWs[activeWorkspaceId] ?? '') : ''
        }
        onTerminalStatusUpdate={(st) => {
          setTerminalStatusByWs((prev) => ({ ...prev, [st.workspace_id]: st }));
          if (st.recent_output) {
            setTerminalOutputByWs((prev) =>
              prev[st.workspace_id] ? prev : { ...prev, [st.workspace_id]: st.recent_output },
            );
          }
        }}
        onClearTerminalOutput={() => {
          if (!activeWorkspaceId) return;
          setTerminalOutputByWs((prev) => ({ ...prev, [activeWorkspaceId]: '' }));
        }}
        room={activeRoom}
        agents={snapshot?.agents ?? []}
        onRefreshPorts={() => {
          void refreshPorts();
          if (activeWorkspaceId && serialSyncFailed) void refreshSerial(activeWorkspaceId);
        }}
        onOpenPort={async (port, baud, monitor) => {
          if (!activeWorkspaceId) return;
          const revision = serialSync.revision;
          const open = monitor ? api.startSerialMonitor : api.openSerialPort;
          const st = await open(activeWorkspaceId, port, baud).catch((err) => {
            void refreshPorts();
            throw err;
          });
          if (activeWsRef.current === activeWorkspaceId && revision === serialSync.revision) {
            serialSync.invalidate(activeWorkspaceId);
            setSerialSyncFailed(false);
            setSerialStatus(st);
          }
        }}
        onClosePort={async () => {
          if (!activeWorkspaceId || !serialStatus?.connected) return;
          const revision = serialSync.revision;
          try {
            if (serialStatus.virtual_port) {
              await api.stopSerialMonitor(activeWorkspaceId, serialStatus.session_id);
            } else {
              await api.closeSerialPort(activeWorkspaceId);
            }
          } catch (err) {
            if (activeWsRef.current !== activeWorkspaceId || serialSync.revision !== revision) return;
            await refreshSerial(activeWorkspaceId);
            throw err;
          }
          if (activeWsRef.current !== activeWorkspaceId || serialSync.revision !== revision) return;
          serialSync.invalidate(activeWorkspaceId);
          setSerialStatus((prev) => prev?.session_id === serialStatus.session_id
            ? { ...prev, connected: false }
            : prev);
        }}
        onWriteSerial={async (data, hex, nl) => {
          if (!activeWorkspaceId) return;
          await api.writeSerialPort(activeWorkspaceId, data, hex, nl);
        }}
        onSetControlLines={async (dtr, rts) => {
          if (!activeWorkspaceId) return;
          await api.setSerialControlLines(activeWorkspaceId, dtr, rts);
        }}
        onInsertProjectPath={(relPath) => {
          insertSeqRef.current += 1;
          setInsertTextRequest({
            seq: insertSeqRef.current,
            text: relPath,
            paneId: focusedPaneId,
            roomId: activeRoomId,
          });
        }}
        onRoomUpdated={(updatedRoom) => {
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  rooms: prev.rooms.map((r) => (r.id === updatedRoom.id ? updatedRoom : r)),
                }
              : prev,
          );
          setGitRefreshSignal((n) => n + 1);
        }}
        onSendDiffFeedback={async (text) => {
          if (activeRoomId) {
            await handleSendMessage(activeRoomId, text);
          }
        }}
      />

      {agentModal && globalConfig && (
        <AgentModal
          lang={lang}
          initialAgent={agentModal.agent}
          targetGroup={agentModal.group}
          existingNames={snapshot?.agents.map((agent) => agent.name) ?? []}
          providers={globalConfig.providers}
          availableSkills={snapshot?.available_skills ?? []}
          onClose={() => setAgentModal(null)}
          onSave={handleSaveAgent}
          onDelete={agentModal.agent ? handleDeleteAgent : undefined}
        />
      )}

      {editingGroup !== undefined && snapshot && (
        <GroupModal
          lang={lang}
          workspaceId={activeWorkspaceId}
          initialRoom={editingGroup}
          agents={snapshot.agents}
          onClose={() => setEditingGroup(undefined)}
          onSave={handleSaveGroup}
        />
      )}

      {showUsage && globalConfig && (
        <UsageDialog
          lang={lang}
          providers={globalConfig.providers
            .filter(p => p.kind === 'codex_cli' || p.kind === 'agy_cli')
            .map(({ id, name, kind }) => ({ id, name, kind }))}
          workspaceId={snapshot?.workspace.id ?? ''}
          workspaceName={snapshot?.workspace.name ?? ''}
          agents={snapshot?.agents ?? []}
          roomAgentStats={snapshot?.room_agent_stats}
          onClose={() => setShowUsage(false)}
        />
      )}

      {showSettings && globalConfig && (
        <SettingsModal
          lang={lang}
          config={globalConfig}
          workspaces={workspaces}
          activeWorkspaceId={activeWorkspaceId}
          activeRooms={snapshot?.rooms ?? []}
          onSkillsChange={(skills, deletedId) => setSnapshot(prev => prev ? {
            ...prev,
            available_skills: skills,
            agents: deletedId ? prev.agents.map(agent => ({
              ...agent, skill_ids: agent.skill_ids.filter(id => id !== deletedId),
            })) : prev.agents,
          } : prev)}
          onClose={() => setShowSettings(false)}
          onSave={handleSaveSettings}
        />
      )}

      {showSsh && <SshModal lang={lang} onClose={() => setShowSsh(false)} />}

      {showRemoteDirModal && (
        <RemoteDirModal
          lang={lang}
          onClose={() => setShowRemoteDirModal(false)}
          onSelectPath={openRemoteOrLocalDir}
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
          roomStats={aggregateAgentStats(
            snapshot.room_agent_stats ?? [],
            inspecting.agent.id,
            inspecting.agent.dm_room_id,
          )}
          onClose={() => setInspecting(null)}
        />
      )}
      </div>
    </div>
    </ExtensionContext.Provider>
    </ExtensionCatalog.Provider>
  );
};
