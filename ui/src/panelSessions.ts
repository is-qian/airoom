import type { PluginSession } from './workspaceExtension';

type Listener = (value: unknown) => void;

export class PanelEvents {
  private channels = new Map<string, Set<Listener>>();

  emit(owner: string, workspace: string | null, event: string, data?: unknown) {
    const key = JSON.stringify([owner, workspace, event]);
    for (const listener of this.channels.get(key) ?? []) {
      try {
        listener(data);
      } catch (error) {
        console.error('Panel event failed', error);
      }
    }
  }

  session(id: string, workspace: string | null, current: () => boolean,
    request: (method: string, args: unknown[]) => Promise<unknown>, indicator: (on: boolean) => void,
    activity: boolean, generation?: string | null) {
    let disposed = false;
    const active = () => !disposed && current();
    const channels = this.channels;
    const cleanup = new Set<() => void>();
    const session: PluginSession = {
      async request<T>(method: string, ...args: unknown[]) {
        if (!active()) throw new Error('Inactive extension session');
        const result = await request(method, args);
        if (!active()) throw new Error('Inactive extension session');
        return result as T;
      },
      subscribe<T>(event: string, listener: (data: T) => void) {
        if (!active()) return () => {};
        const shared = event === 'reconnect' || (activity && event === 'activity');
        const key = JSON.stringify(shared ? ['', null, event]
          : [id, event.startsWith('plugin:') ? generation : workspace, event]);
        const channel = channels.get(key) ?? new Set<Listener>();
        channels.set(key, channel);
        const receive = (data: unknown) => { if (active()) listener(data as T); };
        channel.add(receive);
        const off = () => {
          if (!cleanup.delete(off)) return;
          channel.delete(receive);
          if (!channel.size) channels.delete(key);
        };
        cleanup.add(off);
        return off;
      },
      setIndicator(on) { if (active()) indicator(on); },
    };
    return { session, dispose: () => { disposed = true; for (const off of cleanup) off(); } };
  }
}
