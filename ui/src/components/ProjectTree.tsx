import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  ChevronRight,
  File,
  Folder,
  FolderOpen,
  LoaderCircle,
  RefreshCw,
} from 'lucide-react';
import { api } from '../api';
import { getT, type Lang } from '../i18n';
import type { ProjectEntry } from '../types';

interface ProjectTreeProps {
  lang: Lang;
  workspaceId: string;
  workspaceName: string;
  active: boolean;
}

export const ProjectTree: React.FC<ProjectTreeProps> = ({
  lang,
  workspaceId,
  workspaceName,
  active,
}) => {
  const t = getT(lang);
  const [listings, setListings] = useState<Record<string, ProjectEntry[]>>({});
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(['']));
  const [loadingPaths, setLoadingPaths] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState<string | null>(null);
  const [refreshVersion, setRefreshVersion] = useState(0);
  const generationRef = useRef(0);

  const loadDirectory = useCallback(
    async (path: string) => {
      const generation = generationRef.current;
      setError(null);
      setLoadingPaths((previous) => new Set(previous).add(path));
      try {
        const listing = await api.listProjectDirectory(workspaceId, path);
        if (generation !== generationRef.current) return;
        setListings((previous) => ({ ...previous, [listing.path]: listing.entries }));
      } catch (reason) {
        if (generation === generationRef.current) setError(String(reason));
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
    [workspaceId],
  );

  useEffect(() => {
    generationRef.current += 1;
    setListings({});
    setExpanded(new Set(['']));
    setLoadingPaths(new Set());
    setError(null);
  }, [workspaceId]);

  useEffect(() => {
    if (active) void loadDirectory('');
  }, [active, loadDirectory, refreshVersion]);

  const refresh = () => {
    generationRef.current += 1;
    setListings({});
    setExpanded(new Set(['']));
    setLoadingPaths(new Set());
    setError(null);
    setRefreshVersion((version) => version + 1);
  };

  const toggleDirectory = (entry: ProjectEntry) => {
    const willExpand = !expanded.has(entry.path);
    setExpanded((previous) => {
      const next = new Set(previous);
      if (willExpand) next.add(entry.path);
      else next.delete(entry.path);
      return next;
    });
    if (willExpand && listings[entry.path] === undefined) void loadDirectory(entry.path);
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
      return (
        <React.Fragment key={entry.path}>
          {entry.is_dir ? (
            <button
              type="button"
              onClick={() => toggleDirectory(entry)}
              title={entry.path}
              className="w-full flex items-center gap-1.5 py-1.5 pr-2 text-left text-xs text-slate-300 hover:bg-slate-800/70 hover:text-white cursor-pointer rounded"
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
            <div
              title={entry.path}
              className="flex items-center gap-1.5 py-1.5 pr-2 text-xs text-slate-400"
              style={{ paddingLeft: 22 + depth * 14 }}
            >
              <File className="w-3.5 h-3.5 shrink-0 text-slate-600" />
              <span className="truncate">{entry.name}</span>
            </div>
          )}
          {entry.is_dir && isExpanded && renderDirectory(entry.path, depth + 1)}
        </React.Fragment>
      );
    });
  };

  return (
    <div className="flex-1 min-h-0 flex flex-col border-b border-slate-800/80">
      <div className="px-3 py-2 bg-slate-900/60 border-b border-slate-800/60 flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0 text-[11px] text-slate-300">
          <FolderOpen className="w-3.5 h-3.5 text-blue-400 shrink-0" />
          <span className="truncate" title={workspaceName}>
            {workspaceName}
          </span>
        </div>
        <button
          type="button"
          onClick={refresh}
          title={t.refreshProjectTree}
          className="p-1 rounded hover:bg-slate-800 text-slate-400 hover:text-white cursor-pointer"
        >
          <RefreshCw className="w-3.5 h-3.5" />
        </button>
      </div>
      {error && (
        <div className="m-2 text-[11px] text-rose-400 bg-rose-950/50 border border-rose-500/30 rounded-lg px-2 py-1.5 break-all">
          {error}
        </div>
      )}
      <div className="flex-1 min-h-0 overflow-auto py-1.5 px-1">{renderDirectory('')}</div>
    </div>
  );
};
