import React from 'react';
import { FolderPlus, Languages, Palette, Settings, Trash2 } from 'lucide-react';
import { getLocale, getT, type Lang } from '../i18n';
import type { WorkspaceInfo } from '../types';

export const WORKSPACE_PALETTE = [
  '#3b82f6',
  '#10b981',
  '#f59e0b',
  '#ec4899',
  '#8b5cf6',
  '#06b6d4',
  '#f97316',
  '#14b8a6',
];

export function resolveWorkspaceColor(ws: WorkspaceInfo | null, fallbackIndex = 0): string {
  if (ws?.color) return ws.color;
  return WORKSPACE_PALETTE[fallbackIndex % WORKSPACE_PALETTE.length];
}

interface WorkspaceRailProps {
  lang: Lang;
  workspaces: WorkspaceInfo[];
  activeWorkspaceId: string | null;
  unreadByWorkspace: Record<string, number>;
  onSelectWorkspace: (workspaceId: string) => void;
  onAddWorkspace: () => void;
  onRemoveWorkspace: (workspaceId: string) => void;
  onCycleWorkspaceColor: (workspaceId: string, nextColor: string) => void;
  onToggleLanguage: () => void;
  onOpenSettings: () => void;
}

export const WorkspaceRail: React.FC<WorkspaceRailProps> = ({
  lang,
  workspaces,
  activeWorkspaceId,
  unreadByWorkspace,
  onSelectWorkspace,
  onAddWorkspace,
  onRemoveWorkspace,
  onCycleWorkspaceColor,
  onToggleLanguage,
  onOpenSettings,
}) => {
  const t = getT(lang);
  return (
    <aside className="w-16 shrink-0 bg-slate-950 border-r border-slate-800/80 flex flex-col items-center py-3 gap-2.5 select-none">
      <div
        className="w-10 h-10 rounded-xl bg-gradient-to-br from-sky-400 via-blue-600 to-indigo-600 flex items-center justify-center text-white font-bold text-sm shadow-lg shadow-blue-500/20 mb-1"
        title={t.appTitle}
      >
        AI
      </div>

      <div className="w-8 h-px bg-slate-800 mb-0.5" />

      <div className="flex-1 w-full flex flex-col items-center gap-3 overflow-y-auto px-2 py-2">
        {workspaces.map((ws, idx) => {
          const isActive = ws.id === activeWorkspaceId;
          const unread = unreadByWorkspace[ws.id] ?? 0;
          const shortLabel = ws.name.slice(0, 2).toUpperCase();
          const wsColor = resolveWorkspaceColor(ws, idx);
          const nextColor =
            WORKSPACE_PALETTE[
              (WORKSPACE_PALETTE.indexOf(wsColor) + 1 + WORKSPACE_PALETTE.length) %
                WORKSPACE_PALETTE.length
            ];

          return (
            <div key={ws.id} className="relative group w-full flex justify-center">
              {isActive && (
                <span
                  className="absolute -left-2 top-2 bottom-2 w-1 rounded-r"
                  style={{ backgroundColor: wsColor }}
                />
              )}
              <button
                type="button"
                onClick={() => onSelectWorkspace(ws.id)}
                title={`${ws.name}\n${ws.path}`}
                style={
                  isActive
                    ? {
                        backgroundColor: wsColor,
                        color: '#ffffff',
                        boxShadow: `0 6px 18px -4px ${wsColor}88`,
                      }
                    : {
                        backgroundColor: `${wsColor}22`,
                        color: wsColor,
                        border: `1.5px solid ${wsColor}77`,
                      }
                }
                className={`w-11 h-11 flex items-center justify-center font-bold text-xs transition-all cursor-pointer ${
                  isActive
                    ? 'rounded-xl scale-[1.03]'
                    : 'rounded-2xl hover:rounded-xl hover:brightness-125'
                }`}
              >
                {shortLabel}
              </button>

              {unread > 0 && (
                <span className="absolute -top-1.5 right-0.5 min-w-[18px] h-[18px] px-1 rounded-full bg-rose-500 ring-2 ring-slate-950 text-white text-[10px] font-bold flex items-center justify-center shadow pointer-events-none">
                  {unread > 99 ? '99+' : unread}
                </span>
              )}

              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onCycleWorkspaceColor(ws.id, nextColor);
                }}
                title={t.cycleColor}
                className="hidden group-hover:flex absolute -bottom-1 -left-0.5 w-4 h-4 rounded-full bg-slate-900 border border-slate-700 text-slate-300 hover:text-white items-center justify-center cursor-pointer"
              >
                <Palette className="w-2.5 h-2.5" />
              </button>

              {workspaces.length > 1 && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onRemoveWorkspace(ws.id);
                  }}
                  title={t.removeWorkspace}
                  className="hidden group-hover:flex absolute -bottom-1 -right-0.5 w-4 h-4 rounded-full bg-slate-900 border border-slate-700 text-slate-400 hover:text-rose-400 items-center justify-center cursor-pointer"
                >
                  <Trash2 className="w-2.5 h-2.5" />
                </button>
              )}
            </div>
          );
        })}

        <button
          type="button"
          onClick={onAddWorkspace}
          title={t.addWorkspace}
          className="w-11 h-11 rounded-2xl border border-dashed border-slate-700 hover:border-blue-500 text-slate-400 hover:text-blue-400 flex items-center justify-center transition-colors cursor-pointer mt-1"
        >
          <FolderPlus className="w-5 h-5" />
        </button>
      </div>

      <button
        type="button"
        onClick={onToggleLanguage}
        title={t.toggleLangTooltip}
        className="w-10 h-8 rounded-xl bg-slate-900 hover:bg-slate-800 text-slate-300 hover:text-white flex items-center justify-center gap-1 border border-slate-800 text-[11px] font-semibold transition-colors cursor-pointer"
      >
        <Languages className="w-3.5 h-3.5" />
        <span>{getLocale(lang).shortLabel}</span>
      </button>

      <button
        type="button"
        onClick={onOpenSettings}
        title={t.openSettings}
        className="w-10 h-10 rounded-xl bg-slate-900 hover:bg-slate-800 text-slate-400 hover:text-slate-100 flex items-center justify-center border border-slate-800 transition-colors cursor-pointer"
      >
        <Settings className="w-5 h-5" />
      </button>
    </aside>
  );
};
