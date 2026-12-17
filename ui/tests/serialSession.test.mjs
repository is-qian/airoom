import assert from 'node:assert/strict';
import test from 'node:test';
import { appendSerialLogs, SerialSync } from '../src/serialSession.ts';

const session = { workspace_id: 'a', session_id: 'current', connected: true, recent_logs: [] };
const event = (sequence, session_id = 'current', workspace_id = 'a') => ({
  type: 'serial_log', session_id, workspace_id, entry: { sequence, data: String(sequence) },
});

test('late, duplicate and cross-workspace events do not overwrite the session', () => {
  const status = appendSerialLogs(session, [event(1), event(2)]);
  assert.equal(appendSerialLogs(status, [
    event(3, 'prior'), event(3, 'current', 'b'), event(2), event(1),
  ]), status);
  const stopped = { ...status, connected: false };
  assert.equal(appendSerialLogs(stopped, [event(3)]), stopped);
  assert.equal(appendSerialLogs(null, [event(1)]), null);
});

test('batches keep the latest 300 entries and preserve sequence gaps', () => {
  const status = appendSerialLogs(session, Array.from({ length: 305 }, (_, i) => event(i + 1)));
  const logs = appendSerialLogs(status, [event(308), event(308)]).recent_logs;
  assert.equal(logs.length, 300);
  assert.equal(logs[0].sequence, 7);
  assert.equal(logs.at(-1).sequence - logs.length, 8);
});

test('reconnecting after the server stopped clears the previous monitor', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  sync.record(event(8));
  assert.equal(sync.finish(read, 'a', null), null);
});

test('reconnecting to a replacement restores its virtual port and both directions', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  const tx = { ...event(1, 'replacement').entry, direction: 'tx' };
  const rx = event(2, 'replacement');
  rx.entry.direction = 'rx';
  sync.record(event(9));
  sync.record(event(1, 'replacement'));
  sync.record(event(3, 'replacement', 'b'));
  sync.record(rx);
  const next = { ...session, session_id: 'replacement', virtual_port: 'virtual-b', recent_logs: [tx] };
  const restored = sync.finish(read, 'a', next);
  assert.equal(restored.virtual_port, 'virtual-b');
  assert.deepEqual(restored.recent_logs, [tx, rx.entry]);
  assert.equal(appendSerialLogs(restored, [rx]), restored);
});

test('same-session snapshot fills the offline gap without losing logs received during fetch', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  sync.record(event(4));
  sync.record(event(5));
  const snapshot = appendSerialLogs(session, [event(1), event(2), event(3), event(4)]);
  const restored = sync.finish(read, 'a', snapshot);
  assert.deepEqual(restored.recent_logs.map(e => e.sequence), [1, 2, 3, 4, 5]);
});

test('new status, newer reads and workspace switches supersede slow snapshots', () => {
  const sync = new SerialSync();
  const stale = sync.begin('a');
  const current = sync.begin('a');
  assert.equal(sync.finish(stale, 'a', session), undefined);
  assert.equal(sync.finish(current, 'a', null), null);
  const beforeEvent = sync.begin('a');
  sync.statusChanged({ ...session, session_id: 'other' }, 'a');
  assert.equal(sync.finish(beforeEvent, 'a', session), undefined);
  assert.equal(sync.finish(sync.begin('a'), 'b', session), undefined);
  assert.equal(sync.finish(sync.begin('b'), 'b', session), undefined);
  assert.equal(sync.finish(sync.begin('a'), 'b', null), undefined);
});

test('slow reconnect bounds buffered events and can retry after a failed read', () => {
  const sync = new SerialSync();
  const failed = sync.begin('a');
  assert.equal(sync.cancel(failed), true);
  const read = sync.begin('a');
  assert.equal(sync.cancel(failed), false);
  for (let i = 1; i <= 500; i++) sync.record(event(i));
  assert.equal(read.events.length, 300);
  const restored = sync.finish(read, 'a', session);
  assert.equal(restored.recent_logs[0].sequence, 201);
  assert.equal(restored.recent_logs.at(-1).sequence, 500);
});

test('replacement can end while its snapshot is in flight, but a stale stop cannot end it', () => {
  const sync = new SerialSync();
  const next = { ...session, session_id: 'new' };
  const stopped = { ...next, connected: false };
  const read = sync.begin('a');
  sync.statusChanged(stopped, 'a');
  assert.equal(sync.finish(read, 'a', next), stopped);

  const retry = sync.begin('a');
  sync.statusChanged({ ...session, connected: false }, 'a');
  assert.equal(sync.finish(retry, 'a', next), next);
});

test('switch buffers both directions while the old workspace is still active and refreshing', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  const active = sync.begin('b');
  const tx = event(2);
  tx.entry.direction = 'tx';
  const rx = event(3);
  rx.entry.direction = 'rx';
  for (const item of [rx, tx, event(4, 'old'), tx, event(5, 'current', 'b')]) sync.record(item);
  assert.equal(sync.finish(active, 'b', null), null);
  const first = event(1).entry;
  const snapshot = { ...session, recent_logs: [first, tx.entry] };
  const restored = sync.finish(read, 'a', snapshot);
  assert.deepEqual(restored.recent_logs, [first, tx.entry, rx.entry]);
});

test('a disconnect during a switch wins over an older connected snapshot and preserves logs', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  sync.record(event(2));
  const error = { timed_out: false, message: 'unexpected EOF' };
  const ended = { ...session, connected: false, disconnect_error: error, recent_logs: [event(3).entry] };
  assert.equal(sync.statusChanged(ended, 'b'), false);
  assert.equal(sync.revision, 0);
  const result = sync.finish(read, 'a', { ...session, recent_logs: [event(1).entry] });
  assert.equal(result.connected, false);
  assert.deepEqual(result.disconnect_error, error);
  assert.deepEqual(result.recent_logs.map(e => e.sequence), [1, 2, 3]);
});

test('a replacement started during a switch survives stale stops and unrelated active events', () => {
  const sync = new SerialSync();
  const read = sync.begin('a');
  const replacement = { ...session, session_id: 'new' };
  sync.statusChanged(replacement, 'b');
  sync.statusChanged({ ...session, connected: false }, 'b');
  sync.statusChanged({ ...session, workspace_id: 'b' }, 'b');
  sync.record(event(10));
  sync.record(event(1, 'new'));
  const result = sync.finish(read, 'a', session);
  assert.equal(result.session_id, 'new');
  assert.deepEqual(result.recent_logs, [event(1, 'new').entry]);
});
