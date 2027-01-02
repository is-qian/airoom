import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  BookOpen,
  Brain,
  Check,
  Clock,
  Code2,
  Eye,
  FileText,
  History,
  Layers,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../api';
import {
  computeIdleAge,
  countMemoryCategories,
  filterMemoryEntries,
  formatByteSize,
  indexBudgetStatus,
  parseSourceIdsInput,
  sessionContextStatus,
  type MemoryFilter,
} from '../agentMemory';
import { getDemoScene } from '../demoData';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  AgentMemoryEntry,
  AgentMemoryOverview,
  MemoryConsolidationReport,
} from '../types';
import { formatTokenCount } from './AgentInspectorModal';
import { MarkdownText } from './MarkdownText';

interface AgentMemoryModalProps {
  lang: Lang;
  workspaceId: string;
  agent: Agent;
  onClose: () => void;
}

const DEFAULT_INDEX_TEMPLATE =
  '# 记忆索引\n\n每行一条：大意 + 指向细节文件或消息 id。保持简短，过时的条目直接改掉或删掉。\n\n';

function stripFrontMatter(raw: string): { meta: [string, string][]; body: string } {
  if (!raw.startsWith('---\n')) return { meta: [], body: raw };
  const end = raw.indexOf('\n---', 4);
  if (end === -1) return { meta: [], body: raw };
  const header = raw.slice(4, end);
  const meta: [string, string][] = [];
  for (const line of header.split('\n')) {
    const idx = line.indexOf(':');
    if (idx > 0) {
      meta.push([line.slice(0, idx).trim(), line.slice(idx + 1).trim()]);
    }
  }
  const rest = raw.slice(end + 4).replace(/^-*\n+/, '');
  return { meta, body: rest };
}

export const AgentMemoryModal: React.FC<AgentMemoryModalProps> = ({
  lang,
  workspaceId,
  agent,
  onClose,
}) => {
  const t = getT(lang);
  const [overview, setOverview] = useState<AgentMemoryOverview | null>(null);
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<MemoryFilter>('all');
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [fileContent, setFileContent] = useState<string>('');
  const [fileLoading, setFileLoading] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // View / Edit / Delete state
  const [viewMode, setViewMode] = useState<'preview' | 'raw'>('preview');
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState('');
  const [saving, setSaving] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  // Create Note form state
  const [creating, setCreating] = useState(false);
  const [noteTitle, setNoteTitle] = useState('');
  const [noteKind, setNoteKind] = useState<'decision' | 'fact' | 'preference' | 'lesson' | 'todo'>('decision');
  const [noteSources, setNoteSources] = useState('');
  const [noteBody, setNoteBody] = useState('');

  // Consolidation & session reset state
  const [consolidateMode, setConsolidateMode] = useState<'auto' | 'rule' | 'llm'>('auto');
  const [consolidating, setConsolidating] = useState(false);
  const [lastReport, setLastReport] = useState<MemoryConsolidationReport | null>(null);
  const [resettingRoom, setResettingRoom] = useState<string | null>(null);

  const loadOverview = useCallback(
    async (searchText: string, preferredPath?: string | null) => {
      if (getDemoScene()) {
        setOverview({
          dir: `.airoom/memory/${agent.id}`,
          index_chars: 0,
          index_budget: 4000,
          entries: [],
          pending_episodes: [],
          sessions: [],
          consolidations: [],
          llm_available: false,
        });
        setLoading(false);
        return;
      }
      setLoading(true);
      setError(null);
      try {
        const data = await api.getAgentMemory(workspaceId, agent.id, searchText.trim(), 150);
        setOverview(data);
        setSelectedPath((prev) => {
          if (preferredPath && data.entries.some((e) => e.path === preferredPath)) {
            return preferredPath;
          }
          if (prev && data.entries.some((e) => e.path === prev)) {
            return prev;
          }
          return data.entries[0]?.path ?? null;
        });
      } catch (err) {
        setError(String(err));
      } finally {
        setLoading(false);
      }
    },
    [workspaceId, agent.id],
  );

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadOverview(query);
    }, query ? 200 : 0);
    return () => window.clearTimeout(timer);
  }, [query, loadOverview]);

  const loadFile = useCallback(
    async (path: string) => {
      if (getDemoScene()) return;
      setFileLoading(true);
      setError(null);
      setConfirmDelete(false);
      try {
        const res = await api.readAgentMemoryFile(workspaceId, agent.id, path);
        setFileContent(res.content);
        setDraft(res.content);
      } catch (err) {
        setError(String(err));
        setFileContent('');
      } finally {
        setFileLoading(false);
      }
    },
    [workspaceId, agent.id],
  );

  useEffect(() => {
    if (!selectedPath || filter === 'sessions' || creating) return;
    setEditing(false);
    void loadFile(selectedPath);
  }, [selectedPath, filter, creating, loadFile]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (editing) {
        setEditing(false);
        setDraft(fileContent);
      } else if (creating) {
        setCreating(false);
      } else {
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [editing, creating, fileContent, onClose]);

  const entries = overview?.entries ?? [];
  const pendingEpisodes = overview?.pending_episodes ?? [];
  const sessions = overview?.sessions ?? [];
  const consolidations = overview?.consolidations ?? [];

  const counts = useMemo(
    () => countMemoryCategories(entries, pendingEpisodes),
    [entries, pendingEpisodes],
  );
  const filteredEntries = useMemo(
    () => filterMemoryEntries(entries, filter),
    [entries, filter],
  );
  const selectedEntry = useMemo(
    () => entries.find((e) => e.path === selectedPath) ?? null,
    [entries, selectedPath],
  );
  const budgetInfo = useMemo(
    () => indexBudgetStatus(overview?.index_chars ?? 0, overview?.index_budget ?? 4000),
    [overview?.index_chars, overview?.index_budget],
  );

  const kindLabel = (kind?: string | null): string => {
    switch (kind) {
      case 'decision':
        return t.memoryKindDecision;
      case 'fact':
        return t.memoryKindFact;
      case 'preference':
        return t.memoryKindPreference;
      case 'lesson':
        return t.memoryKindLesson;
      case 'todo':
        return t.memoryKindTodo;
      case 'consolidated':
        return t.memoryKindConsolidated;
      default:
        return kind ?? '';
    }
  };

  const handleSaveEdit = async () => {
    if (!selectedPath) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      await api.writeAgentMemoryFile(workspaceId, agent.id, selectedPath, draft);
      setFileContent(draft);
      setEditing(false);
      await loadOverview(query, selectedPath);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleDeleteFile = async () => {
    if (!selectedPath) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const removed = selectedPath;
      await api.deleteAgentMemoryFile(workspaceId, agent.id, removed);
      setConfirmDelete(false);
      setEditing(false);
      setSelectedPath(null);
      setFileContent('');
      await loadOverview(query, null);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleCreateNote = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!noteTitle.trim() || !noteBody.trim()) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const res = await api.createAgentMemoryNote(workspaceId, agent.id, {
        title: noteTitle.trim(),
        content: noteBody.trim(),
        kind: noteKind,
        source_message_ids: parseSourceIdsInput(noteSources),
      });
      setCreating(false);
      setNoteTitle('');
      setNoteSources('');
      setNoteBody('');
      if (filter === 'sessions' || filter === 'episode' || filter === 'index') {
        setFilter('all');
      }
      await loadOverview(query, res.path);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleCreateIndex = async () => {
    setSaving(true);
    setError(null);
    try {
      await api.writeAgentMemoryFile(workspaceId, agent.id, 'MEMORY.md', DEFAULT_INDEX_TEMPLATE);
      setCreating(false);
      setFilter('all');
      await loadOverview(query, 'MEMORY.md');
      setEditing(true);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleConsolidate = async () => {
    setConsolidating(true);
    setError(null);
    setNotice(null);
    try {
      const report = await api.consolidateAgentMemory(workspaceId, agent.id, consolidateMode);
      setLastReport(report);
      setNotice(
        report.fallback_reason
          ? `${report.summary} (fallback: ${report.fallback_reason})`
          : report.summary,
      );
      const jumpPath = report.notes_written[0] ?? null;
      if (jumpPath) {
        setCreating(false);
        if (filter === 'sessions') setFilter('all');
      }
      await loadOverview(query, jumpPath);
    } catch (err) {
      setError(String(err));
    } finally {
      setConsolidating(false);
    }
  };

  const handleResetSession = async (roomId: string | null) => {
    const key = roomId ?? '__all__';
    setResettingRoom(key);
    setError(null);
    setNotice(null);
    try {
      const res = await api.resetAgentMemorySessions(workspaceId, agent.id, roomId);
      setNotice(t.memorySessionResetDone(res.cleared, res.flushed_episodes.length));
      await loadOverview(query);
    } catch (err) {
      setError(String(err));
    } finally {
      setResettingRoom(null);
    }
  };

  const jumpToFile = (path: string) => {
    setCreating(false);
    setEditing(false);
    setFilter('all');
    setSelectedPath(path);
  };

  const parsedPreview = useMemo(() => stripFrontMatter(fileContent), [fileContent]);

  return (
    <div
      className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-5xl h-[86vh] flex flex-col rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="px-4 py-3 border-b border-slate-800 flex flex-wrap items-center justify-between gap-3 shrink-0 bg-slate-950/60">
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
              <h2 className="text-sm font-semibold text-white truncate flex items-center gap-1.5">
                <Brain className="w-4 h-4 text-violet-400 shrink-0" />
                <span>{t.memoryTitle(agent.name)}</span>
              </h2>
              <div
                className="text-[11px] text-slate-400 font-mono truncate"
                title={overview?.dir ? `${t.memoryDirHint}: ${overview.dir}` : t.memoryDirHint}
              >
                {overview?.dir ?? `.airoom/memory/${agent.id}`}
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0 flex-wrap">
            {counts.pendingEpisodes > 0 && (
              <span className="text-[11px] px-2 py-0.5 rounded-full bg-amber-500/15 border border-amber-500/35 text-amber-300 font-medium">
                {t.memoryPendingBadge(counts.pendingEpisodes)}
              </span>
            )}
            {overview?.llm_available && (
              <select
                value={consolidateMode}
                onChange={(e) => setConsolidateMode(e.target.value as 'auto' | 'rule' | 'llm')}
                className="bg-slate-950 border border-slate-700 rounded-lg px-2 py-1 text-xs text-slate-200 outline-none cursor-pointer"
              >
                <option value="auto">{t.memoryModeAuto}</option>
                <option value="rule">{t.memoryModeRule}</option>
                <option value="llm">{t.memoryModeLlm}</option>
              </select>
            )}
            <button
              type="button"
              disabled={consolidating || counts.pendingEpisodes === 0}
              onClick={() => void handleConsolidate()}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-violet-600/25 hover:bg-violet-600/40 border border-violet-500/45 text-xs font-medium text-violet-200 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer transition-colors"
            >
              <Sparkles className={`w-3.5 h-3.5 ${consolidating ? 'animate-spin' : ''}`} />
              <span>{consolidating ? t.memoryConsolidatingBtn : t.memoryConsolidateBtn}</span>
            </button>
            <button
              type="button"
              onClick={() => void loadOverview(query, selectedPath)}
              title={t.inspectorRefresh}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
              <span>{t.inspectorRefresh}</span>
            </button>
            <button
              type="button"
              onClick={onClose}
              className="p-1.5 rounded-lg text-slate-300 hover:text-white hover:bg-slate-800 cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Status banners */}
        {error && (
          <div className="mx-4 mt-3 p-2.5 rounded-xl bg-rose-950/60 border border-rose-500/40 text-xs text-rose-200 flex items-center justify-between gap-2 shrink-0">
            <span className="break-words">{error}</span>
            <button
              type="button"
              onClick={() => setError(null)}
              className="text-rose-300 hover:text-white cursor-pointer"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}
        {notice && (
          <div className="mx-4 mt-3 p-2.5 rounded-xl bg-emerald-950/50 border border-emerald-500/35 text-xs text-emerald-200 flex items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              <Check className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
              <span className="break-words">{notice}</span>
              {lastReport && lastReport.notes_written.length > 0 && (
                <button
                  type="button"
                  onClick={() => jumpToFile(lastReport.notes_written[0])}
                  className="underline text-emerald-300 hover:text-white font-mono text-[11px] cursor-pointer"
                >
                  {lastReport.notes_written[0]}
                </button>
              )}
            </div>
            <button
              type="button"
              onClick={() => setNotice(null)}
              className="text-emerald-300 hover:text-white cursor-pointer shrink-0"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        {/* Body: 2 columns */}
        <div className="flex-1 min-h-0 flex overflow-hidden">
          {/* Left rail: search, filters, list */}
          <div className="w-72 sm:w-80 border-r border-slate-800 flex flex-col shrink-0 bg-slate-950/35">
            {/* Search */}
            <div className="p-3 border-b border-slate-800/80 space-y-2.5">
              <div className="relative">
                <Search className="w-3.5 h-3.5 text-slate-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder={t.memorySearchPlaceholder}
                  className="w-full pl-8 pr-7 py-1.5 rounded-lg bg-slate-950 border border-slate-800 focus:border-violet-500/60 text-xs text-slate-100 placeholder:text-slate-500 outline-none"
                />
                {query && (
                  <button
                    type="button"
                    onClick={() => setQuery('')}
                    className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-white cursor-pointer"
                  >
                    <X className="w-3 h-3" />
                  </button>
                )}
              </div>

              {/* Filter pills */}
              <div className="flex flex-wrap gap-1">
                {(
                  [
                    ['all', t.memoryFilterAll, counts.all],
                    ['index', t.memoryFilterIndex, counts.index],
                    ['note', t.memoryFilterNotes, counts.note],
                    ['episode', t.memoryFilterEpisodes, counts.episode],
                    ['sessions', t.memoryFilterSessions, sessions.length],
                  ] as [MemoryFilter, string, number][]
                ).map(([key, label, count]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => {
                      setFilter(key);
                      if (key !== 'sessions') setCreating(false);
                    }}
                    className={`px-2 py-1 rounded-md text-[11px] font-medium transition-colors cursor-pointer flex items-center gap-1 ${
                      filter === key
                        ? 'bg-violet-600/30 text-violet-200 border border-violet-500/50'
                        : 'bg-slate-900 text-slate-400 border border-slate-800 hover:text-slate-200'
                    }`}
                  >
                    <span>{label}</span>
                    <span className="font-mono text-[10px] opacity-80">{count}</span>
                  </button>
                ))}
              </div>
            </div>

            {/* File list */}
            <div className="flex-1 overflow-y-auto p-2 space-y-1">
              {filter === 'sessions' ? (
                <div className="p-3 text-xs text-slate-400 space-y-2">
                  <div className="flex items-center gap-1.5 text-slate-200 font-medium">
                    <Layers className="w-3.5 h-3.5 text-cyan-400" />
                    <span>{t.memorySessionsTitle}</span>
                  </div>
                  <p className="text-[11px] leading-relaxed">
                    {sessions.length > 0
                      ? `${sessions.length} active · ${consolidations.length} runs`
                      : t.memorySessionsEmpty}
                  </p>
                </div>
              ) : filteredEntries.length === 0 ? (
                <div className="p-4 text-xs text-slate-400 text-center leading-relaxed">
                  {loading ? '...' : t.memoryEmptyState}
                </div>
              ) : (
                filteredEntries.map((entry: AgentMemoryEntry) => {
                  const active = !creating && selectedPath === entry.path;
                  const isSuperseded = Boolean(entry.superseded_by);
                  return (
                    <button
                      key={entry.path}
                      type="button"
                      onClick={() => {
                        setCreating(false);
                        setSelectedPath(entry.path);
                      }}
                      className={`w-full text-left p-2.5 rounded-xl border transition-colors cursor-pointer space-y-1 ${
                        active
                          ? 'bg-violet-600/20 border-violet-500/50 text-white'
                          : 'bg-slate-900/50 border-slate-800/80 hover:border-slate-700 text-slate-200'
                      } ${isSuperseded ? 'opacity-60' : ''}`}
                    >
                      <div className="flex items-center justify-between gap-1.5">
                        <span
                          className={`text-xs font-medium truncate ${
                            isSuperseded ? 'line-through text-slate-400' : ''
                          }`}
                        >
                          {entry.title || entry.path}
                        </span>
                        <CategoryBadge
                          entry={entry}
                          kindLabel={kindLabel(entry.kind)}
                          consolidatedLabel={t.memoryConsolidatedBadge}
                          pendingLabel={t.memoryPendingStatus}
                          supersededLabel={t.memorySupersededBadge}
                        />
                      </div>
                      {(entry.snippet || entry.summary) && (
                        <p className="text-[11px] text-slate-400 line-clamp-2 break-words">
                          {entry.snippet || entry.summary}
                        </p>
                      )}
                      <div className="flex items-center justify-between text-[10px] font-mono text-slate-500">
                        <span className="truncate max-w-[160px]">{entry.path}</span>
                        <span>
                          {entry.size_bytes !== undefined
                            ? formatByteSize(entry.size_bytes)
                            : entry.modified_at
                              ? new Date(entry.modified_at).toLocaleDateString()
                              : ''}
                        </span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>

            {/* Footer: index budget + New Note */}
            <div className="p-3 border-t border-slate-800 space-y-2.5 shrink-0 bg-slate-950/50">
              <div className="space-y-1">
                <div className="flex items-center justify-between text-[10px] font-mono text-slate-400">
                  <span>
                    {t.memoryIndexBudget(overview?.index_chars ?? 0, overview?.index_budget ?? 4000)}
                  </span>
                  <span
                    className={
                      budgetInfo.level === 'over'
                        ? 'text-rose-400'
                        : budgetInfo.level === 'warn'
                          ? 'text-amber-300'
                          : 'text-emerald-400'
                    }
                  >
                    {budgetInfo.percent}%
                  </span>
                </div>
                <div className="w-full h-1.5 rounded-full bg-slate-800 overflow-hidden">
                  <div
                    className={`h-full rounded-full transition-all ${
                      budgetInfo.level === 'over'
                        ? 'bg-rose-500'
                        : budgetInfo.level === 'warn'
                          ? 'bg-amber-400'
                          : 'bg-emerald-500'
                    }`}
                    style={{ width: `${Math.max(2, budgetInfo.percent)}%` }}
                  />
                </div>
              </div>
              <button
                type="button"
                onClick={() => {
                  setCreating(true);
                  setEditing(false);
                  if (filter === 'sessions') setFilter('all');
                }}
                className="w-full inline-flex items-center justify-center gap-1.5 px-3 py-1.5 rounded-lg bg-blue-600/25 hover:bg-blue-600/40 border border-blue-500/45 text-xs font-medium text-blue-200 cursor-pointer transition-colors"
              >
                <Plus className="w-3.5 h-3.5" />
                <span>{t.memoryNewNoteBtn}</span>
              </button>
            </div>
          </div>

          {/* Right pane: Create / Sessions / File Viewer & Editor */}
          <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
            {creating ? (
              <form
                onSubmit={(e) => void handleCreateNote(e)}
                className="flex-1 overflow-y-auto p-5 space-y-4"
              >
                <div className="flex items-center justify-between">
                  <h3 className="text-sm font-semibold text-white flex items-center gap-2">
                    <Plus className="w-4 h-4 text-blue-400" />
                    <span>{t.memoryNewNoteBtn}</span>
                  </h3>
                  <button
                    type="button"
                    onClick={() => setCreating(false)}
                    className="text-xs text-slate-400 hover:text-white cursor-pointer"
                  >
                    {t.memoryCancelBtn}
                  </button>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                  <div className="sm:col-span-2 space-y-1">
                    <label className="block text-xs text-slate-300">{t.memoryNoteTitleLabel}</label>
                    <input
                      type="text"
                      required
                      maxLength={120}
                      value={noteTitle}
                      onChange={(e) => setNoteTitle(e.target.value)}
                      placeholder={t.memoryNoteTitlePlaceholder}
                      className="w-full px-3 py-2 rounded-lg bg-slate-950 border border-slate-700 focus:border-blue-500 text-xs text-white outline-none"
                    />
                  </div>
                  <div className="space-y-1">
                    <label className="block text-xs text-slate-300">{t.memoryNoteKindLabel}</label>
                    <select
                      value={noteKind}
                      onChange={(e) =>
                        setNoteKind(
                          e.target.value as 'decision' | 'fact' | 'preference' | 'lesson' | 'todo',
                        )
                      }
                      className="w-full px-3 py-2 rounded-lg bg-slate-950 border border-slate-700 focus:border-blue-500 text-xs text-white outline-none cursor-pointer"
                    >
                      <option value="decision">{t.memoryKindDecision}</option>
                      <option value="fact">{t.memoryKindFact}</option>
                      <option value="preference">{t.memoryKindPreference}</option>
                      <option value="lesson">{t.memoryKindLesson}</option>
                      <option value="todo">{t.memoryKindTodo}</option>
                    </select>
                  </div>
                </div>

                <div className="space-y-1">
                  <label className="block text-xs text-slate-300">{t.memoryNoteSourcesLabel}</label>
                  <input
                    type="text"
                    value={noteSources}
                    onChange={(e) => setNoteSources(e.target.value)}
                    placeholder={t.memoryNoteSourcesPlaceholder}
                    className="w-full px-3 py-2 rounded-lg bg-slate-950 border border-slate-700 focus:border-blue-500 text-xs font-mono text-slate-100 outline-none"
                  />
                </div>

                <div className="space-y-1 flex-1 flex flex-col">
                  <label className="block text-xs text-slate-300">{t.memoryNoteContentLabel}</label>
                  <textarea
                    required
                    rows={10}
                    value={noteBody}
                    onChange={(e) => setNoteBody(e.target.value)}
                    placeholder={t.memoryNoteContentPlaceholder}
                    className="w-full flex-1 px-3 py-2 rounded-lg bg-slate-950 border border-slate-700 focus:border-blue-500 text-xs font-mono text-slate-100 outline-none resize-y"
                  />
                </div>

                <div className="flex items-center justify-end gap-2 pt-1">
                  <button
                    type="button"
                    onClick={() => setCreating(false)}
                    className="px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 cursor-pointer"
                  >
                    {t.memoryCancelBtn}
                  </button>
                  <button
                    type="submit"
                    disabled={saving || !noteTitle.trim() || !noteBody.trim()}
                    className="px-4 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-xs font-medium text-white disabled:opacity-40 cursor-pointer"
                  >
                    {saving ? t.memorySavingBtn : t.memorySaveBtn}
                  </button>
                </div>
              </form>
            ) : filter === 'sessions' ? (
              <div className="flex-1 overflow-y-auto p-5 space-y-6">
                {/* Active CLI sessions */}
                <section className="space-y-3">
                  <div className="flex items-center justify-between">
                    <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-300 flex items-center gap-1.5">
                      <Layers className="w-3.5 h-3.5 text-cyan-400" />
                      <span>{t.memorySessionsTitle}</span>
                    </h3>
                    {sessions.length > 1 && (
                      <button
                        type="button"
                        disabled={resettingRoom !== null}
                        onClick={() => void handleResetSession(null)}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/35 text-[11px] text-rose-200 disabled:opacity-40 cursor-pointer"
                      >
                        <RotateCcw className="w-3 h-3" />
                        <span>{t.memorySessionResetAllBtn}</span>
                      </button>
                    )}
                  </div>

                  {sessions.length === 0 ? (
                    <div className="p-4 rounded-xl bg-slate-950/60 border border-slate-800 text-xs text-slate-400 leading-relaxed">
                      {t.memorySessionsEmpty}
                    </div>
                  ) : (
                    <div className="space-y-2.5">
                      {sessions.map((s) => {
                        const ctx = sessionContextStatus(s.context_tokens, s.context_window);
                        const idle = computeIdleAge(s.last_used_at);
                        const busy = resettingRoom === s.room_id || resettingRoom === '__all__';
                        return (
                          <div
                            key={`${s.agent_id}-${s.room_id}`}
                            className="p-3.5 rounded-xl bg-slate-950/80 border border-slate-800 space-y-2.5"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-2 min-w-0">
                                <span className="text-xs font-semibold text-white truncate">
                                  {s.room_name || s.room_id}
                                </span>
                                <span className="px-1.5 py-0.5 rounded bg-slate-800 text-[10px] font-mono text-cyan-300">
                                  {s.provider_kind}
                                </span>
                                <span className="text-[11px] font-mono text-slate-400">
                                  {t.memorySessionTurns(s.turns)}
                                </span>
                              </div>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void handleResetSession(s.room_id)}
                                className="inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-slate-800 hover:bg-amber-500/20 border border-slate-700 hover:border-amber-500/40 text-[11px] text-slate-200 hover:text-amber-200 disabled:opacity-40 cursor-pointer shrink-0 transition-colors"
                              >
                                <RotateCcw className={`w-3 h-3 ${busy ? 'animate-spin' : ''}`} />
                                <span>{t.memorySessionRotateBtn}</span>
                              </button>
                            </div>

                            <div className="space-y-1">
                              <div className="flex items-center justify-between text-[11px] font-mono">
                                <span className="text-slate-300">
                                  {formatTokenCount(s.context_tokens)} /{' '}
                                  {formatTokenCount(s.context_window)} ({ctx.percent}%)
                                </span>
                                <span
                                  className={`flex items-center gap-1 ${
                                    idle.nearRotate ? 'text-amber-300' : 'text-slate-400'
                                  }`}
                                >
                                  <Clock className="w-3 h-3" />
                                  {t.memorySessionIdle(idle.hours, idle.minutes)}
                                </span>
                              </div>
                              <div className="relative w-full h-1.5 rounded-full bg-slate-800 overflow-hidden">
                                <div
                                  className={`h-full rounded-full ${
                                    ctx.nearRotate
                                      ? 'bg-gradient-to-r from-amber-500 to-rose-500'
                                      : 'bg-gradient-to-r from-blue-500 to-cyan-400'
                                  }`}
                                  style={{ width: `${Math.max(2, ctx.percent)}%` }}
                                />
                                {/* 80% auto-rotate marker */}
                                <span
                                  title="80% auto-rotate threshold"
                                  className="absolute top-0 bottom-0 left-[80%] w-0.5 bg-amber-300/80"
                                />
                              </div>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </section>

                {/* Consolidation History */}
                <section className="space-y-3">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-300 flex items-center gap-1.5">
                    <History className="w-3.5 h-3.5 text-violet-400" />
                    <span>{t.memoryConsolidationsTitle}</span>
                  </h3>
                  {consolidations.length === 0 ? (
                    <div className="p-4 rounded-xl bg-slate-950/60 border border-slate-800 text-xs text-slate-400 leading-relaxed">
                      {t.memoryConsolidationsEmpty}
                    </div>
                  ) : (
                    <div className="space-y-2">
                      {consolidations.map((c) => (
                        <div
                          key={c.id}
                          className="p-3 rounded-xl bg-slate-950/80 border border-slate-800 space-y-1.5 text-xs"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <div className="flex items-center gap-2">
                              <span
                                className={`px-1.5 py-0.5 rounded text-[10px] font-mono ${
                                  c.mode === 'llm'
                                    ? 'bg-violet-500/20 text-violet-300 border border-violet-500/35'
                                    : 'bg-slate-800 text-slate-300'
                                }`}
                              >
                                {c.mode}
                              </span>
                              <span className="text-slate-300 font-medium">
                                {t.memoryConsolidationMeta(c.episodes.length, c.notes.length)}
                              </span>
                            </div>
                            <span className="text-[10px] font-mono text-slate-500">
                              {new Date(c.created_at).toLocaleString()}
                            </span>
                          </div>
                          <p className="text-slate-300">{c.summary}</p>
                          {c.notes.length > 0 && (
                            <div className="flex flex-wrap gap-1.5 pt-0.5">
                              {c.notes.map((nPath) => (
                                <button
                                  key={nPath}
                                  type="button"
                                  onClick={() => jumpToFile(nPath)}
                                  className="px-2 py-0.5 rounded bg-slate-900 hover:bg-violet-600/25 border border-slate-700 hover:border-violet-500/50 text-[11px] font-mono text-violet-300 cursor-pointer transition-colors"
                                >
                                  {nPath}
                                </button>
                              ))}
                            </div>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </section>
              </div>
            ) : !selectedPath ? (
              <div className="flex-1 flex flex-col items-center justify-center p-8 text-center space-y-4">
                <BookOpen className="w-10 h-10 text-slate-600" />
                <p className="text-xs text-slate-400 max-w-md leading-relaxed">
                  {entries.length === 0 ? t.memoryEmptyState : t.memorySelectPrompt}
                </p>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setCreating(true)}
                    className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-blue-600/25 hover:bg-blue-600/40 border border-blue-500/45 text-xs font-medium text-blue-200 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    <span>{t.memoryNewNoteBtn}</span>
                  </button>
                  {!entries.some((e) => e.path === 'MEMORY.md') && (
                    <button
                      type="button"
                      disabled={saving}
                      onClick={() => void handleCreateIndex()}
                      className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 border border-slate-700 text-xs text-slate-200 cursor-pointer"
                    >
                      <FileText className="w-3.5 h-3.5" />
                      <span>{t.memoryCreateIndexBtn}</span>
                    </button>
                  )}
                </div>
              </div>
            ) : (
              <>
                {/* File toolbar */}
                <div className="px-4 py-2.5 border-b border-slate-800 flex flex-wrap items-center justify-between gap-2 shrink-0 bg-slate-950/35">
                  <div className="flex items-center gap-2 min-w-0">
                    <FileText className="w-3.5 h-3.5 text-violet-400 shrink-0" />
                    <span className="text-xs font-mono text-slate-100 truncate">
                      {selectedPath}
                    </span>
                    {selectedEntry && (
                      <CategoryBadge
                        entry={selectedEntry}
                        kindLabel={kindLabel(selectedEntry.kind)}
                        consolidatedLabel={t.memoryConsolidatedBadge}
                        pendingLabel={t.memoryPendingStatus}
                        supersededLabel={t.memorySupersededBadge}
                      />
                    )}
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    {!editing ? (
                      <>
                        <div className="inline-flex rounded-lg bg-slate-950 border border-slate-800 p-0.5">
                          <button
                            type="button"
                            onClick={() => setViewMode('preview')}
                            className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] cursor-pointer ${
                              viewMode === 'preview'
                                ? 'bg-slate-800 text-white'
                                : 'text-slate-400 hover:text-slate-200'
                            }`}
                          >
                            <Eye className="w-3 h-3" />
                            <span>{t.memoryPreviewTab}</span>
                          </button>
                          <button
                            type="button"
                            onClick={() => setViewMode('raw')}
                            className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] cursor-pointer ${
                              viewMode === 'raw'
                                ? 'bg-slate-800 text-white'
                                : 'text-slate-400 hover:text-slate-200'
                            }`}
                          >
                            <Code2 className="w-3 h-3" />
                            <span>{t.memoryRawTab}</span>
                          </button>
                        </div>
                        <button
                          type="button"
                          onClick={() => {
                            setDraft(fileContent);
                            setEditing(true);
                            setConfirmDelete(false);
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 cursor-pointer"
                        >
                          <Pencil className="w-3 h-3" />
                          <span>{t.memoryEditBtn}</span>
                        </button>
                        {confirmDelete ? (
                          <div className="inline-flex items-center gap-1">
                            <button
                              type="button"
                              disabled={saving}
                              onClick={() => void handleDeleteFile()}
                              className="px-2.5 py-1 rounded-lg bg-rose-600 hover:bg-rose-500 text-xs font-medium text-white cursor-pointer"
                            >
                              {t.memoryConfirmDeleteBtn}
                            </button>
                            <button
                              type="button"
                              onClick={() => setConfirmDelete(false)}
                              className="px-2 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-300 cursor-pointer"
                            >
                              {t.memoryCancelBtn}
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            onClick={() => setConfirmDelete(true)}
                            className="inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/35 text-xs text-rose-200 cursor-pointer"
                          >
                            <Trash2 className="w-3 h-3" />
                            <span>{t.memoryDeleteBtn}</span>
                          </button>
                        )}
                      </>
                    ) : (
                      <>
                        <button
                          type="button"
                          onClick={() => {
                            setEditing(false);
                            setDraft(fileContent);
                          }}
                          className="px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-300 cursor-pointer"
                        >
                          {t.memoryCancelBtn}
                        </button>
                        <button
                          type="button"
                          disabled={saving}
                          onClick={() => void handleSaveEdit()}
                          className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 text-xs font-medium text-white disabled:opacity-40 cursor-pointer"
                        >
                          <Check className="w-3.5 h-3.5" />
                          <span>{saving ? t.memorySavingBtn : t.memorySaveBtn}</span>
                        </button>
                      </>
                    )}
                  </div>
                </div>

                {/* Superseded banner */}
                {selectedEntry?.superseded_by && (
                  <div className="mx-4 mt-3 px-3 py-2 rounded-lg bg-amber-950/40 border border-amber-500/35 text-xs text-amber-200 flex items-center justify-between gap-2 shrink-0">
                    <span>{t.memorySupersededNotice(selectedEntry.superseded_by)}</span>
                    {entries.some((e) => e.path === selectedEntry.superseded_by) && (
                      <button
                        type="button"
                        onClick={() => jumpToFile(selectedEntry.superseded_by!)}
                        className="underline text-amber-300 hover:text-white font-mono text-[11px] cursor-pointer"
                      >
                        {selectedEntry.superseded_by}
                      </button>
                    )}
                  </div>
                )}

                {/* File content */}
                <div className="flex-1 min-h-0 overflow-y-auto p-4">
                  {fileLoading ? (
                    <div className="text-xs text-slate-400">...</div>
                  ) : editing ? (
                    <textarea
                      value={draft}
                      onChange={(e) => setDraft(e.target.value)}
                      className="w-full h-full min-h-[360px] p-3 rounded-xl bg-slate-950 border border-slate-700 focus:border-blue-500 text-xs font-mono text-slate-100 leading-relaxed outline-none resize-none"
                    />
                  ) : viewMode === 'raw' ? (
                    <pre className="p-3.5 rounded-xl bg-slate-950 border border-slate-800 text-xs font-mono text-slate-200 whitespace-pre-wrap break-words leading-relaxed">
                      {fileContent}
                    </pre>
                  ) : (
                    <div className="space-y-3">
                      {parsedPreview.meta.length > 0 && (
                        <div className="flex flex-wrap gap-1.5 pb-2 border-b border-slate-800/80">
                          {parsedPreview.meta.map(([k, v]) => (
                            <span
                              key={`${k}-${v}`}
                              className="px-2 py-0.5 rounded-md bg-slate-950 border border-slate-800 text-[11px] font-mono text-slate-300"
                            >
                              <span className="text-slate-500">{k}:</span> {v}
                            </span>
                          ))}
                        </div>
                      )}
                      <div className="text-xs text-slate-100 leading-relaxed">
                        <MarkdownText
                          content={parsedPreview.body || fileContent}
                          uiLang={lang}
                          highlight={query.trim() || undefined}
                        />
                      </div>
                    </div>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};

const CategoryBadge: React.FC<{
  entry: AgentMemoryEntry;
  kindLabel: string;
  consolidatedLabel: string;
  pendingLabel: string;
  supersededLabel: string;
}> = ({ entry, kindLabel, consolidatedLabel, pendingLabel, supersededLabel }) => {
  if (entry.superseded_by) {
    return (
      <span className="shrink-0 px-1.5 py-0.5 rounded text-[10px] bg-slate-800 text-slate-400">
        {supersededLabel}
      </span>
    );
  }
  if (entry.category === 'index') {
    return (
      <span className="shrink-0 px-1.5 py-0.5 rounded text-[10px] font-mono bg-blue-500/20 text-blue-300 border border-blue-500/35">
        INDEX
      </span>
    );
  }
  if (entry.category === 'episode') {
    return entry.consolidated ? (
      <span className="shrink-0 px-1.5 py-0.5 rounded text-[10px] bg-emerald-500/15 text-emerald-300 border border-emerald-500/30">
        {consolidatedLabel}
      </span>
    ) : (
      <span className="shrink-0 px-1.5 py-0.5 rounded text-[10px] bg-amber-500/15 text-amber-300 border border-amber-500/35">
        {pendingLabel}
      </span>
    );
  }
  if (kindLabel) {
    return (
      <span className="shrink-0 px-1.5 py-0.5 rounded text-[10px] bg-violet-500/20 text-violet-300 border border-violet-500/35">
        {kindLabel}
      </span>
    );
  }
  return null;
};
