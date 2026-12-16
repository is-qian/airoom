import type { RuntimeEvent, WorkspaceActivity } from './types';

type ActivityEvent = Extract<RuntimeEvent, {
  type: 'agent_status_changed' | 'approval_requested' | 'approval_resolved';
}>;

export function applyActivityEvent<T extends WorkspaceActivity>(state: T, ev: ActivityEvent): T {
  if (ev.type === 'approval_requested') {
    const pending = state.pending_approvals.filter((item) => item.id !== ev.approval.id);
    return { ...state, pending_approvals: [...pending, ev.approval] };
  }
  if (ev.type === 'approval_resolved') {
    return {
      ...state,
      pending_approvals: state.pending_approvals.filter((item) => item.id !== ev.approval_id),
    };
  }

  const activity = (state.agent_activity ?? []).filter((item) => {
    if (ev.trace_id) return item.trace_id !== ev.trace_id;
    // Legacy events can only identify legacy entries by agent and room.
    if (item.trace_id || item.agent_id !== ev.agent_id) return true;
    return Boolean(ev.room_id && item.room_id !== ev.room_id);
  });
  if (ev.room_id && ev.status !== 'idle' && ev.status !== 'error') {
    activity.push({
      trace_id: ev.trace_id,
      agent_id: ev.agent_id,
      room_id: ev.room_id,
      status: ev.status,
    });
  }
  return { ...state, agent_activity: activity };
}

export function summarizeActivity(state: WorkspaceActivity | null) {
  const agentStatuses: Record<string, string> = {};
  const runningRooms = new Set<string>();
  for (const item of state?.agent_activity ?? []) {
    if (item.status === 'idle' || item.status === 'error') continue;
    agentStatuses[item.agent_id] = 'thinking';
    runningRooms.add(item.room_id);
  }
  for (const approval of state?.pending_approvals ?? []) {
    if (approval.status !== 'pending') continue;
    agentStatuses[approval.agent_id] = 'waiting_approval';
    runningRooms.add(approval.room_id);
  }
  return { agentStatuses, runningRooms };
}

export class ActivitySync {
  private pending = new Map<string, ActivityEvent[]>();

  isReading(workspaceId: string) {
    return this.pending.has(workspaceId);
  }

  record(ev: ActivityEvent) {
    const workspaceId = ev.type === 'approval_requested' ? ev.approval.workspace_id : ev.workspace_id;
    this.pending.get(workspaceId)?.push(ev);
    return workspaceId;
  }

  async read<T extends WorkspaceActivity>(workspaceId: string, fetch: (id: string) => Promise<T>) {
    const events: ActivityEvent[] = [];
    this.pending.set(workspaceId, events);
    try {
      const snapshot = await fetch(workspaceId);
      if (this.pending.get(workspaceId) !== events) return;
      // Events received while loading take precedence over the response.
      return events.reduce<T>(applyActivityEvent, snapshot);
    } finally {
      if (this.pending.get(workspaceId) === events) this.pending.delete(workspaceId);
    }
  }
}
