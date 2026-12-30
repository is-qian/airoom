import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Minus,
  Plus,
  Check,
  FileCode2,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  History,
  LoaderCircle,
  MessageSquarePlus,
  RefreshCw,
  Send,
  Trash2,
  Unlink,
  X,
} from 'lucide-react';
import { api } from '../api';
import { GitHistoryPanel } from './GitHistoryPanel';
import { getT, type Lang } from '../i18n';
import type {
  Agent,
  DiffAnnotation,
  GitAction,
  GitFileChange,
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

const largeStageBytes = 100 * 1024 * 1024;

function formatSize(bytes: number) {
  return bytes >= 2 ** 30 ? (bytes / 2 ** 30).toFixed(1) + ' GiB' : (bytes / 2 ** 20).toFixed(1) + ' MiB';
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

export const GitChangesPanel: React.FC<GitChangesPanelProps> = (props) => (
  <RepositoryPicker
    key={JSON.stringify([props.workspaceId, props.room?.id, props.room?.worktree_path])}
    {...props}
  />
);

function RepositoryPicker(props: GitChangesPanelProps) {
  const { workspaceId, room, lang } = props;
  const t = getT(lang);
  const [repositories, setRepositories] = useState<string[]>([]);
  const [selected, setSelected] = useState('');
  const [scan, setScan] = useState(0);
  const [scanning, setScanning] = useState(true);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const repoPath = repositories.includes(selected) ? selected : repositories[0];

  useEffect(() => {
    let ignore = false;
    setScanning(true);
    setError('');
    api.gitPanel(workspaceId, room?.id ?? null, '.').repositories()
      .then(paths => { if (!ignore) setRepositories(paths); })
      .catch(err => { if (!ignore) setError(String(err)); })
      .finally(() => { if (!ignore) setScanning(false); });
    return () => { ignore = true; };
  }, [workspaceId, room?.id, scan]);

  return (
    <>
      <div className="flex items-center gap-2 px-2.5 pt-2 text-xs text-slate-300">
        <span className="shrink-0">{t.gitRepository}</span>
        <select
          aria-label={t.gitRepository}
          className="flex-1 min-w-0 bg-slate-950 border border-slate-700 rounded px-1 py-1"
          value={repoPath ?? ''}
          disabled={busy || scanning || !repoPath}
          onChange={e => setSelected(e.target.value)}
        >
          {repositories.map(path => <option key={path} value={path}>{path === '.' ? t.gitRoot : path}</option>)}
        </select>
        <button type="button" title={t.inspectorRefresh} disabled={busy || scanning}
          className="p-1 rounded hover:bg-slate-800 cursor-pointer" onClick={() => setScan(n => n + 1)}>
          <RefreshCw className={`w-3.5 h-3.5 ${scanning ? 'animate-spin' : ''}`} />
        </button>
      </div>
      {error && <div role="alert" className="p-2 text-xs break-all text-rose-300">{error}</div>}
      {repoPath && (
        <div className="flex shrink-0 gap-1 mx-2.5 my-2 p-0.5 rounded-lg bg-slate-900 text-[11px]">
          {([[false, FileCode2, t.gitWorkingTree], [true, History, t.gitHistory]] as const).map(([history, Icon, label]) => (
            <button key={label} type="button" aria-pressed={showHistory === history} disabled={busy}
              onClick={() => setShowHistory(history)}
              className="flex flex-1 items-center justify-center gap-1.5 py-1 rounded-md text-slate-400 cursor-pointer hover:text-slate-200 aria-pressed:text-violet-200 aria-pressed:bg-violet-500/20 disabled:opacity-50">
              <Icon className="w-3.5 h-3.5" />{label}
            </button>
          ))}
        </div>
      )}
      {repoPath ? (
        <RepositoryChanges key={repoPath} {...props} repoPath={repoPath} showHistory={showHistory}
          refreshSignal={props.refreshSignal + scan} onBusy={setBusy} />
      ) : !scanning && !error && <div className="p-3 text-xs text-slate-400">{t.gitNoRepo}</div>}
    </>
  );
}

const RepositoryChanges: React.FC<GitChangesPanelProps & {
  repoPath: string;
  showHistory: boolean;
  onBusy: (busy: boolean) => void;
}> = ({
  repoPath,
  showHistory,
  onBusy,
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
  const git = useMemo(() => api.gitPanel(workspaceId, room?.id ?? null, repoPath), [workspaceId, room?.id, repoPath]);
  const [selectedFile, setSelectedFile] = useState<GitFileChange | null>(null);
  const statusVersion = useRef(0);
  const [diffData, setDiffData] = useState<GitDiffFile | null>(null);
  const [loadingDiff, setLoadingDiff] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [infoMsg, setInfoMsg] = useState<string | null>(null);

  // Worktree controls
  const [showEnableWt, setShowEnableWt] = useState(false);
  const [branchInput, setBranchInput] = useState('');
  const [commitMsg, setCommitMsg] = useState('');
  const [pendingStage, setPendingStage] = useState<{ paths: string[]; bytes: number } | null>(null);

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

  useEffect(() => {
    onBusy(!!busyAction);
    return () => onBusy(false);
  }, [onBusy, busyAction]);

  const loadStatus = useCallback(async () => {
    const version = ++statusVersion.current;
    setPendingStage(null);
    setLoadingStatus(true);
    setErrorMsg(null);
    try {
      const res = await git.status();
      if (version !== statusVersion.current) return;
      setStatusData(res);
      setSelectedFile(prev => prev && (res.changes.find(c => c.path === prev.path && c.staged === prev.staged)
        ?? res.changes.find(c => c.path === prev.path) ?? null));
    } catch (err) {
      if (version !== statusVersion.current) return;
      setStatusData(null);
      setSelectedFile(null);
      setErrorMsg(String(err));
    } finally {
      if (version === statusVersion.current) setLoadingStatus(false);
    }
  }, [git]);

  useEffect(() => {
    if (active && !showHistory) void loadStatus();
  }, [active, showHistory, refreshSignal, loadStatus]);

  useEffect(() => {
    let ignore = false;
    setDiffData(null);
    setEditingLine(null);
    setLoadingDiff(!!selectedFile);
    if (selectedFile) {
      git.diff(selectedFile.path, selectedFile.staged)
        .then(data => { if (!ignore) setDiffData(data); })
        .catch(err => { if (!ignore) setErrorMsg(String(err)); })
        .finally(() => { if (!ignore) setLoadingDiff(false); });
    }
    return () => { ignore = true; };
  }, [git, selectedFile]);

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

  const repo = statusData?.repo;
  const changes = statusData?.changes ?? [];
  const staged = changes.filter(c => c.staged);
  const unstaged = changes.filter(c => !c.staged);
  const locked = !!busyAction || loadingStatus;
  const conflicts = changes.some(c => c.status === 'conflicted');
  const canCommit = !locked && !conflicts && !!commitMsg.trim() && staged.length > 0;

  const runAction = async (request: GitAction) => {
    if (locked || (request.action === 'commit' && !canCommit)) return;
    setBusyAction(request.action);
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const out = await git.execute(request);
      if (request.action === 'commit' || request.action === 'switch') setCommitMsg('');
      if (request.action === 'switch') {
        setSelectedFile(null);
        setAnnotations([]);
      }
      if (out) setInfoMsg(out);
      await loadStatus();
    } catch (err) {
      await loadStatus();
      setErrorMsg(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const updateIndex = (files: GitFileChange[], unstage: boolean) => {
    const paths = files.map(file => file.path);
    const bytes = files.reduce((total, file) => total + file.size_bytes, 0);
    if (!unstage && bytes >= largeStageBytes) {
      setPendingStage({ paths, bytes });
      return;
    }
    void runAction({ action: unstage ? 'unstage' : 'stage', paths });
  };

  const handleCommit = () => runAction({ action: 'commit', message: commitMsg.trim() });

  const handleMerge = async () => {
    if (!room) return;
    setBusyAction('merge');
    setErrorMsg(null);
    setInfoMsg(null);
    try {
      const res: GitMergeResult = await api.mergeRoomWorktree(
        workspaceId,
        room.id,
        null,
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
    const notes = repoPath === '.' ? annotations : annotations.map(a => ({ ...a, filePath: repoPath + '/' + a.filePath }));
    return formatAnnotationPayload(notes, target, repo?.current_branch);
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

  if (showHistory) {
    return <GitHistoryPanel git={git} lang={lang} refreshSignal={refreshSignal} />;
  }

  if (pendingStage) {
    return (
      <div role="alert" className="m-2 p-3 rounded-lg border border-amber-500/40 bg-amber-950/40 text-amber-200 text-xs">
        {t.gitLargeStage(pendingStage.paths.length, formatSize(pendingStage.bytes))}
        <div className="mt-2 flex justify-end gap-2">
          <button type="button" onClick={() => setPendingStage(null)}
            className="px-2 py-1 rounded bg-slate-800 text-slate-200 cursor-pointer">{t.cancel}</button>
          <button type="button" disabled={locked} onClick={() => {
            setPendingStage(null);
            void runAction({ action: 'stage', paths: pendingStage.paths });
          }} className="px-2 py-1 rounded bg-amber-600 text-white cursor-pointer">{t.gitStage}</button>
        </div>
      </div>
    );
  }

  return (
    <div className="flex-1 min-h-0 flex flex-col border-b border-slate-800/80 overflow-hidden">
      <div className="p-2.5 border-b border-slate-800/80 space-y-2 bg-slate-900/50 shrink-0 max-h-[55%] overflow-auto">
        <div className="flex items-center gap-1.5 text-[11px] text-slate-200">
          <GitBranch className="w-3.5 h-3.5 text-violet-400 shrink-0" />
          <select
            aria-label={t.gitBranch}
            title={repo?.is_worktree ? t.gitBound : t.gitBranch}
            className="flex-1 min-w-0 bg-slate-950 border border-slate-700 rounded px-1 py-1"
            value={repo?.current_branch ? 'local:' + repo.current_branch : ''}
            disabled={locked || !repo || repo.is_worktree}
            onChange={e => {
              const value = e.target.value;
              void runAction({ action: 'switch', remote: value.startsWith('remote:'), branch: value.slice(value.indexOf(':') + 1) });
            }}
          >
            {repo?.current_branch && !statusData?.branches.includes(repo.current_branch) &&
              <option value={'local:' + repo.current_branch}>{repo.current_branch}</option>}
            <optgroup label={t.gitLocal}>
              {statusData?.branches.map(b => <option key={b} value={'local:' + b}>{b}</option>)}
            </optgroup>
            {!!statusData?.remote_branches.length && <optgroup label={t.gitRemote}>
              {statusData.remote_branches.map(b => <option key={b} value={'remote:' + b}>{b}</option>)}
            </optgroup>}
          </select>
          {(loadingStatus || busyAction) && <LoaderCircle className="w-3.5 h-3.5 shrink-0 animate-spin" />}
        </div>
        {repo && statusData && (
          <div className="flex items-center gap-1 text-[11px] text-slate-300">
            <span className="flex-1 truncate" title={statusData.upstream ?? undefined}>
              {repo.is_worktree ? 'Worktree' : statusData.upstream}
              {(repo.is_worktree || statusData.upstream) && ` ↑${statusData.ahead} ↓${statusData.behind}`}
            </span>
            <button type="button" disabled={locked || statusData.detached || !statusData.upstream}
              onClick={() => void runAction({ action: 'pull' })}
              className="inline-flex items-center gap-1 rounded px-2 py-1 bg-slate-800 hover:bg-slate-700 disabled:opacity-40 cursor-pointer">
              <ArrowDown className="w-3 h-3" />{t.gitPull}
            </button>
            <button type="button" disabled={locked || statusData.detached}
              title={statusData.upstream ?? t.gitPublish} onClick={() => void runAction({ action: 'push' })}
              className="inline-flex items-center gap-1 rounded px-2 py-1 bg-slate-800 hover:bg-slate-700 disabled:opacity-40 cursor-pointer">
              <ArrowUp className="w-3 h-3" />{t.gitPush}
            </button>
          </div>
        )}

        {repoPath === '.' && repo?.is_git_repo && room && !room.worktree_path && (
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

        {repo?.is_git_repo && (changes.length > 0 || repo.is_worktree) && (
          <div className="space-y-1.5">
            <div className="flex items-center gap-1">
              <input
                type="text"
                value={commitMsg}
                onChange={(e) => setCommitMsg(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing && canCommit) void handleCommit();
                }}
                disabled={!!busyAction}
                placeholder={staged.length ? t.worktreeCommitPlaceholder : t.gitNeedStage}
                className="flex-1 min-w-0 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-[11px] text-slate-200 placeholder-slate-500 outline-none"
              />
              <button
                type="button"
                disabled={!canCommit}
                onClick={() => void handleCommit()}
                title={t.worktreeCommitBtn}
                className="inline-flex items-center gap-1 px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 disabled:opacity-40 text-slate-200 text-[11px] cursor-pointer shrink-0"
              >
                <GitCommitHorizontal className="w-3 h-3" />
                <span>{t.worktreeCommitBtn} ({staged.length})</span>
              </button>
            </div>
            {conflicts && <div className="text-[11px] text-amber-300">{t.gitConflicts}</div>}
            {repo.is_worktree && (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={locked || changes.length > 0}
                  title={changes.length ? t.gitCleanMerge : t.worktreeMergeBtn}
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
            <span className="truncate" title={infoMsg}>{infoMsg}</span>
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

      {repo?.is_git_repo && (
        <div className={`border-b border-slate-800/80 overflow-y-auto bg-slate-950/40 ${selectedFile ? 'max-h-[35%]' : 'flex-1 min-h-0'}`}>
          {changes.length === 0 ? (
            <div className="p-3 text-[11px] text-slate-400 text-center">{t.worktreeCleanState}</div>
          ) : [true, false].map(isStaged => {
            const files = isStaged ? staged : unstaged;
            const Icon = isStaged ? Minus : Plus;
            return (
              <section key={String(isStaged)} className="text-[11px]">
                <div className="sticky top-0 z-10 px-2 py-1 flex items-center justify-between bg-slate-900 text-slate-300">
                  <span className="font-semibold">{isStaged ? t.gitStaged : t.gitUnstaged} ({files.length})</span>
                  <button type="button" disabled={locked || !files.length}
                    onClick={() => updateIndex(files, isStaged)}
                    className="flex items-center gap-1 rounded hover:bg-slate-700 text-sky-300 disabled:opacity-40 cursor-pointer px-1 py-0.5">
                    <Icon className="w-3 h-3" />{isStaged ? t.gitUnstageAll : t.gitStageAll}
                  </button>
                </div>
                {files.map(c => {
                  const badge = statusBadge(c.status);
                  const isSelected = selectedFile?.path === c.path && selectedFile.staged === c.staged;
                  const annCount = annotations.filter(a => a.filePath === c.path).length;
                  const label = isStaged ? t.gitUnstage : t.gitStage;
                  return (
                    <div key={c.path} className={`flex items-center px-1 gap-1 ${isSelected
                      ? 'bg-blue-600/20 text-blue-200' : 'text-slate-300 hover:bg-slate-800/70'}`}>
                      <button type="button" title={c.old_path ? c.old_path + ' → ' + c.path : c.path}
                        onClick={() => setSelectedFile(isSelected ? null : c)}
                        className="flex flex-1 min-w-0 items-center gap-1.5 px-1 py-1 text-left font-mono cursor-pointer">
                        <span className={`w-4 h-4 rounded border text-[10px] font-bold flex items-center justify-center shrink-0 ${badge.cls}`}>
                          {badge.label}
                        </span>
                        <FileCode2 className="w-3 h-3 text-slate-500 shrink-0" />
                        <span className="truncate flex-1">{c.path}</span>
                        {annCount > 0 && <span className="px-1 rounded bg-amber-500/20 text-amber-300">{annCount}</span>}
                        {c.size_bytes >= largeStageBytes && <span className="text-amber-300">{formatSize(c.size_bytes)}</span>}
                        {c.additions > 0 && <span className="text-emerald-400">+{c.additions}</span>}
                        {c.deletions > 0 && <span className="text-rose-400">-{c.deletions}</span>}
                      </button>
                      <button type="button" title={label} aria-label={label + ' ' + c.path}
                        disabled={locked} onClick={() => updateIndex([c], isStaged)}
                        className="p-1 text-sky-300 rounded hover:bg-slate-700 disabled:opacity-40 cursor-pointer">
                        <Icon className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  );
                })}
              </section>
            );
          })}
        </div>
      )}

      {/* Diff Line Viewer */}
      <div className={`min-h-0 overflow-auto bg-slate-950/70 font-mono text-[11px] ${selectedFile ? 'flex-1' : 'hidden'}`}>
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
                <span className="truncate font-mono text-slate-200">{selectedFile?.staged ? t.gitStaged : t.gitUnstaged} · {diffData.path}</span>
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
