import { createPortal } from 'react-dom';
import React, { useEffect, useRef, useState } from 'react';
import {
  Blocks,
  Cpu,
  FolderTree,
  GitBranch,
  PanelRightClose,
  PanelRightOpen,
  ShieldCheck,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  Message,
  Room,
  WorkspaceInfo,
} from '../types';
import { client } from '../capabilities';
import type { PanelActivity, PanelModule, WorkspaceExtension } from '../workspaceExtension';
import { hasSerialAccess, panelRequest } from '../panelServices';
import { panelMetadata } from '../panelMetadata';
import { ExtensionCenter, WorkspacePanels, type ExtensionState } from '../extensions';
import { GitChangesPanel } from './GitChangesPanel';
import { usePanelTabOrder } from './usePanelTabOrder';
import { ProjectTree } from './ProjectTree';

export type RightPanelTab = 'project' | 'changes' | 'extensions' | `extension:${string}`;

const builtInTabs = ['project', 'changes', 'extensions'];

export interface RightPanelProps {
  messages: Message[];
  lang: Lang;
  width: number;
  collapsed: boolean;
  onToggleCollapse: () => void;
  lastCompleted?: string;
  activity: PanelActivity;
  extensions: ExtensionState;
  requestedTab?: { seq: number; tab: RightPanelTab; roomId?: string; workspaceId?: string; target?: unknown } | null;
  gitRefreshSignal?: number;
  workspaceId: string | null;
  workspaces: WorkspaceInfo[];
  workspaceName: string;
  workspacePath: string;
  room: Room | null;
  agents: Agent[];
  onInsertProjectPath: (relPath: string) => void;
  onRoomUpdated: (room: Room) => void;
  onSendDiffFeedback: (text: string) => Promise<void>;
}

type SlotProps = {
  id: string; generation: string | null; module: PanelModule; info: WorkspaceExtension; active: boolean;
  context: RightPanelProps; indicate: (id: string, on: boolean) => void;
};

// Keep the resident session mounted as its extension card opens and closes.
function CardPanel({ outlet, active, children }: {
  outlet: React.RefObject<HTMLDivElement | null>;
  active: boolean;
  children: React.ReactNode;
}) {
  const [container] = useState(() => document.createElement('div'));
  React.useLayoutEffect(() => {
    if (!active) return;
    outlet.current?.appendChild(container);
    return () => container.remove();
  }, [outlet, active, container]);
  return createPortal(children, container);
}

function PanelSlot({ id, generation, module, info, active, context, indicate }: SlotProps) {
  const { workspaceId, room, extensions, lang, workspacePath, requestedTab, activity } = context;
  const { panels, refresh } = React.useContext(WorkspacePanels);
  const messages = React.useMemo(() => info.roomScoped ? context.messages.map(
    ({ id, sender_kind, sender_name, content }) => ({ id, sender_kind, sender_name, content }),
  ) : [], [info.roomScoped, context.messages]);
  const current = useRef(context);
  current.current = context;
  const plugin = extensions.items.find(p => p.id === id)!;
  const live = React.useMemo(() => ({ current: true }), [workspaceId, module]);
  const scope = React.useMemo(() => extensions.events.session(id, workspaceId, () => live.current,
    (method, args) => panelRequest(plugin, {
      workspaceId, roomId: current.current.room?.id ?? null, workspaces: current.current.workspaces,
    }, method, args), on => indicate(id, on), !!info.activity, generation),
    [extensions.events, id, workspaceId, indicate, info.activity, live, generation, plugin.panelProtocol]);
  // The session must be active before child layout subscriptions run, including Strict Mode replays.
  React.useInsertionEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      scope.dispose();
    };
  }, [scope, live]);
  React.useLayoutEffect(() => () => indicate(id, false), [id, indicate]);
  const query = React.useCallback((params: object) => scope.session.request('query', params), [scope]);
  const Panel = module.Panel;
  const target = requestedTab?.tab === `extension:${id}` && requestedTab.workspaceId === workspaceId &&
    requestedTab.roomId === room?.id ? requestedTab.target : undefined;
  return <Panel {...{ active, lang, workspaceId, query, target }}
    localDesktop={client.nativeDialog} workspacePath={room?.worktree_path || workspacePath}
    host={panels[id]?.host} refresh={refresh[id] ?? 0} session={scope.session}
    activity={info.activity || info.workIntervalMs ? activity : undefined}
    messages={messages}
    completed={info.roomScoped ? context.lastCompleted : undefined}
    roomId={room?.id ?? null} onInsert={context.onInsertProjectPath} />;
}

class PanelBoundary extends React.Component<{ children: React.ReactNode }, { error?: string }> {
  state = { error: '' };
  static getDerivedStateFromError(error: unknown) { return { error: String(error) }; }
  render() {
    return this.state.error ? <p role="alert" className="p-3 text-xs text-amber-300">{this.state.error}</p> : this.props.children;
  }
}

export const RightPanel: React.FC<RightPanelProps> = (props) => {
  const {
    extensions, lang, width, collapsed, onToggleCollapse,
    requestedTab = null, gitRefreshSignal = 0, workspaceId, workspaceName, workspacePath,
    room, agents, onInsertProjectPath, onRoomUpdated, onSendDiffFeedback,
  } = props;
  const t = getT(lang);
  const [tabMode, setPanelMode] = useState<RightPanelTab>('project');
  const lastTabSeqRef = useRef(0);

  useEffect(() => {
    if (requestedTab && requestedTab.seq !== lastTabSeqRef.current) {
      lastTabSeqRef.current = requestedTab.seq;
      setPanelMode(requestedTab.tab);
    }
  }, [requestedTab]);

  const { loaded } = extensions;
  const [indicators, setIndicators] = useState<Record<string, boolean>>({});
  const indicate = React.useCallback((id: string, on: boolean) => {
    setIndicators(prev => !!prev[id] === on ? prev : { ...prev, [id]: on });
  }, []);
  const slots = React.useMemo(() => extensions.items.flatMap(item => {
    const module = loaded[item.id];
    if (!module) return [];
    const info = module.workspaceExtension?.(lang) ?? panelMetadata(item, lang);
    return [{ id: item.id, module, info, generation: item.generation }];
  }), [extensions.items, loaded, lang]);
  const outlets = React.useMemo(() => new Map(slots.filter(({ info }) => info.sidebar === false)
    .map(({ id }) => [id, React.createRef<HTMLDivElement>()])), [slots]);
  const card = tabMode.startsWith('extension:') ? outlets.get(tabMode.slice(10)) : undefined;
  const panelMode = card ? 'extensions' : tabMode;
  const revealed = useRef<number | null>(null);
  React.useLayoutEffect(() => {
    if (collapsed || !card?.current || requestedTab?.tab !== tabMode || revealed.current === requestedTab.seq) return;
    card.current.closest('article')?.scrollIntoView({ block: 'nearest' });
    revealed.current = requestedTab.seq;
  }, [collapsed, card, requestedTab, tabMode]);
  const customId = panelMode.startsWith('extension:') ? panelMode.slice(10) : '';
  const selected = slots.find(slot => slot.id === customId)?.info;
  useEffect(() => {
    if (!builtInTabs.includes(panelMode) && !loaded[customId]) setPanelMode('project');
  }, [loaded, panelMode, customId]);

  const roomMembers = room ? agents.filter((a) => room.member_ids.includes(a.id)) : [];

  const tabs = [
    ['project', t.projectDirectory, FolderTree, 'text-blue-400'],
    ['changes', t.gitChangesTab, GitBranch, 'text-violet-400'],
    ...slots.filter(({ id }) => !outlets.has(id)).map(({ id, info }) =>
      [`extension:${id}`, info.title, info.Icon ?? Blocks, 'text-indigo-400'] as const),
    ['extensions', lang.startsWith('zh') ? '扩展' : 'Extensions', Blocks, 'text-indigo-400'],
  ] as const;
  const orderedTabs = usePanelTabOrder([...tabs], ([tab]) => {
    setPanelMode(tab);
    if (collapsed) onToggleCollapse();
  });
  const ToggleIcon = collapsed ? PanelRightOpen : PanelRightClose;
  const toggleLabel = collapsed ? t.expandRightPanel : t.collapseRightPanel;

  const content = (
    <div
      style={{ width, display: collapsed ? 'none' : undefined }}
      className={`shrink-0 min-w-0 border-l border-slate-800/80 flex flex-col ${selected?.scroll ? 'overflow-y-auto' : 'overflow-hidden'}`}
    >
      {!collapsed && panelMode === 'extensions' &&
        <ExtensionCenter state={extensions} lang={lang} outlets={outlets} />}
      {slots.map(({ id, module, generation, info }) => {
        const outlet = outlets.get(id);
        const active = !collapsed && (outlet ? panelMode === 'extensions' : id === customId);
        if (!active && !info.resident) return null;
        const key = JSON.stringify([id, generation, info.activity || info.workIntervalMs ? null : workspaceId,
          info.roomScoped && room?.id, info.roomScoped && room?.worktree_path,
          !info.resident && requestedTab?.tab === `extension:${id}` && requestedTab.seq]);
        const panel = <PanelBoundary key={key}>
          <PanelSlot {...{ id, generation, module, info, active, indicate }} context={props} />
        </PanelBoundary>;
        return outlet ? <CardPanel key={key} outlet={outlet} active={active}>{panel}</CardPanel> : panel;
      })}
      {collapsed || customId || panelMode === 'extensions' ? null : panelMode === 'changes' && workspaceId ? (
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
      {!collapsed && !selected?.fullHeight && panelMode !== 'extensions' && <div className={`p-3 max-h-56 overflow-y-auto space-y-2 ${selected?.scroll ? 'min-h-12' : ''}`}>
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
              {hasSerialAccess(loaded) && a.can_use_serial && (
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
              {tab.startsWith('extension:') && indicators[tab.slice(10)] &&
                <span className="w-2 h-2 rounded-full bg-emerald-400" />}
              <span className="text-[11px] tracking-wider whitespace-nowrap select-none" style={{ writingMode: 'vertical-rl' }}>{title}</span>
            </button>
          ))}
        </div>
      </div>
    </aside>
  );
};
