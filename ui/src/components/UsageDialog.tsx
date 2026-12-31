import { useEffect, useRef, useState } from 'react';
import { ChartColumn, RefreshCw, X } from 'lucide-react';
import { api } from '../api';
import { usageGroups, usageSince, usageTotals } from '../apiUsage';
import { getDemoScene } from '../demoData';
import { getT, type Lang } from '../i18n';
import { AccountQuotaPanel } from './AccountQuotaPanel';
import type { Agent, ApiUsageRow, ProviderConfig, RoomAgentStats } from '../types';

interface Props {
  workspaceId: string;
  workspaceName: string;
  lang: Lang;
  agents: Agent[];
  roomAgentStats?: RoomAgentStats[];
}

export function UsageDialog({ providers, onClose, ...props }: Props & {
  providers: Pick<ProviderConfig, 'id' | 'name' | 'kind'>[];
  onClose: () => void;
}) {
  const t = getT(props.lang);
  const dialog = useRef<HTMLDialogElement>(null);
  const [project, setProject] = useState(false);
  const showProject = project && !!props.workspaceId;

  useEffect(() => {
    dialog.current?.showModal();
  }, []);

  return (
    <dialog ref={dialog} onClose={onClose} aria-label={showProject ? t.usageProject : t.apiUsage}
      onClick={e => { if (e.target === e.currentTarget) e.currentTarget.close(); }}
      className="mx-auto mt-[12vh] w-[calc(100%-2rem)] max-w-lg rounded-2xl border border-slate-700 bg-slate-950 shadow-2xl backdrop:bg-black/60 backdrop:backdrop-blur-xs">
      <div className="flex max-h-[80vh] flex-col text-xs tabular-nums text-slate-200">
        <div className="flex shrink-0 gap-4 px-4 border-b border-slate-800 bg-slate-900">
          {[false, true].map(value => (
            <button type="button" key={String(value)} aria-pressed={showProject === value}
              disabled={value && !props.workspaceId} onClick={() => setProject(value)}
              className="py-3 text-sm font-semibold text-slate-400 hover:text-white aria-pressed:text-cyan-300 border-b-2 border-transparent aria-pressed:border-cyan-400 cursor-pointer disabled:opacity-50">
              {value ? t.usageProject : t.apiUsage}
            </button>
          ))}
          <button type="button" aria-label={t.close} title={t.close} onClick={() => dialog.current?.close()}
            className="ml-auto self-center p-1.5 rounded-lg text-slate-400 hover:bg-slate-800 hover:text-white cursor-pointer">
            <X className="w-4 h-4" />
          </button>
        </div>
        {showProject ? <ProjectUsage key={props.workspaceId} {...props} /> :
          <AccountQuotaPanel providers={providers} lang={props.lang} />}
      </div>
    </dialog>
  );
}

function ProjectUsage({ workspaceId, workspaceName, lang, agents, roomAgentStats }: Props) {
  const t = getT(lang);
  const ranges = [[1, t.usageToday], ['24h', t.usageLast24h], [7, t.usageWeek], [30, t.usageMonth], [0, t.usageAll]] as const;
  const [range, setRange] = useState<typeof ranges[number][0]>(1);
  const [by, setBy] = useState<'agent' | 'model'>('agent');
  const [refresh, setRefresh] = useState(0);
  const [rows, setRows] = useState<ApiUsageRow[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  useEffect(() => {
    if (range === 0) return;
    const midnight = new Date();
    midnight.setHours(24, 0, 0, 0);
    const delay = range === '24h' ? 60_000 : midnight.getTime() - Date.now();
    const timer = window.setTimeout(() => setRefresh(n => n + 1), delay);
    return () => window.clearTimeout(timer);
  }, [range, refresh]);

  useEffect(() => {
    let disposed = false;
    setLoading(true);
    setError(false);
    const request = getDemoScene() ? Promise.resolve([]) :
      range === '24h' ? api.apiUsage24h(workspaceId) : api.apiUsage(workspaceId, usageSince(range));
    request.then((data) => {
      if (!disposed) setRows(data);
    }).catch(() => {
      if (!disposed) setError(true);
    }).finally(() => {
      if (!disposed) setLoading(false);
    });
    return () => { disposed = true; };
  }, [workspaceId, range, refresh, roomAgentStats]);

  const total = usageTotals(rows);
  const number = (n: number) => n.toLocaleString(lang);
  const usd = new Intl.NumberFormat(lang, { style: 'currency', currency: 'USD', maximumFractionDigits: 6 });

  function breakdown(sum: ReturnType<typeof usageTotals>) {
    return (
      <dl className="grid grid-cols-[1fr_auto] items-baseline gap-x-2 gap-y-1.5 text-slate-400">
        <dt>{t.inspectorInputLabel}</dt><dd className="text-right text-slate-200">{number(sum.input)}</dd>
        <dt className="pl-2 text-[11px]">{t.usageCached}</dt><dd className="text-right text-cyan-300">{number(sum.cached)}</dd>
        <dt>{t.inspectorOutputLabel}</dt><dd className="text-right text-slate-200">{number(sum.output)}</dd>
        {sum.estimated > 0 && <>
          <dt>{t.usageEstimated}</dt><dd className="text-right text-amber-300">~{number(sum.estimated)}</dd>
        </>}
        <dt>{t.usageCost}{sum.priced > 0 && <span className="ml-1 text-[10px]">({t.usageTurns(sum.priced)})</span>}</dt>
        <dd className="text-right text-slate-200">{sum.priced ? usd.format(sum.cost) : t.usageNoCost}</dd>
      </dl>
    );
  }

  return (
    <section className="flex min-h-0 flex-1 flex-col text-xs tabular-nums text-slate-200" aria-label={t.usageProject}>
      <div className="p-3 border-b border-slate-800 space-y-3">
        <div className="flex items-center gap-2">
          <ChartColumn className="w-4 h-4 shrink-0 text-cyan-400" />
          <h2 className="font-semibold shrink-0">{t.usageProject}</h2>
          <span className="truncate text-slate-400" title={workspaceName}>{workspaceName}</span>
          <button type="button" title={t.inspectorRefresh} aria-label={t.inspectorRefresh}
            className="ml-auto p-1.5 hover:bg-slate-800 rounded-lg cursor-pointer" onClick={() => setRefresh(n => n + 1)}>
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
          </button>
        </div>
        <div className="flex bg-slate-900 rounded-lg p-0.5">
          {ranges.map(([value, label]) => (
            <button type="button" key={value} aria-pressed={range === value}
              onClick={() => { if (range !== value) { setRows([]); setLoading(true); setRange(value); } }}
              className="flex-1 whitespace-nowrap py-1.5 text-[11px] text-slate-400 rounded-md hover:text-white aria-pressed:bg-slate-700 aria-pressed:text-white cursor-pointer">
              {label}
            </button>
          ))}
        </div>
      </div>
      <div className="min-h-0 overflow-y-auto p-3 space-y-4" aria-busy={loading}>
        {error ? <p role="alert" className="text-rose-300">{t.usageError}</p> :
          !rows.length ? (!loading && <p className="text-slate-400 leading-5">{t.usageEmpty}</p>) : (
          <>
            <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-3 space-y-3">
              <div className="flex justify-between text-slate-400">
                <span>{t.usageReported}</span><span>{t.usageTurns(total.turns)}</span>
              </div>
              <p className="text-2xl font-semibold text-cyan-300 break-all">{number(total.reported)}</p>
              {breakdown(total)}
            </div>
            <div>
              <div className="flex gap-4 border-b border-slate-800">
                {(['agent', 'model'] as const).map(key => (
                  <button type="button" key={key} aria-pressed={by === key} onClick={() => setBy(key)}
                    className="pb-2 text-slate-400 hover:text-white aria-pressed:text-cyan-300 border-b-2 border-transparent aria-pressed:border-cyan-400 cursor-pointer">
                    {key === 'agent' ? t.usageByAgent : t.usageByModel}
                  </button>
                ))}
              </div>
              {usageGroups(rows, by).map(({ key, first, totals }) => {
                const agent = agents.find(a => a.id === first.agent_id);
                const name = by === 'agent' ? (agent ? `${agent.avatar} ${agent.name}` : t.usageDeleted) : first.model || t.usageUnnamed;
                return (
                  <details key={key} className="py-3 border-b border-slate-800 space-y-2">
                    <summary className="cursor-pointer text-slate-300 hover:text-white">
                      <span className="float-right ml-2 text-cyan-300">{number(totals.reported)}</span>
                      <span className="break-all">{name}</span>
                      <div className="flex justify-between gap-2 mt-1 text-[11px] text-slate-400">
                        <span className="truncate">{by === 'model' && first.provider_kind}</span>
                        {totals.estimated > 0 && <span className="text-amber-300">~{number(totals.estimated)}</span>}
                        <span className="shrink-0">{t.usageTurns(totals.turns)}</span>
                      </div>
                      {total.reported > 0 && <div className="mt-2 h-1 bg-slate-800 rounded-full overflow-hidden">
                        <div className="h-full bg-cyan-500 rounded-full" style={{ width: `${100 * totals.reported / total.reported}%` }} />
                      </div>}
                    </summary>
                    {breakdown(totals)}
                  </details>
                );
              })}
            </div>
          </>
        )}
        <p className="text-[11px] leading-5 text-slate-400">{t.usageHint}</p>
      </div>
    </section>
  );
}
