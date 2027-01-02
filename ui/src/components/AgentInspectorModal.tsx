import React, { useCallback, useEffect, useState } from 'react';
import {
  Activity,
  AlertCircle,
  Brain,
  CheckCircle2,
  Clock,
  Cpu,
  FileText,
  Layers,
  RefreshCw,
  ShieldCheck,
  Square,
  Terminal,
  Trash2,
  Wrench,
  X,
} from 'lucide-react';
import { api } from '../api';
import { getDemoScene } from '../demoData';
import { getT, type Lang } from '../i18n';
import type { Agent, AgentTurnTrace, Room, RoomAgentStats } from '../types';

export function formatTokenCount(n: number): string {
  if (n >= 1_000_000) {
    return `${(n / 1_000_000).toFixed(1)}M`;
  }
  if (n >= 1_000) {
    return `${(n / 1_000).toFixed(1)}k`;
  }
  return String(n);
}

/** Aggregate an AI employee's context & token consumption across all rooms (DM + groups). */
export function aggregateAgentStats(
  roomAgentStats: RoomAgentStats[],
  agentId: string,
  dmRoomId?: string,
): RoomAgentStats | undefined {
  const entries = roomAgentStats.filter((s) => s.agent_id === agentId);
  if (entries.length === 0) return undefined;

  const parseTs = (iso: string) => {
    const t = Date.parse(iso);
    return Number.isFinite(t) ? t : 0;
  };

  const dmStats = dmRoomId ? entries.find((s) => s.room_id === dmRoomId) : undefined;
  let latestActive: RoomAgentStats | undefined;
  let latestActiveTs = -1;
  let latestAny: RoomAgentStats = entries[0];
  let latestAnyTs = parseTs(entries[0].updated_at);
  let totalTokensConsumed = 0;
  let totalTurnCount = 0;
  let maxContextWindow = 0;

  for (const s of entries) {
    totalTokensConsumed += s.total_tokens_consumed;
    totalTurnCount += s.turn_count;
    if (s.context_window > maxContextWindow) {
      maxContextWindow = s.context_window;
    }
    const ts = parseTs(s.updated_at);
    if (ts >= latestAnyTs) {
      latestAny = s;
      latestAnyTs = ts;
    }
    if (s.turn_count > 0 && ts >= latestActiveTs) {
      latestActive = s;
      latestActiveTs = ts;
    }
  }

  const contextSource = latestActive ?? dmStats ?? latestAny;
  return {
    room_id: dmRoomId ?? contextSource.room_id,
    agent_id: agentId,
    last_context_tokens: contextSource.last_context_tokens,
    context_window: contextSource.context_window || maxContextWindow,
    total_tokens_consumed: totalTokensConsumed,
    turn_count: totalTurnCount,
    is_estimated: contextSource.is_estimated,
    updated_at: latestAny.updated_at,
  };
}

interface AgentInspectorModalProps {
  lang: Lang;
  workspaceId: string;
  agent: Agent;
  rooms: Room[];
  currentRoomId: string | null;
  focusMessageId?: string | null;
  roomStats?: RoomAgentStats | null;
  onOpenMemory?: (agent: Agent) => void;
  onClose: () => void;
}

export const AgentInspectorModal: React.FC<AgentInspectorModalProps> = ({
  lang,
  workspaceId,
  agent,
  rooms,
  currentRoomId,
  focusMessageId,
  roomStats,
  onOpenMemory,
  onClose,
}) => {
  const t = getT(lang);
  const [traces, setTraces] = useState<AgentTurnTrace[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [tab, setTab] = useState<'trace' | 'context'>('trace');
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [stoppingIds, setStoppingIds] = useState<Record<string, boolean>>({});
  const [clearingAll, setClearingAll] = useState(false);

  const loadTraces = useCallback(
    async (silent = false) => {
      if (getDemoScene()) {
        setTraces([]);
        setLoading(false);
        return;
      }
      if (!silent) {
        setLoading(true);
        setError(null);
      }
      try {
        const list = await api.listAgentTraces(workspaceId, agent.id, null, 25);
        setTraces(list);
        if (list.length > 0) {
          const byMsg = focusMessageId
            ? list.find((tr) => tr.message_id === focusMessageId)
            : undefined;
          const byRoom = currentRoomId
            ? list.find((tr) => tr.room_id === currentRoomId)
            : undefined;
          const pick = byMsg ?? byRoom ?? list[0];
          setSelectedId((prev) => (prev && list.some((x) => x.id === prev) ? prev : pick.id));
        } else {
          setSelectedId(null);
        }
      } catch (err) {
        if (!silent) {
          setError(String(err));
        }
      } finally {
        if (!silent) {
          setLoading(false);
        }
      }
    },
    [workspaceId, agent.id, currentRoomId, focusMessageId],
  );

  useEffect(() => {
    void loadTraces(false);
  }, [loadTraces]);

  const hasRunningTrace = traces.some((tr) => tr.status === 'running');
  useEffect(() => {
    if (!hasRunningTrace || getDemoScene()) return;
    const timer = window.setInterval(() => {
      void loadTraces(true);
    }, 1500);
    return () => window.clearInterval(timer);
  }, [hasRunningTrace, loadTraces]);

  const handleStopTrace = async (traceId: string) => {
    setStoppingIds((prev) => ({ ...prev, [traceId]: true }));
    setError(null);
    try {
      await api.cancelAgentTrace(workspaceId, agent.id, traceId);
      await loadTraces(true);
    } catch (err) {
      setError(String(err));
    } finally {
      setStoppingIds((prev) => {
        const next = { ...prev };
        delete next[traceId];
        return next;
      });
    }
  };

  const handleDeleteTrace = async (traceId: string) => {
    setError(null);
    try {
      await api.clearAgentTraces(workspaceId, agent.id, traceId);
      setTraces((prev) => {
        const remaining = prev.filter((tr) => tr.id !== traceId);
        setSelectedId((cur) =>
          cur === traceId ? (remaining[0]?.id ?? null) : cur,
        );
        return remaining;
      });
    } catch (err) {
      setError(String(err));
    }
  };

  const handleClearAllTraces = async () => {
    setClearingAll(true);
    setError(null);
    try {
      await api.clearAgentTraces(workspaceId, agent.id, null);
      setTraces([]);
      setSelectedId(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setClearingAll(false);
    }
  };

  const activeTrace = traces.find((tr) => tr.id === selectedId) ?? traces[0] ?? null;
  const contextTokens = activeTrace?.usage.last_context_tokens ?? activeTrace?.usage.input_tokens ?? 0;
  const ctxPct =
    activeTrace && activeTrace.usage.context_window > 0
      ? Math.min(
          100,
          (contextTokens / activeTrace.usage.context_window) * 100,
        )
      : 0;

  return (
    <div
      className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-4xl h-[86vh] flex flex-col rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="px-4 py-3 border-b border-slate-800 flex items-center justify-between gap-3 shrink-0 bg-slate-950/60">
          <div className="flex items-center gap-2.5 min-w-0">
            <span
              className="w-9 h-9 rounded-xl flex items-center justify-center text-lg shrink-0"
              style={{
                backgroundColor: `${agent.color}28`,
                border: `1.5px solid ${agent.color}77`,
              }}
            >
              {agent.avatar}
            </span>
            <div className="min-w-0">
              <h2 className="text-sm font-semibold text-white truncate">
                {t.inspectorTitle(agent.name)}
              </h2>
              <div className="text-[11px] text-slate-300 flex items-center gap-2 truncate">
                <span>{agent.role}</span>
                <span>·</span>
                <span className="font-mono text-blue-300">{agent.model || 'default'}</span>
                {roomStats && roomStats.turn_count > 0 && (
                  <>
                    <span>·</span>
                    <span className="font-mono text-emerald-300">
                      {roomStats.is_estimated ? '~' : ''}
                      {formatTokenCount(roomStats.total_tokens_consumed)} total ({roomStats.turn_count} turns)
                    </span>
                  </>
                )}
              </div>
            </div>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            {onOpenMemory && (
              <button
                type="button"
                onClick={() => onOpenMemory(agent)}
                title={t.memoryTitle(agent.name)}
                className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-violet-600/20 hover:bg-violet-600/35 border border-violet-500/40 text-xs text-violet-200 cursor-pointer transition-colors"
              >
                <Brain className="w-3.5 h-3.5" />
                <span>{t.memoryOpenBtn}</span>
              </button>
            )}
            <button
              type="button"
              onClick={() => void loadTraces(false)}
              title={t.inspectorRefresh}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
              <span>{t.inspectorRefresh}</span>
            </button>
            {traces.length > 0 && (
              <button
                type="button"
                disabled={clearingAll}
                onClick={() => void handleClearAllTraces()}
                title={t.inspectorClearAll}
                className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/35 text-xs text-rose-200 disabled:opacity-40 cursor-pointer transition-colors"
              >
                <Trash2 className="w-3.5 h-3.5" />
                <span>{t.inspectorClearAll}</span>
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              className="p-1.5 rounded-lg text-slate-300 hover:text-white hover:bg-slate-800 cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Turn Selector Strip */}
        {traces.length > 0 && (
          <div className="px-4 py-2 border-b border-slate-800/80 bg-slate-950/30 flex items-center gap-2 overflow-x-auto shrink-0">
            <span className="text-[11px] text-slate-400 shrink-0">{t.inspectorTurnsTitle}:</span>
            {traces.map((tr) => {
              const selected = activeTrace?.id === tr.id;
              const roomName = rooms.find((r) => r.id === tr.room_id)?.name ?? tr.room_id;
              const isStopping = Boolean(stoppingIds[tr.id]);
              return (
                <div
                  key={tr.id}
                  onClick={() => setSelectedId(tr.id)}
                  role="button"
                  tabIndex={0}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      setSelectedId(tr.id);
                    }
                  }}
                  className={`px-2 py-1 rounded-lg text-[11px] border flex items-center gap-1.5 shrink-0 cursor-pointer transition-colors ${
                    selected
                      ? 'bg-blue-600/25 border-blue-500/60 text-blue-200 font-medium'
                      : 'bg-slate-950 border-slate-800 text-slate-300 hover:border-slate-600'
                  }`}
                >
                  <span
                    className={`w-1.5 h-1.5 rounded-full ${
                      tr.status === 'error' || tr.status === 'canceled'
                        ? 'bg-rose-400'
                        : tr.status === 'running'
                          ? 'bg-amber-400 animate-pulse'
                          : 'bg-emerald-400'
                    }`}
                  />
                  <span className="truncate max-w-[110px]">{roomName}</span>
                  <span className="text-slate-400 font-mono">
                    {new Date(tr.created_at).toLocaleTimeString([], {
                      hour12: false,
                      hour: '2-digit',
                      minute: '2-digit',
                      second: '2-digit',
                    })}
                  </span>
                  {tr.status === 'running' && (
                    <button
                      type="button"
                      disabled={isStopping}
                      onClick={(e) => {
                        e.stopPropagation();
                        void handleStopTrace(tr.id);
                      }}
                      title={t.inspectorStopTurn}
                      className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-rose-500/20 hover:bg-rose-500/35 border border-rose-500/40 text-[10px] text-rose-200 disabled:opacity-50 cursor-pointer"
                    >
                      <Square className="w-2.5 h-2.5 fill-current" />
                      <span>{isStopping ? t.inspectorStoppingTurn : t.inspectorStopTurn}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleDeleteTrace(tr.id);
                    }}
                    title={t.inspectorClearTurn}
                    className="p-0.5 rounded text-slate-400 hover:text-rose-300 hover:bg-slate-800/80 cursor-pointer"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </div>
              );
            })}
          </div>
        )}

        {/* Body */}
        <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
          {error && (
            <div className="m-4 p-3 rounded-xl bg-rose-950/60 border border-rose-500/40 text-xs text-rose-200">
              {error}
            </div>
          )}

          {!loading && !activeTrace ? (
            <div className="flex-1 flex items-center justify-center text-sm text-slate-400 p-8 text-center">
              {t.inspectorNoTraces}
            </div>
          ) : activeTrace ? (
            <>
              {/* Metrics Row */}
              <div className="p-4 grid grid-cols-3 gap-3 border-b border-slate-800/80 shrink-0">
                <div className="p-3 rounded-xl bg-slate-950/80 border border-slate-800 space-y-1.5">
                  <div className="flex items-center justify-between text-[11px] text-slate-400">
                    <span className="flex items-center gap-1">
                      <Layers className="w-3.5 h-3.5 text-blue-400" />
                      {t.inspectorContextUsed}
                    </span>
                    <span className="font-mono text-blue-300">{ctxPct.toFixed(1)}%</span>
                  </div>
                  <div className="text-sm font-semibold font-mono text-white">
                    {activeTrace.usage.is_estimated ? '~' : ''}
                    {formatTokenCount(contextTokens)} /{' '}
                    {formatTokenCount(activeTrace.usage.context_window)}
                  </div>
                  <div className="w-full h-1.5 rounded-full bg-slate-800 overflow-hidden">
                    <div
                      className="h-full bg-gradient-to-r from-blue-500 to-cyan-400 rounded-full"
                      style={{ width: `${Math.max(2, ctxPct)}%` }}
                    />
                  </div>
                </div>

                <div className="p-3 rounded-xl bg-slate-950/80 border border-slate-800 space-y-1">
                  <div className="flex items-center justify-between text-[11px] text-slate-400">
                    <span className="flex items-center gap-1">
                      <Cpu className="w-3.5 h-3.5 text-emerald-400" />
                      {t.inspectorTokensConsumed}
                    </span>
                    <span
                      title={activeTrace.usage.is_estimated ? t.inspectorEstimatedHint : undefined}
                      className={`text-[10px] px-1.5 py-0.5 rounded border ${
                        activeTrace.usage.is_estimated
                          ? 'bg-amber-500/10 border-amber-500/30 text-amber-300'
                          : 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                      }`}
                    >
                      {activeTrace.usage.is_estimated
                        ? t.inspectorEstimatedBadge
                        : t.inspectorExactBadge}
                    </span>
                  </div>
                  <div className="text-sm font-semibold font-mono text-white">
                    {activeTrace.usage.is_estimated ? '~' : ''}
                    {activeTrace.usage.total_tokens.toLocaleString()} tok
                  </div>
                  <div className="text-[11px] font-mono text-slate-300 flex flex-wrap gap-2">
                    <span>
                      {t.inspectorInputLabel}: {activeTrace.usage.input_tokens.toLocaleString()}
                    </span>
                    <span>
                      {t.inspectorOutputLabel}: {activeTrace.usage.output_tokens.toLocaleString()}
                    </span>
                    {activeTrace.usage.cached_input_tokens > 0 && (
                      <span className="text-cyan-300">
                        {t.inspectorCachedLabel(
                          activeTrace.usage.cached_input_tokens.toLocaleString(),
                        )}
                      </span>
                    )}
                  </div>
                </div>

                <div className="p-3 rounded-xl bg-slate-950/80 border border-slate-800 space-y-1">
                  <div className="flex items-center justify-between text-[11px] text-slate-400 gap-2">
                    <span className="flex items-center gap-1">
                      <Clock className="w-3.5 h-3.5 text-amber-400" />
                      {t.inspectorDuration}
                    </span>
                    <div className="flex items-center gap-1.5">
                      {activeTrace.status === 'running' && (
                        <button
                          type="button"
                          disabled={Boolean(stoppingIds[activeTrace.id])}
                          onClick={() => void handleStopTrace(activeTrace.id)}
                          className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-rose-500/20 hover:bg-rose-500/35 border border-rose-500/45 text-[10px] font-medium text-rose-200 disabled:opacity-50 cursor-pointer"
                        >
                          <Square className="w-2.5 h-2.5 fill-current" />
                          <span>
                            {stoppingIds[activeTrace.id]
                              ? t.inspectorStoppingTurn
                              : t.inspectorStopTurn}
                          </span>
                        </button>
                      )}
                      <span className="text-[10px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-200 font-mono">
                        {activeTrace.status}
                      </span>
                    </div>
                  </div>
                  <div className="text-sm font-semibold font-mono text-white">
                    {(activeTrace.duration_ms / 1000).toFixed(2)}s
                  </div>
                  <div className="text-[11px] text-slate-300 truncate font-mono">
                    {activeTrace.provider_kind} · {activeTrace.model || 'default'}
                  </div>
                </div>
              </div>

              {/* Tabs */}
              <div className="px-4 pt-2 border-b border-slate-800 flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => setTab('trace')}
                  className={`px-3 py-1.5 text-xs font-medium border-b-2 transition-colors cursor-pointer flex items-center gap-1.5 ${
                    tab === 'trace'
                      ? 'border-blue-500 text-blue-300'
                      : 'border-transparent text-slate-400 hover:text-slate-200'
                  }`}
                >
                  <Activity className="w-3.5 h-3.5" />
                  <span>
                    {t.inspectorTabTrace} ({activeTrace.steps.length})
                  </span>
                </button>
                <button
                  type="button"
                  onClick={() => setTab('context')}
                  className={`px-3 py-1.5 text-xs font-medium border-b-2 transition-colors cursor-pointer flex items-center gap-1.5 ${
                    tab === 'context'
                      ? 'border-blue-500 text-blue-300'
                      : 'border-transparent text-slate-400 hover:text-slate-200'
                  }`}
                >
                  <FileText className="w-3.5 h-3.5" />
                  <span>
                    {t.inspectorTabContext} ({activeTrace.context_messages.length})
                  </span>
                </button>
              </div>

              {/* Tab Content */}
              <div className="flex-1 overflow-y-auto p-4 space-y-2.5">
                {tab === 'trace' ? (
                  <>
                    {activeTrace.cli_command && (
                      <div className="p-2.5 rounded-xl bg-slate-950 border border-slate-800 text-xs space-y-1">
                        <div className="text-[11px] text-slate-400 font-medium">
                          {t.inspectorCliCommandLabel}
                        </div>
                        <code className="block font-mono text-[11px] text-blue-300 break-all">
                          {activeTrace.cli_command}
                        </code>
                      </div>
                    )}

                    {activeTrace.steps.map((step, i) => (
                      <div
                        key={i}
                        className="p-3 rounded-xl bg-slate-950/90 border border-slate-800 space-y-1.5 text-xs"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-2 font-medium text-slate-100">
                            <StepIcon kind={step.kind} status={step.status} />
                            <span>{step.title}</span>
                          </div>
                          <div className="flex items-center gap-2 text-[10px] font-mono text-slate-400">
                            <span>
                              {new Date(step.timestamp).toLocaleTimeString([], {
                                hour12: false,
                                hour: '2-digit',
                                minute: '2-digit',
                                second: '2-digit',
                              })}
                            </span>
                            <span className="px-1.5 py-0.5 rounded bg-slate-800 text-slate-300">
                              {step.kind}
                            </span>
                          </div>
                        </div>
                        {step.detail && (
                          <pre className="p-2.5 rounded-lg bg-slate-900 border border-slate-800/80 text-[11px] font-mono text-slate-200 whitespace-pre-wrap break-words max-h-60 overflow-y-auto">
                            {step.detail}
                          </pre>
                        )}
                      </div>
                    ))}

                    {activeTrace.stderr_log.trim() && (
                      <div className="p-3 rounded-xl bg-rose-950/30 border border-rose-500/30 space-y-1.5 text-xs">
                        <div className="text-[11px] font-medium text-rose-300">
                          {t.inspectorStderrLabel}
                        </div>
                        <pre className="p-2 rounded bg-slate-950 text-[11px] font-mono text-rose-200 whitespace-pre-wrap break-all max-h-48 overflow-y-auto">
                          {activeTrace.stderr_log}
                        </pre>
                      </div>
                    )}
                  </>
                ) : (
                  activeTrace.context_messages.map((ctxMsg, idx) => (
                    <div
                      key={idx}
                      className="p-3 rounded-xl bg-slate-950/90 border border-slate-800 space-y-2 text-xs"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <span
                            className={`px-2 py-0.5 rounded text-[11px] font-mono font-semibold ${
                              ctxMsg.role === 'system'
                                ? 'bg-purple-500/20 text-purple-300 border border-purple-500/30'
                                : ctxMsg.role === 'assistant'
                                  ? 'bg-emerald-500/20 text-emerald-300 border border-emerald-500/30'
                                  : ctxMsg.role === 'tool'
                                    ? 'bg-amber-500/20 text-amber-300 border border-amber-500/30'
                                    : 'bg-blue-500/20 text-blue-300 border border-blue-500/30'
                            }`}
                          >
                            {ctxMsg.role}
                          </span>
                          {ctxMsg.image_names.map((img, j) => (
                            <span
                              key={j}
                              className="px-1.5 py-0.5 rounded bg-slate-800 text-[10px] text-cyan-300 font-mono"
                            >
                              🖼 {img}
                            </span>
                          ))}
                        </div>
                        <span className="text-[11px] font-mono text-slate-400">
                          ~{ctxMsg.estimated_tokens} tok
                        </span>
                      </div>
                      {ctxMsg.tool_calls_summary && (
                        <div className="text-[11px] font-mono text-amber-300 bg-amber-950/30 border border-amber-500/20 rounded px-2 py-1 break-all">
                          tool_calls: {ctxMsg.tool_calls_summary}
                        </div>
                      )}
                      <pre className="p-2.5 rounded-lg bg-slate-900 border border-slate-800/80 text-[11px] font-mono text-slate-200 whitespace-pre-wrap break-words max-h-72 overflow-y-auto">
                        {ctxMsg.content || '(empty)'}
                      </pre>
                    </div>
                  ))
                )}
              </div>
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
};

const StepIcon: React.FC<{ kind: string; status: string }> = ({ kind, status }) => {
  if (status === 'error' || kind === 'error') {
    return <AlertCircle className="w-3.5 h-3.5 text-rose-400 shrink-0" />;
  }
  switch (kind) {
    case 'reasoning':
      return <Brain className="w-3.5 h-3.5 text-purple-400 shrink-0" />;
    case 'tool_call':
      return <Wrench className="w-3.5 h-3.5 text-amber-400 shrink-0" />;
    case 'approval':
      return <ShieldCheck className="w-3.5 h-3.5 text-emerald-400 shrink-0" />;
    case 'cli_command':
      return <Terminal className="w-3.5 h-3.5 text-blue-400 shrink-0" />;
    case 'context_built':
      return <Layers className="w-3.5 h-3.5 text-cyan-400 shrink-0" />;
    default:
      return <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400 shrink-0" />;
  }
};
