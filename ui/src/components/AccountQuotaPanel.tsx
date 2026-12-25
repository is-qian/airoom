import { useEffect, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { api } from '../api';
import { getDemoScene } from '../demoData';
import { getT, type Lang } from '../i18n';
import type { AccountQuota, ProviderConfig, QuotaWindow } from '../types';

interface Props {
  lang: Lang;
  providers: Pick<ProviderConfig, 'id' | 'name' | 'kind'>[];
}

function windowLabel(window: QuotaWindow, lang: Lang) {
  const t = getT(lang);
  const mins = window.minutes;
  if (!mins) {
    if (window.label === 'primary') return t.quotaPrimary;
    if (window.label === 'secondary') return t.quotaSecondary;
    return window.label;
  }
  const [unit, divisor] = mins % 1440 === 0 ? ['day', 1440] : mins % 60 === 0 ? ['hour', 60] : ['minute', 1];
  return new Intl.NumberFormat(lang, { style: 'unit', unit, unitDisplay: 'long' }).format(mins / divisor);
}

function QuotaDetails({ quota, lang }: { quota: AccountQuota; lang: Lang }) {
  const t = getT(lang);
  if (quota.status !== 'available') {
    return <p className="text-amber-300">{quota.status === 'signed_out' ? t.quotaSignedOut : t.quotaApiKey}</p>;
  }
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });
  const percent = new Intl.NumberFormat(lang, { style: 'percent', maximumFractionDigits: 2 });
  return (
    <>
      {quota.windows.map((window, index) => {
        const left = window.remaining_percent;
        const label = windowLabel(window, lang);
        return (
          <article key={index} className="border border-slate-800 rounded-xl p-3 bg-slate-900/70 space-y-2">
            <div className="flex gap-2 items-center">
              <h3 className="font-semibold break-words min-w-0">{window.group}</h3>
              {quota.plan && <span className="ml-auto rounded px-2 bg-slate-800 text-slate-300 capitalize">{quota.plan}</span>}
            </div>
            <div className="flex items-baseline justify-between gap-2">
              <span>{label}</span>
              <span className="shrink-0 text-slate-400">{t.quotaRemaining}{' '}
                <strong className={`text-xl ${left <= 10 ? 'text-rose-300' : left <= 25 ? 'text-amber-300' : 'text-cyan-300'}`}>
                  {percent.format(left / 100)}
                </strong>
              </span>
            </div>
            <div className="h-1.5 bg-slate-800 rounded-full overflow-hidden"
              role="meter" aria-label={`${window.group} ${label} ${t.quotaRemaining}`} aria-valuemin={0} aria-valuenow={left} aria-valuemax={100}>
              <div className={`h-full ${left <= 10 ? 'bg-rose-400' : left <= 25 ? 'bg-amber-400' : 'bg-cyan-400'}`}
                style={{ width: `${left}%` }} />
            </div>
            {window.resets_at && <div className="text-slate-400 text-[11px]">
              {t.quotaResets} · {date.format(window.resets_at * 1000)}
            </div>}
          </article>
        );
      })}
      {quota.credits && <div className="flex justify-between"><span>{t.quotaCredits}</span><strong>{quota.credits}</strong></div>}
      {!quota.windows.length && !quota.credits && <p>{t.quotaEmpty}</p>}
    </>
  );
}

export function AccountQuotaPanel({ providers, lang }: Props) {
  const t = getT(lang);
  const [selection, setSelection] = useState('');
  const provider = providers.find(p => p.id === selection) ?? providers.find(p => p.kind === 'codex_cli') ?? providers[0];
  const id = getDemoScene() ? undefined : provider?.id;
  const [refresh, setRefresh] = useState(0);
  const [result, setResult] = useState<{ id: string; data: AccountQuota | null; checked: Date }>();
  const current = result?.id === id ? result : undefined;
  const loading = !!id && !current;

  useEffect(() => {
    if (!id) return;
    let disposed = false;
    api.accountQuota(id).then(data => {
      if (!disposed) setResult({ id, data, checked: new Date() });
    }).catch(() => {
      if (!disposed) setResult({ id, data: null, checked: new Date() });
    });
    return () => { disposed = true; };
  }, [id, refresh]);

  return (
    <div className="min-h-0 overflow-y-auto p-3 space-y-3 leading-5" aria-busy={loading}>
      {id && <div className="flex items-center gap-2">
        <select aria-label={t.quotaProvider} value={id} onChange={e => {
          setResult(undefined);
          setSelection(e.target.value);
        }} className="min-w-0 flex-1 truncate rounded-lg bg-slate-900 border border-slate-700 p-2">
          {providers.map(p => <option key={p.id} value={p.id}>{p.name || p.id}</option>)}
        </select>
        <button type="button" title={t.inspectorRefresh} aria-label={t.inspectorRefresh} disabled={loading}
          className="p-2 hover:bg-slate-800 rounded-lg cursor-pointer disabled:opacity-50"
          onClick={() => { setResult(undefined); setRefresh(n => n + 1); }}>
          <RefreshCw className={`w-4 h-4 ${loading ? 'animate-spin' : ''}`} />
        </button>
      </div>}
      {loading && <p role="status" className="text-slate-400">{t.quotaChecking}</p>}
      {current && (current.data ? <>
        <QuotaDetails lang={lang} quota={current.data} />
        <p className="text-[11px] text-slate-400">{t.quotaUpdated} · {current.checked.toLocaleString(lang)}</p>
      </> : <p role="alert" className="text-rose-300">{t.quotaError}</p>)}
      <p className="text-[11px] text-slate-400">{t.quotaHint}</p>
    </div>
  );
}
