import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { Check, ChevronLeft, ChevronRight, Copy, GitBranch, LoaderCircle, X } from 'lucide-react';
import type { api } from '../api';
import { copyTextToClipboard } from '../clipboard';
import { getT, type Lang } from '../i18n';
import type { GitCommit, GitCommitFile, GitCommitFiles, GitDiffFile, GitHistory } from '../types';
import { DiffRow, FileBadge, LineCounts } from './GitDiff';

type HistoryProps = {
  git: ReturnType<typeof api.gitPanel>;
  lang: Lang;
  refreshSignal: number;
};

export function GitHistoryPanel({ git, lang, refreshSignal }: HistoryProps) {
  const t = getT(lang);
  const [page, setPage] = useState<GitHistory | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const version = useRef(0);

  const load = useCallback(async (previous?: GitHistory) => {
    const request = ++version.current;
    setLoading(true);
    setError('');
    try {
      const next = await git.history(previous?.commits.length ?? 0, previous?.commits[0]?.hash ?? null);
      if (request !== version.current) return;
      setPage(current => {
        if (previous && next.offset > 0) {
          return { ...next, commits: [...previous.commits, ...next.commits] };
        }
        // Background refreshes should leave already loaded pages in place.
        if (current && current.commits[0]?.hash === next.commits[0]?.hash && current.commits.length > next.commits.length) {
          return { ...current, branch: next.branch };
        }
        return next;
      });
    } catch (err) {
      if (request === version.current) setError(String(err));
    } finally {
      if (request === version.current) setLoading(false);
    }
  }, [git]);

  useEffect(() => {
    void load();
    return () => { version.current++; };
  }, [load, refreshSignal]);

  return (
    <section aria-label={t.gitHistory} aria-busy={loading}
      className="flex flex-col flex-1 min-h-0 border-y border-slate-800/80 text-[11px]">
      <div className="flex items-center gap-1.5 px-3 py-2 bg-slate-900/50 text-slate-300">
        <GitBranch className="w-3.5 h-3.5 text-violet-400 shrink-0" />
        <span className="flex-1 truncate" title={page?.branch ?? undefined}>{page?.branch || 'HEAD'}</span>
        {loading && <LoaderCircle className="w-3.5 h-3.5 animate-spin" />}
      </div>
      {error && <div role="alert" className="p-2 text-rose-300 break-all">{error}</div>}
      {page && (
        <div key={page.commits[0]?.hash} className="overflow-y-auto min-h-0">
          {!page.commits.length && <p className="p-4 text-center text-slate-400">{t.gitNoCommits}</p>}
          {page.commits.map(commit => <CommitRow git={git} key={commit.hash} commit={commit} lang={lang} />)}
          {page.has_more && (
            <button type="button" onClick={() => void load(page)} disabled={loading}
              className="w-full p-2.5 cursor-pointer text-violet-300 hover:bg-slate-800 disabled:opacity-50">
              {t.gitOlderCommits}
            </button>
          )}
        </div>
      )}
    </section>
  );
}

type CommitProps = Pick<HistoryProps, 'git' | 'lang'> & { commit: GitCommit };

const CommitRow = memo(function CommitRow({ git, commit, lang }: CommitProps) {
  const [expanded, setExpanded] = useState(false);
  const t = getT(lang);
  const [copied, setCopied] = useState<boolean | null>(null);
  useEffect(() => {
    if (copied === null) return;
    const timer = window.setTimeout(() => setCopied(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const date = new Date(commit.committed_at);
  const message = commit.message.trim() || t.gitEmptyMessage;
  const end = message.indexOf('\n');
  return (
    <details onToggle={event => setExpanded(event.currentTarget.open)} className="group border-b border-slate-800/80 open:bg-slate-900/60">
      <summary className="cursor-pointer list-none px-2.5 py-2 hover:bg-slate-800/50 [&::-webkit-details-marker]:hidden">
        <div className="flex gap-1.5 items-start">
          <ChevronRight className="mt-0.5 w-3.5 h-3.5 shrink-0 text-slate-500 group-open:rotate-90" />
          <span className="text-xs leading-4 text-slate-100 line-clamp-2 break-words min-w-0 group-open:line-clamp-none">
            {end < 0 ? message : message.slice(0, end)}
          </span>
        </div>
        <div className="flex items-center gap-2 mt-1 ml-5 text-slate-400">
          <code className="text-violet-300">{commit.hash.slice(0, 8)}</code>
          <span className="flex-1 truncate" title={commit.author}>{commit.author}</span>
          <time className="shrink-0 text-[10px]" dateTime={commit.committed_at} title={commit.committed_at}>
            {date.toLocaleString(lang, { dateStyle: 'short', timeStyle: 'short', hour12: false })}
          </time>
        </div>
      </summary>
      <div className="pl-7 pr-2.5 pb-2.5 space-y-2">
        {end >= 0 && (
          <p className="text-slate-300 whitespace-pre-wrap break-words">{message.slice(end + 1).trimStart()}</p>
        )}
        <div className="flex items-center gap-1.5">
          <code className="select-all text-[10px] text-slate-400 break-all">{commit.hash}</code>
          <button type="button" title={copied ? t.copied : t.gitCopyHash}
            aria-label={copied ? t.copied : t.gitCopyHash}
            onClick={async () => setCopied(await copyTextToClipboard(commit.hash))}
            className="p-1 rounded text-violet-300 hover:bg-slate-700 cursor-pointer shrink-0">
            {copied ? <Check className="w-3.5 h-3.5 text-emerald-300" /> : <Copy className="w-3.5 h-3.5" />}
          </button>
        </div>
        {copied === false && <p role="alert" className="text-rose-300">{t.gitCopyFailed}</p>}
      </div>
      {expanded && <CommitFiles git={git} commit={commit} lang={lang} />}
    </details>
  );
});

function fileLabel(file: GitCommitFile) {
  return file.old_path ? `${file.old_path} → ${file.path}` : file.path;
}

function CommitFiles({ git, commit, lang }: CommitProps) {
  const t = getT(lang);
  const [list, setList] = useState<GitCommitFiles | null>(null);
  const [error, setError] = useState('');
  const [selected, setSelected] = useState<number | null>(null);
  useEffect(() => {
    let ignore = false;
    git.commitFiles(commit.hash)
      .then(result => { if (!ignore) setList(result); })
      .catch(err => { if (!ignore) setError(String(err)); });
    return () => { ignore = true; };
  }, [git, commit.hash]);

  if (error) return <div role="alert" className="px-3 pb-2 text-rose-300 break-all">{error}</div>;
  if (!list) return <LoaderCircle className="mx-auto mb-2 w-4 h-4 animate-spin text-slate-400" />;

  const { files, truncated } = list;
  return (
    <div className="mx-2 pb-2">
      {truncated && <p className="p-1 text-amber-300">{t.gitFilesTruncated}</p>}
      {files.length > 0 ? (
        <div className="flex items-center gap-1.5 px-1 py-1 text-slate-400">
          {t.gitChangedFiles} <span className="text-slate-300">{files.length}</span>
        </div>
      ) : !truncated && <p className="p-1 text-slate-400">{t.gitNoChangedFiles}</p>}
      {files.map((file, index) => (
        <button key={file.path} type="button" title={fileLabel(file)} aria-haspopup="dialog"
          onClick={() => setSelected(index)}
          className="w-full flex items-center gap-1.5 px-1 py-1.5 text-left font-mono rounded cursor-pointer text-slate-300 hover:bg-slate-800 hover:text-white">
          <FileBadge status={file.status} />
          <span className="break-all flex-1 min-w-0">{fileLabel(file)}</span>
          <LineCounts file={file} />
          <ChevronRight className="w-3 h-3 shrink-0 text-slate-500" />
        </button>
      ))}
      {selected !== null && (
        <CommitDiffDialog git={git} commit={commit} lang={lang} files={files}
          index={selected} select={setSelected} />
      )}
    </div>
  );
}

function CommitDiffDialog({ git, commit, lang, files, index, select }: CommitProps & {
  files: GitCommitFile[];
  index: number;
  select: (index: number | null) => void;
}) {
  const t = getT(lang);
  const dialog = useRef<HTMLDialogElement>(null);
  const file = files[index];
  useEffect(() => { dialog.current?.showModal(); }, []);
  const button = 'p-1.5 rounded cursor-pointer hover:bg-slate-700 disabled:opacity-30 disabled:cursor-default';
  return (
    <dialog ref={dialog} aria-label={fileLabel(file)} onClose={() => select(null)}
      onClick={event => { if (event.target === event.currentTarget) dialog.current?.close(); }}
      className="m-auto w-[94vw] max-w-5xl rounded-xl border border-slate-700 bg-slate-950 shadow-2xl backdrop:bg-black/60">
      <div className="flex flex-col h-[min(80vh,46rem)] text-xs text-slate-200">
        <header className="flex items-center gap-2 px-3 py-2 bg-slate-900 border-b border-slate-800">
          <code className="text-violet-300">{commit.hash.slice(0, 8)}</code>
          <span className="flex-1 truncate">{commit.message.split('\n')[0] || t.gitEmptyMessage}</span>
          {files.length > 1 && <>
            <button type="button" className={button} disabled={!index} onClick={() => select(index - 1)}
              title={t.gitPreviousFile} aria-label={t.gitPreviousFile}><ChevronLeft className="w-4 h-4" /></button>
            <span className="tabular-nums text-slate-400">{index + 1} / {files.length}</span>
            <button type="button" className={button} disabled={index === files.length - 1} onClick={() => select(index + 1)}
              title={t.gitNextFile} aria-label={t.gitNextFile}><ChevronRight className="w-4 h-4" /></button>
          </>}
          <button type="button" className={button} onClick={() => dialog.current?.close()}
            title={t.close} aria-label={t.close}><X className="w-4 h-4" /></button>
        </header>
        <div className="flex items-center gap-2 px-3 py-2 font-mono border-b border-slate-800">
          <FileBadge status={file.status} />
          <span className="flex-1 break-all">{fileLabel(file)}</span>
          <LineCounts file={file} />
        </div>
        <CommitDiff key={file.path} git={git} commit={commit} lang={lang} path={file.path} />
      </div>
    </dialog>
  );
}

function CommitDiff({ git, commit, lang, path }: CommitProps & { path: string }) {
  const t = getT(lang);
  const [diff, setDiff] = useState<GitDiffFile | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let ignore = false;
    git.commitDiff(commit.hash, path)
      .then(result => { if (!ignore) setDiff(result); })
      .catch(err => { if (!ignore) setError(String(err)); });
    return () => { ignore = true; };
  }, [git, commit.hash, path]);

  if (error) return <div role="alert" className="p-4 text-rose-300 break-all">{error}</div>;
  if (!diff) return <LoaderCircle className="m-6 self-center w-5 h-5 animate-spin text-slate-400" />;
  if (diff.is_binary) return <p className="p-4 text-slate-400">{t.worktreeBinaryDiffHint}</p>;
  return <>
    {diff.truncated && <p className="px-3 py-2 text-amber-300">{t.worktreeTruncatedDiffHint}</p>}
    {!diff.lines.length && !diff.truncated && <p className="p-4 text-slate-400">{t.gitNoLineChanges}</p>}
    <div className="overflow-auto font-mono select-text flex-1">
      <div className="min-w-max">
        {diff.lines.map((line, idx) => <DiffRow key={idx} line={line} />)}
      </div>
    </div>
  </>;
}
