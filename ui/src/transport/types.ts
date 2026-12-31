import type { RuntimeEvent } from '../types';
import type { SshConnection } from '../ssh';

/** `local`: main desktop window, in process. `ssh`: desktop SSH window through
 * a tunnel. `http`: browser with an access token. */
export type TransportKind = 'local' | 'ssh' | 'http';

export interface RequestOptions {
  signal?: AbortSignal;
  /** Browser only: use this token instead of the saved one. */
  token?: string;
}

export type Unsubscribe = () => void;

export interface Transport {
  kind: TransportKind;
  /** Send one API request. `body` is JSON-encoded when present. Non-2xx
   * responses reject with {@link ApiError}. */
  request<T>(method: string, path: string, body?: unknown, opts?: RequestOptions): Promise<T>;
  /** Receive runtime events until the returned function is called. Reconnects
   * on its own; `onConnected` runs after every (re)connect. */
  subscribe(
    handler: (event: RuntimeEvent) => void,
    onConnected?: (connection?: SshConnection) => void,
    onDisconnected?: (reason: string) => void,
  ): Promise<Unsubscribe>;
}

/** An error response from the API, identical across transports. */
export class ApiError extends Error {
  status: number;
  code: string;

  constructor(message: string, status: number, code: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
  }

  /** Show the server's message as is, like errors from the desktop app did. */
  toString() {
    return this.message;
  }
}

/** The `{status, body}` reply of the `api_request` and `ssh_request` commands. */
export interface ApiReply {
  status: number;
  body: unknown;
}

export function encodeBody(body: unknown): string | null {
  return body === undefined ? null : JSON.stringify(body);
}

export function unwrapReply<T>(reply: ApiReply): T {
  if (reply.status >= 200 && reply.status < 300) return reply.body as T;
  const body = (reply.body ?? {}) as { error?: unknown; code?: unknown };
  throw new ApiError(
    typeof body.error === 'string' && body.error ? body.error : `HTTP ${reply.status}`,
    reply.status,
    typeof body.code === 'string' ? body.code : 'internal',
  );
}

/** Settle with `request`, or reject as soon as `signal` aborts. Local and SSH
 * requests keep running on the host; only the caller stops waiting. */
export function abortable<T>(request: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return request;
  if (signal.aborted) return Promise.reject(signal.reason);
  return new Promise<T>((resolve, reject) => {
    const abort = () => reject(signal.reason);
    signal.addEventListener('abort', abort, { once: true });
    request.then(resolve, reject).finally(() => signal.removeEventListener('abort', abort));
  });
}
