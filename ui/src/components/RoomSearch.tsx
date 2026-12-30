import React, { useEffect, useRef, useState } from 'react';
import { ArrowDown, ArrowLeft, Search, X } from 'lucide-react';
import { api } from '../api';
import { getT, type Lang } from '../i18n';
import type { Message, SearchHit } from '../types';
import { highlightMatches } from './MarkdownText';

const PAGE_SIZE = 30;

export interface RoomSearchTarget {
  id: string;
  query: string;
  context?: Message[];
}

export type MessageLocation = Pick<SearchHit, 'workspace_id' | 'room_id' | 'message_id'>;

export async function resolveSearchTarget(
  hit: MessageLocation, query: string, messages: Message[],
): Promise<RoomSearchTarget> {
  const id = hit.message_id;
  if (messages.some((m) => m.id === id)) return { id, query };
  const context = await api.listMessages(hit.workspace_id, hit.room_id, 41, id);
  if (!context.some((m) => m.id === id)) throw new Error('Message unavailable');
  return { id, query, context };
}

interface RoomSearchProps {
  lang: Lang;
  workspaceId: string;
  roomId: string;
  messages: Message[];
  inputRef: React.RefObject<HTMLInputElement | null>;
  target: RoomSearchTarget | null;
  onTarget: (target: RoomSearchTarget | null) => void;
  onClose: () => void;
}

export function RoomSearch({
  lang, workspaceId, roomId, messages, inputRef, target, onTarget, onClose,
}: RoomSearchProps) {
  const t = getT(lang);
  const [value, setValue] = useState('');
  const query = value.trim();
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [index, setIndex] = useState(0);
  const request = useRef(0);
  const selectedRef = useRef<HTMLButtonElement>(null);

  const load = async (before?: string) => {
    const seq = ++request.current;
    setBusy(true);
    setFailed(false);
    try {
      const page = await api.searchRoomMessages(workspaceId, roomId, query, PAGE_SIZE + 1, before);
      if (request.current !== seq) return;
      if (!before) setIndex(0);
      setHits((prev) => [...(before ? prev : []), ...page.slice(0, PAGE_SIZE)]);
      setHasMore(page.length > PAGE_SIZE);
    } catch {
      if (request.current === seq) setFailed(true);
    } finally {
      if (request.current === seq) setBusy(false);
    }
  };

  useEffect(() => {
    setHits([]);
    setIndex(0);
    setHasMore(false);
    setFailed(false);
    setBusy(Boolean(query));
    const timer = query ? window.setTimeout(() => void load(), 200) : undefined;
    return () => {
      window.clearTimeout(timer);
      request.current++;
    };
  }, [workspaceId, roomId, query]);

  useEffect(() => {
    if (!target) selectedRef.current?.scrollIntoView({ block: 'nearest' });
  }, [index, target]);

  const select = async (hit: SearchHit) => {
    const seq = ++request.current;
    setIndex(hits.indexOf(hit));
    setBusy(true);
    setFailed(false);
    try {
      const selected = await resolveSearchTarget(hit, query, messages);
      if (request.current !== seq) return;
      onTarget(selected);
      inputRef.current?.focus();
    } catch {
      if (request.current === seq) setFailed(true);
    } finally {
      if (request.current === seq) setBusy(false);
    }
  };

  return (
    <section
      role="search"
      aria-label={t.searchRoom}
      className="@container flex flex-col max-h-[45%] min-h-10 bg-slate-950/80 border-b border-slate-700 text-xs text-slate-300"
    >
      <div className="flex items-center gap-2 px-3 py-1.5">
        <Search className="w-4 h-4 shrink-0 text-blue-400" />
        <input
          ref={inputRef}
          autoFocus
          value={value}
          aria-label={t.searchRoomPlaceholder}
          placeholder={t.searchRoomPlaceholder}
          onChange={(e) => {
            if (e.target.value.trim() !== query) request.current++;
            setValue(e.target.value);
            onTarget(null);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || !hits.length) return;
            if (e.key === 'Enter') {
              e.preventDefault();
              if (target) onTarget(null);
              else if (hits[index]) void select(hits[index]);
            } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
              e.preventDefault();
              onTarget(null);
              setIndex((i) => (i + (e.key === 'ArrowDown' ? 1 : -1) + hits.length) % hits.length);
            }
          }}
          className="min-w-0 flex-1 px-2 py-1 rounded-md bg-slate-900 border border-slate-700 focus:border-blue-400 text-slate-100 outline-none"
        />
        {target ? (
          <>
            <button type="button" title={t.backToResults} onClick={() => { onTarget(null); inputRef.current?.focus(); }}
              className="flex items-center gap-1 text-blue-300 hover:text-white cursor-pointer">
              <ArrowLeft className="w-3.5 h-3.5" /><span className="@max-md:sr-only">{t.backToResults}</span>
            </button>
            <button type="button" title={t.backToLatest} onClick={onClose}
              className="flex items-center gap-1 text-blue-300 hover:text-white cursor-pointer">
              <ArrowDown className="w-3.5 h-3.5" /><span className="@max-md:sr-only">{t.backToLatest}</span>
            </button>
          </>
        ) : hits.length > 0 && (
          <span className="tabular-nums">{index + 1} / {hits.length}{hasMore ? '+' : ''}</span>
        )}
        <button type="button" onClick={onClose} title={t.closeSearch} aria-label={t.closeSearch}
          className="p-1 rounded hover:bg-slate-800 hover:text-white cursor-pointer">
          <X className="w-4 h-4" />
        </button>
      </div>
      <div hidden={!query || Boolean(target)} className="overflow-y-auto overscroll-contain">
        {hits.map((hit, i) => (
          <button
            type="button"
            ref={i === index ? selectedRef : null}
            key={hit.message_id}
            onClick={() => void select(hit)}
            className={`block w-full px-4 py-2 text-left cursor-pointer hover:bg-slate-800 ${i === index ? 'bg-blue-500/15' : ''}`}
          >
            <span className="flex items-center justify-between gap-2 mb-1">
              <span className="truncate text-blue-300">{hit.sender_name}</span>
              <time className="shrink-0 text-[11px] text-slate-400">{new Date(hit.created_at).toLocaleString(lang)}</time>
            </span>
            <span className="line-clamp-2 break-words text-slate-200">{highlightMatches(hit.snippet, query)}</span>
          </button>
        ))}
        <div role="status" className="text-center text-slate-400">
          {busy ? <p className="p-2">{t.searching}</p> : failed ? (
            <button type="button" className="p-2 text-rose-300 cursor-pointer"
              onClick={() => void load()}>{t.historyLoadFailed}</button>
          ) : hasMore ? (
            <button type="button" className="p-2 text-blue-300 hover:text-white cursor-pointer"
              onClick={() => void load(hits[hits.length - 1].message_id)}>{t.moreSearchResults}</button>
          ) : !hits.length && <p className="p-3">{t.noSearchResults}</p>}
        </div>
      </div>
    </section>
  );
}
