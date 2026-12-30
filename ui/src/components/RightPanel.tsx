import React, { useEffect, useRef, useState } from 'react';
import {
  Cable,
  CircuitBoard,
  Blocks,
  Cpu,
  Building2,
  Cat,
  FolderTree,
  GitBranch,
  PanelRightClose,
  PanelRightOpen,
  ShieldCheck,
  TerminalSquare,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  Message,
  Room,
  SerialPortInfo,
  SerialSessionStatus,
  TerminalStatus,
  WorkspaceInfo,
} from '../types';
import { api, isTauriEnv } from '../api';
import type { Mood, roomActivity } from '../roomActivity';
import { ExtensionCenter, type ExtensionState } from '../extensions';
import { GitChangesPanel } from './GitChangesPanel';
import { usePanelTabOrder } from './usePanelTabOrder';
import { ProjectTree } from './ProjectTree';

export type RightPanelTab = 'project' | 'changes' | 'terminal' | 'serial' | 'hardware' | 'extensions' | `extension:${string}`;

const builtInTabs = ['project', 'changes', 'extensions'];

export interface RightPanelProps {
  messages: Message[];
  lang: Lang;
  width: number;
  collapsed: boolean;
  onToggleCollapse: () => void;
  hardwareCompleted?: string;
  requestedTab?: { seq: number; tab: RightPanelTab; roomId?: string; workspaceId?: string; target?: import('../hardware').HardwareTarget } | null;
  gitRefreshSignal?: number;
  workspaceId: string | null;
  workspaces: WorkspaceInfo[];
  workspaceName: string;
  workspacePath: string;
  defaultPort: string | null;
  defaultBaudRate: number;
  monitorSupported: boolean | null;
  scanning: boolean;
  portsFailed: boolean;
  serialSyncFailed: boolean;
  serialPorts: SerialPortInfo[];
  serialStatus: SerialSessionStatus | null;
  terminalStatus: TerminalStatus | null;
  terminalOutput: string;
  onTerminalStatusUpdate: (st: TerminalStatus) => void;
  onClearTerminalOutput: () => void;
  room: Room | null;
  agents: Agent[];
  onRefreshPorts: () => void;
  onOpenPort: (portName: string, baudRate: number, monitor: boolean) => Promise<void>;
  onClosePort: () => Promise<void>;
  onWriteSerial: (data: string, hexMode: boolean, appendNewline: boolean) => Promise<void>;
  onSetControlLines: (dtr: boolean | null, rts: boolean | null) => Promise<void>;
  onInsertProjectPath: (relPath: string) => void;
  onRoomUpdated: (room: Room) => void;
  onSendDiffFeedback: (text: string) => Promise<void>;
}

export const RightPanel: React.FC<RightPanelProps & {
  extensions: ExtensionState;
  petMood: Mood;
  petNotices: import('../petNotices').PetNotices;
  roomView: ReturnType<typeof roomActivity>;
  onOpenChat: (id: string) => void;
}> = (props) => {
  const {
    extensions, messages, lang, width, collapsed, onToggleCollapse, hardwareCompleted,
    requestedTab = null, gitRefreshSignal = 0, workspaceId, workspaceName, workspacePath,
    serialStatus, terminalStatus, terminalOutput, onTerminalStatusUpdate, onClearTerminalOutput,
    room, agents, onInsertProjectPath, onRoomUpdated, onSendDiffFeedback,
  } = props;
  const t = getT(lang);
  const [panelMode, setPanelMode] = useState<RightPanelTab>('project');
  const lastTabSeqRef = useRef(0);

  useEffect(() => {
    if (requestedTab && requestedTab.seq !== lastTabSeqRef.current) {
      lastTabSeqRef.current = requestedTab.seq;
      setPanelMode(requestedTab.tab);
    }
  }, [requestedTab]);

  const effectivePath = room?.worktree_path || workspacePath;
  const {loaded} = extensions;
  const customId = panelMode.startsWith('extension:') ? panelMode.slice(10) : '';
  const CustomPanel = loaded[customId]?.Panel;
  const Pet = loaded['desktop-pet']?.Panel;
  const petActive = !collapsed && customId === 'desktop-pet';
  const petQuery = React.useCallback(
    (params: object) => api.managePlugin('desktop-pet', 'query', JSON.stringify(params)),
    [],
  );
  const {HardwarePanel} = loaded.hardware ?? {};
  const {ProjectTerminal} = loaded.terminal ?? {};
  const {SerialPanel} = loaded.serial ?? {};
  useEffect(() => {
    if (!builtInTabs.includes(panelMode) && !loaded[customId||panelMode]) setPanelMode('project');
  }, [loaded, panelMode, customId]);

  const roomMembers = room ? agents.filter((a) => room.member_ids.includes(a.id)) : [];

  const tabs = [
    ['project', t.projectDirectory, FolderTree, 'text-blue-400'],
    ['changes', t.gitChangesTab, GitBranch, 'text-violet-400'],
    ['terminal', t.terminalTab, TerminalSquare, 'text-sky-400'],
    ['serial', t.serialTool, Cable, 'text-emerald-400'],
    ['hardware', t.hardwareTab, CircuitBoard, 'text-teal-400'],
    ...extensions.items.filter(item => loaded[item.id]?.Panel).map(({ id, title }) => {
      const office = id === 'pixel-office';
      const pet = id === 'desktop-pet';
      const label = lang.startsWith('zh') && (office || pet)
        ? office ? '像素办公室' : '独立桌宠'
        : title || id;
      return [`extension:${id}`, label, office ? Building2 : pet ? Cat : Blocks, 'text-indigo-400'] as const;
    }),
    ['extensions', lang.startsWith('zh') ? '扩展' : 'Extensions', Blocks, 'text-indigo-400'],
  ] as const;
  const visibleTabs = tabs.filter(([tab]) =>
    builtInTabs.includes(tab) || tab.startsWith('extension:') || !!loaded[tab],
  );
  const orderedTabs = usePanelTabOrder(visibleTabs, ([tab]) => {
    setPanelMode(tab);
    if (collapsed) onToggleCollapse();
  });
  const ToggleIcon = collapsed ? PanelRightOpen : PanelRightClose;
  const toggleLabel = collapsed ? t.expandRightPanel : t.collapseRightPanel;

  const content = (
    <div
      style={{ width, display: collapsed ? 'none' : undefined }}
      className={`shrink-0 min-w-0 border-l border-slate-800/80 flex flex-col ${panelMode === 'serial' ? 'overflow-y-auto' : 'overflow-hidden'}`}
    >
      {Pet && (
        <Pet lang={lang} query={petQuery} active={petActive}
          localDesktop={isTauriEnv()} mood={props.petMood} notices={props.petNotices} />
      )}
      {collapsed || petActive ? null : CustomPanel ? (
        <CustomPanel
          key={customId === 'pixel-office' ? JSON.stringify([customId, workspaceId, room?.id]) : customId}
          lang={lang}
          query={params => api.managePlugin(customId, 'query', JSON.stringify(params))}
          {...(customId === 'pixel-office' ? { team: props.roomView.team, openChat: props.onOpenChat } : {})}
        />
      ) : panelMode === 'hardware' && HardwarePanel && workspaceId ? (
        <HardwarePanel
          completed={hardwareCompleted}
          target={requestedTab?.workspaceId === workspaceId && requestedTab?.roomId === room?.id ? requestedTab?.target : undefined}
          messages={messages}
          workspaceId={workspaceId}
          roomId={room?.id ?? null}
          key={JSON.stringify([workspaceId, room?.id, room?.worktree_path, requestedTab?.seq])}
          lang={lang}
          onInsert={onInsertProjectPath}
          canInsert={!!room}
        />
      ) : panelMode === 'serial' && SerialPanel ? (
        <SerialPanel {...props} />
      ) : panelMode === 'extensions' ? (
        <ExtensionCenter state={extensions} lang={lang} />
      ) : panelMode === 'changes' && workspaceId ? (
        <GitChangesPanel
          lang={lang}
          workspaceId={workspaceId}
          room={room}
          agents={agents}
          active={panelMode === 'changes'}
          refreshSignal={gitRefreshSignal}
          onRoomUpdated={onRoomUpdated}
          onSendFeedback={onSendDiffFeedback}
          onInsertFeedback={onInsertProjectPath}
        />
      ) : panelMode === 'terminal' && ProjectTerminal && workspaceId ? (
        <ProjectTerminal
          lang={lang}
          workspaceId={workspaceId}
          workspacePath={effectivePath}
          roomId={room?.id ?? null}
          active={panelMode === 'terminal'}
          status={terminalStatus}
          output={terminalOutput}
          onStatusUpdate={onTerminalStatusUpdate}
          onClearOutput={onClearTerminalOutput}
        />
      ) : workspaceId ? (
        <ProjectTree
          lang={lang}
          workspaceId={workspaceId}
          workspaceName={workspaceName}
          roomId={room?.id ?? null}
          worktreeBranch={room?.worktree_branch ?? null}
          active={panelMode === 'project'}
          onInsertPath={onInsertProjectPath}
        />
      ) : null}

      {/* Room Member Permissions Overview */}
      {!collapsed && !petActive && customId !== 'pixel-office' && panelMode !== 'hardware' && panelMode !== 'extensions' && <div className={`p-3 max-h-56 overflow-y-auto space-y-2 ${panelMode === 'serial' ? 'min-h-12' : ''}`}>
        <div className="flex items-center gap-1.5 text-xs font-semibold text-slate-300">
          <ShieldCheck className="w-3.5 h-3.5 text-blue-400" />
          <span>{t.memberPermissionsTitle}</span>
        </div>
        {roomMembers.map((a) => (
          <div
            key={a.id}
            className="p-2 rounded-lg bg-slate-900/80 border border-slate-800/80 space-y-1"
          >
            <div className="flex items-center justify-between text-xs">
              <span className="font-medium text-slate-200">
                {a.avatar} {a.name}
              </span>
              <span className="text-[10px] text-slate-400 flex items-center gap-1">
                <Cpu className="w-3 h-3" />
                {a.model}
              </span>
            </div>
            <div className="flex flex-wrap gap-1 text-[10px]">
              {a.can_use_fs && (
                <span className="px-1.5 py-0.5 rounded bg-slate-800 text-slate-300">{t.permFs}</span>
              )}
              {a.can_use_shell && (
                <span className="px-1.5 py-0.5 rounded bg-slate-800 text-amber-300">{t.permShell}</span>
              )}
              {loaded.serial && a.can_use_serial && (
                <span className="px-1.5 py-0.5 rounded bg-emerald-900/50 text-emerald-300">
                  {t.permSerial}
                </span>
              )}
              {a.require_approval_for_write && (
                <span className="px-1.5 py-0.5 rounded bg-rose-900/40 text-rose-300">
                  {t.permApproval}
                </span>
              )}
            </div>
          </div>
        ))}
      </div>}
    </div>
  );

  return (
    <aside className="flex shrink-0 bg-slate-950/75">
      {Object.entries(loaded).map(([id,mod])=>mod?.panelStyles && <style key={id}>{mod.panelStyles}</style>)}
      {content}
      <div className="w-11 shrink-0 border-l border-slate-800/80 flex flex-col items-center py-2.5 gap-2">
        <button
          type="button"
          onClick={onToggleCollapse}
          title={toggleLabel}
          aria-label={toggleLabel}
          aria-expanded={!collapsed}
          className="p-1.5 rounded-lg hover:bg-slate-800 text-slate-300 hover:text-white cursor-pointer transition-colors"
        >
          <ToggleIcon className="w-4 h-4" />
        </button>
        <div className="w-6 h-px shrink-0 bg-slate-800" />
        <div className="w-full flex flex-col items-center gap-2 overflow-y-auto">
          {orderedTabs.map(({ tab: [tab, title, Icon, color], direction, dragging, handlers }) => (
            <button
              key={tab}
              type="button"
              {...handlers}
              aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
              title={title}
              aria-pressed={panelMode === tab}
              className={`relative w-8 shrink-0 flex flex-col items-center gap-1.5 py-2 px-1 rounded-lg touch-none select-none transition-colors text-slate-400 hover:bg-slate-800/60 aria-pressed:bg-slate-800/80 aria-pressed:text-slate-200 ${dragging ? 'opacity-50 cursor-grabbing' : 'cursor-grab'}`}
            >
              {direction !== 0 && (
                <span className={`absolute inset-x-0 h-0.5 rounded-full bg-blue-400 ${direction < 0 ? 'top-0' : 'bottom-0'}`} />
              )}
              <Icon className={`w-4 h-4 shrink-0 ${color}`} />
              {tab === 'terminal' && terminalStatus?.running && <span className="w-2 h-2 rounded-full bg-sky-400" />}
              {tab === 'serial' && serialStatus?.connected && <span className="w-2 h-2 rounded-full bg-emerald-400 animate-pulse" />}
              <span className="text-[11px] tracking-wider whitespace-nowrap select-none" style={{ writingMode: 'vertical-rl' }}>{title}</span>
            </button>
          ))}
        </div>
      </div>
    </aside>
  );
};
