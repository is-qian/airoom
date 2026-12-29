import { useEffect, useState } from 'react';
import { Github, PackageOpen } from 'lucide-react';
import { api } from './api';
import type { ExtensionState, PluginInfo } from './extensions';
import { archivePluginId } from './pluginArchive';
import { compareOffer, readArchive, type Confirmation, type Offer } from './pluginSources';

type Translate = (zh: string, en: string) => string;
type Release = { offers?: Offer[]; error?: string };

function lookup(repository: string) {
  return api.managePlugin<Offer[]>('catalog', 'github', repository);
}

export function useRepositoryUpdates(items: PluginInfo[], refresh: number) {
  const [results, setResults] = useState<Record<string, Release>>({});
  const repos = JSON.stringify(
    [
      ...new Set(
        items.flatMap((item) => (item.installed && item.source?.repository ? [item.source.repository] : [])),
      ),
    ].sort(),
  );
  useEffect(() => {
    let active = true;
    setResults({});
    const queue: string[] = JSON.parse(repos);
    async function check() {
      while (active && queue.length) {
        const repo = queue.shift()!;
        const result = await lookup(repo).then(
          (offers) => ({ offers }),
          (e) => ({ error: String(e) }),
        );
        if (active) setResults((prev) => ({ ...prev, [repo]: result }));
      }
    }
    void check();
    void check();
    return () => {
      active = false;
    };
  }, [repos, refresh]);
  return results;
}

export function ExtensionInstaller({ state, tr }: { state: ExtensionState; tr: Translate }) {
  const [repo, setRepo] = useState('');
  const [results, setResults] = useState<Confirmation[]>([]);
  const [error, setError] = useState('');
  const [checking, setChecking] = useState(false);
  const [fileName, setFileName] = useState('');
  const busy = state.busy || checking;
  async function inspect(file?: File) {
    setChecking(true);
    setError('');
    setResults([]);
    setFileName(file?.name || '');
    try {
      if (file) {
        const id = archivePluginId(file.name);
        if (!id) throw new Error(tr('请选择保留原文件名的插件包。', 'Keep the original archive filename.'));
        const archive = await readArchive(file);
        const offer = await api.managePlugin<Offer>(id, 'inspect', archive);
        setResults([{ offer, archive }]);
      } else {
        setResults((await lookup(repo.trim())).map((offer) => ({ offer })));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setChecking(false);
    }
  }

  return (
    <div className="mb-3 rounded-xl border border-slate-700 p-3 space-y-2">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy && repo.trim()) void inspect();
        }}
      >
        <label className="flex items-center gap-1.5 mb-2 text-slate-200" htmlFor="extension-repo">
          <Github size={14} />
          {tr('从 GitHub 安装', 'Install from GitHub')}
        </label>
        <div className="flex gap-1.5">
          <input
            id="extension-repo"
            value={repo}
            disabled={busy}
            maxLength={180}
            onChange={(e) => {
              setRepo(e.target.value);
              setResults([]);
              setError('');
            }}
            className="min-w-0 flex-1 rounded bg-slate-950 border border-slate-700 px-2 py-1.5"
            placeholder="https://github.com/owner/repo"
          />
          <button
            className="rounded px-2 bg-indigo-600 disabled:opacity-50 cursor-pointer"
            disabled={!repo.trim() || busy}
          >
            {tr('获取', 'Find')}
          </button>
        </div>
      </form>
      <label className="flex items-center gap-1.5 text-sky-300 cursor-pointer hover:underline">
        <PackageOpen size={14} />
        {tr('从本地插件包安装或升级…', 'Install or upgrade from archive…')}
        <input
          className="sr-only"
          type="file"
          accept=".tar.gz"
          disabled={busy}
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = '';
            if (file) void inspect(file);
          }}
        />
      </label>
      {checking && <p role="status">{tr('正在检查兼容性和文件…', 'Checking compatibility and files…')}</p>}
      {error && (
        <p role="alert" className="text-amber-300 break-all">
          {error}
        </p>
      )}
      {results.length > 0 && (
        <div className="border-t border-slate-700 pt-2 space-y-2 break-words">
          <p className="break-all text-sky-300">{fileName || results[0].offer.source?.repository}</p>
          <p className="text-amber-300 leading-relaxed">
            {tr(
              '安装会在当前主机以系统账户权限运行原生程序，面板可访问应用数据。只安装自己编写或信任的插件。升级将结束当前插件会话。',
              'Native code runs as the host user. Panels can access app data. Only install code you trust. Upgrades end active sessions.',
            )}
          </p>
          {results.map((request) => {
            const { offer } = request;
            const current = state.items.find((item) => item.id === offer.id);
            const action = compareOffer(offer, current);
            return (
              <div className="rounded bg-slate-950 p-2 space-y-1 break-all" key={offer.id}>
                <strong>
                  {offer.title} · {offer.id}
                </strong>
                <p>
                  {current?.installed && current.version && 'v' + current.version + ' → '}v{offer.version}
                </p>
                <p className="text-slate-300">
                  {!offer.source
                    ? tr('官方包', 'Official package')
                    : offer.source.publicKey
                      ? tr('签名公钥', 'Signing key') + ' · ' + offer.source.publicKey
                      : tr('未签名 · 仅信任本次选择的本地包', 'Unsigned · trust only this local build')}
                </p>
                <details className="text-slate-400">
                  <summary className="cursor-pointer">SHA-256</summary>
                  {offer.sha256}
                </details>
                {action === 'install' || action === 'upgrade' ? (
                  <button
                    disabled={busy}
                    className="bg-blue-600 rounded px-2 py-1 cursor-pointer disabled:opacity-50"
                    onClick={async () => {
                      if (await state.sync(offer.id, action, request)) setResults([]);
                    }}
                  >
                    {action === 'install'
                      ? tr('信任并安装', 'Trust and install')
                      : tr('确认升级', 'Confirm upgrade')}
                  </button>
                ) : (
                  <p className="text-amber-300">
                    {action === 'conflict'
                      ? tr(
                          '来源或签名公钥不同，不能覆盖已安装插件。',
                          'Different origin or key. Cannot replace installed plugin.',
                        )
                      : tr('已安装相同或更高版本。', 'Same or newer version installed.')}
                  </p>
                )}
              </div>
            );
          })}
          <button className="cursor-pointer text-slate-300" disabled={busy} onClick={() => setResults([])}>
            {tr('取消', 'Cancel')}
          </button>
        </div>
      )}
    </div>
  );
}
