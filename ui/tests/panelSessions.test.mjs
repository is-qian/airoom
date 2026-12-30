import assert from 'node:assert/strict';
import test from 'node:test';
import { PanelEvents } from '../src/panelSessions.ts';

test('panels only receive their own events in the active workspace', () => {
  const bus = new PanelEvents();
  const calls = [];
  const open = (id, project, activity = false) =>
    bus.session(id, project, () => true, async () => {}, () => {}, activity);
  const a = open('one', 'a', true);
  const b = open('one', 'b');
  const c = open('two', 'a');
  for (const scope of [a, b, c]) {
    scope.session.subscribe('output', v => calls.push(v));
    scope.session.subscribe('activity', v => calls.push(v));
  }
  bus.emit('one', 'a', 'output', 'first');
  bus.emit('', null, 'activity', 'shared');
  assert.deepEqual(calls, ['first', 'shared']);
  a.dispose();
  a.dispose();
  bus.emit('one', 'a', 'output', 'ignored');
  bus.emit('', null, 'activity', 'ignored');
  bus.emit('two', 'a', 'output', 'other');
  assert.deepEqual(calls, ['first', 'shared', 'other']);
});

test('closing or switching rejects stale requests and callbacks', async () => {
  const bus = new PanelEvents();
  let current = true;
  let calls = 0;
  const scope = bus.session('one', 'a', () => current, async () => ++calls, () => ++calls, false);
  const off = scope.session.subscribe('output', () => ++calls);
  const pending = scope.session.request('status');
  current = false;
  await assert.rejects(pending, /Inactive/);
  await assert.rejects(scope.session.request('write'), /Inactive/);
  scope.session.setIndicator(true);
  bus.emit('one', 'a', 'output', 'dropped');
  off();
  off();
  assert.equal(calls, 1);
});

test('plugin notifications follow the installed generation and disposal is final', async () => {
  const bus = new PanelEvents();
  const scope = bus.session('demo', 'a', () => true, async () => {}, () => {}, false, 'rev');
  const events = [];
  scope.session.subscribe('plugin:updated', data => events.push(data));
  bus.emit('demo', 'old', 'plugin:updated', 1);
  bus.emit('other', 'rev', 'plugin:updated', 2);
  bus.emit('demo', 'rev', 'plugin:updated', 3);
  scope.dispose();
  bus.emit('demo', 'rev', 'plugin:updated', 4);
  assert.deepEqual(events, [3]);
  await assert.rejects(scope.session.request('query'), /Inactive/);
});
