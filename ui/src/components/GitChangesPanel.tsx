import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Check,
  FileCode2,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  LoaderCircle,
  MessageSquarePlus,
  RefreshCw,
  Send,
  Trash2,
  Unlink,
  X,
} from 'lucide-react';
import { api } from '../api';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  DiffAnnotation,
  GitDiffFile,
  GitDiffLine,
  GitMergeResult,
  GitStatusResponse,
  Room,
} from '../types';

interface GitChangesPanelProps {
  lang: Lang;
  workspaceId: string;
  room: Room | null;
  agents: Agent[];
  active: boolean;
  refreshSignal: number;
  onRoomUpdated: (room: Room) => void;
  onSendFeedback: (text: string) => Promise<void>;
  onInsertFeedback: (text: string) => void;
}

function statusBadge(status: string): { label: string; cls: string } {
  switch (status) {
    case 'added':
      return { label: 'A', cls: 'text-emerald-300 bg-emerald-500/15 border-emerald-500/30' };
    case 'deleted':
      return { label: 'D', cls: 'text-rose-300 bg-rose-500/15 border-rose-500/30' };
    case 'untracked':
      return { label: '?', cls: 'text-sky-300 bg-sky-500/15 border-sky-500/30' };
    case 'conflicted':
      return { label: 'U', cls: 'text-amber-300 bg-amber-500/20 border-amber-500/40' };
    case 'renamed':
      return { label: 'R', cls: 'text-violet-300 bg-violet-500/15 border-violet-500/30' };
    default:
      return { label: 'M', cls: 'text-amber-200 bg-amber-500/15 border-amber-500/30' };
  }
}

function formatAnnotationPayload(
  annotations: DiffAnnotation[],
  targetAgent: Agent | null,
  worktreeBranch?: string | null,
): string {
  const prefix = targetAgent ? `@${targetAgent.name} ` : '';
  const branchHeader = worktreeBranch ? ` (branch: ${worktreeBranch})` : '';
  const header = `${prefix}请根据以下 Diff 行内批注修改代码${branchHeader}：`;
  const blocks = annotations.map((ann, idx) => {
    const loc = ann.lineNumber ? `${ann.filePath}:${ann.lineNumber}` : ann.filePath;
    const sign = ann.lineKind === 'add' ? '+' : ann.lineKind === 'del' ? '-' : ' ';
    const snippet = ann.codeSnippet ? `\n\`\`\`\n${sign} ${ann.codeSnippet}\n\`\`\`` : '';
    return `${idx + 1}. \`${loc}\`${snippet}\n批注：${ann.comment}`;
  });
  return `${header}\n\n${blocks.join('\n\n')}`;
}

export const GitChangesPanel: React.FC<GitChangesPanelProps> = ({
  lang,
  workspaceId,
  room,
  agents,
  active,
  refreshSignal,
  onRoomUpdated,
  onSendFeedback,
  onInsertFeedback,
}) => {
  const t = getT(lang);
  const [statusData, setStatusData] = useState<GitStatusResponse | null>(null);
  const [loadingStatus, setLoadingStatus] = useState(false);
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diffData, setDiffData] = useState<GitDiffFile | null>(null);
  const [loadingDiff, setLoadingDiff] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [infoMsg, setInfoMsg] = useState<string | null>(null);

  // Worktree controls
  const [showEnableWt, setShowEnableWt] = useState(false);
  const [branchInput, setBranchInput] = useState('');
  const [commitMsg, setCommitMsg] = useState('');

  // Inline diff annotations keyed in a flat list per room session
  const [annotations, setAnnotations] = useState<DiffAnnotation[]>([]);
  const [editingLine, setEditingLine] = useState<{
    filePath: string;
    lineNumber: number | null;
    lineKind: string;
    codeSnippet: string;
    lineKey: string;
  } | null>(null);
  const [noteInput, setNoteInput] = useState('');
  const [targetAgentId, setTargetAgentId] = useState<string>('');
  const [sendingReview, setSendingReview] = useState(false);

  const roomMembers = useMemo(
    () => (room ? agents.filter((a) => room.member_ids.includes(a.id)) : []),
    [room, agents],
  );

  useEffect(() => {
    if (room?.kind === 'dm' && roomMembers.length === 1) {
      setTargetAgentId(roomMembers[0].id);
    } else if (!roomMembers.some((a) => a.id === targetAgentId)) {
      setTargetAgentId('');
    }
  }, [room?.id, room?.kind, roomMembers, targetAgentId]);

  // Clear per-room transient line composer when room switches
  useEffect(() => {
    setSelectedFile(null);
    setDiffData(null);
    setEditingLine(null);
    setNoteInput('');
    setErrorMsg(null);
    setInfoMsg(null);
    setShowEnableWt(false);
    setBranchInput('');
  }, [workspaceId, room?.id]);

  const loadStatus = useCallback(async () => {
    if (!workspaceId) return;
    setLoadingStatus(true);
    setErrorMsg(null);
    try {
      const res = await api.getGitStatus(workspaceId, room?.id ?? null);
      setStatusData(res);
      if (selectedFile && !res.changes.some((c) => c.path === selectedFile)) {
        setSelectedFile(null);
        setDiffData(null);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setLoadingStatus(false);
    }
  }, [workspaceId, room?.id, selectedFile]);

  const loadDiff = useCallback(
    async (filePath: string) => {
      if (!workspaceId) return;
      setSelectedFile(filePath);
      setLoadingDiff(true);
      setErrorMsg(null);
      setEditingLine(null);
      try {
        const res = await api.getGitDiff(workspaceId, filePath, room?.id ?? null);
        setDiffData(res);
      } catch (err) {
        setErrorMsg(String(err));
        setDiffData(null);
      } finally {
        setLoadingDiff(false);
      }
    },
    [workspaceId, room?.id],
  );

  useEffect(() => {
    if (!active) return;
    void loadStatus();
  }, [active, workspaceId, room?.id, room?.worktree_path, refreshSignal, loadStatus]);

  useEffect(() => {
    if (!active || !selectedFile) return;
    void loadDiff(selectedFile);
  }, [refreshSignal]); // eslint-disable-line react-hooks/exhaustive-deps

  const handleBindWorktree = async () => {
    if (!room) return;
    setBusyAction('bind');
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const updated = await api.bindRoomWorktree(
        workspaceId,
        room.id,
        branchInput.trim() || null,
      );
      onRoomUpdated(updated);
      setShowEnableWt(false);
      setBranchInput('');
      await loadStatus();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleUnbindWorktree = async (force: boolean) => {
    if (!room) return;
    setBusyAction('unbind');
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const updated = await api.unbindRoomWorktree(workspaceId, room.id, true, force);
      onRoomUpdated(updated);
      setSelectedFile(null);
      setDiffData(null);
      await loadStatus();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleCommit = async () => {
    if (!commitMsg.trim()) return;
    setBusyAction('commit');
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const out = await api.commitRoomChanges(workspaceId, commitMsg.trim(), room?.id ?? null);
      setCommitMsg('');
      setInfoMsg(out || 'Committed');
      setSelectedFile(null);
      setDiffData(null);
      await loadStatus();
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleMerge = async () => {
    if (!room) return;
    setBusyAction('merge');
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const res: GitMergeResult = await api.mergeRoomWorktree(
        workspaceId,
        room.id,
        commitMsg.trim() || null,
      );
      if (res.ok) {
        setCommitMsg('');
        setInfoMsg(res.summary);
        await loadStatus();
      } else {
        const conflictText =
          res.conflicts.length > 0 ? ` (${res.conflicts.join(', ')})` : '';
        setErrorMsg(`${res.summary}${conflictText}`);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const lineKeyOf = (idx: number, line: GitDiffLine) =>
    `${idx}:${line.kind}:${line.new_line ?? line.old_line ?? 0}`;

  const handleAddAnnotation = () => {
    if (!editingLine || !noteInput.trim()) return;
    const ann: DiffAnnotation = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      filePath: editingLine.filePath,
      lineNumber: editingLine.lineNumber,
      lineKind: editingLine.lineKind,
      codeSnippet: editingLine.codeSnippet.trim(),
      comment: noteInput.trim(),
    };
    setAnnotations((prev) => [...prev, ann]);
    setEditingLine(null);
    setNoteInput('');
  };

  const buildPayload = () => {
    const target = roomMembers.find((a) => a.id === targetAgentId) ?? null;
    return formatAnnotationPayload(annotations, target, room?.worktree_branch);
  };

  const handleSendAllFeedback = async () => {
    if (annotations.length === 0 || sendingReview) return;
    setSendingReview(true);
    setErrorMsg(null);
    try {
      await onSendFeedback(buildPayload());
      setAnnotations([]);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setSendingReview(false);
    }
  };

  const handleInsertAllFeedback = () => {
    if (annotations.length === 0) return;
    onInsertFeedback(buildPayload());
  };

  const repo = statusData?.repo;
  const changes = statusData?.changes ?? [];

  return (
    <div className="flex-1 min-h-0 flex flex-col border-b border-slate-800/80 overflow-hidden">
      {/* Worktree / Git Status Header */}
      <div className="p-2.5 border-b border-slate-800/80 space-y-2 bg-slate-900/50 shrink-0">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 min-w-0">
            <GitBranch className="w-3.5 h-3.5 text-violet-400 shrink-0" />
            <span className="text-xs font-semibold text-slate-200 truncate">
              {repo?.current_branch ?? t.worktreeSectionTitle}
            </span>
            {repo?.is_worktree && (
              <span className="px-1.5 py-0.5 rounded text-[10px] bg-violet-500/20 text-violet-300 border border-violet-500/30 shrink-0">
                Worktree
                {statusData && (statusData.ahead > 0 || statusData.behind > 0)
                  ? ` +${statusData.ahead}/-${statusData.behind}`
                  : ''}
              </span>
            )}
          </div>
          <button
            type="button"
            onClick={() => void loadStatus()}
            disabled={loadingStatus}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
            title={t.inspectorRefresh}
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loadingStatus ? 'animate-spin' : ''}`} />
          </button>
        </div>

        {repo && !repo.is_git_repo && (
          <div className="text-[11px] text-slate-400 bg-slate-950/70 border border-slate-800 rounded-lg px-2.5 py-2">
            {t.worktreeNotGitRepo}
          </div>
        )}

        {repo?.is_git_repo && room && !room.worktree_path && (
          <div>
            {!showEnableWt ? (
              <button
                type="button"
                onClick={() => setShowEnableWt(true)}
                className="w-full inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-violet-600/20 hover:bg-violet-600/30 border border-violet-500/35 text-violet-200 text-[11px] font-medium cursor-pointer"
              >
                <GitBranch className="w-3.5 h-3.5" />
                <span>{t.worktreeEnableBtn}</span>
              </button>
            ) : (
              <div className="space-y-1.5 p-2 rounded-lg bg-slate-950 border border-slate-800">
                <input
                  type="text"
                  value={branchInput}
                  onChange={(e) => setBranchInput(e.target.value)}
                  placeholder={t.worktreeBranchPlaceholder}
                  className="w-full bg-slate-900 border border-slate-700 rounded px-2 py-1 text-[11px] text-slate-100 outline-none"
                />
                <div className="flex items-center justify-end gap-1.5">
                  <button
                    type="button"
                    onClick={() => setShowEnableWt(false)}
                    className="px-2 py-1 rounded text-[11px] bg-slate-800 text-slate-300 cursor-pointer"
                  >
                    {t.cancel}
                  </button>
                  <button
                    type="button"
                    disabled={busyAction !== null}
                    onClick={() => void handleBindWorktree()}
                    className="px-2.5 py-1 rounded text-[11px] bg-violet-600 hover:bg-violet-500 text-white font-medium cursor-pointer disabled:opacity-50"
                  >
                    {busyAction === 'bind' ? '...' : t.worktreeEnableBtn}
                  </button>
                </div>
              </div>
            )}
          </div>
        )}

        {repo?.is_git_repo && (changes.length > 0 || room?.worktree_path) && (
          <div className="space-y-1.5">
            <div className="flex items-center gap-1">
              <input
                type="text"
                value={commitMsg}
                onChange={(e) => setCommitMsg(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && commitMsg.trim()) void handleCommit();
                }}
                placeholder={t.worktreeCommitPlaceholder}
                className="flex-1 min-w-0 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-[11px] text-slate-200 placeholder-slate-500 outline-none"
              />
              <button
                type="button"
                disabled={busyAction !== null || !commitMsg.trim() || changes.length === 0}
                onClick={() => void handleCommit()}
                title={t.worktreeCommitBtn}
                className="inline-flex items-center gap-1 px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 disabled:opacity-40 text-slate-200 text-[11px] cursor-pointer shrink-0"
              >
                <GitCommitHorizontal className="w-3 h-3" />
                <span>{t.worktreeCommitBtn}</span>
              </button>
            </div>
            {room?.worktree_path && (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={busyAction !== null}
                  onClick={() => void handleMerge()}
                  className="flex-1 inline-flex items-center justify-center gap-1 px-2 py-1 rounded bg-emerald-600/20 hover:bg-emerald-600/30 border border-emerald-500/35 text-emerald-200 text-[11px] cursor-pointer disabled:opacity-50"
                >
                  <GitMerge className="w-3 h-3" />
                  <span>{busyAction === 'merge' ? '...' : t.worktreeMergeBtn}</span>
                </button>
                <button
                  type="button"
                  disabled={busyAction !== null}
                  onClick={() => void handleUnbindWorktree(false)}
                  title={t.worktreeUnbindBtn}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded bg-slate-800 hover:bg-rose-950/70 border border-slate-700 hover:border-rose-500/40 text-slate-300 hover:text-rose-200 text-[11px] cursor-pointer disabled:opacity-50"
                >
                  <Unlink className="w-3 h-3" />
                  <span>{t.worktreeUnbindBtn}</span>
                </button>
              </div>
            )}
          </div>
        )}

        {errorMsg && (
          <div className="p-2 rounded bg-rose-950/60 border border-rose-500/40 text-[11px] text-rose-200 space-y-1">
            <div className="flex items-start gap-1.5">
              <AlertTriangle className="w-3.5 h-3.5 text-rose-400 shrink-0 mt-0.5" />
              <span className="break-all">{errorMsg}</span>
            </div>
            {room?.worktree_path && errorMsg.includes('worktree remove failed') && (
              <button
                type="button"
                onClick={() => void handleUnbindWorktree(true)}
                className="px-2 py-0.5 rounded bg-rose-600/40 hover:bg-rose-600/60 text-white text-[10px] cursor-pointer"
              >
                {t.worktreeForceUnbindBtn}
              </button>
            )}
          </div>
        )}

        {infoMsg && (
          <div className="px-2 py-1.5 rounded bg-emerald-950/50 border border-emerald-500/35 text-[11px] text-emerald-200 flex items-center justify-between gap-2">
            <span className="truncate">{infoMsg}</span>
            <button
              type="button"
              onClick={() => setInfoMsg(null)}
              className="text-emerald-300 hover:text-white cursor-pointer"
            >
              <X className="w-3 h-3" />
            </button>
          </div>
        )}
      </div>

      {/* Changed Files List */}
      {repo?.is_git_repo && (
        <div className="border-b border-slate-800/80 max-h-36 overflow-y-auto shrink-0 bg-slate-950/40">
          {changes.length === 0 ? (
            <div className="px-3 py-3 text-[11px] text-slate-400 text-center">
              {t.worktreeCleanState}
            </div>
          ) : (
            <div className="p-1.5 space-y-0.5">
              <div className="px-1.5 py-0.5 text-[10px] text-slate-400 font-medium">
                {t.worktreeChangedFiles(changes.length)}
              </div>
              {changes.map((c) => {
                const badge = statusBadge(c.status);
                const isSelected = selectedFile === c.path;
                const annCount = annotations.filter((a) => a.filePath === c.path).length;
                return (
                  <button
                    key={c.path}
                    type="button"
                    onClick={() => void loadDiff(c.path)}
                    className={`w-full flex items-center justify-between gap-1.5 px-2 py-1 rounded text-left text-[11px] cursor-pointer transition-colors ${
                      isSelected
                        ? 'bg-blue-600/20 text-blue-200 border border-blue-500/30'
                        : 'text-slate-300 hover:bg-slate-800/70'
                    }`}
                  >
                    <span className="flex items-center gap-1.5 min-w-0 flex-1">
                      <span
                        className={`w-4 h-4 rounded border text-[10px] font-mono font-bold flex items-center justify-center shrink-0 ${badge.cls}`}
                      >
                        {badge.label}
                      </span>
                      <FileCode2 className="w-3 h-3 text-slate-500 shrink-0" />
                      <span className="truncate font-mono">{c.path}</span>
                    </span>
                    <span className="flex items-center gap-1 text-[10px] font-mono shrink-0">
                      {annCount > 0 && (
                        <span className="px-1 rounded bg-amber-500/20 text-amber-300">
                          {annCount}
                        </span>
                      )}
                      {c.additions > 0 && (
                        <span className="text-emerald-400">+{c.additions}</span>
                      )}
                      {c.deletions > 0 && (
                        <span className="text-rose-400">-{c.deletions}</span>
                      )}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

      {/* Diff Line Viewer */}
      <div className="flex-1 min-h-0 overflow-auto bg-slate-950/70 font-mono text-[11px]">
        {loadingDiff ? (
          <div className="p-4 flex items-center justify-center gap-2 text-slate-400 text-xs">
            <LoaderCircle className="w-4 h-4 animate-spin" />
          </div>
        ) : diffData ? (
          diffData.is_binary ? (
            <div className="p-3 text-xs text-slate-400 font-sans">{t.worktreeBinaryDiffHint}</div>
          ) : (
            <div className="min-w-max">
              <div className="sticky top-0 z-10 px-2.5 py-1 bg-slate-900/95 border-b border-slate-800 flex items-center justify-between text-[10px] text-slate-400 font-sans">
                <span className="truncate font-mono text-slate-200">{diffData.path}</span>
                <span>{t.worktreeAddAnnotationTitle}</span>
              </div>
              {diffData.truncated && (
                <div className="px-2.5 py-1 bg-amber-950/50 text-amber-300 text-[10px] font-sans">
                  {t.worktreeTruncatedDiffHint}
                </div>
              )}
              {diffData.lines.map((line, idx) => {
                const isAnnotatable =
                  line.kind === 'add' || line.kind === 'del' || line.kind === 'context';
                const ln = line.new_line ?? line.old_line ?? null;
                const key = lineKeyOf(idx, line);
                const isEditing = editingLine?.lineKey === key;
                const lineAnnotations = annotations.filter(
                  (a) =>
                    a.filePath === diffData.path &&
                    a.lineNumber === ln &&
                    a.lineKind === line.kind,
                );

                const rowCls =
                  line.kind === 'add'
                    ? 'bg-emerald-950/35 text-emerald-200 hover:bg-emerald-950/55'
                    : line.kind === 'del'
                      ? 'bg-rose-950/35 text-rose-200 hover:bg-rose-950/55'
                      : line.kind === 'hunk'
                        ? 'bg-sky-950/30 text-sky-300'
                        : line.kind === 'meta'
                          ? 'text-slate-500'
                          : 'text-slate-300 hover:bg-slate-800/50';

                return (
                  <div key={key}>
                    <div
                      onClick={() => {
                        if (!isAnnotatable) return;
                        setEditingLine({
                          filePath: diffData.path,
                          lineNumber: ln,
                          lineKind: line.kind,
                          codeSnippet: line.content,
                          lineKey: key,
                        });
                        setNoteInput('');
                      }}
                      className={`group flex items-stretch leading-5 px-1.5 ${rowCls} ${
                        isAnnotatable ? 'cursor-pointer' : ''
                      }`}
                    >
                      <span className="w-8 text-right pr-1.5 text-slate-600 select-none shrink-0">
                        {line.old_line ?? ''}
                      </span>
                      <span className="w-8 text-right pr-1.5 text-slate-600 select-none shrink-0">
                        {line.new_line ?? ''}
                      </span>
                      <span className="w-4 text-center select-none shrink-0">
                        {line.kind === 'add'
                          ? '+'
                          : line.kind === 'del'
                            ? '-'
                            : line.kind === 'context'
                              ? ' '
                              : ''}
                      </span>
                      <span className="whitespace-pre flex-1 pr-2">{line.content}</span>
                      {isAnnotatable && (
                        <MessageSquarePlus className="w-3.5 h-3.5 text-amber-300 opacity-0 group-hover:opacity-100 self-center shrink-0" />
                      )}
                    </div>

                    {lineAnnotations.map((ann) => (
                      <div
                        key={ann.id}
                        className="mx-3 my-1 px-2.5 py-1.5 rounded bg-amber-950/40 border border-amber-500/35 font-sans text-[11px] text-amber-100 flex items-start justify-between gap-2"
                      >
                        <span className="break-words">{ann.comment}</span>
                        <button
                          type="button"
                          onClick={() =>
                            setAnnotations((prev) => prev.filter((x) => x.id !== ann.id))
                          }
                          className="text-amber-300 hover:text-rose-300 cursor-pointer shrink-0"
                        >
                          <Trash2 className="w-3 h-3" />
                        </button>
                      </div>
                    ))}

                    {isEditing && (
                      <div className="mx-3 my-1.5 p-2 rounded-lg bg-slate-900 border border-blue-500/40 font-sans space-y-1.5">
                        <div className="text-[10px] text-blue-300 font-mono">
                          {editingLine.filePath}:{editingLine.lineNumber ?? '?'}
                        </div>
                        <textarea
                          rows={2}
                          autoFocus
                          value={noteInput}
                          onChange={(e) => setNoteInput(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                              e.preventDefault();
                              handleAddAnnotation();
                            } else if (e.key === 'Escape') {
                              setEditingLine(null);
                            }
                          }}
                          placeholder={t.worktreeAnnotationPlaceholder}
                          className="w-full bg-slate-950 border border-slate-700 rounded px-2 py-1 text-xs text-slate-100 outline-none resize-none"
                        />
                        <div className="flex justify-end gap-1.5">
                          <button
                            type="button"
                            onClick={() => setEditingLine(null)}
                            className="px-2 py-0.5 rounded text-[11px] bg-slate-800 text-slate-300 cursor-pointer"
                          >
                            {t.cancel}
                          </button>
                          <button
                            type="button"
                            disabled={!noteInput.trim()}
                            onClick={handleAddAnnotation}
                            className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded text-[11px] bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white cursor-pointer"
                          >
                            <Check className="w-3 h-3" />
                            <span>{t.worktreeSaveAnnotationBtn}</span>
                          </button>
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )
        ) : repo?.is_git_repo && changes.length > 0 ? (
          <div className="p-4 text-center text-[11px] text-slate-500 font-sans">
            {t.worktreeAddAnnotationTitle}
          </div>
        ) : null}
      </div>

      {/* Queued Inline Review Annotations Composer */}
      {annotations.length > 0 && (
        <div className="p-2.5 border-t border-slate-800/80 bg-slate-900/90 space-y-2 shrink-0">
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-semibold text-amber-300">
              {t.worktreeDraftAnnotationsTitle(annotations.length)}
            </span>
            <button
              type="button"
              onClick={() => setAnnotations([])}
              className="text-[10px] text-slate-400 hover:text-rose-300 cursor-pointer"
            >
              {t.worktreeClearAnnotationsBtn}
            </button>
          </div>
          <div className="max-h-24 overflow-y-auto space-y-1">
            {annotations.map((ann) => (
              <div
                key={ann.id}
                className="flex items-center justify-between gap-1.5 px-2 py-1 rounded bg-slate-950/80 border border-slate-800 text-[10px]"
              >
                <span className="truncate text-slate-200">
                  <span className="font-mono text-amber-300">
                    {ann.filePath}:{ann.lineNumber ?? '?'}
                  </span>{' '}
                  {ann.comment}
                </span>
                <button
                  type="button"
                  onClick={() =>
                    setAnnotations((prev) => prev.filter((x) => x.id !== ann.id))
                  }
                  className="text-slate-500 hover:text-rose-300 cursor-pointer shrink-0"
                >
                  <X className="w-3 h-3" />
                </button>
              </div>
            ))}
          </div>
          {room?.kind === 'group' && roomMembers.length > 0 && (
            <div className="flex items-center gap-1.5 text-[11px]">
              <span className="text-slate-400 shrink-0">{t.worktreeTargetAgentLabel}:</span>
              <select
                value={targetAgentId}
                onChange={(e) => setTargetAgentId(e.target.value)}
                className="flex-1 min-w-0 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-[11px] text-slate-200 outline-none"
              >
                <option value="">{t.worktreeTargetAll}</option>
                {roomMembers.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.avatar} @{a.name}
                  </option>
                ))}
              </select>
            </div>
          )}
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={handleInsertAllFeedback}
              className="px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 text-[11px] cursor-pointer"
            >
              {t.worktreeInsertReviewBtn}
            </button>
            <button
              type="button"
              disabled={!room || sendingReview}
              onClick={() => void handleSendAllFeedback()}
              className="flex-1 inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white text-[11px] font-medium cursor-pointer"
            >
              <Send className="w-3 h-3" />
              <span>{t.worktreeSendReviewBtn}</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
};
