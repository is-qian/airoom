import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Check,
  ChevronRight,
  Copy,
  CornerDownLeft,
  Eye,
  File,
  FilePlus,
  FileWarning,
  Folder,
  FolderOpen,
  FolderOpenDot,
  FolderPlus,
  LoaderCircle,
  Pencil,
  RefreshCw,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../api';
import { client } from '../capabilities';
import { getT, type Lang } from '../i18n';
import type { ProjectEntry, ProjectFilePreview } from '../types';

interface ProjectTreeProps {
  lang: Lang;
  workspaceId: string;
  workspaceName: string;
  roomId?: string | null;
  worktreeBranch?: string | null;
  active: boolean;
  onInsertPath: (relPath: string) => void;
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

export const ProjectTree: React.FC<ProjectTreeProps> = ({
  lang,
  workspaceId,
  workspaceName,
  roomId = null,
  worktreeBranch = null,
  active,
  onInsertPath,
}) => {
  const t = getT(lang);
  const [listings, setListings] = useState<Record<string, ProjectEntry[]>>({});
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(['']));
  const [loadingPaths, setLoadingPaths] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState<string | null>(null);
  const [dropTargetDir, setDropTargetDir] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const generationRef = useRef(0);
  const requestedPathsRef = useRef(new Set<string>());
  const expandedRef = useRef(expanded);
  expandedRef.current = expanded;
  const dropZoneRef = useRef<HTMLDivElement>(null);
  const dropTargetDirRef = useRef<string | null>(null);
  dropTargetDirRef.current = dropTargetDir;

  // Context menu state
  const [contextMenu, setContextMenu] = useState<{
    entry: ProjectEntry;
    x: number;
    y: number;
  } | null>(null);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);

  // Preview modal state
  const [previewEntry, setPreviewEntry] = useState<ProjectEntry | null>(null);
  const [previewData, setPreviewData] = useState<ProjectFilePreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const previewReqRef = useRef(0);

  // Create / Rename / Delete dialogs
  const [nameDialog, setNameDialog] = useState<{
    mode: 'create-file' | 'create-folder' | 'rename';
    parentDir: string;
    entry?: ProjectEntry;
  } | null>(null);
  const [nameInput, setNameInput] = useState('');
  const [dialogBusy, setDialogBusy] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ProjectEntry | null>(null);
  const nameInputRef = useRef<HTMLInputElement>(null);

  const parentDirOf = (relPath: string): string => {
    const idx = relPath.lastIndexOf('/');
    return idx >= 0 ? relPath.slice(0, idx) : '';
  };

  const loadDirectory = useCallback(
    async function loadDirectory(path: string, includeExpanded = true) {
      const generation = generationRef.current;
      const requested = requestedPathsRef.current;
      requested.add(path);
      setLoadingPaths((previous) => new Set(previous).add(path));
      try {
        const listing = await api.listProjectDirectory(workspaceId, path, roomId);
        if (generation !== generationRef.current) return;
        setListings((previous) => ({ ...previous, [listing.path]: listing.entries }));
        if (!includeExpanded) return;
        if (!expandedRef.current.has(path)) {
          requested.delete(path);
          return;
        }
        for (const entry of listing.entries) {
          if (entry.is_dir && expandedRef.current.has(entry.path) && !requested.has(entry.path)) {
            void loadDirectory(entry.path);
          }
        }
      } catch (reason) {
        if (generation === generationRef.current) {
          requested.delete(path);
          setError(String(reason));
        }
      } finally {
        if (generation === generationRef.current) {
          setLoadingPaths((previous) => {
            const next = new Set(previous);
            next.delete(path);
            return next;
          });
        }
      }
    },
    [workspaceId, roomId],
  );

  useEffect(() => {
    generationRef.current += 1;
    requestedPathsRef.current.clear();
    setListings({});
    setExpanded(new Set(['']));
    setLoadingPaths(new Set());
    setError(null);
    setContextMenu(null);
    setPreviewEntry(null);
    setPreviewData(null);
    setPreviewError(null);
    setNameDialog(null);
    setDeleteTarget(null);
  }, [workspaceId, roomId, worktreeBranch]);

  useEffect(() => {
    if (active) void loadDirectory('');
  }, [active, loadDirectory, worktreeBranch]);

  const refreshTargetDirs = useCallback(
    async (targetDir: string) => {
      if (targetDir) {
        const parts = targetDir.split('/').filter(Boolean);
        setExpanded((previous) => {
          const next = new Set(previous);
          next.add('');
          let cur = '';
          for (const part of parts) {
            cur = cur ? `${cur}/${part}` : part;
            next.add(cur);
          }
          return next;
        });
      }
      const generation = generationRef.current;
      await loadDirectory('', false);
      if (targetDir && generation === generationRef.current) {
        await loadDirectory(targetDir);
      }
    },
    [loadDirectory],
  );

  const resolveDropDirAtPoint = useCallback(
    (rawX: number, rawY: number, isPhysical: boolean): string | null => {
      const container = dropZoneRef.current;
      if (!container) return null;
      const dpr = isPhysical ? window.devicePixelRatio || 1 : 1;
      const x = rawX / dpr;
      const y = rawY / dpr;
      const rect = container.getBoundingClientRect();
      if (x < rect.left || x > rect.right || y < rect.top || y > rect.bottom) {
        return null;
      }
      const el = document.elementFromPoint(x, y) as HTMLElement | null;
      const row = el?.closest?.('[data-drop-dir]') as HTMLElement | null;
      return row ? (row.dataset.dropDir ?? '') : '';
    },
    [],
  );

  useEffect(() => {
    if (!active) {
      setDropTargetDir(null);
      return;
    }
    let unlisten: (() => void) | undefined;
    void api
      .listenDragDrop((ev) => {
        if (ev.type === 'leave') {
          setDropTargetDir(null);
          return;
        }
        if ((ev.type === 'enter' || ev.type === 'over') && ev.position) {
          const hit = resolveDropDirAtPoint(ev.position.x, ev.position.y, true);
          setDropTargetDir(hit);
          return;
        }
        if (ev.type === 'drop') {
          const targetDir = ev.position
            ? resolveDropDirAtPoint(ev.position.x, ev.position.y, true)
            : dropTargetDirRef.current;
          setDropTargetDir(null);
          if (targetDir === null || !ev.paths || ev.paths.length === 0) return;
          setImporting(true);
          setError(null);
          void api
            .importProjectPaths(workspaceId, targetDir, ev.paths, roomId)
            .then(() => refreshTargetDirs(targetDir))
            .catch((reason) => setError(String(reason)))
            .finally(() => setImporting(false));
        }
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      unlisten?.();
    };
  }, [active, workspaceId, roomId, refreshTargetDirs, resolveDropDirAtPoint]);

  useEffect(() => {
    if (nameDialog) {
      requestAnimationFrame(() => {
        nameInputRef.current?.focus();
        nameInputRef.current?.select();
      });
    }
  }, [nameDialog]);

  useEffect(() => {
    if (!contextMenu && !previewEntry && !nameDialog && !deleteTarget) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (nameDialog) {
          setNameDialog(null);
        } else if (deleteTarget) {
          setDeleteTarget(null);
        } else if (contextMenu) {
          setContextMenu(null);
        } else if (previewEntry) {
          setPreviewEntry(null);
        }
      }
    };
    const onDismissMenu = () => setContextMenu(null);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('click', onDismissMenu);
    window.addEventListener('scroll', onDismissMenu, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('click', onDismissMenu);
      window.removeEventListener('scroll', onDismissMenu, true);
    };
  }, [contextMenu, previewEntry, nameDialog, deleteTarget]);

  const refresh = () => {
    generationRef.current += 1;
    // Keep the visible rows mounted while each expanded directory is revalidated.
    requestedPathsRef.current.clear();
    setLoadingPaths(new Set());
    setError(null);
    void loadDirectory('');
  };

  const toggleDirectory = (entry: ProjectEntry) => {
    const willExpand = !expanded.has(entry.path);
    setExpanded((previous) => {
      const next = new Set(previous);
      if (willExpand) next.add(entry.path);
      else next.delete(entry.path);
      return next;
    });
    if (willExpand && !requestedPathsRef.current.has(entry.path)) {
      setError(null);
      void loadDirectory(entry.path);
    }
  };

  const openPreview = async (entry: ProjectEntry) => {
    if (entry.is_dir) return;
    const reqId = ++previewReqRef.current;
    setPreviewEntry(entry);
    setPreviewData(null);
    setPreviewError(null);
    setPreviewLoading(true);
    try {
      const res = await api.readProjectFile(workspaceId, entry.path, roomId);
      if (reqId !== previewReqRef.current) return;
      setPreviewData(res);
    } catch (reason) {
      if (reqId !== previewReqRef.current) return;
      setPreviewError(String(reason));
    } finally {
      if (reqId === previewReqRef.current) {
        setPreviewLoading(false);
      }
    }
  };

  const handleCopyPath = async (relPath: string) => {
    try {
      await navigator.clipboard.writeText(relPath);
      setCopiedPath(relPath);
      setTimeout(() => {
        setCopiedPath((prev) => (prev === relPath ? null : prev));
      }, 1500);
    } catch {
      // Ignore clipboard permission errors
    }
  };

  const openInFileManager = async (path: string) => {
    setContextMenu(null);
    setError(null);
    const generation = generationRef.current;
    try {
      await api.openInFileManager(workspaceId, path, roomId);
    } catch (reason) {
      if (generation === generationRef.current) setError(t.fileManagerError(String(reason)));
    }
  };

  const handleContextMenu = (e: React.MouseEvent, entry: ProjectEntry) => {
    e.preventDefault();
    e.stopPropagation();
    const menuWidth = 224;
    const menuHeight = !entry.path ? 104 : entry.is_dir ? 236 : 264;
    const x = Math.max(8, Math.min(e.clientX, window.innerWidth - menuWidth));
    const y = Math.max(8, Math.min(e.clientY, window.innerHeight - menuHeight));
    setContextMenu({ entry, x, y });
  };

  const rootContextMenu = client.fileManager
    ? (e: React.MouseEvent) => handleContextMenu(e, { name: workspaceName, path: '', is_dir: true })
    : undefined;

  const openNameDialog = (
    mode: 'create-file' | 'create-folder' | 'rename',
    parentDir: string,
    entry?: ProjectEntry,
  ) => {
    setError(null);
    setNameInput(mode === 'rename' && entry ? entry.name : '');
    setNameDialog({ mode, parentDir, entry });
  };

  const submitNameDialog = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!nameDialog || dialogBusy) return;
    const trimmed = nameInput.trim();
    if (!trimmed) return;

    setDialogBusy(true);
    setError(null);
    try {
      if (nameDialog.mode === 'rename' && nameDialog.entry) {
        const oldEntry = nameDialog.entry;
        const renamed = await api.renameProjectEntry(workspaceId, oldEntry.path, trimmed, roomId);
        if (previewEntry?.path === oldEntry.path) {
          setPreviewEntry(renamed);
          if (!renamed.is_dir) {
            void openPreview(renamed);
          }
        }
        await refreshTargetDirs(nameDialog.parentDir);
      } else {
        const isDir = nameDialog.mode === 'create-folder';
        const created = await api.createProjectEntry(
          workspaceId,
          nameDialog.parentDir,
          trimmed,
          isDir,
          roomId,
        );
        await refreshTargetDirs(nameDialog.parentDir);
        if (!isDir) {
          void openPreview(created);
        }
      }
      setNameDialog(null);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setDialogBusy(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget || dialogBusy) return;
    const target = deleteTarget;
    setDialogBusy(true);
    setError(null);
    try {
      await api.deleteProjectEntry(workspaceId, target.path, roomId);
      if (
        previewEntry &&
        (previewEntry.path === target.path ||
          previewEntry.path.startsWith(`${target.path}/`))
      ) {
        setPreviewEntry(null);
        setPreviewData(null);
      }
      setDeleteTarget(null);
      await refreshTargetDirs(parentDirOf(target.path));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setDialogBusy(false);
    }
  };

  const handleHtmlDrop = async (e: React.DragEvent) => {
    const targetDir = resolveDropDirAtPoint(e.clientX, e.clientY, false) ?? '';
    setDropTargetDir(null);
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (files.length === 0) return;
    e.preventDefault();
    e.stopPropagation();

    setImporting(true);
    setError(null);
    try {
      const payloads = await Promise.all(
        files.map(
          (file) =>
            new Promise<{ name: string; data_base64: string }>((resolve, reject) => {
              const reader = new FileReader();
              reader.onload = () => {
                const res = typeof reader.result === 'string' ? reader.result : '';
                if (!res) {
                  reject(new Error(`Failed to read file: ${file.name}`));
                  return;
                }
                resolve({ name: file.name, data_base64: res });
              };
              reader.onerror = () => reject(new Error(`Failed to read file: ${file.name}`));
              reader.readAsDataURL(file);
            }),
        ),
      );
      await api.uploadProjectFiles(workspaceId, targetDir, payloads, roomId);
      await refreshTargetDirs(targetDir);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setImporting(false);
    }
  };

  const renderDirectory = (path: string, depth = 0): React.ReactNode => {
    const entries = listings[path];
    if (entries === undefined) {
      return loadingPaths.has(path) ? (
        <div className="flex items-center gap-1.5 px-3 py-2 text-[11px] text-slate-500">
          <LoaderCircle className="w-3 h-3 animate-spin" />
          {t.projectLoading}
        </div>
      ) : null;
    }
    if (entries.length === 0) {
      return (
        <div
          className="px-3 py-2 text-[11px] text-slate-600"
          style={{ paddingLeft: 12 + depth * 14 }}
        >
          {t.projectEmpty}
        </div>
      );
    }
    return entries.map((entry) => {
      const isExpanded = expanded.has(entry.path);
      const isLoading = loadingPaths.has(entry.path);
      const isPreviewing = previewEntry?.path === entry.path;
      const isDropFolder = entry.is_dir && dropTargetDir === entry.path;
      return (
        <React.Fragment key={entry.path}>
          {entry.is_dir ? (
            <button
              type="button"
              data-drop-dir={entry.path}
              aria-expanded={isExpanded}
              onClick={() => toggleDirectory(entry)}
              onContextMenu={(e) => handleContextMenu(e, entry)}
              title={`${entry.path} (${t.insertRelativePath})`}
              className={`w-full flex items-center gap-1.5 py-1.5 pr-2 text-left text-xs cursor-pointer rounded transition-colors ${
                isDropFolder
                  ? 'bg-blue-600/35 text-white ring-1 ring-blue-400'
                  : 'text-slate-300 hover:bg-slate-800/70 hover:text-white'
              }`}
              style={{ paddingLeft: 8 + depth * 14 }}
            >
              {isLoading ? (
                <LoaderCircle className="w-3.5 h-3.5 shrink-0 animate-spin text-slate-500" />
              ) : (
                <ChevronRight
                  className={`w-3.5 h-3.5 shrink-0 text-slate-500 transition-transform ${
                    isExpanded ? 'rotate-90' : ''
                  }`}
                />
              )}
              {isExpanded ? (
                <FolderOpen className="w-3.5 h-3.5 shrink-0 text-blue-400" />
              ) : (
                <Folder className="w-3.5 h-3.5 shrink-0 text-blue-400" />
              )}
              <span className="truncate">{entry.name}</span>
            </button>
          ) : (
            <button
              type="button"
              data-drop-dir={parentDirOf(entry.path)}
              onClick={() => void openPreview(entry)}
              onContextMenu={(e) => handleContextMenu(e, entry)}
              title={entry.path}
              className={`w-full flex items-center gap-1.5 py-1.5 pr-2 text-left text-xs cursor-pointer rounded transition-colors ${
                isPreviewing
                  ? 'bg-blue-600/25 text-blue-200'
                  : 'text-slate-300 hover:bg-slate-800/70 hover:text-white'
              }`}
              style={{ paddingLeft: 22 + depth * 14 }}
            >
              <File className="w-3.5 h-3.5 shrink-0 text-slate-400" />
              <span className="truncate">{entry.name}</span>
            </button>
          )}
          {entry.is_dir && isExpanded && renderDirectory(entry.path, depth + 1)}
        </React.Fragment>
      );
    });
  };

  const textLines =
    previewData && !previewData.is_binary && !previewData.mime_type.startsWith('image/')
      ? previewData.content.split('\n')
      : [];

  return (
    <div
      ref={dropZoneRef}
      onDragOver={(e) => {
        if (e.dataTransfer?.types?.includes('Files')) {
          e.preventDefault();
          const hit = resolveDropDirAtPoint(e.clientX, e.clientY, false);
          setDropTargetDir(hit ?? '');
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) {
          setDropTargetDir(null);
        }
      }}
      onDrop={(e) => void handleHtmlDrop(e)}
      className={`flex-1 min-h-0 flex flex-col border-b border-slate-800/80 relative ${
        dropTargetDir !== null ? 'ring-1 ring-inset ring-blue-500/70 bg-blue-950/15' : ''
      }`}
    >
      <div className="px-3 py-2 bg-slate-900/60 border-b border-slate-800/60 flex items-center justify-between gap-2">
        <div onContextMenu={rootContextMenu} className="flex items-center gap-1.5 min-w-0 text-[11px] text-slate-300">
          <FolderOpen className="w-3.5 h-3.5 text-blue-400 shrink-0" />
          <span className="truncate" title={workspaceName}>
            {workspaceName}
          </span>
        </div>
        <div className="flex items-center gap-0.5 shrink-0">
          <button
            type="button"
            onClick={() => openNameDialog('create-file', '')}
            title={t.newFile}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <FilePlus className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={() => openNameDialog('create-folder', '')}
            title={t.newFolder}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <FolderPlus className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            onClick={refresh}
            title={t.refreshProjectTree}
            className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${importing || loadingPaths.size ? 'animate-spin text-blue-400' : ''}`} />
          </button>
        </div>
      </div>
      {dropTargetDir !== null && (
        <div className="mx-2 mt-1.5 px-2.5 py-1 rounded-lg bg-blue-600/20 border border-blue-400/50 text-[11px] text-blue-200 truncate pointer-events-none">
          {t.dropToImportProject(dropTargetDir)}
        </div>
      )}
      {importing && (
        <div className="mx-2 mt-1.5 px-2.5 py-1 rounded-lg bg-slate-800/80 border border-slate-700 text-[11px] text-slate-300 flex items-center gap-1.5">
          <LoaderCircle className="w-3 h-3 animate-spin text-blue-400" />
          <span>{t.importingFiles}</span>
        </div>
      )}
      {error && (
        <div className="m-2 text-[11px] text-rose-400 bg-rose-950/50 border border-rose-500/30 rounded-lg px-2 py-1.5 break-all">
          {error}
        </div>
      )}
      <div onContextMenu={rootContextMenu} className="flex-1 min-h-0 overflow-auto py-1.5 px-1">
        {renderDirectory('')}
      </div>

      {/* Floating Right-Click Context Menu */}
      {contextMenu && (
        <div
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onClick={(e) => e.stopPropagation()}
          className="fixed z-50 w-52 rounded-xl bg-slate-900 border border-slate-700 shadow-2xl py-1 text-xs text-slate-200"
        >
          {!contextMenu.entry.is_dir && (
            <button
              type="button"
              onClick={() => {
                const target = contextMenu.entry;
                setContextMenu(null);
                void openPreview(target);
              }}
              className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
            >
              <Eye className="w-3.5 h-3.5 text-blue-400 shrink-0" />
              <span className="truncate">{t.previewFile}</span>
            </button>
          )}
          {client.fileManager && (
            <button
              type="button"
              onClick={() => void openInFileManager(contextMenu.entry.path)}
              className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
            >
              <FolderOpenDot className="w-3.5 h-3.5 text-blue-400 shrink-0" />
              <span className="truncate">{t.openInFileManager}</span>
            </button>
          )}
          <button
            type="button"
            onClick={() => {
              const entry = contextMenu.entry;
              const targetDir = entry.is_dir ? entry.path : parentDirOf(entry.path);
              setContextMenu(null);
              openNameDialog('create-file', targetDir);
            }}
            className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
          >
            <FilePlus className="w-3.5 h-3.5 text-slate-300 shrink-0" />
            <span className="truncate">{t.newFile}</span>
          </button>
          <button
            type="button"
            onClick={() => {
              const entry = contextMenu.entry;
              const targetDir = entry.is_dir ? entry.path : parentDirOf(entry.path);
              setContextMenu(null);
              openNameDialog('create-folder', targetDir);
            }}
            className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
          >
            <FolderPlus className="w-3.5 h-3.5 text-blue-400 shrink-0" />
            <span className="truncate">{t.newFolder}</span>
          </button>
          {contextMenu.entry.path && (
            <>
              <div className="my-1 border-t border-slate-800" />
              <button
                type="button"
                onClick={() => {
                  const relPath = contextMenu.entry.path;
                  setContextMenu(null);
                  onInsertPath(relPath);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
              >
                <CornerDownLeft className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                <span className="truncate">{t.insertRelativePath}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  const relPath = contextMenu.entry.path;
                  setContextMenu(null);
                  void handleCopyPath(relPath);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
              >
                {copiedPath === contextMenu.entry.path ? (
                  <Check className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                ) : (
                  <Copy className="w-3.5 h-3.5 text-slate-400 shrink-0" />
                )}
                <span className="truncate">{t.copyRelativePath}</span>
              </button>
              <div className="my-1 border-t border-slate-800" />
              <button
                type="button"
                onClick={() => {
                  const entry = contextMenu.entry;
                  setContextMenu(null);
                  openNameDialog('rename', parentDirOf(entry.path), entry);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
              >
                <Pencil className="w-3.5 h-3.5 text-amber-300 shrink-0" />
                <span className="truncate">{t.renameEntry}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  const entry = contextMenu.entry;
                  setContextMenu(null);
                  setError(null);
                  setDeleteTarget(entry);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-rose-600/25 text-rose-300 text-left cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">{t.deleteEntry}</span>
              </button>
            </>
          )}
        </div>
      )}

      {/* Create / Rename Modal */}
      {nameDialog && (
        <div
          className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4"
          onClick={() => setNameDialog(null)}
        >
          <form
            onSubmit={(e) => void submitNameDialog(e)}
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-sm rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl p-4 space-y-3"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-xs font-semibold text-white truncate">
                {nameDialog.mode === 'create-file'
                  ? t.newFilePromptTitle(nameDialog.parentDir)
                  : nameDialog.mode === 'create-folder'
                    ? t.newFolderPromptTitle(nameDialog.parentDir)
                    : t.renamePromptTitle(nameDialog.entry?.name ?? '')}
              </h3>
              <button
                type="button"
                onClick={() => setNameDialog(null)}
                className="p-1 rounded text-slate-400 hover:text-white cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
            <input
              ref={nameInputRef}
              type="text"
              value={nameInput}
              onChange={(e) => setNameInput(e.target.value)}
              placeholder={t.entryNamePlaceholder}
              className="w-full bg-slate-950 border border-slate-700 focus:border-blue-500 rounded-lg px-3 py-2 text-xs text-white placeholder-slate-500 outline-none"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setNameDialog(null)}
                className="px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-300 cursor-pointer"
              >
                {t.cancel}
              </button>
              <button
                type="submit"
                disabled={!nameInput.trim() || dialogBusy}
                className="px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-xs text-white font-medium cursor-pointer"
              >
                {nameDialog.mode === 'rename' ? t.renameBtn : t.createBtn}
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Delete Confirmation Modal */}
      {deleteTarget && (
        <div
          className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-center justify-center p-4"
          onClick={() => setDeleteTarget(null)}
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-sm rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl p-4 space-y-3"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-xs font-semibold text-rose-300 flex items-center gap-1.5">
                <Trash2 className="w-3.5 h-3.5" />
                <span>{t.confirmDeleteTitle}</span>
              </h3>
              <button
                type="button"
                onClick={() => setDeleteTarget(null)}
                className="p-1 rounded text-slate-400 hover:text-white cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
            <p className="text-xs text-slate-300 leading-relaxed break-all">
              {t.confirmDeleteMsg(deleteTarget.path, deleteTarget.is_dir)}
            </p>
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setDeleteTarget(null)}
                className="px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-300 cursor-pointer"
              >
                {t.cancel}
              </button>
              <button
                type="button"
                disabled={dialogBusy}
                onClick={() => void confirmDelete()}
                className="px-3 py-1.5 rounded-lg bg-rose-600 hover:bg-rose-500 disabled:opacity-40 text-xs text-white font-medium cursor-pointer"
              >
                {t.deleteBtn}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* File Preview Modal */}
      {previewEntry && (
        <div
          className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
          onClick={() => setPreviewEntry(null)}
        >
          <div
            className="w-full max-w-4xl h-[82vh] flex flex-col rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl overflow-hidden"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="px-4 py-2.5 border-b border-slate-800 bg-slate-950/70 flex items-center justify-between gap-3 shrink-0">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <File className="w-4 h-4 text-blue-400 shrink-0" />
                  <span className="text-sm font-semibold text-white truncate">
                    {previewEntry.name}
                  </span>
                  {previewData && (
                    <span className="text-[11px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-300 font-mono shrink-0">
                      {formatBytes(previewData.size)}
                    </span>
                  )}
                  {previewData?.truncated && (
                    <span className="text-[11px] px-2 py-0.5 rounded bg-amber-500/20 text-amber-300 border border-amber-500/30 shrink-0">
                      {t.filePreviewTruncated}
                    </span>
                  )}
                </div>
                <div className="text-[11px] text-slate-400 font-mono truncate mt-0.5">
                  {previewEntry.path}
                </div>
              </div>

              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => {
                    onInsertPath(previewEntry.path);
                    setPreviewEntry(null);
                  }}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 text-xs text-white font-medium cursor-pointer"
                >
                  <CornerDownLeft className="w-3.5 h-3.5" />
                  <span>{t.insertRelativePath}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleCopyPath(previewEntry.path)}
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 cursor-pointer"
                >
                  {copiedPath === previewEntry.path ? (
                    <>
                      <Check className="w-3.5 h-3.5 text-emerald-400" />
                      <span className="text-emerald-300">{t.copiedPath}</span>
                    </>
                  ) : (
                    <>
                      <Copy className="w-3.5 h-3.5" />
                      <span>{t.copyRelativePath}</span>
                    </>
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => setPreviewEntry(null)}
                  className="p-1.5 rounded-lg text-slate-300 hover:text-white hover:bg-slate-800 cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>
              </div>
            </div>

            <div className="flex-1 min-h-0 overflow-auto bg-slate-950">
              {previewLoading ? (
                <div className="h-full flex items-center justify-center gap-2 text-xs text-slate-400">
                  <LoaderCircle className="w-4 h-4 animate-spin" />
                  <span>{t.filePreviewLoading}</span>
                </div>
              ) : previewError ? (
                <div className="p-4 m-4 rounded-xl bg-rose-950/60 border border-rose-500/40 text-xs text-rose-200">
                  {previewError}
                </div>
              ) : previewData?.is_binary ? (
                <div className="h-full flex flex-col items-center justify-center gap-2 text-slate-400 text-xs p-6">
                  <FileWarning className="w-8 h-8 text-amber-400" />
                  <span>{t.filePreviewBinary}</span>
                  <span className="font-mono text-slate-500">
                    {formatBytes(previewData.size)}
                  </span>
                </div>
              ) : previewData?.mime_type.startsWith('image/') ? (
                <div className="h-full flex items-center justify-center p-6">
                  <img
                    src={previewData.content}
                    alt={previewData.name}
                    className="max-w-full max-h-full rounded-lg border border-slate-800 object-contain shadow-xl"
                  />
                </div>
              ) : previewData && previewData.content === '' ? (
                <div className="h-full flex items-center justify-center text-xs text-slate-500">
                  {t.filePreviewEmpty}
                </div>
              ) : (
                <table className="w-full border-collapse font-mono text-xs leading-5 text-slate-200 select-text">
                  <tbody>
                    {textLines.map((line, idx) => (
                      <tr key={idx} className="hover:bg-slate-900/70">
                        <td className="px-3 py-0.5 text-right text-[11px] text-slate-500 select-none border-r border-slate-800/80 w-12 align-top">
                          {idx + 1}
                        </td>
                        <td className="px-3 py-0.5 whitespace-pre-wrap break-all">
                          {line.length > 0 ? line : ' '}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
