import { listenSsh, sshRequest } from '../ssh.ts';
import { abortable, encodeBody, unwrapReply, type Transport } from './types.ts';

/** Desktop SSH window: requests go through the window's SSH tunnel. */
export const sshTransport: Transport = {
  kind: 'ssh',
  request: <T,>(method: string, path: string, body?: unknown, opts?: { signal?: AbortSignal }) =>
    abortable(sshRequest(method, path, encodeBody(body)).then(unwrapReply<T>), opts?.signal),
  subscribe: async (handler, onConnected, onDisconnected) =>
    listenSsh(handler, onConnected, onDisconnected),
};
