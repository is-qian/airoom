import { useEffect, useState } from 'react';
import { getDemoScene } from './demoData';
import { transport } from './transport';

/** `GET /api/capabilities`: what the host can do for this client. */
export interface HostCapabilities {
  version: string;
  binary: string;
  os: string;
  arch: string;
  origin: 'local' | 'ssh' | 'remote';
  tools: string[];
  features: {
    serialMonitor: boolean;
    selfUpdate: boolean;
    remoteAccessAdmin: boolean;
    importHostPaths: boolean;
  };
}

const local = transport.kind === 'local';
const windows = typeof navigator !== 'undefined' && navigator.userAgent.includes('Windows');

/** What the client shell can do on the machine the user sits at. Only the
 * main desktop window has native access; SSH windows and browsers do not. */
export const client = {
  /** Native file and folder pickers that return paths on the host. */
  nativeDialog: local,
  /** Reveal host files in the system file manager. */
  fileManager: local,
  /** System notifications and the tray unread badge. */
  desktopNotify: local,
  /** Files dropped on the window arrive as host paths. */
  dragDropPaths: local,
  /** The OS can ask this window to switch workspace (second launch). */
  workspaceSwitch: local,
  /** Open SSH windows to other hosts. */
  sshClient: local && !windows,
  /** Signed in with an access token that can be cleared. */
  accessToken: transport.kind === 'http',
} as const;

const DEMO: HostCapabilities = {
  version: '', binary: 'airoom', os: '', arch: '', origin: 'remote', tools: [],
  features: { serialMonitor: false, selfUpdate: true, remoteAccessAdmin: false, importHostPaths: false },
};

let cached: HostCapabilities | null = null;
let pending: Promise<HostCapabilities> | null = null;
const listeners = new Set<(caps: HostCapabilities) => void>();

/** Load host capabilities once; pass `refresh` after reconnecting. */
export function hostCapabilities(refresh = false): Promise<HostCapabilities> {
  if (getDemoScene()) return Promise.resolve((cached = DEMO));
  if (!pending || refresh) {
    const request = transport.request<HostCapabilities>('GET', '/api/capabilities').then((caps) => {
      cached = caps;
      listeners.forEach((cb) => cb(caps));
      return caps;
    });
    request.catch(() => {
      if (pending === request) pending = null;
    });
    pending = request;
  }
  return pending;
}

/** Host capabilities for rendering; `null` until the first load finishes. */
export function useHostCapabilities(): HostCapabilities | null {
  const [caps, setCaps] = useState(cached);
  useEffect(() => {
    listeners.add(setCaps);
    void hostCapabilities().then(setCaps, () => {});
    return () => {
      listeners.delete(setCaps);
    };
  }, []);
  return caps;
}
