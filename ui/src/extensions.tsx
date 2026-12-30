import React, { createContext, useContext, useEffect, useRef, useState } from 'react';
import * as jsx from 'react/jsx-runtime';
import { Blocks, RefreshCw } from 'lucide-react';
import { sha256 } from '@noble/hashes/sha256';
import { bytesToHex } from '@noble/hashes/utils';
import { api } from './api';
import { getDemoScene } from './demoData';
import { getT, SUPPORTED_LOCALES } from './i18n';
import { ed25519 } from '@noble/curves/ed25519';
import trust from './pluginTrust.json';
import { storagePrefix } from './ssh';
import { ExtensionInstaller, useRepositoryUpdates } from './ExtensionInstaller';
import { compareOffer, sourceIdentity, type Confirmation, type PluginSource } from './pluginSources';
import type { PanelModule, WorkspaceExtension, WorkspaceHost } from './workspaceExtension';
import { copyTextToClipboard } from './clipboard';
import { panelMetadata } from './panelMetadata';
import { PanelEvents } from './panelSessions';

type Id = string;
type Action = 'install' | 'upgrade' | 'enable' | 'disable' | 'uninstall';
type Panels = Record<string, PanelModule>;
export interface SkillContribution {
  checks?: string[];
  id: string;
  bind: string[];
  description: string;
  chat: boolean;
  stages: string[];
  tool?: string;
}
export type PluginInfo = {
  source?: PluginSource | null;
  bmad?: {
    checks: string[];
    workflow?: { kind: string; defaultChecks: string[]; inputs: Record<string, string> };
    sharedInputs?: Record<string, string[]>;
    regeneratePlacement?: boolean;
    scopedMcp?: boolean;
    skills: SkillContribution[];
    team?: Record<string, string[]>;
    tracks?: { id: string; title: string; titleZh: string; team: Record<string, string[]> }[];
  };
  id: string;
  installed: boolean;
  enabled: boolean;
  available: boolean;
  version: string | null;
  incompatible: boolean;
  upgrade: boolean;
  latest: string | null;
  generation: string | null;
  icon?: string;
  locales?: Record<string, { title: string; description: string }>;
  title?: string;
  description?: string;
  remote: boolean;
};
export const ExtensionCatalog = createContext<PluginInfo[]>([]);
export const useContributions = () => useContext(ExtensionCatalog).filter((p) => p.enabled && p.bmad);
export const ExtensionContext = createContext<Partial<Panels>>({});
export const useExtensions = () => useContext(ExtensionContext);

function panelKey(id: string) {
  return storagePrefix + 'airoom:panel:' + id;
}

function approved(item: PluginInfo) {
  if (!item.source) return true;
  return localStorage.getItem(panelKey(item.id)) === sourceIdentity(item.source);
}

async function loadPanel(item: PluginInfo): Promise<PanelModule> {
  const id = item.id;
  if (!approved(item)) throw new Error(id + ' · Confirm panel trust on this client');
  const { code, manifest } = await api.managePlugin<{ code: string; manifest: string }>(id, 'panel');
  const digest = bytesToHex(sha256(new TextEncoder().encode(code)));
  const envelope = JSON.parse(manifest);
  let legacy = true;
  // The desktop may be connected to a different host over SSH.
  if (item.source || envelope.signature) {
    let meta;
    if (item.source?.manifestHash) {
      if (
        item.source.repository ||
        item.source.publicKey ||
        bytesToHex(sha256(new TextEncoder().encode(manifest))) !== item.source.manifestHash
      )
        throw new Error(id + ' · Local manifest changed');
      meta = envelope;
    } else {
      const bytes = new TextEncoder().encode(envelope.payload);
      const key = item.source?.publicKey ?? trust.publicKey;
      if (!ed25519.verify(envelope.signature, bytes, key, { zip215: false }))
        throw new Error(id + ' · Invalid signature');
      meta = JSON.parse(envelope.payload);
    }
    legacy = meta.panelApi == null || meta.panelApi === 1;
    if (!legacy && meta.panelApi !== 2) throw new Error(id + ' · Unsupported panel API');
    if (
      meta.id !== id ||
      meta.api !== 1 ||
      meta.version !== item.version ||
      meta.sha256['panel.js'] !== digest
    )
      throw new Error(id + ' · Invalid panel');
  } else if (item.version !== '1.0.6' || digest !== trust.panels[id as keyof typeof trust.panels]) {
    throw new Error(id + ' · Untrusted panel');
  }
  Object.assign(globalThis, {
    __airoomSdk: {
      react: React, jsx, i18n: { getT }, demo: { getDemoScene },
      ...(legacy ? { api: { api: {
        pickHardwareFile: api.pickHardwareFile, hardwareQuery: api.hardwareQuery,
        getTerminalStatus: api.getTerminalStatus, startTerminal: api.startTerminal, closeTerminal: api.closeTerminal,
        resizeTerminal: api.resizeTerminal, writeTerminal: api.writeTerminal,
      } } } : {}),
    },
  });
  const url = URL.createObjectURL(new Blob([code], { type: 'text/javascript' }));
  try {
    const module = await import(/* @vite-ignore */ url);
    const panel: PanelModule = legacy
      ? (await import('./legacyPanels')).normalizePanel(item, module) : module;
    if (typeof panel.Panel !== 'function') throw new Error(id + ' · Missing panel entry');
    if (panel.workspaceExtension) {
      if (item.source && !item.source.manifestHash && item.source.publicKey !== trust.publicKey)
        throw new Error(id + ' · Workspace access requires an official or confirmed local build');
      for (const { code: lang } of SUPPORTED_LOCALES) {
        const info: WorkspaceExtension = panel.workspaceExtension(lang);
        const actions = info.messageActions ?? [];
        if (['resident', 'activity', 'scroll', 'roomScoped', 'fullHeight'].some(key =>
              key in info && typeof info[key as keyof WorkspaceExtension] !== 'boolean') ||
            (info.messageDecorations != null && typeof info.messageDecorations !== 'function') ||
            (info.promptContribution != null && typeof info.promptContribution !== 'function') ||
            (info.workIntervalMs != null && (!Number.isSafeInteger(info.workIntervalMs) ||
              info.workIntervalMs < 5000 || info.workIntervalMs > 3600000)) ||
            typeof info.title !== 'string' || typeof info.description !== 'string' ||
            new Set(actions.map(a => a.id)).size !== actions.length ||
            actions.some(a => typeof a.id !== 'string' || !a.id || typeof a.run !== 'function' ||
              typeof a.label !== 'string' || (a.selectionLabel != null && typeof a.selectionLabel !== 'string') ||
              (a.multiLabel != null && typeof a.multiLabel !== 'string')))
          throw new Error(id + ' · Invalid workspace extension');
      }
    }
    return panel;
  } finally {
    URL.revokeObjectURL(url);
  }
}

export function useExtensionState(ready: boolean) {
  const [events] = useState(() => new PanelEvents());
  const [items, setItems] = useState<PluginInfo[]>([]);
  const [loaded, setLoaded] = useState<Partial<Panels>>({});
  const current = useRef<Partial<Panels>>({});
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const generations = useRef<Record<string, string | null>>({});
  const seq = useRef(0);
  const mutating = useRef(false);
  const [catalogError, setCatalogError] = useState('');
  const [refreshing, setRefreshing] = useState(false);
  const checking = useRef(false);
  const refresh = async () => {
    if (checking.current) return;
    checking.current = true;
    setRefreshing(true);
    setCatalogError('');
    const start = seq.current;
    try {
      await api.managePlugin('catalog', 'refresh');
      if (start === seq.current) await sync();
    } catch (e) {
      setCatalogError(String(e));
    } finally {
      checking.current = false;
      setRefreshing(false);
    }
  };
  const sync = async (id?: Id, action?: Action, confirmation?: Confirmation) => {
    if (mutating.current) return;
    mutating.current = !!action;
    const request = ++seq.current;
    setBusy(true);
    setError('');
    try {
      const list =
        id && action
          ? await api.managePlugin<PluginInfo[]>(
              id,
              confirmation ? 'confirm-' + action : action,
              confirmation && JSON.stringify(confirmation),
            )
          : await api.listPlugins();
      if (request !== seq.current) return;
      if (id && action === 'uninstall') localStorage.removeItem(panelKey(id));
      if (confirmation?.offer.source && id) {
        localStorage.setItem(panelKey(id), sourceIdentity(confirmation.offer.source));
      }
      const next: Partial<Panels> = {};
      const errors: string[] = [];
      const nextGenerations: Record<string, string | null> = {};
      for (const item of list) {
        if (!item.enabled || !/^[a-z][a-z0-9-]{0,47}$/.test(item.id)) continue;
        const key = item.id;
        try {
          next[key] =
            (generations.current[key] === item.generation && approved(item) && current.current[key]) ||
            (await loadPanel(item));
          nextGenerations[key] = item.generation;
        } catch (err) {
          errors.push(String(err));
        }
      }
      if (request !== seq.current) return;
      generations.current = nextGenerations;
      current.current = next;
      setLoaded(next);
      setItems(list);
      setError(errors.join(' · '));
      return true;
    } catch (err) {
      if (request === seq.current) setError(String(err));
    } finally {
      if (action) mutating.current = false;
      if (request === seq.current) setBusy(false);
    }
  };
  useEffect(() => {
    if (!ready) return;
    void sync();
    const refresh = () => {
      if (document.visibilityState === 'visible') void sync();
    };
    document.addEventListener('visibilitychange', refresh);
    return () => {
      seq.current++;
      document.removeEventListener('visibilitychange', refresh);
    };
  }, [ready]);
  return { events, items, loaded, error, busy, sync, refresh, refreshing, catalogError };
}

export type ExtensionState = ReturnType<typeof useExtensionState>;
export function ExtensionCenter({ lang, state }: { lang: string; state: ExtensionState }) {
  const tr = (zh: string, en: string) => (lang.startsWith('zh') ? zh : en);
  const { items, loaded, busy, error, sync } = state;
  const [revision, setRevision] = useState(0);
  const releases = useRepositoryUpdates(items, revision);
  const [pending, setPending] = useState<{ id: Id; action: Action; confirmation?: Confirmation }>();
  useEffect(() => {
    void state.refresh();
  }, []);
  const actions = {
    upgrade: tr('升级', 'Upgrade'),
    install: tr('安装', 'Install'),
    enable: tr('启用', 'Enable'),
    disable: tr('禁用', 'Disable'),
    uninstall: tr('卸载', 'Uninstall'),
  };
  return (
    <section className="p-3 overflow-y-auto text-xs">
      <header className="flex gap-2 items-center mb-3 text-slate-200">
        <Blocks size={16} className="text-indigo-300" />
        <h2 className="font-semibold text-sm">{tr('扩展中心', 'Extensions')}</h2>
        <button
          disabled={busy || state.refreshing}
          onClick={() => {
            setRevision((v) => v + 1);
            void state.refresh();
          }}
          className="p-1 ml-auto cursor-pointer"
          title={tr('刷新', 'Refresh')}
        >
          <RefreshCw size={14} className={state.refreshing ? 'animate-spin' : ''} />
        </button>
      </header>
      <p className="text-slate-400 mb-4">
        {tr('扩展对当前主机的所有项目生效。', 'Extensions apply to all projects on this host.')}
      </p>
      <ExtensionInstaller tr={tr} state={state} />
      {state.refreshing && (
        <p className="mb-3 text-sky-300">{tr('正在检查发布版本…', 'Checking releases…')}</p>
      )}
      {state.catalogError && (
        <p className="mb-3 text-amber-300" title={state.catalogError}>
          {tr(
            '在线目录暂不可用，显示本机及已缓存的版本。',
            'Catalog offline. Showing local and cached versions.',
          )}
        </p>
      )}
      {error && (
        <p role="alert" className="text-amber-300 break-words mb-3">
          {error}
        </p>
      )}
      {items.map((item) => {
        const { id, installed, enabled, available, version, source, incompatible, title, description } = item;
        const repo = source?.repository;
        const release = repo ? releases[repo] : undefined;
        const offer = release?.offers?.find((candidate) => candidate.id === id);
        const status = offer && compareOffer(offer, item);
        const update = status === 'upgrade' ? offer : undefined;
        const upgrade = item.upgrade || !!update;
        const latest = update?.version ?? item.latest;
        const info = loaded[id]?.workspaceExtension?.(lang) ?? panelMetadata(item, lang);
        const Icon = info.Icon ?? Blocks;
        const options: Action[] = !installed
          ? ['install']
          : incompatible
            ? ['uninstall']
            : [enabled ? 'disable' : 'enable', 'uninstall'];
        if (upgrade && !incompatible) options.unshift('upgrade');
        return (
          <article
            key={id}
            className="mb-3 border border-slate-800 bg-slate-900/70 rounded-xl p-3"
            data-plugin={id}
          >
            <div className="flex flex-wrap gap-2 items-center">
              <Icon size={16} className="text-sky-300" />
              <h3 className="font-semibold text-[13px]">{info.title || title || id}</h3>
              {version && (
                <span className="text-slate-400">
                  v{version}
                  {upgrade && ' → ' + latest}
                </span>
              )}
              <span className={'ml-auto ' + (loaded[id] ? 'text-emerald-400' : 'text-slate-400')}>
                {incompatible
                  ? tr('版本不兼容', 'Incompatible')
                  : loaded[id]
                    ? tr('已启用', 'Enabled')
                    : enabled
                      ? tr('加载失败', 'Load failed')
                      : installed
                        ? tr('已禁用', 'Disabled')
                        : tr('未安装', 'Not installed')}
              </span>
            </div>
            <p className="my-2 leading-relaxed text-slate-400">{info.description || description || id}</p>
            {!installed && !available && (
              <p className="mb-2 text-amber-300">
                {tr('暂无可用版本，可从签名包安装。', 'No compatible release. Choose a signed package.')}
              </p>
            )}
            {source && (
              <div className="mb-2 space-y-1 break-all">
                <p className="text-sky-300">
                  {repo
                    ? 'GitHub · ' + repo
                    : source.publicKey
                      ? tr('本地签名包', 'Local signed package')
                      : tr('本地开发 · 未签名', 'Local build · unsigned')}
                </p>
                {source.publicKey && (
                  <details className="text-slate-400">
                    <summary className="cursor-pointer">{tr('签名公钥', 'Signing key')}</summary>
                    {source.publicKey}
                  </details>
                )}
                {repo && !release && <p>{tr('正在检查更新…', 'Checking for updates…')}</p>}
                {repo && release && !offer && (
                  <p className="text-amber-300" title={release.error}>
                    {tr(
                      '无法获取兼容版本，保留当前版本。',
                      'No compatible release available. Keeping installed version.',
                    )}
                  </p>
                )}
                {status === 'conflict' && (
                  <p className="text-amber-300">
                    {tr('发布者公钥已变化，已阻止升级。', 'Signing key changed. Update blocked.')}
                  </p>
                )}
                {enabled && !approved(item) && (
                  <>
                    <p className="text-amber-300">
                      {tr(
                        '面板可访问本客户端的应用数据。请核对公钥或清单摘要。',
                        'Panels can access app data. Check the key or manifest digest.',
                      )}
                    </p>
                    <code>{source.publicKey || source.manifestHash}</code>
                    <button
                      disabled={busy}
                      className="block rounded px-2 py-1 bg-blue-600 cursor-pointer"
                      onClick={() => {
                        localStorage.setItem(panelKey(id), sourceIdentity(source));
                        void sync();
                      }}
                    >
                      {tr('在此客户端信任面板', 'Trust panel on this client')}
                    </button>
                  </>
                )}
              </div>
            )}
            {pending?.id === id ? (
              <>
                {pending.confirmation && (
                  <p className="mb-2 break-all text-sky-300">
                    {id} · v{pending.confirmation.offer.version} ·{' '}
                    {pending.confirmation.offer.source?.repository}
                  </p>
                )}
                <p className="mb-2 text-amber-300">
                  {tr(
                    '将结束此扩展的会话，未保存的工作可能丢失。保留工程文件和员工设置。',
                    'Active sessions will stop. Unsaved work may be lost. Project files and agent settings are kept.',
                  )}
                </p>
                <button
                  className="px-2 py-1 rounded bg-rose-900 cursor-pointer"
                  disabled={busy}
                  onClick={() => {
                    void sync(id, pending.action, pending.confirmation);
                    setPending(undefined);
                  }}
                >
                  {tr('确认', 'Confirm ') + actions[pending.action]}
                </button>
                <button className="ml-3 cursor-pointer" onClick={() => setPending(undefined)}>
                  {tr('取消', 'Cancel')}
                </button>
              </>
            ) : (
              options
                .filter((action) => action !== 'install' || available)
                .map((action) => (
                  <button
                    key={action}
                    disabled={busy || (!installed && !available)}
                    className={`px-2.5 py-1 mr-2 rounded hover:brightness-125 disabled:opacity-50 cursor-pointer ${action === 'upgrade' || action === 'install' ? 'bg-blue-600' : 'bg-slate-800'}`}
                    onClick={() =>
                      enabled || action === 'upgrade'
                        ? setPending({
                            id,
                            action,
                            confirmation: action === 'upgrade' && update ? { offer: update } : undefined,
                          })
                        : void sync(id, action)
                    }
                  >
                    {actions[action]}
                  </button>
                ))
            )}
          </article>
        );
      })}
    </section>
  );
}

type WorkspacePanel = { host: WorkspaceHost; info: WorkspaceExtension; generation: string };
export const WorkspacePanels = createContext<{
  panels: Record<string, WorkspacePanel>;
  refresh: Record<string, number>;
}>({ panels: {}, refresh: {} });

export function useWorkspacePanels(
  { items, loaded }: ExtensionState, workspaceId: string | null, lang: string,
  openMessage: WorkspaceHost['openMessage'], showPanel: (id: string) => void,
) {
  const [dialog, setDialog] = useState<React.ReactNode>(null);
  const [refresh, setRefresh] = useState<Record<string, number>>({});
  const current = useRef({ workspaceId, loaded, openMessage, showPanel });
  current.current = { workspaceId, loaded, openMessage, showPanel };
  const panels = React.useMemo(() => {
    const result: Record<string, WorkspacePanel> = {};
    if (!workspaceId) return result;
    for (const { id, generation } of items) {
      const mod = loaded[id];
      if (!mod?.workspaceExtension || !generation) continue;
      const active = () => current.current.workspaceId === workspaceId && current.current.loaded[id] === mod;
      const host: WorkspaceHost = {
        copyText: copyTextToClipboard,
        records: op => active()
          ? api.extensionRecords(workspaceId, id, generation, op)
          : Promise.reject(new Error('Workspace or extension changed')),
        openMessage: (room, message) => {
          if (active()) current.current.openMessage(room, message);
        },
        openDialog: render => {
          if (active()) setDialog(render(() => setDialog(null)));
        },
        refreshPanel: reveal => {
          if (!active()) return;
          setRefresh(prev => ({ ...prev, [id]: (prev[id] ?? 0) + 1 }));
          if (reveal) current.current.showPanel(id);
        },
      };
      result[id] = { host, generation, info: mod.workspaceExtension(lang) };
    }
    return result;
  }, [workspaceId, items, loaded, lang]);
  return { dialog, panels, refresh };
}
