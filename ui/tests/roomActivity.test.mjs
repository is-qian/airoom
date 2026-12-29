import test from 'node:test';
import assert from 'node:assert/strict';
import { roomActivity } from '../src/roomActivity.ts';

const room = { id: 'work', member_ids: ['a', 'b'] };
const agents = ['a', 'b', 'c'].map((id) => ({ id, name: id, role: 'dev', system_prompt: 'private' }));
const turn = (agent_id, room_id = 'work', status = 'thinking') => ({ agent_id, room_id, status });
test('only active room members and display fields reach the office', () => {
  const result = roomActivity(room, agents, {
    agent_activity: [turn('a', 'dm'), turn('b', 'work', 'error'), turn('c')],
    pending_approvals: [turn('b', 'dm', 'pending'), turn('a', 'work', 'approved')],
  });
  assert.deepEqual(result, {
    mood: 'idle',
    team: ['a', 'b'].map((id) => ({ id, name: id, role: 'dev', mood: 'idle' })),
  });
  assert.deepEqual(roomActivity(null, agents, null), { mood: 'idle', team: [] });
});
test('approval overrides work until resolved, then reflects remaining turns', () => {
  const activity = {
    agent_activity: [turn('a'), turn('b')],
    pending_approvals: [turn('a', 'work', 'pending')],
  };
  const result = roomActivity(room, agents, activity);
  assert.deepEqual(
    result.team.map((a) => a.mood),
    ['waiting', 'busy'],
  );
  assert.equal(result.mood, 'waiting');
  assert.equal(roomActivity(room, agents, { ...activity, pending_approvals: [] }).mood, 'busy');
});
