import assert from 'node:assert/strict';
import { webcrypto } from 'node:crypto';
import test from 'node:test';
import { mockIPC } from '@tauri-apps/api/mocks';
import { localTransport } from '../src/transport/local.ts';
import { sshTransport } from '../src/transport/ssh.ts';
import { httpTransport, onRemoteAuthRequired } from '../src/transport/http.ts';
import { ApiError } from '../src/transport/types.ts';

const forbidden = { error: 'Requires the local desktop app', code: 'permission' };

function fakeWindow(t, extra = {}) {
  const timers = [];
  globalThis.window = {
    crypto: webcrypto,
    setTimeout(callback, delay) { return timers.push({ callback, delay }); },
    clearTimeout() {},
    ...extra,
  };
  t.after(() => { delete globalThis.window; });
  return timers;
}

async function rejectsWith(promise, status, code, message) {
  const err = await promise.then(() => assert.fail('expected rejection'), (e) => e);
  assert.ok(err instanceof ApiError);
  assert.equal(err.status, status);
  assert.equal(err.code, code);
  assert.equal(String(err), message);
}

test('local requests route through api_request with a JSON body', async (t) => {
  fakeWindow(t);
  const calls = [];
  mockIPC((cmd, payload) => {
    calls.push({ cmd, payload });
    return { status: 200, body: [{ id: 'r' }] };
  });
  assert.deepEqual(await localTransport.request('GET', '/api/workspaces/w/rooms'), [{ id: 'r' }]);
  await localTransport.request('POST', '/api/workspaces/w/color', { color: 'red' });
  assert.deepEqual(calls, [
    { cmd: 'api_request', payload: { method: 'GET', path: '/api/workspaces/w/rooms', body: null } },
    { cmd: 'api_request', payload: { method: 'POST', path: '/api/workspaces/w/color', body: '{"color":"red"}' } },
  ]);
});

test('every transport turns an error status into the same ApiError', async (t) => {
  fakeWindow(t);
  mockIPC(() => ({ status: 403, body: forbidden }));
  await rejectsWith(localTransport.request('POST', '/api/remote-access', {}), 403, 'permission', forbidden.error);
  await rejectsWith(sshTransport.request('POST', '/api/remote-access', {}), 403, 'permission', forbidden.error);

  const fetches = [];
  globalThis.fetch = async (path, init) => {
    fetches.push({ path, init });
    return new Response(JSON.stringify(forbidden), { status: 403 });
  };
  t.after(() => { delete globalThis.fetch; });
  await rejectsWith(httpTransport.request('POST', '/api/remote-access', {}), 403, 'permission', forbidden.error);
  assert.equal(fetches[0].init.method, 'POST');
  assert.equal(fetches[0].init.body, '{}');
});

test('a broken SSH tunnel still rejects with its own message', async (t) => {
  fakeWindow(t);
  mockIPC(() => { throw 'SSH reconnecting'; });
  await assert.rejects(sshTransport.request('GET', '/api/workspaces'), (err) => err === 'SSH reconnecting');
});

test('browser requests send the token and report a missing one', async (t) => {
  const store = new Map([['airoom_remote_token', 'saved']]);
  fakeWindow(t, {
    localStorage: {
      getItem: (k) => store.get(k) ?? null,
      setItem: (k, v) => store.set(k, v),
      removeItem: (k) => store.delete(k),
    },
  });
  const seen = [];
  let status = 200;
  globalThis.fetch = async (path, init) => {
    seen.push(init.headers.get('Authorization'));
    return new Response(status === 200 ? '{"ok":true}' : '', { status });
  };
  t.after(() => { delete globalThis.fetch; });
  assert.deepEqual(await httpTransport.request('GET', '/api/auth/verify'), { ok: true });
  await httpTransport.request('GET', '/api/auth/verify', undefined, { token: 'typed' });
  assert.deepEqual(seen, ['Bearer saved', 'Bearer typed']);

  let asked = 0;
  const stop = onRemoteAuthRequired(() => { asked += 1; });
  t.after(stop);
  status = 401;
  await rejectsWith(httpTransport.request('GET', '/api/workspaces'), 401, 'unauthorized',
    'Unauthorized: invalid or missing remote access token');
  assert.equal(asked, 1);
});

test('local events connect, deliver and resubscribe after a failure', async (t) => {
  const timers = fakeWindow(t);
  const channels = [];
  mockIPC((cmd, payload) => {
    assert.equal(cmd, 'api_events');
    channels.push(payload.channel);
    if (channels.length === 1) return new Promise(() => {});
    throw 'Runtime stopped';
  });
  const events = [];
  const connected = [];
  const lost = [];
  const stop = await localTransport.subscribe(
    (ev) => events.push(ev),
    (...args) => connected.push(args),
    (reason) => lost.push(reason),
  );
  // The first subscription stays open, so do not wait for it to end.
  void timers.shift().callback();
  await new Promise((resolve) => setImmediate(resolve));
  channels[0].onmessage({ connected: true });
  channels[0].onmessage({ event: { type: 'room_updated' } });
  assert.deepEqual(connected, [[]], 'local connections carry no SSH details');
  assert.deepEqual(events, [{ type: 'room_updated' }]);

  stop();
  channels[0].onmessage({ event: { type: 'late' } });
  assert.equal(events.length, 1, 'no events after unsubscribing');

  // A failed subscription reports the reason and retries with backoff.
  const stopRetry = await localTransport.subscribe(() => {}, undefined, (reason) => lost.push(reason));
  await timers.shift().callback();
  assert.deepEqual(lost, ['Runtime stopped']);
  assert.equal(timers[0].delay, 1000);
  stopRetry();
});
