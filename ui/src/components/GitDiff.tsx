import type { GitCommitFile, GitDiffLine } from '../types';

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

export function FileBadge({ status }: { status: string }) {
  const badge = statusBadge(status);
  return (
    <span className={`w-4 h-4 rounded border text-[10px] font-bold flex items-center justify-center shrink-0 ${badge.cls}`}>
      {badge.label}
    </span>
  );
}

export function LineCounts({ file }: { file: GitCommitFile }) {
  return <>
    {file.additions > 0 && <span className="text-emerald-400">+{file.additions}</span>}
    {file.deletions > 0 && <span className="text-rose-400">-{file.deletions}</span>}
  </>;
}

const colors = {
  add: 'bg-emerald-950/35 text-emerald-200 hover:bg-emerald-950/55',
  del: 'bg-rose-950/35 text-rose-200 hover:bg-rose-950/55',
  hunk: 'bg-sky-950/30 text-sky-300',
  meta: 'text-slate-400',
  context: 'text-slate-300 hover:bg-slate-800/50',
};

export function DiffRow({ line, onClick, children }: {
  line: GitDiffLine;
  onClick?: () => void;
  children?: React.ReactNode;
}) {
  return (
    <div onClick={onClick}
      className={`group flex items-stretch leading-5 px-1.5 ${colors[line.kind]} ${onClick ? 'cursor-pointer' : ''}`}>
      <span className="min-w-10 text-right pr-1.5 text-slate-500 select-none shrink-0">{line.old_line}</span>
      <span className="min-w-10 text-right pr-1.5 text-slate-500 select-none shrink-0">{line.new_line}</span>
      <span className="w-4 text-center select-none shrink-0">
        {line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ''}
      </span>
      <span className="whitespace-pre flex-1 pr-2">{line.content}</span>
      {children}
    </div>
  );
}
