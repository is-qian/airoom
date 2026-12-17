import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  CornerDownLeft,
  Eraser,
  Play,
  RotateCcw,
  Square,
  TerminalSquare,
} from 'lucide-react';
import { api } from '../api';
import { getDemoScene } from '../demoData';
import { parseTerminalScreen } from '../terminalScreen';
import { getT, type Lang } from '../i18n';
import type { TerminalStatus } from '../types';

interface ProjectTerminalProps {
  lang: Lang;
  workspaceId: string;
  workspacePath: string;
  roomId?: string | null;
  active: boolean;
  status: TerminalStatus | null;
  output: string;
  onStatusUpdate: (st: TerminalStatus) => void;
  onClearOutput: () => void;
}

export const ProjectTerminal: React.FC<ProjectTerminalProps> = ({
  lang,
  workspaceId,
  workspacePath,
  roomId = null,
  active,
  status,
  output,
  onStatusUpdate,
  onClearOutput,
}) => {
  const t = getT(lang);
  const [cmdInput, setCmdInput] = useState('');
  const [cmdHistory, setCmdHistory] = useState<string[]>([]);
  const [historyIdx, setHistoryIdx] = useState<number>(-1);
  const [focused, setFocused] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const screenRef = useRef<HTMLDivElement>(null);
  const endRef = useRef<HTMLDivElement>(null);
  const autoStartedRef = useRef<Set<string>>(new Set());
  const dimsRef = useRef<{ cols: number; rows: number }>({ cols: 80, rows: 24 });

  const computeDims = () => {
    const el = screenRef.current;
    if (!el) return dimsRef.current;
    const cols = Math.max(30, Math.floor((el.clientWidth - 20) / 7.2));
    const rows = Math.max(10, Math.floor((el.clientHeight - 16) / 18));
    return { cols, rows };
  };

  useEffect(() => {
    if (!active || !workspaceId || getDemoScene()) return;
    let cancelled = false;
    const boot = async () => {
      try {
        const st = await api.getTerminalStatus(workspaceId, roomId);
        if (cancelled) return;
        onStatusUpdate(st);
        if (!st.running && !autoStartedRef.current.has(workspaceId)) {
          autoStartedRef.current.add(workspaceId);
          const { cols, rows } = computeDims();
          const started = await api.startTerminal(workspaceId, cols, rows, roomId);
          if (!cancelled) onStatusUpdate(started);
        }
      } catch (err) {
        if (!cancelled) setErrorMsg(String(err));
      }
    };
    void boot();
    return () => {
      cancelled = true;
    };
  }, [active, workspaceId, roomId]);

  useEffect(() => {
    if (!active || !workspaceId || getDemoScene()) return;
    const el = screenRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const observer = new ResizeObserver(() => {
      const next = computeDims();
      if (
        next.cols === dimsRef.current.cols &&
        next.rows === dimsRef.current.rows
      ) {
        return;
      }
      dimsRef.current = next;
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        if (status?.running) {
          void api.resizeTerminal(workspaceId, next.cols, next.rows).catch(() => {});
        }
      }, 150);
    });
    observer.observe(el);
    return () => {
      if (timer) clearTimeout(timer);
      observer.disconnect();
    };
  }, [active, workspaceId, status?.running]);

  const parsedLines = useMemo(() => parseTerminalScreen(output), [output]);

  useEffect(() => {
    if (active) {
      endRef.current?.scrollIntoView({ behavior: 'auto' });
    }
  }, [parsedLines, active]);

  const sendRaw = async (data: string) => {
    if (!workspaceId || getDemoScene()) return;
    setErrorMsg(null);
    try {
      await api.writeTerminal(workspaceId, data);
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleStart = async () => {
    if (!workspaceId || busy || getDemoScene()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const { cols, rows } = computeDims();
      const st = await api.startTerminal(workspaceId, cols, rows, roomId);
      onStatusUpdate(st);
      screenRef.current?.focus();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRestart = async () => {
    if (!workspaceId || busy || getDemoScene()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      await api.closeTerminal(workspaceId, roomId);
      onClearOutput();
      const { cols, rows } = computeDims();
      const st = await api.startTerminal(workspaceId, cols, rows, roomId);
      onStatusUpdate(st);
      screenRef.current?.focus();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async () => {
    if (!workspaceId || busy || getDemoScene()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const st = await api.closeTerminal(workspaceId, roomId);
      onStatusUpdate(st);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleScreenKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!status?.running || e.nativeEvent.isComposing) return;
    if (e.ctrlKey && e.key.toLowerCase() === 'c') {
      const selected = window.getSelection()?.toString() ?? '';
      if (selected.length > 0) return; // allow copy when text is selected
      e.preventDefault();
      void sendRaw('\x03');
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === 'd') {
      e.preventDefault();
      void sendRaw('\x04');
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      void sendRaw('\x0c');
      return;
    }
    if (e.key === 'Enter') {
      e.preventDefault();
      void sendRaw('\r');
      return;
    }
    if (e.key === 'Backspace') {
      e.preventDefault();
      void sendRaw('\x7f');
      return;
    }
    if (e.key === 'Tab') {
      e.preventDefault();
      void sendRaw('\t');
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      void sendRaw('\x1b');
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      void sendRaw('\x1b[A');
      return;
    }
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      void sendRaw('\x1b[B');
      return;
    }
    if (e.key === 'ArrowRight') {
      e.preventDefault();
      void sendRaw('\x1b[C');
      return;
    }
    if (e.key === 'ArrowLeft') {
      e.preventDefault();
      void sendRaw('\x1b[D');
      return;
    }
    if (e.key === 'Home') {
      e.preventDefault();
      void sendRaw('\x1b[H');
      return;
    }
    if (e.key === 'End') {
      e.preventDefault();
      void sendRaw('\x1b[F');
      return;
    }
    if (e.key === 'Delete') {
      e.preventDefault();
      void sendRaw('\x1b[3~');
      return;
    }
    if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      void sendRaw(e.key);
    }
  };

  const handleRunCommand = async () => {
    const cmd = cmdInput;
    if (!status?.running) {
      await handleStart();
    }
    setCmdInput('');
    setHistoryIdx(-1);
    if (cmd.trim().length > 0) {
      setCmdHistory((prev) => [cmd, ...prev.slice(0, 49)]);
    }
    await sendRaw(`${cmd}\r`);
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col border-b border-slate-800/80">
      {/* Header */}
      <div className="px-3 py-2 bg-slate-900/60 border-b border-slate-800/60 flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0 text-[11px] text-slate-300">
          <TerminalSquare className="w-3.5 h-3.5 text-sky-400 shrink-0" />
          <span
            className="truncate font-mono"
            title={status?.cwd || workspacePath}
          >
            {status?.cwd || workspacePath}
          </span>
        </div>
        <div className="flex items-center gap-1 shrink-0">
          <span
            className={`text-[10px] px-1.5 py-0.5 rounded border ${
              status?.running
                ? 'text-emerald-300 border-emerald-500/30 bg-emerald-500/10'
                : 'text-slate-400 border-slate-700 bg-slate-900'
            }`}
          >
            {status?.running ? t.terminalRunning : t.terminalStopped}
          </span>
          {!status?.running ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleStart()}
              title={t.terminalStart}
              className="p-1 rounded hover:bg-slate-800 text-emerald-400 hover:text-emerald-300 cursor-pointer"
            >
              <Play className="w-3.5 h-3.5" />
            </button>
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleStop()}
              title="Stop"
              className="p-1 rounded hover:bg-slate-800 text-rose-400 hover:text-rose-300 cursor-pointer"
            >
              <Square className="w-3 h-3" />
            </button>
          )}
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleRestart()}
            title={t.terminalRestart}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={onClearOutput}
            title={t.terminalClear}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <Eraser className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {status?.running && status.cwd !== workspacePath && (
        <div className="px-3 py-1.5 bg-violet-950/50 border-b border-violet-500/30 flex items-center justify-between gap-2 text-[11px] text-violet-200">
          <span className="truncate font-mono" title={workspacePath}>
            {workspacePath}
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleRestart()}
            className="px-2 py-0.5 rounded bg-violet-600/40 hover:bg-violet-600/60 text-white text-[10px] shrink-0 cursor-pointer"
          >
            {t.worktreeSwitchTerminalDirBtn}
          </button>
        </div>
      )}

      {errorMsg && (
        <div className="m-2 text-[11px] text-rose-300 bg-rose-950/60 border border-rose-500/40 rounded-lg px-2 py-1 break-all">
          {errorMsg}
        </div>
      )}

      {/* Terminal Screen */}
      <div
        ref={screenRef}
        tabIndex={0}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={handleScreenKeyDown}
        onPaste={(e) => {
          if (!status?.running) return;
          const text = e.clipboardData?.getData('text');
          if (text) {
            e.preventDefault();
            void sendRaw(text);
          }
        }}
        className={`flex-1 min-h-0 overflow-auto p-2.5 bg-slate-950 font-mono text-[11.5px] leading-[18px] text-slate-200 outline-none select-text cursor-text ${
          focused ? 'ring-1 ring-inset ring-sky-500/50' : ''
        }`}
      >
        {parsedLines.map((spans, idx) => (
          <div key={idx} className="whitespace-pre-wrap break-all min-h-[18px]">
            {spans.length === 0 ? (
              ' '
            ) : (
              spans.map((sp, sIdx) => (
                <span
                  key={sIdx}
                  style={{
                    color: sp.fg,
                    fontWeight: sp.bold ? 600 : undefined,
                  }}
                >
                  {sp.text}
                </span>
              ))
            )}
          </div>
        ))}
        <div ref={endRef} />
      </div>

      {/* Bottom Command Input + Ctrl+C */}
      <div className="p-2 bg-slate-900/50 border-t border-slate-800/60 flex items-center gap-1.5">
        <button
          type="button"
          disabled={!status?.running}
          onClick={() => void sendRaw('\x03')}
          title="Ctrl+C"
          className="px-1.5 py-1 rounded text-[10px] font-mono border border-slate-700 bg-slate-900 hover:bg-slate-800 disabled:opacity-40 text-amber-300 cursor-pointer shrink-0"
        >
          ^C
        </button>
        <input
          type="text"
          value={cmdInput}
          onChange={(e) => setCmdInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void handleRunCommand();
            } else if (e.key === 'ArrowUp' && cmdHistory.length > 0) {
              e.preventDefault();
              const nextIdx = Math.min(cmdHistory.length - 1, historyIdx + 1);
              setHistoryIdx(nextIdx);
              setCmdInput(cmdHistory[nextIdx]);
            } else if (e.key === 'ArrowDown' && historyIdx >= 0) {
              e.preventDefault();
              const nextIdx = historyIdx - 1;
              setHistoryIdx(nextIdx);
              setCmdInput(nextIdx >= 0 ? cmdHistory[nextIdx] : '');
            }
          }}
          placeholder={t.terminalInputPlaceholder}
          className="flex-1 min-w-0 bg-slate-950 border border-slate-800 focus:border-sky-500/60 rounded px-2 py-1 text-xs font-mono text-slate-200 placeholder-slate-500 outline-none"
        />
        <button
          type="button"
          onClick={() => void handleRunCommand()}
          className="p-1.5 rounded bg-sky-600 hover:bg-sky-500 text-white cursor-pointer shrink-0"
        >
          <CornerDownLeft className="w-3 h-3" />
        </button>
      </div>
    </div>
  );
};
