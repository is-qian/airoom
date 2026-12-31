import type { PluginSession } from './workspaceExtension';

type Listener = (value: unknown) => void;

export class PanelEvents {
  private channels = new Map<string, Set<Listener>>();

  emit(owner: string, workspace: string | null, event: string, data?: unknown) {
    this.deliver(JSON.stringify([owner, workspace, event]), data);
  }

  emitScoped(owner: string, generation: string, workspace: string, event: string, data: unknown) {
    this.deliver(JSON.stringify([owner, generation, workspace, event]), data);
  }

  private deliver(key: string, data: unknown) {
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
        const keys = [key];
        if (!shared && !event.startsWith('plugin:') && generation && workspace) {
          keys.push(JSON.stringify([id, generation, workspace, event]));
        }
        const receive = (data: unknown) => { if (active()) listener(data as T); };
        for (const channelKey of keys) {
          const channel = channels.get(channelKey) ?? new Set<Listener>();
          channels.set(channelKey, channel);
          channel.add(receive);
        }
        const off = () => {
          if (!cleanup.delete(off)) return;
          for (const channelKey of keys) {
            const channel = channels.get(channelKey);
            channel?.delete(receive);
            if (!channel?.size) channels.delete(channelKey);
          }
        };
        cleanup.add(off);
        return off;
      },
      setIndicator(on) { if (active()) indicator(on); },
    };
    return { session, dispose: () => { disposed = true; for (const off of cleanup) off(); } };
  }
}
