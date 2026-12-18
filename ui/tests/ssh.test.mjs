import assert from 'node:assert/strict';
import { randomUUID, webcrypto } from 'node:crypto';
import test from 'node:test';
import { mockIPC } from '@tauri-apps/api/mocks';
import { listenSsh, openSsh } from '../src/ssh.ts';

test('password stays separate from the recent connection and preserves whitespace', async (t) => {
  globalThis.window = {};
  t.after(() => { delete globalThis.window; });
  const target = { host: 'dev-team', port: null };
  const password = ` ${randomUUID()} `;
  const calls = [];
  mockIPC((cmd, payload) => calls.push({ cmd, payload }));
  await openSsh(target, password);
  await openSsh(target, '');
  assert.deepEqual(target, { host: 'dev-team', port: null });
  assert.deepEqual(calls, [
    { cmd: 'ssh_open', payload: { target, password } },
    { cmd: 'ssh_open', payload: { target, password: null } },
  ]);
});

test('retry on network failure but stop when the password is rejected', async (t) => {
  const timers = [];
  globalThis.window = {
    crypto: webcrypto,
    setTimeout(callback, delay) { return timers.push({ callback, delay }); },
    clearTimeout() {},
  };
  t.after(() => { delete globalThis.window; });
  const failures = ['Disconnected', 'SSH server installation failed: SSH_PASSWORD_DENIED'];
  const messages = [];
  mockIPC(() => { throw failures[messages.length]; });
  const stop = listenSsh(() => {}, undefined, reason => messages.push(reason));
  await timers.shift().callback();
  assert.equal(timers[0].delay, 1000);
  await timers.shift().callback();
  assert.deepEqual(messages, failures);
  assert.equal(timers.length, 0);
  stop();
});
