import { applyActivityEvent } from './agentActivity.ts';
import type { Room, WorkspaceActivity, WorkspaceSnapshot } from './types';

type ActivityEvent = Parameters<typeof applyActivityEvent>[1];
type MeetingRoom = Pick<Room, 'name' | 'member_ids'>;
export type OfficeMeeting = { name: string; memberIds: string[]; speakerIds: string[] };
type Schedule = {
  groups: Map<string, MeetingRoom>;
  activity: WorkspaceActivity;
  turns: Set<string>;
  order: string[];
  slots: (string | null)[];
  meetings: (OfficeMeeting | null)[];
};
export type OfficeSchedules = Map<string, Schedule>;

function schedule(groups: Schedule['groups'], activity: WorkspaceActivity, previous?: Schedule): Schedule {
  const turns = new Set<string>();
  const starts: string[] = [];
  const privateTasks = new Set<string>();
  const waiting = new Set<string>();
  const speakers = new Map<string, Set<string>>();
  const key = (room: string, agent: string) => JSON.stringify([room, agent]);
  const start = (room: string, agent: string, trace?: string) => {
    const group = groups.get(room);
    if (!group) {
      privateTasks.add(agent);
      return;
    }
    if (!group.member_ids.includes(agent)) return;
    const id = JSON.stringify([room, agent, trace]);
    if (!previous?.turns.has(id)) starts.push(room);
    turns.add(id);
  };
  const active = (activity.agent_activity ?? []).filter(a => a.status !== 'idle' && a.status !== 'error');
  const activePairs = new Set(active.map(a => key(a.room_id, a.agent_id)));
  for (const a of activity.pending_approvals) {
    if (a.status !== 'pending') continue;
    const pair = key(a.room_id, a.agent_id);
    waiting.add(pair);
    if (activePairs.has(pair)) turns.add(JSON.stringify([a.room_id, a.agent_id, a.id]));
    else start(a.room_id, a.agent_id, a.id);
  }
  for (const { room_id, agent_id, trace_id, status } of active) {
    start(room_id, agent_id, trace_id);
    if (status === 'waiting_approval' || waiting.has(key(room_id, agent_id))) continue;
    if (!speakers.has(room_id)) speakers.set(room_id, new Set());
    speakers.get(room_id)!.add(agent_id);
  }

  // Keep silent meetings until a participant changes tasks. Old traces cannot reopen them.
  const order: string[] = [];
  const occupied = new Set(privateTasks);
  for (const id of new Set([...starts.reverse(), ...(previous?.order ?? [])])) {
    const room = groups.get(id);
    if (!room?.member_ids.length || room.member_ids.some(member => occupied.has(member))) continue;
    order.push(id);
    for (const member of room.member_ids) occupied.add(member);
  }
  const visible = order.slice(0, 2);
  const slots = (previous?.slots ?? [null, null]).map(id => id && visible.includes(id) ? id : null);
  for (const id of visible) if (!slots.includes(id)) slots[slots.indexOf(null)] = id;
  const meetings = slots.map(id => {
    if (!id) return null;
    const room = groups.get(id)!;
    return {
      name: room.name,
      memberIds: room.member_ids,
      speakerIds: room.member_ids.filter(member => speakers.get(id)?.has(member)),
    };
  });
  return { groups, activity, turns, order, slots, meetings };
}

export function officeSchedules(
  state: OfficeSchedules,
  update: WorkspaceSnapshot | ActivityEvent,
): OfficeSchedules {
  const workspaceId = 'workspace' in update ? update.workspace.id
    : update.type === 'approval_requested' ? update.approval.workspace_id : update.workspace_id;
  const previous = state.get(workspaceId);
  if ('workspace' in update) {
    const members = new Set(update.agents.map(agent => agent.id));
    const groups = new Map<string, MeetingRoom>();
    for (const { kind, id, name, member_ids } of update.rooms) {
      if (kind === 'group') groups.set(id, {
        name, member_ids: [...new Set(member_ids.filter(member => members.has(member)))],
      });
    }
    const { agent_activity, pending_approvals } = update;
    return new Map(state).set(workspaceId, schedule(groups, { agent_activity, pending_approvals }, previous));
  }
  if (!previous) return state;
  const activity = applyActivityEvent(previous.activity, update);
  return new Map(state).set(workspaceId, schedule(previous.groups, activity, previous));
}
