import { useId, useState } from 'react';
import { Check, ChevronDown, LoaderCircle, RefreshCw } from 'lucide-react';
import { api } from '../api';
import type { TranslationMessages } from '../i18n';
import type { ModelOption, ProviderConfig } from '../types';

interface Props {
  t: TranslationMessages;
  label: string;
  provider?: ProviderConfig;
  savedProvider?: ProviderConfig;
  value: string;
  onChange: (id: string) => void;
  placeholder?: string;
  className: string;
}

export function ModelInput({
  t, label, provider, savedProvider, value, onChange, placeholder, className,
}: Props) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [models, setModels] = useState<ModelOption[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [filter, setFilter] = useState('');
  const available = provider && provider.kind !== 'mock';
  const unsaved = available && (
    provider.base_url !== savedProvider?.base_url ||
    provider.api_key !== savedProvider?.api_key ||
    provider.cli_args !== savedProvider?.cli_args
  );

  const load = async () => {
    if (!available || unsaved || loading) return;
    setLoading(true);
    setFailed(false);
    try {
      setModels(await api.listProviderModels(provider.id));
    } catch {
      setFailed(true);
    } finally {
      setLoading(false);
    }
  };

  const query = filter.trim().toLowerCase();
  const matches = models?.filter((m) => (m.name + ' ' + m.id).toLowerCase().includes(query));

  return (
    <div className="min-w-0">
      <div className="flex items-center justify-between gap-1 mb-1">
        <label htmlFor={id} className="text-slate-300">{label}</label>
        {available && (
          <button
            type="button"
            aria-expanded={open}
            className="inline-flex items-center gap-1 text-sky-400 hover:text-sky-200 cursor-pointer"
            onClick={() => {
              setOpen(!open);
              setFilter('');
              if (!open && (!models || failed)) void load();
            }}
          >
            {t.chooseModel}
            <ChevronDown className={`size-3.5 ${open ? 'rotate-180' : ''}`} />
          </button>
        )}
      </div>
      <input
        id={id}
        value={value}
        onChange={(e) => { onChange(e.target.value); setOpen(false); }}
        placeholder={placeholder ?? t.modelManual}
        className={className}
      />
      {available && open && (
        <div className="mt-1 rounded-lg border border-slate-700 bg-slate-900 p-1.5 text-xs">
          {unsaved ? (
            <p className="p-1 text-slate-400">{t.modelSaveFirst}</p>
          ) : (
            <>
              <div className="flex items-center gap-1">
                <input
                  type="search"
                  value={filter}
                  aria-label={t.modelFilter}
                  placeholder={t.modelFilter}
                  onChange={(e) => setFilter(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') e.preventDefault();
                    if (e.key === 'Escape') { e.stopPropagation(); setOpen(false); }
                  }}
                  className="min-w-0 flex-1 rounded bg-slate-950 px-2 py-1 text-slate-100"
                />
                <button
                  type="button"
                  title={t.inspectorRefresh}
                  aria-label={t.inspectorRefresh}
                  disabled={loading}
                  onClick={load}
                  className="p-1.5 text-slate-400 hover:text-sky-300 cursor-pointer"
                >
                  {loading ? <LoaderCircle className="size-3.5 animate-spin" /> : <RefreshCw className="size-3.5" />}
                </button>
              </div>
              <div role="status" className="text-slate-400">
                {failed && <p className="p-1 text-amber-300">{t.modelLoadError}</p>}
                {!failed && !loading && !matches?.length && (
                  <p className="p-1">{models?.length ? t.modelNoMatch : t.modelEmpty}</p>
                )}
              </div>
              <div className="max-h-40 overflow-y-auto overscroll-contain">
                {matches?.map((model) => (
                  <button
                    key={model.id}
                    type="button"
                    aria-pressed={value === model.id}
                    onClick={() => { onChange(model.id); setOpen(false); }}
                    className="mt-1 w-full text-left flex items-center justify-between gap-1 rounded px-2 py-1.5 text-slate-200 hover:bg-slate-800 aria-pressed:bg-sky-900/60 cursor-pointer"
                  >
                    <span className="break-all">
                      {model.name}
                      {model.name !== model.id && <span className="block text-slate-400 font-mono">{model.id}</span>}
                    </span>
                    {value === model.id && <Check className="size-3.5 shrink-0 text-sky-300" />}
                  </button>
                ))}
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}
