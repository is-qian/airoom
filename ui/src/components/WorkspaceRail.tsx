import React, { useEffect, useRef, useState } from 'react';
import { Bell, FolderPlus, Gauge, Server, Languages, Palette, Settings, Trash2 } from 'lucide-react';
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
  onOpenSsh?: () => void;
  onRemoveWorkspace: (workspaceId: string) => void;
  onCycleWorkspaceColor: (workspaceId: string, nextColor: string) => void;
  onReorderWorkspaces: (orderedIds: string[]) => void;
  onToggleLanguage: () => void;
  unreadErrors: number;
  onOpenErrors: () => void;
  onOpenUsage: () => void;
  onOpenSettings: () => void;
}

export const WorkspaceRail: React.FC<WorkspaceRailProps> = ({
  lang,
  workspaces,
  activeWorkspaceId,
  unreadByWorkspace,
  onSelectWorkspace,
  onAddWorkspace,
  onOpenSsh,
  onRemoveWorkspace,
  onCycleWorkspaceColor,
  onReorderWorkspaces,
  onToggleLanguage,
  unreadErrors,
  onOpenErrors,
  onOpenUsage,
  onOpenSettings,
}) => {
  const t = getT(lang);
  const errorLabel = unreadErrors > 0 ? t.unreadErrors(unreadErrors) : t.errorNotifications;
  const [draggingId, setDraggingId] = useState<string | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);
  const itemRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const suppressClickRef = useRef(false);
  const cleanupDragRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      cleanupDragRef.current?.();
    };
  }, []);

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>, wsId: string, idx: number) => {
    if (e.button !== 0 || workspaces.length < 2) return;
    if ((e.target as HTMLElement).closest('[data-rail-action]')) return;

    cleanupDragRef.current?.();
    const startY = e.clientY;
    let active = false;
    let currentTargetIdx = idx;

    const computeTargetIndex = (clientY: number): number => {
      const centers: number[] = [];
      for (const w of workspaces) {
        const el = itemRefs.current[w.id];
        if (el) {
          const r = el.getBoundingClientRect();
          centers.push(r.top + r.height / 2);
        }
      }
      if (centers.length !== workspaces.length) return idx;
      let target = 0;
      for (let i = 0; i < centers.length; i++) {
        if (i === idx) continue;
        if (clientY > centers[i]) {
          target++;
        }
      }
      return Math.max(0, Math.min(workspaces.length - 1, target));
    };

    const onMove = (ev: PointerEvent) => {
      if (!active) {
        if (Math.abs(ev.clientY - startY) < 5) return;
        active = true;
        setDraggingId(wsId);
      }
      const nextIdx = computeTargetIndex(ev.clientY);
      currentTargetIdx = nextIdx;
      setDropIndex(nextIdx);
    };

    const cleanup = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      cleanupDragRef.current = null;
    };

    const finishDrag = (commit: boolean) => {
      cleanup();
      if (active) {
        suppressClickRef.current = true;
        setTimeout(() => {
          suppressClickRef.current = false;
        }, 0);
        if (commit && currentTargetIdx !== idx) {
          const ids = workspaces.map((w) => w.id);
          const [moved] = ids.splice(idx, 1);
          ids.splice(currentTargetIdx, 0, moved);
          onReorderWorkspaces(ids);
        }
      }
      setDraggingId(null);
      setDropIndex(null);
    };

    const onUp = () => finishDrag(true);
    const onCancel = () => finishDrag(false);

    cleanupDragRef.current = cleanup;
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
  };

  const draggingIdx = draggingId ? workspaces.findIndex((w) => w.id === draggingId) : -1;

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

          const isDragged = draggingId === ws.id;
          const showTopBar =
            draggingIdx >= 0 && dropIndex === idx && dropIndex < draggingIdx;
          const showBottomBar =
            draggingIdx >= 0 && dropIndex === idx && dropIndex > draggingIdx;

          return (
            <div
              key={ws.id}
              ref={(el) => {
                itemRefs.current[ws.id] = el;
              }}
              onPointerDown={(e) => handlePointerDown(e, ws.id, idx)}
              className={`relative group w-full flex justify-center transition-transform ${
                isDragged ? 'opacity-45 scale-95 cursor-grabbing' : ''
              }`}
            >
              {showTopBar && (
                <span className="absolute -top-2 left-1.5 right-1.5 h-0.5 rounded-full bg-blue-400 shadow-[0_0_8px_rgba(96,165,250,0.9)] pointer-events-none" />
              )}
              {showBottomBar && (
                <span className="absolute -bottom-2 left-1.5 right-1.5 h-0.5 rounded-full bg-blue-400 shadow-[0_0_8px_rgba(96,165,250,0.9)] pointer-events-none" />
              )}
              {isActive && (
                <span
                  className="absolute -left-2 top-2 bottom-2 w-1 rounded-r"
                  style={{ backgroundColor: wsColor }}
                />
              )}
              <button
                type="button"
                onClick={() => {
                  if (suppressClickRef.current) return;
                  onSelectWorkspace(ws.id);
                }}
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
                className={`w-11 h-11 flex items-center justify-center font-bold text-xs transition-all ${
                  isDragged ? 'cursor-grabbing' : 'cursor-pointer'
                } ${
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
                data-rail-action="true"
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
                  data-rail-action="true"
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
        {onOpenSsh && (
          <button type="button" onClick={onOpenSsh} title={t.sshOpen} aria-label={t.sshOpen}
            className="w-11 h-11 shrink-0 rounded-2xl border border-teal-800/80 hover:border-teal-400 text-teal-400 hover:bg-teal-950 flex flex-col items-center justify-center gap-0.5 transition-colors cursor-pointer">
            <Server className="w-4 h-4" />
            <span className="text-[10px] font-semibold">SSH</span>
          </button>
        )}
      </div>

      <button
        type="button"
        onClick={onOpenErrors}
        title={errorLabel}
        aria-label={errorLabel}
        aria-haspopup="dialog"
        className="relative w-10 h-10 shrink-0 rounded-xl bg-slate-900 hover:bg-slate-800 text-slate-400 hover:text-rose-300 flex items-center justify-center border border-slate-800 transition-colors cursor-pointer"
      >
        <Bell className="w-5 h-5" />
        {unreadErrors > 0 && (
          <span className="absolute -top-1.5 -right-1.5 min-w-[18px] px-1 rounded-full bg-rose-500 ring-2 ring-slate-950 text-white text-[10px] leading-[18px] font-bold">
            {unreadErrors > 99 ? '99+' : unreadErrors}
          </span>
        )}
      </button>

      <button
        type="button"
        onClick={onOpenUsage}
        title={t.apiUsage}
        aria-label={t.apiUsage}
        aria-haspopup="dialog"
        className="w-10 h-10 rounded-xl bg-slate-900 hover:bg-slate-800 text-slate-400 hover:text-cyan-300 flex items-center justify-center border border-slate-800 transition-colors cursor-pointer"
      >
        <Gauge className="w-5 h-5" />
      </button>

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
