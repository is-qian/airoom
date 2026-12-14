import React, { useEffect, useRef, useState } from 'react';
import {
  Cable,
  Cpu,
  FolderTree,
  GitBranch,
  PanelRightClose,
  PanelRightOpen,
  Plug,
  PlugZap,
  RefreshCw,
  Send,
  ShieldCheck,
  Terminal,
  TerminalSquare,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  Room,
  SerialPortInfo,
  SerialSessionStatus,
  TerminalStatus,
} from '../types';
import { GitChangesPanel } from './GitChangesPanel';
import { ProjectTerminal } from './ProjectTerminal';
import { ProjectTree } from './ProjectTree';

export type RightPanelTab = 'project' | 'changes' | 'terminal' | 'serial';

interface RightPanelProps {
  lang: Lang;
  width: number;
  collapsed: boolean;
  onToggleCollapse: () => void;
  requestedTab?: { seq: number; tab: RightPanelTab } | null;
  gitRefreshSignal?: number;
  workspaceId: string | null;
  workspaceName: string;
  workspacePath: string;
  defaultPort: string | null;
  defaultBaudRate: number;
  serialPorts: SerialPortInfo[];
  serialStatus: SerialSessionStatus | null;
  terminalStatus: TerminalStatus | null;
  terminalOutput: string;
  onTerminalStatusUpdate: (st: TerminalStatus) => void;
  onClearTerminalOutput: () => void;
  room: Room | null;
  agents: Agent[];
  onRefreshPorts: () => void;
  onOpenPort: (portName: string, baudRate: number) => Promise<void>;
  onClosePort: () => Promise<void>;
  onWriteSerial: (data: string, hexMode: boolean, appendNewline: boolean) => Promise<void>;
  onSetControlLines: (dtr: boolean | null, rts: boolean | null) => Promise<void>;
  onInsertProjectPath: (relPath: string) => void;
  onRoomUpdated: (room: Room) => void;
  onSendDiffFeedback: (text: string) => Promise<void>;
}

export const RightPanel: React.FC<RightPanelProps> = ({
  lang,
  width,
  collapsed,
  onToggleCollapse,
  requestedTab = null,
  gitRefreshSignal = 0,
  workspaceId,
  workspaceName,
  workspacePath,
  defaultPort,
  defaultBaudRate,
  serialPorts,
  serialStatus,
  terminalStatus,
  terminalOutput,
  onTerminalStatusUpdate,
  onClearTerminalOutput,
  room,
  agents,
  onRefreshPorts,
  onOpenPort,
  onClosePort,
  onWriteSerial,
  onSetControlLines,
  onInsertProjectPath,
  onRoomUpdated,
  onSendDiffFeedback,
}) => {
  const t = getT(lang);
  const [selectedPort, setSelectedPort] = useState(defaultPort ?? '');
  const [panelMode, setPanelMode] = useState<RightPanelTab>('project');
  const lastTabSeqRef = useRef(0);

  useEffect(() => {
    if (requestedTab && requestedTab.seq !== lastTabSeqRef.current) {
      lastTabSeqRef.current = requestedTab.seq;
      setPanelMode(requestedTab.tab);
    }
  }, [requestedTab]);

  const effectivePath = room?.worktree_path || workspacePath;
  const [baudRate, setBaudRate] = useState(defaultBaudRate || 115200);
  const [txInput, setTxInput] = useState('');
  const [hexMode, setHexMode] = useState(false);
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const logEndRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (serialStatus?.connected) {
      setSelectedPort(serialStatus.port_name);
      setBaudRate(serialStatus.baud_rate);
    } else if (defaultPort) {
      setSelectedPort(defaultPort);
    } else if (serialPorts.length > 0 && !selectedPort) {
      setSelectedPort(serialPorts[0].port_name);
    }
  }, [defaultPort, serialPorts, serialStatus]);

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [serialStatus?.recent_logs.length]);

  const handleToggleConnect = async () => {
    if (!workspaceId) return;
    setErrorMsg(null);
    setBusy(true);
    try {
      if (serialStatus?.connected) {
        await onClosePort();
      } else if (selectedPort) {
        await onOpenPort(selectedPort, baudRate);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSend = async () => {
    if (!txInput.trim() || !serialStatus?.connected) return;
    setErrorMsg(null);
    try {
      await onWriteSerial(txInput, hexMode, !hexMode);
      setTxInput('');
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const roomMembers = room ? agents.filter((a) => room.member_ids.includes(a.id)) : [];

  if (collapsed) {
    return (
      <aside className="w-11 shrink-0 bg-slate-950/75 border-l border-slate-800/80 flex flex-col items-center py-2.5 gap-2 overflow-y-auto">
        <button
          type="button"
          onClick={onToggleCollapse}
          title={t.expandRightPanel}
          className="p-1.5 rounded-lg hover:bg-slate-800 text-slate-300 hover:text-white cursor-pointer transition-colors"
        >
          <PanelRightOpen className="w-4 h-4" />
        </button>
        <div className="w-6 h-px bg-slate-800" />
        <button
          type="button"
          onClick={() => {
            setPanelMode('project');
            onToggleCollapse();
          }}
          title={t.projectDirectory}
          className={`w-8 flex flex-col items-center gap-1.5 py-2 px-1 rounded-lg cursor-pointer transition-colors ${
            panelMode === 'project'
              ? 'bg-slate-800/80 text-blue-300 border border-blue-500/30'
              : 'text-slate-400 hover:bg-slate-800/60 hover:text-white'
          }`}
        >
          <FolderTree className="w-4 h-4 text-blue-400 shrink-0" />
          <span
            className="text-[11px] tracking-wider select-none"
            style={{ writingMode: 'vertical-rl' }}
          >
            {t.projectDirectory}
          </span>
        </button>
        <button
          type="button"
          onClick={() => {
            setPanelMode('changes');
            onToggleCollapse();
          }}
          title={t.worktreeSectionTitle}
          className={`w-8 flex flex-col items-center gap-1.5 py-2 px-1 rounded-lg cursor-pointer transition-colors ${
            panelMode === 'changes'
              ? 'bg-slate-800/80 text-violet-300 border border-violet-500/30'
              : 'text-slate-400 hover:bg-slate-800/60 hover:text-white'
          }`}
        >
          <GitBranch className="w-4 h-4 text-violet-400 shrink-0" />
          <span
            className="text-[11px] tracking-wider select-none"
            style={{ writingMode: 'vertical-rl' }}
          >
            {t.gitChangesTab}
          </span>
        </button>
        <button
          type="button"
          onClick={() => {
            setPanelMode('terminal');
            onToggleCollapse();
          }}
          title={t.terminalTitle}
          className={`w-8 flex flex-col items-center gap-1.5 py-2 px-1 rounded-lg cursor-pointer transition-colors ${
            panelMode === 'terminal'
              ? 'bg-slate-800/80 text-sky-300 border border-sky-500/30'
              : 'text-slate-400 hover:bg-slate-800/60 hover:text-white'
          }`}
        >
          <TerminalSquare
            className={`w-4 h-4 shrink-0 ${
              terminalStatus?.running ? 'text-sky-400' : 'text-slate-400'
            }`}
          />
          {terminalStatus?.running && (
            <span className="w-2 h-2 rounded-full bg-sky-400" />
          )}
          <span
            className="text-[11px] tracking-wider select-none"
            style={{ writingMode: 'vertical-rl' }}
          >
            {t.terminalTab}
          </span>
        </button>
        <button
          type="button"
          onClick={() => {
            setPanelMode('serial');
            onToggleCollapse();
          }}
          title={t.serialWorkbench}
          className={`w-8 flex flex-col items-center gap-1.5 py-2 px-1 rounded-lg cursor-pointer transition-colors ${
            panelMode === 'serial'
              ? 'bg-slate-800/80 text-emerald-300 border border-emerald-500/30'
              : 'text-slate-400 hover:bg-slate-800/60 hover:text-white'
          }`}
        >
          <Cable
            className={`w-4 h-4 shrink-0 ${
              serialStatus?.connected ? 'text-emerald-400' : 'text-slate-400'
            }`}
          />
          {serialStatus?.connected && (
            <span className="w-2 h-2 rounded-full bg-emerald-400 animate-pulse" />
          )}
          <span
            className="text-[11px] tracking-wider select-none"
            style={{ writingMode: 'vertical-rl' }}
          >
            {t.serialTool}
          </span>
        </button>
      </aside>
    );
  }

  return (
    <aside
      style={{ width }}
      className="shrink-0 min-w-0 bg-slate-950/75 border-l border-slate-800/80 flex flex-col overflow-hidden"
    >
      <div className="p-2 border-b border-slate-800/80 flex items-center gap-1.5">
        <div className="flex-1 min-w-0 grid grid-cols-4 gap-1 p-0.5 rounded-lg bg-slate-900/80">
          <button
            type="button"
            onClick={() => setPanelMode('project')}
            className={`flex items-center justify-center gap-1 px-1 py-1.5 rounded-md text-[11px] cursor-pointer ${
              panelMode === 'project'
                ? 'bg-slate-800 text-blue-300'
                : 'text-slate-500 hover:text-slate-300'
            }`}
          >
            <FolderTree className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{t.projectDirectory}</span>
          </button>
          <button
            type="button"
            onClick={() => setPanelMode('changes')}
            className={`flex items-center justify-center gap-1 px-1 py-1.5 rounded-md text-[11px] cursor-pointer ${
              panelMode === 'changes'
                ? 'bg-slate-800 text-violet-300'
                : 'text-slate-500 hover:text-slate-300'
            }`}
          >
            <GitBranch className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{t.gitChangesTab}</span>
          </button>
          <button
            type="button"
            onClick={() => setPanelMode('terminal')}
            className={`flex items-center justify-center gap-1 px-1 py-1.5 rounded-md text-[11px] cursor-pointer ${
              panelMode === 'terminal'
                ? 'bg-slate-800 text-sky-300'
                : 'text-slate-500 hover:text-slate-300'
            }`}
          >
            <TerminalSquare className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{t.terminalTab}</span>
          </button>
          <button
            type="button"
            onClick={() => setPanelMode('serial')}
            className={`flex items-center justify-center gap-1 px-1 py-1.5 rounded-md text-[11px] cursor-pointer ${
              panelMode === 'serial'
                ? 'bg-slate-800 text-emerald-300'
                : 'text-slate-500 hover:text-slate-300'
            }`}
          >
            <Cable className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{t.serialTool}</span>
          </button>
        </div>
        {panelMode === 'serial' && (
          <button
            type="button"
            onClick={onRefreshPorts}
            title={t.rescanPorts}
            className="p-1.5 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        )}
        <button
          type="button"
          onClick={onToggleCollapse}
          title={t.collapseRightPanel}
          className="p-1.5 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
        >
          <PanelRightClose className="w-3.5 h-3.5" />
        </button>
      </div>

      {panelMode === 'serial' ? (
        <>
          <div className="p-3 border-b border-slate-800/80 space-y-2.5">
        <div className="grid grid-cols-3 gap-1.5">
          <select
            value={selectedPort}
            onChange={(e) => setSelectedPort(e.target.value)}
            disabled={serialStatus?.connected}
            className="col-span-2 bg-slate-900 border border-slate-800 rounded-lg px-2 py-1 text-xs text-slate-200 outline-none truncate"
          >
            <option value="">{t.selectPort}</option>
            {serialPorts.map((p) => (
              <option key={p.port_name} value={p.port_name}>
                {p.port_name} {p.description ? `(${p.description})` : ''}
              </option>
            ))}
          </select>
          <select
            value={baudRate}
            onChange={(e) => setBaudRate(Number(e.target.value))}
            disabled={serialStatus?.connected}
            className="bg-slate-900 border border-slate-800 rounded-lg px-1.5 py-1 text-xs text-slate-200 outline-none"
          >
            {[9600, 19200, 38400, 57600, 115200, 460800, 921600].map((b) => (
              <option key={b} value={b}>
                {b}
              </option>
            ))}
          </select>
        </div>

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={busy || (!serialStatus?.connected && !selectedPort)}
            onClick={() => void handleToggleConnect()}
            className={`flex-1 inline-flex items-center justify-center gap-1.5 py-1.5 rounded-lg text-xs font-medium cursor-pointer transition-colors ${
              serialStatus?.connected
                ? 'bg-rose-600/20 border border-rose-500/40 text-rose-300 hover:bg-rose-600/30'
                : 'bg-emerald-600 hover:bg-emerald-500 disabled:opacity-40 text-white'
            }`}
          >
            {serialStatus?.connected ? (
              <>
                <PlugZap className="w-3.5 h-3.5" />
                <span>{t.disconnectPort(serialStatus.port_name)}</span>
              </>
            ) : (
              <>
                <Plug className="w-3.5 h-3.5" />
                <span>{t.connectPort}</span>
              </>
            )}
          </button>

          {serialStatus?.connected && (
            <>
              <button
                type="button"
                onClick={() => void onSetControlLines(false, true)}
                title={t.rstTitle}
                className="px-2 py-1.5 rounded-lg bg-slate-900 hover:bg-slate-800 border border-slate-700 text-[11px] text-slate-300 cursor-pointer"
              >
                RST
              </button>
            </>
          )}
        </div>

        {errorMsg && (
          <div className="text-[11px] text-rose-400 bg-rose-950/50 border border-rose-500/30 rounded-lg px-2 py-1 break-all">
            {errorMsg}
          </div>
        )}
          </div>

          {/* Live Serial Terminal Logs */}
          <div className="flex-1 min-h-0 flex flex-col border-b border-slate-800/80">
        <div className="px-3 py-1.5 bg-slate-900/60 border-b border-slate-800/60 flex items-center justify-between text-[11px] text-slate-300">
          <span className="flex items-center gap-1">
            <Terminal className="w-3 h-3" />
            <span>{t.serialMonitor}</span>
          </span>
          <span>{serialStatus?.connected ? t.serialReady : t.serialDisconnected}</span>
        </div>

        <div className="flex-1 overflow-y-auto p-2.5 bg-slate-950 font-mono text-[11px] space-y-1">
          {!serialStatus || serialStatus.recent_logs.length === 0 ? (
            <div className="text-slate-400 text-center py-8">
              {t.serialEmptyHint}
            </div>
          ) : (
            serialStatus.recent_logs.map((entry, idx) => (
              <div key={idx} className="leading-snug break-all">
                <span className="text-slate-400 mr-1.5">
                  {new Date(entry.timestamp).toLocaleTimeString([], {
                    hour12: false,
                    hour: '2-digit',
                    minute: '2-digit',
                    second: '2-digit',
                  })}
                </span>
                <span
                  className={`mr-1.5 font-semibold ${
                    entry.direction === 'tx'
                      ? 'text-blue-400'
                      : entry.direction === 'rx'
                        ? 'text-emerald-400'
                        : 'text-amber-400'
                  }`}
                >
                  [{entry.direction.toUpperCase()}]
                </span>
                <span className="text-slate-200">{entry.data}</span>
              </div>
            ))
          )}
          <div ref={logEndRef} />
        </div>

        {/* Manual Serial Send */}
        <div className="p-2 bg-slate-900/50 border-t border-slate-800/60 flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => setHexMode((v) => !v)}
            className={`px-1.5 py-1 rounded text-[10px] font-mono border cursor-pointer ${
              hexMode
                ? 'bg-amber-500/20 border-amber-500/40 text-amber-300'
                : 'bg-slate-900 border-slate-700 text-slate-400'
            }`}
          >
            {hexMode ? 'HEX' : 'TXT'}
          </button>
          <input
            type="text"
            value={txInput}
            onChange={(e) => setTxInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void handleSend();
            }}
            disabled={!serialStatus?.connected}
            placeholder={hexMode ? 'AA BB 01...' : t.serialSendPlaceholder}
            className="flex-1 min-w-0 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-xs text-slate-200 placeholder-slate-600 outline-none"
          />
          <button
            type="button"
            disabled={!serialStatus?.connected || !txInput.trim()}
            onClick={() => void handleSend()}
            className="p-1.5 rounded bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white cursor-pointer"
          >
            <Send className="w-3 h-3" />
          </button>
        </div>
          </div>
        </>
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
      ) : panelMode === 'terminal' && workspaceId ? (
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
      <div className="p-3 max-h-56 overflow-y-auto space-y-2">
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
              {a.can_use_serial && (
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
      </div>
    </aside>
  );
};
