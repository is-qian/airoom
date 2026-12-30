import { panelMetadata } from './panelMetadata';
import { useLayoutEffect, useReducer, useState, type ComponentType } from 'react';
import { getT } from './i18n';
import type { ActivityEvent, ChatMessage, PanelModule, PanelProps } from './workspaceExtension';
import { petActivity } from './agentActivity';
import { petNotices } from './petNotices';
import { officeSchedules } from './officeMeetings';
import { projectOffice } from './roomActivity';
import type { WorkspaceSnapshot, TerminalStatus } from './types';
import type { HardwareTarget } from './hardware';
import type { PluginInfo } from './extensions';

type LegacyModule = Partial<PanelModule> & {
  SerialPanel?: ComponentType<LegacySerialProps>;
  ProjectTerminal?: ComponentType<Record<string, unknown>>;
  HardwarePanel?: ComponentType<Record<string, unknown>>;
  hardwareTargets?: (message: ChatMessage) => HardwareTarget[];
  deliveryPrompt?: (id: string, prompt: string) => string;
};

export function normalizePanel(item: PluginInfo, mod: LegacyModule): PanelModule {
  const { id } = item;
  if (typeof mod.Panel === 'function' && (mod.workspaceExtension || !['pixel-office', 'desktop-pet'].includes(id))) {
    return mod as PanelModule;
  }
  const entry = id === 'serial' ? mod.SerialPanel : id === 'terminal' ? mod.ProjectTerminal
    : id === 'hardware' ? mod.HardwarePanel : mod.Panel;
  if (typeof entry !== 'function') throw new Error(id + ' · Missing panel entry');
  if (id === 'hardware' && (typeof mod.hardwareTargets !== 'function' || typeof mod.deliveryPrompt !== 'function'))
    throw new Error('Missing hardware contributions');
  const View = entry as ComponentType<Record<string, unknown>>;
  return {
    panelStyles: mod.panelStyles,
    workspaceExtension(lang) {
      const info = panelMetadata(item, lang);
      switch (id) {
        case 'terminal': return { ...info, resident: true };
        case 'serial': return { ...info, resident: true, scroll: true };
        case 'desktop-pet': return { ...info, fullHeight: true, resident: true, workIntervalMs: 15000 };
        case 'pixel-office': return { ...info, fullHeight: true, resident: true, activity: true };
        default: return {
          ...info, fullHeight: true, roomScoped: true, promptContribution: (role, prompt) => {
            const text = mod.deliveryPrompt!(role, prompt);
            if (text === prompt) return;
            const t = getT(lang);
            return { text, label: role === 'hw-mechanical' ? t.hwMiaPrompt : t.hwUpdatePrompt };
          },
          messageDecorations: message => mod.hardwareTargets!(message).map(target => ({
            target, label: lang.startsWith('zh') ? '在硬件面板打开' : 'Open in Hardware',
            detail: target.file || (lang.startsWith('zh') ? '员工提案' : 'Chat proposals'),
          })),
        };
      }
    },
    Panel(props) {
      const { activity, active, lang, workspaceId, roomId } = props;
      if (id === 'serial') return <LegacySerial {...props} View={mod.SerialPanel!} />;
      if (id === 'terminal') return <LegacyTerminal {...props} View={View} />;
      if (id === 'hardware') return workspaceId ? <View {...props} canInsert={!!roomId} /> : null;
      if (id === 'pixel-office') return <LegacyOffice {...props} View={View} />;
      const { mood, waiting } = petActivity(activity?.work ?? {});
      const notices = petNotices(activity?.unread ?? {}, waiting, activity?.tasks ?? 0, activity?.errors ?? 0);
      return <View {...{ active, lang, mood, notices, localDesktop: props.localDesktop, query: props.query }} />;
    },
  };
}

type LegacyProps = PanelProps & { View: ComponentType<Record<string, unknown>> };

function LegacyOffice({ View, activity, active, session, lang }: LegacyProps) {
  const [state, update] = useReducer(officeSchedules, new Map());
  const project = activity?.project as WorkspaceSnapshot | null;
  useLayoutEffect(() => { if (project) update(project); }, [project]);
  useLayoutEffect(() => session.subscribe<ActivityEvent>('activity', ev =>
    update(ev as Parameters<typeof officeSchedules>[1])), [session]);
  if (!active || !activity) return null;
  const id = project?.workspace.id;
  const data = projectOffice(project, activity.statuses, id ? state.get(id)?.meetings : [],
    id ? activity.unread[id] : undefined);
  return <View key={id} lang={lang} {...data} openChat={activity.openChat} />;
}

function LegacyTerminal({ View, active, lang, workspaceId, workspacePath, roomId, session }: LegacyProps) {
  const [status, setStatus] = useState<TerminalStatus | null>(null);
  const [output, setOutput] = useState('');
  useLayoutEffect(() => {
    const stop = session.subscribe<TerminalStatus>('status', setStatus);
    const off = session.subscribe<string>('output', chunk => setOutput(prev => (prev + chunk).slice(-65536)));
    return () => { stop(); off(); };
  }, [session]);
  useLayoutEffect(() => { session.setIndicator(!!status?.running); }, [session, status?.running]);
  if (!active || !workspaceId) return null;
  return <View {...{ session, lang, workspaceId, workspacePath, roomId, active, status, output }}
    onStatusUpdate={(next: TerminalStatus) => {
      setStatus(next);
      if (next.recent_output) setOutput(prev => prev || next.recent_output.slice(-65536));
    }}
    onClearOutput={() => setOutput('')} />;
}

import type { SerialPortInfo, SerialSessionStatus } from './types';
import { SerialSync, appendSerialLogs, type SerialEvent } from './serialSession';
interface LegacySerialProps {
  lang: string;
  collapsed: boolean;
  workspaceId: string | null;
  workspaces: { id: string; name: string }[];
  defaultPort: string | null;
  defaultBaudRate: number;
  monitorSupported: boolean | null;
  scanning: boolean;
  portsFailed: boolean;
  serialSyncFailed: boolean;
  serialPorts: SerialPortInfo[];
  serialStatus: SerialSessionStatus | null;
  onRefreshPorts: () => void;
  onOpenPort: (portName: string, baudRate: number, monitor: boolean) => Promise<void>;
  onClosePort: () => Promise<void>;
  onWriteSerial: (data: string, hexMode: boolean, appendNewline: boolean) => Promise<void>;
  onSetControlLines: (dtr: boolean | null, rts: boolean | null) => Promise<void>;
}
type Ports = {
  workspaces: { id: string; name: string }[];
  defaultPort: string | null;
  defaultBaudRate: number;
  serialPorts: SerialPortInfo[];
  monitorSupported: boolean | null;
};

function LegacySerial({ View, active, lang, workspaceId, session }: PanelProps & { View: ComponentType<LegacySerialProps> }) {
  const [ports, setPorts] = useState<Ports>({
    workspaces: [], defaultPort: null, defaultBaudRate: 115200, serialPorts: [], monitorSupported: null,
  });
  const [scanning, setScanning] = useState(false);
  const [portsFailed, setPortsFailed] = useState(false);
  const [serialSyncFailed, setFailed] = useState(false);
  const [status, setStatus] = useState<SerialSessionStatus | null>(null);
  const [sync] = useState(() => new SerialSync());
  const [scan] = useState(() => ({ sequence: 0 }));
  const refreshPorts = async () => {
    const seq = ++scan.sequence;
    setScanning(true);
    try {
      const result = await session.request<Ports>('ports');
      if (seq === scan.sequence) {
        setPorts(result);
        setPortsFailed(false);
      }
    } catch {
      if (seq === scan.sequence) {
        setPorts(prev => ({ ...prev, serialPorts: [] }));
        setPortsFailed(true);
      }
    } finally {
      if (seq === scan.sequence) setScanning(false);
    }
  };
  const restore = async () => {
    if (!workspaceId) return;
    const read = sync.begin(workspaceId);
    try {
      const next = sync.finish(read, workspaceId, await session.request<SerialSessionStatus | null>('status'));
      if (next === undefined) return;
      setStatus(next);
      setFailed(false);
    } catch {
      if (sync.cancel(read)) setFailed(true);
    }
  };
  useLayoutEffect(() => {
    let frame: number | undefined;
    let events: SerialEvent[] = [];
    const refresh = () => { void refreshPorts(); void restore(); };
    const stop = session.subscribe<SerialSessionStatus>('status', next => {
      void refreshPorts();
      if (!sync.statusChanged(next, workspaceId)) return;
      setFailed(false);
      setStatus(prev => !next.connected && prev && prev.session_id !== next.session_id ? prev : next);
    });
    const off = session.subscribe<SerialEvent>('log', event => {
      sync.record(event);
      events.push(event);
      if (events.length > 300) events.shift();
      frame ??= requestAnimationFrame(() => {
        const batch = events;
        events = [];
        frame = undefined;
        setStatus(prev => appendSerialLogs(prev, batch));
      });
    });
    const reconnect = session.subscribe('reconnect', refresh);
    refresh();
    return () => {
      stop(); off(); reconnect();
      sync.invalidate(workspaceId);
      scan.sequence++;
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [session, workspaceId]);
  useLayoutEffect(() => { session.setIndicator(!!status?.connected); }, [session, status?.connected]);

  if (!active) return null;
  return <View {...ports} {...{ lang, workspaceId, scanning, portsFailed, serialSyncFailed }}
    serialStatus={status} collapsed={false}
    onRefreshPorts={() => { void refreshPorts(); if (serialSyncFailed) void restore(); }}
    onOpenPort={async (port, baud, monitor) => {
      const revision = sync.revision;
      const next = await session.request<SerialSessionStatus>(monitor ? 'monitor' : 'open', port, baud)
        .catch(error => { void refreshPorts(); throw error; });
      if (revision !== sync.revision) return;
      sync.invalidate(workspaceId);
      setStatus(next);
      setFailed(false);
    }}
    onClosePort={async () => {
      if (!status?.connected) return;
      const revision = sync.revision;
      try {
        if (status.virtual_port) await session.request('stop', status.session_id);
        else await session.request('close');
      } catch (error) {
        if (revision !== sync.revision) return;
        await restore();
        throw error;
      }
      if (revision !== sync.revision) return;
      sync.invalidate(workspaceId);
      setStatus(prev => prev?.session_id === status.session_id ? { ...prev, connected: false } : prev);
    }}
    onWriteSerial={(...args) => session.request<void>('write', ...args)}
    onSetControlLines={(...args) => session.request<void>('lines', ...args)} />;
}
