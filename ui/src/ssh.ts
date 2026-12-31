import { Channel, invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { RuntimeEvent } from './types';
import type { ApiReply } from './transport/types';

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

export function sshAliases() {
  return invoke<string[]>('ssh_aliases');
}

export function cancelSsh() {
  return invoke<void>('ssh_cancel');
}

export function passwordDenied(error: string) {
  return error.endsWith('SSH_PASSWORD_DENIED');
}

/** One API request through the SSH tunnel of this window. Rejects with a
 * plain string when the tunnel itself fails. */
export function sshRequest(method: string, path: string, body: string | null) {
  return invoke<ApiReply>('ssh_request', { path, method, body });
}

/**
 * Subscribe to a Tauri event command that streams `{event}` messages over a
 * Channel. Any other message means (re)connected. Retries with backoff until
 * stopped, or until `fatal` says the error cannot be fixed by retrying.
 */
export function listenChannel<C>(
  command: string,
  handler: (event: RuntimeEvent) => void,
  connected?: (message: C) => void,
  disconnected?: (reason: string) => void,
  fatal: (reason: string) => boolean = () => false,
) {
  let stopped = false;
  let timer: number | undefined;
  let delay = 1000;
  const subscribe = async () => {
    if (stopped) return;
    const channel = new Channel<C | { event: RuntimeEvent }>();
    channel.onmessage = (message) => {
      if (stopped) return;
      if (message && typeof message === 'object' && 'event' in message) handler(message.event);
      else {
        delay = 1000;
        connected?.(message as C);
      }
    };
    try {
      await invoke(command, { channel });
    } catch (err) {
      if (stopped) return;
      const reason = String(err);
      disconnected?.(reason);
      if (fatal(reason)) return;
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

export function listenSsh(
  handler: (event: RuntimeEvent) => void,
  connected?: (connection?: SshConnection) => void,
  disconnected?: (reason: string) => void,
) {
  return listenChannel<SshConnection>('ssh_events', handler, connected, disconnected, passwordDenied);
}
