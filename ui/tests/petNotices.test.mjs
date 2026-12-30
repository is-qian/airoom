import test from 'node:test';
import assert from 'node:assert/strict';
import { addUnread, unreadTotals, petNotices } from '../src/petNotices.ts';

test('classify chats, preserve sidebar totals and exclude approvals from chat counts', () => {
  let rooms = addUnread({}, 'a', 'chat', 'dm');
  rooms = addUnread(rooms, 'a', 'chat', 'approval');
  rooms = addUnread(rooms, 'a', 'team', 'group');
  rooms = addUnread(rooms, 'b', 'chat');
  assert.deepEqual(unreadTotals(rooms), { a: { chat: 2, team: 1 }, b: { chat: 1 } });
  assert.deepEqual(petNotices(rooms, 2, 3, 4),
    { dm: 1, group: 1, message: 1, waiting: 2, task: 3, error: 4 });
  delete rooms.a.chat;
  assert.deepEqual(petNotices(rooms, 0, 0, 0),
    { dm: 0, group: 1, message: 1, waiting: 0, task: 0, error: 0 });
});

test('reading the room does not resolve an approval and resolving it never generates mail', () => {
  const rooms = addUnread({}, 'a', 'chat', 'approval');
  assert.equal(petNotices({}, 1, 0, 0).waiting, 1);
  assert.ok(Object.values(petNotices(rooms, 0, 0, 0)).every(n => n === 0));
});
