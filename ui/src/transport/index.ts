import { desktop, sshWindow } from '../ssh.ts';
import { httpTransport } from './http.ts';
import { localTransport } from './local.ts';
import { sshTransport } from './ssh.ts';
import type { Transport } from './types.ts';

export { ApiError } from './types.ts';
export type { Transport, TransportKind, RequestOptions } from './types.ts';
export { getRemoteToken, setRemoteToken, onRemoteAuthRequired } from './http.ts';

/** Chosen once at startup from the window this UI runs in. */
export const transport: Transport = sshWindow ? sshTransport : desktop ? localTransport : httpTransport;
