import { invoke } from '@tauri-apps/api/core';
import { listenChannel } from '../ssh.ts';
import { abortable, encodeBody, unwrapReply, type ApiReply, type Transport } from './types.ts';

/** Main desktop window: in-process backend or attached local daemon. */
export const localTransport: Transport = {
  kind: 'local',
  request: <T,>(method: string, path: string, body?: unknown, opts?: { signal?: AbortSignal }) =>
    abortable(
      invoke<ApiReply>('api_request', { method, path, body: encodeBody(body) }).then(unwrapReply<T>),
      opts?.signal,
    ),
  subscribe: async (handler, onConnected, onDisconnected) =>
    listenChannel('api_events', handler, () => onConnected?.(), onDisconnected),
};
