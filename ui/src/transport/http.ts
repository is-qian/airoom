import type { RuntimeEvent } from '../types';
import { ApiError, encodeBody, unwrapReply, type RequestOptions, type Transport } from './types.ts';

const REMOTE_TOKEN_KEY = 'airoom_remote_token';
const authListeners = new Set<() => void>();

export function getRemoteToken(): string {
  if (typeof window === 'undefined' || !window.localStorage) return '';
  return window.localStorage.getItem(REMOTE_TOKEN_KEY) ?? '';
}

export function setRemoteToken(token: string): void {
  if (typeof window === 'undefined' || !window.localStorage) return;
  if (token.trim()) {
    window.localStorage.setItem(REMOTE_TOKEN_KEY, token.trim());
  } else {
    window.localStorage.removeItem(REMOTE_TOKEN_KEY);
  }
}

export function onRemoteAuthRequired(cb: () => void): () => void {
  authListeners.add(cb);
  return () => {
    authListeners.delete(cb);
  };
}

function notifyAuthRequired(): void {
  authListeners.forEach((cb) => cb());
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function request<T>(
  method: string,
  path: string,
  body?: unknown,
  opts: RequestOptions = {},
): Promise<T> {
  const token = opts.token ?? getRemoteToken();
  const headers = new Headers();
  if (token) headers.set('Authorization', `Bearer ${token}`);
  const encoded = encodeBody(body);
  if (encoded !== null) headers.set('Content-Type', 'application/json');
  const resp = await fetch(path, {
    method,
    headers,
    body: encoded,
    signal: opts.signal,
    cache: 'no-store',
  });
  if (resp.status === 401) {
    notifyAuthRequired();
    throw new ApiError('Unauthorized: invalid or missing remote access token', 401, 'unauthorized');
  }
  const text = await resp.text();
  let parsed: unknown;
  try {
    parsed = text ? JSON.parse(text) : undefined;
  } catch {
    parsed = resp.ok ? text : { error: text || `HTTP ${resp.status}` };
  }
  return unwrapReply<T>({ status: resp.status, body: parsed });
}

async function subscribe(
  handler: (event: RuntimeEvent) => void,
  onConnected?: () => void,
) {
  const controller = new AbortController();
  let stopped = false;

  const pump = async () => {
    while (!stopped) {
      const token = getRemoteToken();
      if (!token) {
        await sleep(1000);
        continue;
      }
      try {
        const resp = await fetch('/api/events', {
          headers: { Authorization: `Bearer ${token}` },
          signal: controller.signal,
        });
        if (resp.status === 401) {
          notifyAuthRequired();
          await sleep(2000);
          continue;
        }
        if (!resp.ok || !resp.body) {
          await sleep(1500);
          continue;
        }
        onConnected?.();
        const reader = resp.body.getReader();
        const decoder = new TextDecoder();
        let buf = '';
        while (!stopped) {
          const { value, done } = await reader.read();
          if (done) break;
          buf += decoder.decode(value, { stream: true });
          let idx = buf.indexOf('\n\n');
          while (idx !== -1) {
            const block = buf.slice(0, idx);
            buf = buf.slice(idx + 2);
            for (const line of block.split('\n')) {
              if (!line.startsWith('data:')) continue;
              const json = line.slice(5).trim();
              if (!json) continue;
              try {
                handler(JSON.parse(json) as RuntimeEvent);
              } catch {
                // ignore malformed event
              }
            }
            idx = buf.indexOf('\n\n');
          }
        }
      } catch {
        if (stopped) break;
        await sleep(1500);
      }
    }
  };
  void pump();

  return () => {
    stopped = true;
    controller.abort();
  };
}

/** Browser: HTTP with a bearer token, events over SSE. */
export const httpTransport: Transport = {
  kind: 'http',
  request,
  subscribe: (handler, onConnected) => subscribe(handler, () => onConnected?.()),
};
