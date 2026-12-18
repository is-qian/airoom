import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { LoaderCircle, Server, X } from 'lucide-react';
import { getT, type Lang } from '../i18n';
import { openSsh, passwordDenied, type SshTarget } from '../ssh';
import { ModalShell } from './Modals';

const historyKey = 'airoom_ssh_recent';
function readHistory(): SshTarget[] {
  try {
    const items: SshTarget[] = JSON.parse(localStorage.getItem(historyKey) ?? '[]');
    return items.filter(item => typeof item?.host === 'string' &&
      (item.port === null || Number.isInteger(item.port))).slice(0, 6)
      .map(({ host, port }) => ({ host, port }));
  } catch {
    return [];
  }
}

export function SshModal({ lang, onClose }: { lang: Lang; onClose: () => void }) {
  const t = getT(lang);
  const [recent, setRecent] = useState(readHistory);
  const [aliases, setAliases] = useState<string[]>([]);
  const [host, setHost] = useState('');
  const [port, setPort] = useState('');
  const password = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    void invoke<string[]>('ssh_aliases').then(setAliases).catch(() => {});
  }, []);

  const save = (items: SshTarget[]) => {
    setRecent(items);
    try { localStorage.setItem(historyKey, JSON.stringify(items)); } catch { /* Storage is optional. */ }
  };

  const close = () => {
    if (busy) void invoke('ssh_cancel');
    onClose();
  };

  const connect = async () => {
    const target = { host: host.trim(), port: port ? Number(port) : null };
    setBusy(true);
    setError('');
    try {
      const pending = openSsh(target, password.current?.value);
      if (password.current) password.current.value = '';
      await pending;
      save([target, ...recent.filter(item => item.host !== target.host || item.port !== target.port)].slice(0, 6));
      onClose();
    } catch (err) {
      const reason = String(err);
      setError(passwordDenied(reason) ? t.sshPasswordDenied
        : reason.includes('Permission denied (') ? t.sshKeyDenied : reason);
    } finally {
      setBusy(false);
    }
  };

  return (
    <ModalShell title={t.sshOpen} onClose={close}>
      <form className="space-y-4 text-xs" onSubmit={event => { event.preventDefault(); void connect(); }}>
        <div className="flex gap-3">
          <label className="flex-1 space-y-1.5 min-w-0">
            <span>{t.sshHost}</span>
            <input autoFocus list="ssh-aliases" required disabled={busy} autoComplete="off"
              className="block w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono outline-none focus:border-teal-500"
              value={host} onChange={event => setHost(event.target.value)} />
            <datalist id="ssh-aliases">{aliases.map(alias => <option key={alias} value={alias} />)}</datalist>
          </label>
          <label className="w-28 space-y-1.5">
            <span>{t.sshPort}</span>
            <input type="number" min="1" max="65535" disabled={busy} placeholder={t.sshDefault}
              className="block w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono outline-none focus:border-teal-500"
              value={port} onChange={event => setPort(event.target.value)} />
          </label>
        </div>
        <label className="block space-y-1.5">
          <span>{t.sshPassword}</span>
          <input key={JSON.stringify([host, port])} ref={password} type="password" autoComplete="off"
            disabled={busy} placeholder={t.sshPasswordPlaceholder}
            className="block w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 outline-none focus:border-teal-500" />
          <span className="block text-slate-400">{t.sshPasswordHint}</span>
        </label>
        {recent.length > 0 && (
          <div className="space-y-1">
            <p className="text-slate-400">{t.sshRecent}</p>
            {recent.map(item => (
              <div key={JSON.stringify(item)} className="flex items-center gap-2 rounded-lg bg-slate-800/60 hover:bg-slate-800">
                <button type="button" disabled={busy} onClick={() => {
                  setHost(item.host);
                  setPort(item.port?.toString() ?? '');
                }} className="min-w-0 flex-1 flex gap-2 items-center text-left font-mono px-3 py-2 cursor-pointer">
                  <Server className="w-4 h-4 text-teal-400 shrink-0" />
                  <span className="truncate">{item.host}{item.port ? ' · ' + item.port : ''}</span>
                </button>
                <button type="button" disabled={busy} title={t.sshForget} onClick={() => save(recent.filter(entry => item !== entry))}
                  className="p-2 cursor-pointer hover:text-rose-400"><X className="w-3.5 h-3.5" /></button>
              </div>
            ))}
          </div>
        )}
        <p className="text-slate-400 leading-relaxed">{t.sshHelp}</p>
        {error && <div role="alert" className="text-rose-300 break-words whitespace-pre-wrap">{error}</div>}
        <div className="flex justify-end gap-2">
          <button type="button" className="px-3 py-2 cursor-pointer" onClick={close}>{t.cancel}</button>
          <button type="submit" disabled={!host.trim() || busy}
            className="flex items-center gap-2 rounded-lg bg-teal-600 hover:bg-teal-500 disabled:opacity-50 px-4 py-2 font-semibold cursor-pointer">
            {busy && <LoaderCircle className="w-4 h-4 animate-spin" />}
            {busy ? t.sshConnecting : t.sshConnect}
          </button>
        </div>
      </form>
    </ModalShell>
  );
}
