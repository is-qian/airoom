import type { BmadTask, BmadUpdate } from './types';
import type { ProjectActivity } from './workspaceExtension';

export function bmadStatuses(lang: string) {
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  return {
    ready: tr('待开始', 'Ready'), running: tr('执行中', 'Running'), confirm: tr('待确认方案', 'Confirm plan'),
    awaiting_user: tr('等待用户确认', 'Awaiting your input'),
    paused: tr('已暂停', 'Paused'), blocked: tr('已阻塞', 'Blocked'), changes: tr('需返工', 'Changes needed'),
    acceptance: tr('待人工验收', 'Awaiting acceptance'), done: tr('已验收', 'Accepted'), dropped: tr('已终止', 'Stopped'),
  };
}

export function needsBmadAction(status: BmadTask['status']) {
  return ['confirm', 'awaiting_user', 'acceptance', 'changes', 'blocked'].includes(status);
}

export type BmadRooms = Record<string, Record<string, BmadUpdate>>;

export function panelBmadActions(project: ProjectActivity | null, updates: BmadRooms, lang: string,
  open: (update: BmadUpdate) => void) {
  const tasks = project && updates[project.workspace.id];
  if (!tasks) return [];
  const labels = bmadStatuses(lang);
  return project.rooms.flatMap(({ id, name, kind }) => {
    const task = tasks[id];
    if (kind !== 'group' || !task || !needsBmadAction(task.status)) return [];
    return [{ roomId: id, roomName: name, label: labels[task.status], open: () => open(task) }];
  });
}

function merge(rooms: BmadRooms, update: BmadUpdate): BmadRooms {
  const { workspace_id: ws, room_id: room } = update;
  const old = rooms[ws]?.[room];
  if (old && old.task_id === update.task_id && old.version >= update.version) return rooms;
  return { ...rooms, [ws]: { ...rooms[ws], [room]: update } };
}

export class BmadSync {
  rooms: BmadRooms = {};
  private loading?: BmadUpdate[];

  record(update: BmadUpdate) {
    const old = this.rooms[update.workspace_id]?.[update.room_id];
    this.loading?.push(update);
    const next = merge(this.rooms, update);
    if (next === this.rooms) return false;
    this.rooms = next;
    return needsBmadAction(update.status) &&
      (old?.task_id !== update.task_id || old.status !== update.status);
  }

  async restore(fetch: () => Promise<BmadUpdate[]>) {
    const events: BmadUpdate[] = [];
    this.loading = events;
    try {
      const snapshot = await fetch();
      if (this.loading !== events) return;
      // A task may advance while the initial snapshot is in flight.
      this.rooms = [...snapshot, ...events].reduce(merge, {});
      return this.rooms;
    } finally {
      if (this.loading === events) this.loading = undefined;
    }
  }
}

export function withBmadBadges(unread: Record<string, Record<string, number>>, rooms: BmadRooms) {
  const result = { ...unread };
  for (const [ws, tasks] of Object.entries(rooms)) {
    for (const [room, task] of Object.entries(tasks)) {
      if (!needsBmadAction(task.status)) continue;
      if (result[ws] === unread[ws]) result[ws] = { ...unread[ws] };
      result[ws][room] = (result[ws][room] ?? 0) + 1;
    }
  }
  return result;
}
