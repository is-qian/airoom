import type { Agent, Room, WorkspaceActivity } from './types';

export type Mood = 'idle' | 'busy' | 'waiting';
export type Teammate = Pick<Agent, 'id' | 'name' | 'role'> & { mood: Mood };

export function roomActivity(room: Room | null, agents: Agent[], activity: WorkspaceActivity | null) {
  const status = new Map<string, Mood>();
  if (room) {
    for (const turn of activity?.agent_activity ?? []) {
      if (turn.room_id === room.id && turn.status !== 'idle' && turn.status !== 'error')
        status.set(turn.agent_id, 'busy');
    }
    for (const request of activity?.pending_approvals ?? []) {
      if (request.room_id === room.id && request.status === 'pending')
        status.set(request.agent_id, 'waiting');
    }
  }
  const ids = new Set(room?.member_ids);
  const team: Teammate[] = agents
    .filter((a) => ids.has(a.id))
    .map(({ id, name, role }) => ({ id, name, role, mood: status.get(id) ?? 'idle' }));
  const mood: Mood = team.some((a) => a.mood === 'waiting')
    ? 'waiting'
    : team.some((a) => a.mood === 'busy')
      ? 'busy'
      : 'idle';
  return { team, mood };
}
