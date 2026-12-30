import { api } from './api';
import type { RuntimeEvent, WorkspaceInfo } from './types';
import type { PanelEvents } from './panelSessions';

export function hasSerialAccess(loaded: Record<string, unknown>) {
  return !!loaded.serial;
}

export function routePanelEvent(bus: PanelEvents, ev: RuntimeEvent) {
  switch (ev.type) {
    case 'plugin_event':
      bus.emit(ev.plugin_id, ev.generation, 'plugin:' + ev.name, ev.data);
      return true;
    case 'serial_status_changed':
      bus.emit('serial', ev.status.workspace_id, 'status', ev.status);
      break;
    case 'serial_log':
      bus.emit('serial', ev.workspace_id, 'log', ev);
      break;
    case 'terminal_status_changed':
      bus.emit('terminal', ev.status.workspace_id, 'status', ev.status);
      break;
    case 'terminal_output':
      bus.emit('terminal', ev.workspace_id, 'output', ev.data);
      break;
    case 'agent_status_changed':
    case 'approval_resolved':
      bus.emit('', null, 'activity', ev);
      break;
    case 'approval_requested': {
      const { id, workspace_id, room_id, agent_id, status } = ev.approval;
      bus.emit('', null, 'activity', { type: ev.type, approval: { id, workspace_id, room_id, agent_id, status } });
      break;
    }
    default: return false;
  }
  return ev.type.startsWith('serial_') || ev.type.startsWith('terminal_');
}

export function projectService<T>(plugin: string, ws: string, room: string | null, request: Record<string, unknown>) {
  if (plugin !== 'hardware') return Promise.reject(new Error('Unavailable project service'));
  return api.hardwareQuery<T>(ws, room, request);
}

type Scope = { workspaceId: string | null; roomId: string | null; workspaces: WorkspaceInfo[] };

export async function panelRequest(id: string, { workspaceId: ws, roomId, workspaces }: Scope,
  method: string, args: unknown[]) {
  if (method === 'query') return api.managePlugin(id, 'query', JSON.stringify(args[0]));
  if (id === 'serial' && method === 'ports') {
    const project = workspaces.find(w => w.id === ws);
    const [serialPorts, monitorSupported] = await Promise.all([
      api.listSerialPorts(), api.serialMonitorSupported().catch(() => null),
    ]);
    return {
      serialPorts, monitorSupported, workspaces: workspaces.map(({ id, name }) => ({ id, name })),
      defaultPort: project?.default_serial_port ?? null, defaultBaudRate: project?.default_baud_rate ?? 115200,
    };
  }
  if (!ws) throw new Error('No active project');
  const [a, b, c] = args;
  switch (id) {
    case 'terminal':
      switch (method) {
        case 'status': return api.getTerminalStatus(ws, roomId);
        case 'start': return api.startTerminal(ws, a as number, b as number, roomId);
        case 'write': return api.writeTerminal(ws, a as string);
        case 'resize': return api.resizeTerminal(ws, a as number, b as number);
        case 'close': return api.closeTerminal(ws, roomId);
      }
      break;
    case 'serial':
      switch (method) {
        case 'status': return (await api.getWorkspaceSnapshot(ws)).serial_status;
        case 'monitor': return api.startSerialMonitor(ws, a as string, b as number);
        case 'open': return api.openSerialPort(ws, a as string, b as number);
        case 'stop': return api.stopSerialMonitor(ws, a as string);
        case 'close': return api.closeSerialPort(ws);
        case 'write': return api.writeSerialPort(ws, a as string, b as boolean, c as boolean);
        case 'lines': return api.setSerialControlLines(ws, a as boolean | null, b as boolean | null);
      }
      break;
    case 'hardware':
      if (method === 'project') return projectService(id, ws, roomId, a as Record<string, unknown>);
      if (method === 'pick' && api.pickHardwareFile) return api.pickHardwareFile(ws, roomId);
  }
  throw new Error('Unsupported extension request');
}
