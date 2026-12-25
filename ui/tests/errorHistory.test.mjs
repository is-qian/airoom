import assert from 'node:assert/strict';
import test from 'node:test';
import { emptyErrorHistory, errorHistory, ERROR_HISTORY_LIMIT } from '../src/errorHistory.ts';

const add = (state, message) => errorHistory(state, {
  type: 'add', notice: { time: 1000, message, source: 'Project · Chat' },
});

test('simultaneous errors remain distinct and appear newest first', () => {
  const first = add(emptyErrorHistory, 'A');
  const next = add(add(first, 'A'), 'B');
  assert.equal(next.unread, 3);
  assert.deepEqual(next.items.map(n => n.message), ['B', 'A', 'A']);
  assert.equal(new Set(next.items.map(n => n.id)).size, 3);
  assert.deepEqual(next.items[2], first.items[0]);
  assert.equal(first.items.length, 1);
});

test('opening marks errors read, keeps live updates and allows clearing', () => {
  const open = errorHistory(add(emptyErrorHistory, 'A'), { type: 'open' });
  assert.equal(open.unread, 0);
  const closed = errorHistory(add(open, 'B'), { type: 'close' });
  assert.equal(closed.unread, 0);
  assert.equal(closed.items.length, 2);
  assert.equal(add(closed, 'C').unread, 1);
  const cleared = errorHistory(open, { type: 'clear' });
  assert.deepEqual(cleared, { items: [], unread: 0, open: true });
});

test('history and unread count only include retained notifications', () => {
  let state = emptyErrorHistory;
  for (let i = 0; i < ERROR_HISTORY_LIMIT + 2; i++) state = add(state, String(i));
  assert.equal(state.items.length, ERROR_HISTORY_LIMIT);
  assert.equal(state.items.at(-1).message, '2');
  assert.equal(state.unread, ERROR_HISTORY_LIMIT);
});
