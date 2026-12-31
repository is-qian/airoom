import { Blocks, ArrowLeftRight, Building2, Cat, Cable, CircuitBoard, TerminalSquare, NotebookPen } from 'lucide-react';
import type { PluginInfo } from './extensions';
import type { WorkspaceExtension } from './workspaceExtension';

const icons: Record<string, typeof Blocks> = { ArrowLeftRight, Building2, Cat, Cable, CircuitBoard, TerminalSquare, NotebookPen };

export function panelMetadata(item: PluginInfo, lang: string): WorkspaceExtension {
  const { id, locales } = item;
  const local = locales?.[lang] ?? locales?.[lang.split('-')[0]];
  const text = (value: unknown) => typeof value === 'string' ? value : '';
  return {
    title: text(local?.title) || text(item.title) || id,
    description: text(local?.description) || text(item.description) || id,
    Icon: item.icon && Object.prototype.hasOwnProperty.call(icons, item.icon) ? icons[item.icon] : Blocks,
  };
}
