import test from 'node:test';
import assert from 'node:assert/strict';
import { projectOffice } from '../src/roomActivity.ts';
import { summarizeActivity } from '../src/agentActivity.ts';

const agents = ['a', 'b', 'c'].map((id) => ({
  id, name: id, role: 'dev', system_prompt: 'private', dm_room_id: 'dm-' + id,
}));
const turn = (agent_id, room_id, status = 'thinking') => ({ agent_id, room_id, status });
const office = (snapshot) => projectOffice(snapshot, summarizeActivity(snapshot).agentStatuses);

test('the project roster includes non-members and only display fields', () => {
  const result = office({
    rooms: [{ id: 'work', member_ids: ['a'] }],
    agents: [{ ...agents[0], group_id: 'g' }, ...agents.slice(1)],
    agent_groups: [{ id: 'g', name: 'Design', sort_order: 1, created_at: 'private' }],
    agent_activity: [turn('a', 'dm-a'), turn('b', 'other', 'error'), turn('removed', 'work')],
    pending_approvals: [turn('b', 'other', 'pending'), turn('a', 'work', 'approved')],
  });
  assert.deepEqual(result, {
    meetings: [],
    groups: [{ id: 'g', name: 'Design' }],
    team: [
      { id: 'a', name: 'a', role: 'dev', groupId: 'g', mood: 'busy' },
      { id: 'b', name: 'b', role: 'dev', groupId: null, mood: 'waiting' },
      { id: 'c', name: 'c', role: 'dev', groupId: null, mood: 'idle' },
    ],
  });
  assert.deepEqual(office(null), { team: [], groups: [], meetings: [] });
});

test('one desk per employee across rooms, approvals take priority until resolved', () => {
  const activity = {
    agents, agent_activity: [turn('a', 'dm-a'), turn('a', 'work'), turn('b', 'work')],
    pending_approvals: [turn('a', 'other', 'pending')],
  };
  assert.deepEqual(office(activity).team.map(a => a.mood), ['waiting', 'busy', 'idle']);
  assert.equal(office({ ...activity, pending_approvals: [] }).team[0].mood, 'busy');
  assert.deepEqual(office({ agents: [agents[2]], pending_approvals: [] }).team.map(a => a.id), ['c']);
});
