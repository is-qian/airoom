import type { AgentActivity, RuntimeEvent, WorkspaceActivity } from './types';
import type { Mood } from './roomActivity';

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

  return { ...state, agent_activity: updateTurns(state.agent_activity ?? [], ev) };
}

function updateTurns(turns: AgentActivity[], ev: Extract<ActivityEvent, { type: 'agent_status_changed' }>) {
  const activity = turns.filter((item) => {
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
  return activity;
}

export type ActiveWork = Record<string, { agent_activity: AgentActivity[]; pending_ids: string[] }>;

export function petActivity(work: ActiveWork) {
  let busy = false;
  let waiting = 0;
  for (const { agent_activity, pending_ids } of Object.values(work)) {
    waiting += pending_ids.length;
    if (agent_activity.some(({ status }) => status !== 'idle' && status !== 'error' &&
      (status !== 'waiting_approval' || !pending_ids.length))) busy = true;
  }
  const mood: Mood = busy ? 'busy' : waiting ? 'waiting' : 'idle';
  return { mood, waiting };
}

type WorkUpdate =
  | { id: string; event: ActivityEvent }
  | { id: string; snapshot: ActiveWork[string] | null };

function updateWork(work: ActiveWork, update: WorkUpdate): ActiveWork {
  const { id } = update;
  const before = work[id] ?? { agent_activity: [], pending_ids: [] };
  let next;
  if ('snapshot' in update) {
    next = update.snapshot;
  } else {
    const ev = update.event;
    if (ev.type === 'agent_status_changed') {
      next = { ...before, agent_activity: updateTurns(before.agent_activity, ev) };
    } else {
      const ids = new Set(before.pending_ids);
      if (ev.type === 'approval_requested') ids.add(ev.approval.id);
      else ids.delete(ev.approval_id);
      next = { ...before, pending_ids: [...ids] };
    }
  }
  if (next && (next.agent_activity.length || next.pending_ids.length)) return { ...work, [id]: next };
  if (!work[id]) return work;
  const { [id]: _, ...rest } = work;
  return rest;
}

export class WorkSync {
  private work: ActiveWork = {};
  private loading?: WorkUpdate[];
  private global = false;

  seed(id: string, activity: WorkspaceActivity) {
    // A late response for the selected workspace must not overwrite global activity.
    if (!this.global) {
      this.work = updateWork(this.work, { id, snapshot: {
        agent_activity: activity.agent_activity ?? [],
        pending_ids: activity.pending_approvals.filter(a => a.status === 'pending').map(a => a.id),
      } });
    }
    return this.work;
  }

  record(update: WorkUpdate) {
    this.loading?.push(update);
    this.work = updateWork(this.work, update);
    return this.work;
  }

  async restore(fetch: () => Promise<ActiveWork>) {
    const updates: WorkUpdate[] = [];
    this.loading = updates;
    try {
      const snapshot = await fetch();
      if (this.loading !== updates) return;
      this.global = true;
      this.work = updates.reduce(updateWork, snapshot);
      return this.work;
    } finally {
      if (this.loading === updates) this.loading = undefined;
    }
  }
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
