import { useEffect, useRef, useState } from 'react';
import { Bell, Check, ChevronRight, CircleAlert, Copy, Trash2, X } from 'lucide-react';
import { copyTextToClipboard } from '../clipboard';
import { ERROR_HISTORY_LIMIT, type ErrorNotice } from '../errorHistory';
import { getT, type Lang } from '../i18n';

export function ErrorToast({ notice, lang, onOpen }: {
  notice: ErrorNotice;
  lang: Lang;
  onOpen: () => void;
}) {
  const t = getT(lang);
  const [hidden, setHidden] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);

  useEffect(() => {
    if (hovered || focused || hidden) return;
    const timer = window.setTimeout(() => setHidden(true), 5000);
    return () => window.clearTimeout(timer);
  }, [hovered, focused, hidden]);

  if (hidden) return null;
  return (
    <div onMouseEnter={() => setHovered(true)} onMouseLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
      className="fixed top-3 right-3 z-[90] flex items-start w-[calc(100%-1.5rem)] max-w-sm rounded-xl bg-rose-950 border border-rose-500/50 text-xs text-rose-200 shadow-xl">
      <button type="button" aria-haspopup="dialog" onClick={onOpen}
        className="flex flex-1 min-w-0 items-start gap-2 p-3 pr-0 text-left cursor-pointer hover:text-white">
        <CircleAlert className="w-4 h-4 shrink-0" />
        <span className="min-w-0">
          <span role="alert" className="line-clamp-3 break-words leading-5">{notice.message}</span>
          <span className="mt-1 flex items-center gap-1 font-medium">
            {t.viewErrors}<ChevronRight className="w-3.5 h-3.5" />
          </span>
        </span>
      </button>
      <button type="button" onClick={() => setHidden(true)} aria-label={t.close} title={t.close}
        className="m-1.5 p-1.5 rounded-lg cursor-pointer hover:bg-rose-900 hover:text-white">
        <X className="w-4 h-4" />
      </button>
    </div>
  );
}

export function ErrorDialog({ lang, items, onClear, onClose }: {
  lang: Lang;
  items: ErrorNotice[];
  onClear: () => void;
  onClose: () => void;
}) {
  const t = getT(lang);
  const dialog = useRef<HTMLDialogElement>(null);
  const [copy, setCopy] = useState<{ id: number; ok: boolean } | null>(null);

  const close = () => {
    dialog.current?.close();
    onClose();
  };

  useEffect(() => { dialog.current?.showModal(); }, []);
  useEffect(() => {
    if (!copy) return;
    const timer = window.setTimeout(() => setCopy(null), 2500);
    return () => window.clearTimeout(timer);
  }, [copy]);

  const time = new Intl.DateTimeFormat(lang, { dateStyle: 'short', timeStyle: 'medium' });
  return (
    <dialog ref={dialog} aria-label={t.errorNotifications} onCancel={onClose}
      onClick={e => { if (e.target === e.currentTarget) close(); }}
      className="m-auto w-[calc(100%-2rem)] max-w-xl rounded-2xl border border-slate-700 bg-slate-950 shadow-2xl backdrop:bg-black/60 backdrop:backdrop-blur-xs">
      <div className="flex max-h-[80vh] flex-col text-xs text-slate-200">
        <header className="flex shrink-0 items-center gap-2 px-4 py-3 bg-slate-900 border-b border-slate-800">
          <Bell className="w-4 h-4 text-slate-400" />
          <h2 className="font-semibold text-sm">{t.errorNotifications}</h2>
          <button type="button" disabled={!items.length} onClick={() => { setCopy(null); onClear(); }}
            className="ml-auto flex items-center gap-1 rounded-lg p-1.5 text-slate-400 enabled:hover:bg-slate-800 enabled:hover:text-rose-300 enabled:cursor-pointer disabled:opacity-40">
            <Trash2 className="w-3.5 h-3.5" />{t.clearErrors}
          </button>
          <button type="button" onClick={close} aria-label={t.close} title={t.close}
            className="p-1.5 rounded-lg text-slate-400 hover:bg-slate-800 hover:text-white cursor-pointer">
            <X className="w-4 h-4" />
          </button>
        </header>
        <div className="min-h-0 overflow-y-auto px-4 divide-y divide-slate-800">
          {!items.length && <p className="py-12 text-center text-slate-400">{t.noErrors}</p>}
          {items.map(item => (
            <article key={item.id} className="py-3">
              <div className="flex gap-2 items-center text-slate-400">
                <CircleAlert className="shrink-0 w-4 h-4 text-rose-400" />
                <time className="shrink-0 tabular-nums">{time.format(item.time)}</time>
                <span className="truncate" title={item.source}>{item.source}</span>
                <button type="button" className="ml-auto shrink-0 flex gap-1 items-center p-1.5 rounded-lg hover:bg-slate-800 hover:text-white cursor-pointer"
                  onClick={async () => {
                    const ok = await copyTextToClipboard(item.message, dialog.current!);
                    setCopy({ id: item.id, ok });
                  }}>
                  {copy?.id === item.id && copy.ok
                    ? <><Check className="w-3.5 h-3.5 text-emerald-400" />{t.copied}</>
                    : <><Copy className="w-3.5 h-3.5" />{t.copy}</>}
                </button>
              </div>
              {copy?.id === item.id && !copy.ok && <p role="alert" className="text-amber-300">{t.errorCopyFailed}</p>}
              <p className="mt-1 whitespace-pre-wrap break-words select-text text-sm leading-6">{item.message}</p>
            </article>
          ))}
        </div>
        <p className="shrink-0 px-4 py-3 text-slate-400 border-t border-slate-800">{t.errorHistoryHint(ERROR_HISTORY_LIMIT)}</p>
      </div>
    </dialog>
  );
}
