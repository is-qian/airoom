import type { RoomKind } from './types';

export type UnreadRooms = Record<string, Record<string, {
  total: number;
  chats: number;
  kind?: RoomKind;
}>>;

export function addUnread(prev: UnreadRooms, ws: string, room: string, kind?: RoomKind | 'approval'): UnreadRooms {
  const rooms = prev[ws];
  const old = rooms?.[room];
  return { ...prev, [ws]: { ...rooms, [room]: {
    total: (old?.total ?? 0) + 1,
    chats: (old?.chats ?? 0) + Number(kind !== 'approval'),
    kind: kind && kind !== 'approval' ? kind : old?.kind,
  } } };
}

export function unreadTotals(unread: UnreadRooms) {
  return Object.fromEntries(Object.entries(unread).map(([ws, rooms]) => [
    ws, Object.fromEntries(Object.entries(rooms).map(([id, room]) => [id, room.total])),
  ]));
}
