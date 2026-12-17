import type { RuntimeEvent, SerialSessionStatus } from './types';

export type SerialEvent = Extract<RuntimeEvent, { type: 'serial_log' }>;

export function appendSerialLogs(status: SerialSessionStatus | null, events: SerialEvent[]) {
  if (!status?.connected) return status;
  const logs = status.recent_logs;
  let sequence = logs[logs.length - 1]?.sequence ?? 0;
  const entries = [];
  for (const event of events) {
    if (event.workspace_id !== status.workspace_id || event.session_id !== status.session_id) continue;
    if (event.entry.sequence <= sequence) continue;
    entries.push(event.entry);
    sequence = event.entry.sequence;
  }
  return entries.length ? { ...status, recent_logs: [...logs, ...entries].slice(-300) } : status;
}

type PendingRead = {
  workspaceId: string;
  events: SerialEvent[];
  started?: SerialSessionStatus;
  ended?: SerialSessionStatus;
};

export class SerialSync {
  private pending = new Map<string, PendingRead>();
  revision = 0;

  begin(workspaceId: string) {
    const read: PendingRead = { workspaceId, events: [] };
    this.pending.set(workspaceId, read);
    return read;
  }

  invalidate(workspaceId: string | null) {
    if (workspaceId) this.pending.delete(workspaceId);
    this.revision++;
  }

  statusChanged(status: SerialSessionStatus, activeWorkspaceId: string | null) {
    const read = this.pending.get(status.workspace_id);
    if (read) {
      if (status.connected) {
        read.started = status;
        read.ended = undefined;
      } else if (!read.started || read.started.session_id === status.session_id) {
        read.ended = status;
      }
    }
    if (status.workspace_id !== activeWorkspaceId) return false;
    if (status.connected) this.invalidate(activeWorkspaceId);
    else this.revision++;
    return true;
  }

  record(event: SerialEvent) {
    const read = this.pending.get(event.workspace_id);
    if (!read) return;
    // A replacement session's events can arrive before its snapshot.
    read.events.push(event);
    if (read.events.length > 300) read.events.shift();
  }

  cancel(read: PendingRead) {
    if (this.pending.get(read.workspaceId) !== read) return false;
    this.pending.delete(read.workspaceId);
    return true;
  }

  finish(read: PendingRead, activeWorkspaceId: string | null, status: SerialSessionStatus | null) {
    if (!this.cancel(read)) return undefined;
    if (read.workspaceId !== activeWorkspaceId || (status && status.workspace_id !== activeWorkspaceId)) {
      return undefined;
    }
    if (read.started && read.started.session_id !== status?.session_id) status = read.started;
    const ended = read.ended;
    const latest = ended && (!status || ended.session_id === status.session_id) ? ended : status;
    if (!latest || !read.events.length) return latest;

    // A final status can overlap both the snapshot and events buffered during the switch.
    const logs = new Map<number, SerialEvent['entry']>();
    for (const event of read.events) {
      if (event.session_id === latest.session_id) logs.set(event.entry.sequence, event.entry);
    }
    for (const entry of status?.recent_logs ?? []) logs.set(entry.sequence, entry);
    for (const entry of latest.recent_logs) logs.set(entry.sequence, entry);
    const recent_logs = [...logs.values()].sort((a, b) => a.sequence - b.sequence).slice(-300);
    return { ...latest, recent_logs };
  }
}
