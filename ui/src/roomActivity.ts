import type { OfficeMeeting } from './officeMeetings';
import type { UnreadRooms } from './petNotices';
import type { Agent, AgentGroup, WorkspaceSnapshot } from './types';

export type Mood = 'idle' | 'busy' | 'waiting';
export type Teammate = Pick<Agent, 'id' | 'name' | 'role'> & { mood: Mood; groupId: string | null; unread?: number };
export type OfficeGroup = Pick<AgentGroup, 'id' | 'name'>;

export function projectOffice(
  snapshot: WorkspaceSnapshot | null,
  statuses: Record<string, string>,
  meetings: (OfficeMeeting | null)[] = [],
  unreadRooms?: UnreadRooms[string],
) {
  const groups: OfficeGroup[] = (snapshot?.agent_groups ?? []).map(({ id, name }) => ({ id, name }));
  const team: Teammate[] = (snapshot?.agents ?? []).map(({ id, name, role, group_id, dm_room_id }) => {
    const status = statuses[id];
    const mood = status === 'waiting_approval' ? 'waiting' : status === 'thinking' ? 'busy' : 'idle';
    const unread = unreadRooms?.[dm_room_id]?.chats ?? 0;
    return { id, name, role, mood, groupId: group_id ?? null, ...(unread > 0 && { unread }) };
  });
  return { team, groups, meetings };
}
