import test from 'node:test';
import assert from 'node:assert/strict';
import { addUnread, unreadTotals } from '../src/petNotices.ts';

test('classify chats, preserve sidebar totals and exclude approvals from chat counts', () => {
  let rooms = addUnread({}, 'a', 'chat', 'dm');
  rooms = addUnread(rooms, 'a', 'chat', 'approval');
  rooms = addUnread(rooms, 'a', 'team', 'group');
  rooms = addUnread(rooms, 'b', 'chat');
  assert.deepEqual(unreadTotals(rooms), { a: { chat: 2, team: 1 }, b: { chat: 1 } });
  assert.deepEqual(rooms.a.chat, { total: 2, chats: 1, kind: 'dm' });
  assert.deepEqual(rooms.a.team, { total: 1, chats: 1, kind: 'group' });
  assert.equal(rooms.b.chat.chats, 1);
});

test('an approval by itself adds no unread chat', () => {
  const rooms = addUnread({}, 'a', 'chat', 'approval');
  assert.deepEqual(rooms.a.chat, { total: 1, chats: 0, kind: undefined });
});
