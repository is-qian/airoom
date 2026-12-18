import { Channel, invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { RuntimeEvent } from './types';

export const desktop = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
const label = desktop ? getCurrentWindow().label : '';
export const sshWindow = label.startsWith('ssh-');
export const storagePrefix = sshWindow ? label + ':' : '';

export interface SshTarget {
  host: string;
  port: number | null;
}

export interface SshConnection {
  target: SshTarget;
  info: { version: string; tools: string[] };
}

export function openSsh(target: SshTarget, password?: string) {
  return invoke<void>('ssh_open', { target, password: password || null });
}

export function passwordDenied(error: string) {
  return error.endsWith('SSH_PASSWORD_DENIED');
}

export function sshRequest<T>(path: string, init: RequestInit): Promise<T> {
  if (init.signal?.aborted) return Promise.reject(init.signal.reason);
  const request = invoke<T>('ssh_request', {
    path, method: init.method ?? 'GET', body: init.body ?? null,
  });
  const signal = init.signal;
  if (!signal) return request;
  return new Promise<T>((resolve, reject) => {
    const abort = () => reject(signal.reason);
    signal.addEventListener('abort', abort, { once: true });
    request.then(resolve, reject).finally(() => signal.removeEventListener('abort', abort));
  });
}

export function listenSsh(
  handler: (event: RuntimeEvent) => void,
  connected?: (connection?: SshConnection) => void,
  disconnected?: (reason: string) => void,
) {
  let stopped = false;
  let timer: number | undefined;
  let delay = 1000;
  const subscribe = async () => {
    if (stopped) return;
    const channel = new Channel<SshConnection | { event: RuntimeEvent }>();
    channel.onmessage = (message) => {
      if (stopped) return;
      if ('event' in message) handler(message.event);
      else {
        delay = 1000;
        connected?.(message);
      }
    };
    try {
      await invoke('ssh_events', { channel });
    } catch (err) {
      if (stopped) return;
      const reason = String(err);
      disconnected?.(reason);
      if (passwordDenied(reason)) return;
      timer = window.setTimeout(subscribe, delay);
      delay = Math.min(delay * 2, 30000);
    }
  };
  timer = window.setTimeout(subscribe, 0);
  return () => {
    stopped = true;
    window.clearTimeout(timer);
  };
}
