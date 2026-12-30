import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { Check, ChevronRight, Copy, GitBranch, LoaderCircle } from 'lucide-react';
import type { api } from '../api';
import { copyTextToClipboard } from '../clipboard';
import { getT, type Lang } from '../i18n';
import type { GitCommit, GitHistory } from '../types';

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
          {page.commits.map(commit => <CommitRow key={commit.hash} commit={commit} lang={lang} />)}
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

const CommitRow = memo(function CommitRow({ commit, lang }: { commit: GitCommit; lang: Lang }) {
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
    <details className="group border-b border-slate-800/80 open:bg-slate-900/60">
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
    </details>
  );
});
