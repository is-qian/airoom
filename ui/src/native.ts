/**
 * Operations of the desktop shell on the machine the user sits at. They are
 * not backend API calls and only work where `client` says so.
 */
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { client } from './capabilities';

type PickedFile = { name: string; source: string } | null;

const noop: UnlistenFn = () => {};

export const native = {
  pickDirectory: async (title: string): Promise<string | null> => {
    if (!client.nativeDialog) return null;
    const selected = await openDialog({ directory: true, multiple: false, title });
    return typeof selected === 'string' ? selected : null;
  },

  openInFileManager: (workspaceId: string, path: string, roomId?: string | null) =>
    invoke<void>('open_in_file_manager', { workspaceId, roomId: roomId ?? null, path }),

  pickHardwareFile: client.nativeDialog
    ? (workspaceId: string, roomId: string | null) =>
        invoke<PickedFile>('pick_hardware_file', { workspaceId, roomId })
    : undefined,

  pickPluginFile: client.nativeDialog
    ? (id: string, generation: string, workspaceId: string, roomId: string | null) =>
        invoke<PickedFile>('pick_plugin_file', { id, generation, workspaceId, roomId })
    : undefined,

  requestNotificationPermission: () => {
    if (!client.desktopNotify && typeof window !== 'undefined' && 'Notification' in window &&
        window.Notification.permission === 'default') {
      void window.Notification.requestPermission().catch(() => {});
    }
  },

  syncUnreadBadge: async (count: number): Promise<void> => {
    if (client.desktopNotify) await invoke<void>('set_unread_badge', { count });
  },

  sendNotification: async (title: string, body: string): Promise<void> => {
    if (client.desktopNotify) {
      await invoke<void>('send_system_notification', { title, body });
    } else if (typeof window !== 'undefined' && 'Notification' in window &&
        window.Notification.permission === 'granted') {
      new window.Notification(title, { body });
    }
  },

  listenWorkspaceSwitch: (handler: (workspaceId: string) => void): Promise<UnlistenFn> =>
    client.workspaceSwitch
      ? listen<string>('airoom://switch-workspace', (event) => handler(event.payload))
      : Promise.resolve(noop),

  listenDragDrop: (handler: (event: {
    type: 'enter' | 'over' | 'drop' | 'leave';
    paths?: string[];
    position?: { x: number; y: number };
  }) => void): Promise<UnlistenFn> => {
    if (!client.dragDropPaths) return Promise.resolve(noop);
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    const register = async () => {
      type DragPayload = { paths?: string[]; position: { x: number; y: number } };
      const fns = await Promise.all([
        listen<DragPayload>('tauri://drag-enter', (ev) =>
          handler({ type: 'enter', paths: ev.payload.paths, position: ev.payload.position }),
        ),
        listen<DragPayload>('tauri://drag-over', (ev) =>
          handler({ type: 'over', position: ev.payload.position }),
        ),
        listen<DragPayload>('tauri://drag-drop', (ev) =>
          handler({ type: 'drop', paths: ev.payload.paths, position: ev.payload.position }),
        ),
        listen<unknown>('tauri://drag-leave', () => handler({ type: 'leave' })),
      ]);
      if (disposed) fns.forEach((fn) => fn());
      else unlisteners.push(...fns);
    };
    void register();
    return Promise.resolve(() => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    });
  },
};
