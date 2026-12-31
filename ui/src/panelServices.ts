import { api } from './api';
import { legacyEvent, legacyPanelRequest, legacyProjectService, type Scope } from './legacyPanel';
import type { PluginInfo } from './extensions';
import type { RuntimeEvent } from './types';
import type { PanelEvents } from './panelSessions';

export function hasSerialAccess(loaded: Record<string, unknown>) {
  return !!loaded.serial;
}

export function routePanelEvent(bus: PanelEvents, ev: RuntimeEvent) {
  switch (ev.type) {
    case 'plugin_event':
      bus.emit(ev.plugin_id, ev.generation, 'plugin:' + ev.name, ev.data);
      return true;
    case 'workspace_plugin_event':
      bus.emitScoped(ev.plugin_id, ev.generation, ev.workspace_id, ev.name, ev.data);
      return true;
    case 'agent_status_changed':
    case 'approval_resolved':
      bus.emit('', null, 'activity', ev);
      break;
    case 'approval_requested': {
      const { id, workspace_id, room_id, agent_id, status } = ev.approval;
      bus.emit('', null, 'activity', { type: ev.type, approval: { id, workspace_id, room_id, agent_id, status } });
      break;
    }
    default: return legacyEvent(bus, ev);
  }
  return false;
}

export function projectService<T>(plugin: PluginInfo | undefined, workspaceId: string, roomId: string | null, request: Record<string, unknown>) {
  if (!plugin?.generation) return Promise.reject(new Error('Unavailable project service'));
  if (plugin.panelProtocol == null) return legacyProjectService<T>(plugin.id, workspaceId, roomId, request);
  return api.panelRequest<T>(plugin.id, {
    generation: plugin.generation, workspaceId, roomId, method: 'project', args: [request],
  });
}

export async function panelRequest(plugin: PluginInfo, scope: Scope, method: string, args: unknown[]) {
  const { id, generation } = plugin;
  if (plugin.panelProtocol == null) return legacyPanelRequest(id, scope, method, args);
  if (!generation || plugin.panelProtocol !== 1) throw new Error('Unsupported panel protocol');
  const { workspaceId, roomId } = scope;
  if (method === 'pick') {
    if (!workspaceId || !api.pickPluginFile || args.length) throw new Error('File picker unavailable');
    return api.pickPluginFile(id, generation, workspaceId, roomId);
  }
  return api.panelRequest(id, { generation, workspaceId, roomId, method, args });
}
