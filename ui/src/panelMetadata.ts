import { Blocks, Building2, Cat, Cable, CircuitBoard, TerminalSquare, NotebookPen } from 'lucide-react';
import type { PluginInfo } from './extensions';
import type { WorkspaceExtension } from './workspaceExtension';

const icons: Record<string, typeof Blocks> = { Building2, Cat, Cable, CircuitBoard, TerminalSquare, NotebookPen };

export function panelMetadata(item: PluginInfo, lang: string): WorkspaceExtension {
  const { id, locales } = item;
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const names: Record<string, string> = {
    'pixel-office': tr('像素办公室', 'Pixel Office'),
    'desktop-pet': tr('独立桌宠', 'Desktop Pet'),
    serial: tr('串口工具', 'Serial tools'),
    terminal: tr('终端', 'Terminal'),
    hardware: tr('硬件设计', 'Hardware design'),
  };
  const legacyIcons: Record<string, typeof Blocks> = {
    'pixel-office': Building2,
    'desktop-pet': Cat,
    serial: Cable,
    terminal: TerminalSquare,
    hardware: CircuitBoard,
  };
  const desc: Record<string, string> = {
    'pixel-office': tr(
      '查看项目员工、分组和群聊会议，点选员工进入私聊。',
      'See project employees, groups and meetings, or open a private chat.',
    ),
    'desktop-pet': tr(
      '在面板里逗猫，或在本机 Linux 桌面打开悬浮窗。',
      'Play in the panel or on your local Linux desktop.',
    ),
    serial: tr(
      '连接主机串口、监听数据，供已授权的员工调试。',
      'Connect to serial devices and grant agents access for debugging.',
    ),
    terminal: tr(
      '在项目或工作树中运行交互式 Shell，使用当前系统用户权限。',
      'Run an interactive shell in a project or worktree as the current user.',
    ),
    hardware: tr(
      '编辑 KiCad 工程、检查制造文件、设计外壳。需另备 KiCad 和 CAD 运行时。',
      'Edit KiCad projects, review fabrication files and design enclosures. Requires separate KiCad and CAD runtimes.',
    ),
  };
  const local = locales?.[lang] ?? locales?.[lang.split('-')[0]];
  const text = (value: unknown) => typeof value === 'string' ? value : '';
  return {
    title: text(local?.title) || (!locales && names[id]) || text(item.title) || id,
    description: text(local?.description) || (!locales && desc[id]) || text(item.description) || id,
    Icon: item.icon && Object.prototype.hasOwnProperty.call(icons, item.icon) ? icons[item.icon] : legacyIcons[id] ?? Blocks,
  };
}
