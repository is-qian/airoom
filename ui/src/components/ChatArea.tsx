import React, { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowDown,
  AtSign,
  Blocks,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Columns2,
  Copy,
  GitBranch,
  Hash,
  ImagePlus,
  ListChecks,
  Pause,
  Play,
  Quote,
  Rows2,
  Search,
  Send,
  ShieldAlert,
  Square,
  Trash2,
  User,
  Users,
  Wrench,
  X,
} from 'lucide-react';
import { WorkspacePanels } from '../extensions';
import { TransferDialog } from './TransferDialog';
import { BmadTaskCard } from './BmadTaskCard';
import { parseTaskBrief } from '../taskBrief';
import { BmadPanel, formatBmadReport } from './BmadPanel';
import type { ProviderKinds } from '../bmadExtensions';
import { copyTextToClipboard } from '../clipboard';
import { api } from '../api';
import { getT, type Lang } from '../i18n';
import { InputHistory } from '../inputHistory';
import type {
  Agent,
  ApprovalRequest,
  Message,
  Room,
  RoomAgentStats,
  RoutingMode,
  SendImageInput,
  ToolCallRecord,
} from '../types';
import { aggregateAgentStats, formatTokenCount } from './AgentInspectorModal';
import { highlightMatches, MarkdownText } from './MarkdownText';
import { RoomSearch, type RoomSearchTarget } from './RoomSearch';
import {
  clampNumber,
  loadStoredNumber,
  saveStoredValue,
  startPointerResize,
} from '../layoutDrag';

interface PendingImage {
  id: string;
  name: string;
  mimeType: string;
  dataUrl: string;
}

interface MessageContextMenuState {
  x: number;
  y: number;
  message: Message;
  selectedText: string;
  agent?: Agent;
}

const MAX_IMAGE_FILE_BYTES = 15 * 1024 * 1024;
const MAX_FULL_QUOTE_CHARS = 800;

function roomDisplayName(room: Room): string {
  return room.kind === 'dm' ? room.name.replace(/ \((?:私聊|DM)\)$/, '') : room.name;
}

function formatQuotedSnippet(
  senderName: string,
  rawText: string,
  mentionAgentName?: string,
): string {
  const trimmed = rawText.trim();
  const body =
    trimmed.length > MAX_FULL_QUOTE_CHARS
      ? `${trimmed.slice(0, MAX_FULL_QUOTE_CHARS)}...`
      : trimmed;
  const label = mentionAgentName ? `@${mentionAgentName}` : senderName;
  const lines = body.split(/\r?\n/);
  const quoted = lines.map((line, idx) => (idx === 0 ? `> ${label}: ${line}` : `> ${line}`));
  return `${quoted.join('\n')}\n\n`;
}

interface ChatAreaProps {
  lang: Lang;
  workspaceId: string | null;
  paneId?: string;
  allRooms?: Room[];
  isFocused?: boolean;
  paneCount?: number;
  room: Room | null;
  agents: Agent[];
  serialProviders: string[];
  providerKinds: ProviderKinds;
  messages: Message[];
  pendingApprovals: ApprovalRequest[];
  roomAgentStats: RoomAgentStats[];
  sidebarTarget: RoomSearchTarget | null;
  draft: string;
  onDraftChange: (roomId: string, value: string) => void;
  onHistoryError: () => void;
  insertTextRequest?: {
    seq: number;
    text: string;
    paneId?: string | null;
    roomId?: string | null;
  } | null;
  onInsertTextHandled?: (seq: number) => void;
  bmadUpdate?: string;
  onOpenBmadHandled?: () => void;
  isRunning?: boolean;
  onFocusPane?: () => void;
  onClearSidebarTarget: () => void;
  onSelectPaneRoom?: (roomId: string) => void;
  onSplitPane?: (direction: 'horizontal' | 'vertical') => void;
  onClosePane?: () => void;
  onSendMessage: (content: string, images?: SendImageInput[]) => Promise<void>;
  onStopExecution?: () => void;
  onTogglePause: (paused: boolean) => void;
  onChangeRoutingMode: (mode: RoutingMode, maxAutoTurns?: number) => void;
  onCreateGroup: () => void;
  onEditRoom: (room: Room) => void;
  onDeleteRoom: (roomId: string) => void;
  onResolveApproval: (
    approvalId: string,
    approved: boolean,
    selectedOption?: string | null,
  ) => void;
  onSelectDmAgent: (agent: Agent) => void;
  onInspectAgent: (agent: Agent, focusMessageId?: string | null) => void;
  onOpenMemory?: (agent: Agent) => void;
  onOpenPanel?: (id: string, target: unknown) => void;
  onOpenGitChanges?: () => void;
}

export const ChatArea: React.FC<ChatAreaProps> = ({
  lang,
  workspaceId,
  paneId,
  allRooms,
  isFocused = true,
  paneCount = 1,
  room,
  agents,
  serialProviders,
  providerKinds,
  messages,
  pendingApprovals,
  roomAgentStats,
  sidebarTarget,
  draft,
  onDraftChange,
  onHistoryError,
  insertTextRequest,
  onInsertTextHandled,
  bmadUpdate,
  onOpenBmadHandled,
  isRunning = false,
  onFocusPane,
  onClearSidebarTarget,
  onSelectPaneRoom,
  onSplitPane,
  onClosePane,
  onSendMessage,
  onStopExecution,
  onTogglePause,
  onChangeRoutingMode,
  onCreateGroup,
  onEditRoom,
  onDeleteRoom,
  onResolveApproval,
  onSelectDmAgent,
  onInspectAgent,
  onOpenMemory,
  onOpenPanel,
  onOpenGitChanges,
}) => {
  const { panels } = React.useContext(WorkspacePanels);
  const actions = React.useMemo(() => Object.entries(panels).flatMap(([id, { info, generation, host }]) =>
    (info.messageActions ?? []).map(action => ({
      key: JSON.stringify([id, generation, action.id]), action, Icon: info.Icon ?? Blocks,
      run: (messages: Message[], selection?: string) =>
        action.run(host, messages.map(({ id, sender_name, content }) => ({ id, sender_name, content })), selection),
    })),
  ), [panels]);
  const t = getT(lang);
  const [imagesByRoom, setImagesByRoom] = useState<Record<string, PendingImage[]>>({});
  const [imageError, setImageError] = useState<string | null>(null);
  const [isDraggingFile, setIsDraggingFile] = useState(false);
  const [lightboxImage, setLightboxImage] = useState<{ url: string; name: string } | null>(null);
  const [sending, setSending] = useState(false);
  const [mentionFilter, setMentionFilter] = useState<string | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);
  const [selection, setSelection] = useState<{ key: string; ids: string[] } | null>(null);
  const selectedAction = actions.find(a => a.key === selection?.key);
  const [messageContextMenu, setMessageContextMenu] =
    useState<MessageContextMenuState | null>(null);
  const [taskSeed, setTaskSeed] = useState<{ text?: string; room: string } | null>(null);
  const [taskToolbar, setTaskToolbar] = useState<HTMLDivElement | null>(null);
  const [transferText, setTransferText] = useState<string | null>(null);
  const [copyToastVisible, setCopyToastVisible] = useState(false);
  const [composerHeight, setComposerHeight] = useState(() =>
    loadStoredNumber('airoom_composer_height', 132, 84, 440),
  );
  const endRef = useRef<HTMLDivElement>(null);
  const highlightedRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchTarget, setSearchTarget] = useState<RoomSearchTarget | null>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const historyRef = useRef<InputHistory | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const mentionButtonRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const lastInsertSeqRef = useRef(0);
  const copyToastTimerRef = useRef<number | null>(null);

  const currentRoomId = room?.id ?? '';
  const pendingImages = currentRoomId ? (imagesByRoom[currentRoomId] ?? []) : [];
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const updateRoomImages = (
    roomId: string,
    updater: (prev: PendingImage[]) => PendingImage[],
  ) => {
    if (!roomId) return;
    setImagesByRoom((prev) => {
      const nextList = updater(prev[roomId] ?? []);
      if (nextList.length === 0) {
        if (!(roomId in prev)) return prev;
        const next = { ...prev };
        delete next[roomId];
        return next;
      }
      return { ...prev, [roomId]: nextList };
    });
  };

  const roomMembers = room
    ? agents.filter((a) => room.member_ids.includes(a.id))
    : [];

  const roomPendingApprovals = room
    ? pendingApprovals.filter((a) => a.room_id === room.id && a.status === 'pending')
    : [];

  const target = sidebarTarget ?? searchTarget;
  const visibleMessages = target?.context ?? messages;
  const selectableMessages = selectedAction ? visibleMessages.filter(m => m.content.trim()) : [];
  const selectedIds = React.useMemo(() => new Set(selection?.ids), [selection]);
  const selectedMessages = selectableMessages.filter(m => selectedIds.has(m.id));
  React.useLayoutEffect(() => {
    setSelection(null);
    setMessageContextMenu(null);
  }, [workspaceId, currentRoomId, target?.context]);
  React.useLayoutEffect(() => {
    if (selection && !selectedAction) setSelection(null);
  }, [selection, selectedAction]);
  const closeSearch = () => {
    setSearchOpen(false);
    setSearchTarget(null);
  };

  const openSearch = () => {
    onClearSidebarTarget();
    setSearchOpen(true);
    setSearchTarget(null);
    searchInputRef.current?.select();
  };

  React.useLayoutEffect(closeSearch, [workspaceId, currentRoomId]);

  const resetHistory = () => {
    historyRef.current = null;
  };
  React.useLayoutEffect(() => resetHistory, [workspaceId, currentRoomId]);

  React.useLayoutEffect(() => {
    if (sidebarTarget) closeSearch();
  }, [sidebarTarget]);

  useEffect(() => {
    if (!isFocused || !workspaceId || !currentRoomId) return;
    const handleShortcut = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing) return;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        openSearch();
      } else if (searchOpen && e.key === 'Escape') {
        closeSearch();
      } else if (sidebarTarget && e.key === 'Escape') {
        onClearSidebarTarget();
      }
    };
    window.addEventListener('keydown', handleShortcut);
    return () => window.removeEventListener('keydown', handleShortcut);
  }, [isFocused, workspaceId, currentRoomId, searchOpen, sidebarTarget, onClearSidebarTarget]);

  useEffect(() => {
    if (target) {
      const el = highlightedRef.current;
      (el?.querySelector('mark') ?? el)?.scrollIntoView({ block: 'center', inline: 'nearest' });
    }
  }, [target]);

  useEffect(() => {
    if (!searchOpen && !target && !selection) {
      endRef.current?.scrollIntoView({ behavior: 'smooth' });
    }
  }, [messages.length, currentRoomId, target, searchOpen]);

  const browseHistory = async (key: 'ArrowUp' | 'ArrowDown') => {
    if (!workspaceId) return;
    const history = historyRef.current ??= new InputHistory(currentRoomId, messages);
    try {
      const text = key === 'ArrowUp'
        ? await history.older((before) => api.listInputHistory(workspaceId, currentRoomId, before))
        : history.newer();
      if (historyRef.current !== history || draftRef.current !== draft) return;
      if (text === '') resetHistory();
      if (text !== undefined) onDraftChange(currentRoomId, text);
    } catch {
      if (historyRef.current === history) onHistoryError();
    }
  };

  const handleDraftChange = (value: string) => {
    resetHistory();
    onDraftChange(currentRoomId, value);
    const cursor = inputRef.current?.selectionStart ?? value.length;
    const before = value.slice(0, cursor);
    const match = before.match(/@([A-Za-z0-9_\u4e00-\u9fa5-]*)$/);
    setMentionFilter(match ? match[1] : null);
    setMentionIndex(0);
  };

  const insertMention = (agentName: string) => {
    const cursor = inputRef.current?.selectionStart ?? draft.length;
    const before = draft.slice(0, cursor);
    const after = draft.slice(cursor);
    const replaced = before.replace(/@([A-Za-z0-9_\u4e00-\u9fa5-]*)$/, `@${agentName} `);
    onDraftChange(currentRoomId, replaced + after);
    setMentionFilter(null);
    setMentionIndex(0);
    requestAnimationFrame(() => {
      if (!inputRef.current) return;
      inputRef.current.focus();
      inputRef.current.setSelectionRange(replaced.length, replaced.length);
    });
  };

  const appendImageFiles = (fileList: FileList | File[]) => {
    if (!currentRoomId) return;
    const targetRoomId = currentRoomId;
    setImageError(null);
    const files = Array.from(fileList).filter((f) => f.type.startsWith('image/'));
    for (const file of files) {
      if (file.size > MAX_IMAGE_FILE_BYTES) {
        setImageError(t.imageTooLarge(file.name));
        continue;
      }
      const reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader.result === 'string' ? reader.result : '';
        if (!result) return;
        updateRoomImages(targetRoomId, (prev) => [
          ...prev.slice(0, 5),
          {
            id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
            name: file.name || 'pasted-image.png',
            mimeType: file.type || 'image/png',
            dataUrl: result,
          },
        ]);
      };
      reader.readAsDataURL(file);
    }
  };

  const handlePaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = e.clipboardData?.items;
    if (!items) return;
    const imageFiles: File[] = [];
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const f = item.getAsFile();
        if (f) imageFiles.push(f);
      }
    }
    if (imageFiles.length > 0) {
      e.preventDefault();
      appendImageFiles(imageFiles);
    }
  };

  const submit = async () => {
    const rawDraft = draft;
    const trimmed = rawDraft.trim();
    if ((!trimmed && pendingImages.length === 0) || !room || sending) return;
    const targetRoomId = room.id;
    const rawImages = pendingImages;
    const imagesToSend: SendImageInput[] = rawImages.map((img) => ({
      name: img.name,
      mime_type: img.mimeType,
      data_base64: img.dataUrl,
    }));
    setSending(true);
    resetHistory();
    closeSearch();
    onDraftChange(targetRoomId, '');
    updateRoomImages(targetRoomId, () => []);
    setImageError(null);
    setMentionFilter(null);
    try {
      await onSendMessage(trimmed, imagesToSend);
    } catch (err) {
      onDraftChange(targetRoomId, rawDraft);
      updateRoomImages(targetRoomId, () => rawImages);
      setImageError(String(err));
    } finally {
      setSending(false);
      inputRef.current?.focus();
    }
  };

  const filteredMentions =
    mentionFilter !== null
      ? roomMembers.filter((a) =>
          a.name.toLowerCase().includes(mentionFilter.toLowerCase()),
        )
      : [];
  const activeMentionIndex =
    filteredMentions.length > 0
      ? Math.min(mentionIndex, filteredMentions.length - 1)
      : 0;

  useEffect(() => {
    setMentionFilter(null);
    setMentionIndex(0);
    setImageError(null);
    setIsDraggingFile(false);
    setTransferText(null);
  }, [workspaceId, room?.id]);

  useEffect(() => {
    if (!messageContextMenu) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setMessageContextMenu(null);
      }
    };
    const dismiss = (event: Event) => {
      if (event.type === 'scroll' && event.target instanceof Element && event.target.closest('[data-message-menu]')) return;
      setMessageContextMenu(null);
    };
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('click', dismiss);
    window.addEventListener('scroll', dismiss, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('click', dismiss);
      window.removeEventListener('scroll', dismiss, true);
    };
  }, [messageContextMenu]);

  useEffect(() => {
    return () => {
      if (copyToastTimerRef.current !== null) {
        window.clearTimeout(copyToastTimerRef.current);
      }
    };
  }, []);

  const triggerCopyFeedback = (text: string) => {
    void copyTextToClipboard(text).then((ok) => {
      if (!ok) return;
      setCopyToastVisible(true);
      if (copyToastTimerRef.current !== null) {
        window.clearTimeout(copyToastTimerRef.current);
      }
      copyToastTimerRef.current = window.setTimeout(() => {
        setCopyToastVisible(false);
      }, 1400);
    });
  };

  const insertSnippetIntoComposer = (snippet: string, placeAtTop = false) => {
    if (!currentRoomId) return;
    const rawDraft = draftRef.current;
    let nextDraft: string;
    let nextCursor: number;

    if (placeAtTop) {
      const normalized = rawDraft.trimStart();
      nextDraft = normalized ? `${snippet}${normalized}` : snippet;
      nextCursor = nextDraft.length;
    } else {
      const input = inputRef.current;
      const start = input?.selectionStart ?? rawDraft.length;
      const end = input?.selectionEnd ?? rawDraft.length;
      const before = rawDraft.slice(0, start);
      const after = rawDraft.slice(end);
      nextDraft = `${before}${snippet}${after}`;
      nextCursor = before.length + snippet.length;
    }

    onDraftChange(currentRoomId, nextDraft);
    requestAnimationFrame(() => {
      if (!inputRef.current) return;
      inputRef.current.focus();
      inputRef.current.setSelectionRange(nextCursor, nextCursor);
    });
  };

  function openTaskDraft(text: string) {
    if (!room) return;
    if (room.kind === 'dm') setTransferText(text);
    else setTaskSeed({ room: room.id, text });
    setMessageContextMenu(null);
  }

  const handleBubbleContextMenu = (
    e: React.MouseEvent<HTMLDivElement>,
    msg: Message,
    agent?: Agent,
  ) => {
    const selection = window.getSelection();
    const rawSelected =
      selection &&
      !selection.isCollapsed &&
      selection.anchorNode &&
      selection.focusNode &&
      e.currentTarget.contains(selection.focusNode) &&
      e.currentTarget.contains(selection.anchorNode)
        ? selection.toString()
        : '';

    const hasContent = Boolean(msg.content?.trim()) || rawSelected.trim().length > 0;
    const canMention = Boolean(room?.kind === 'group' && msg.sender_kind === 'agent' && agent);
    if (!hasContent && !canMention) return;

    e.preventDefault();
    e.stopPropagation();

    const menuWidth = 216;
    const menuHeight = 248 + actions.reduce((h, a) => h + (a.action.multiLabel ? 64 : 32), 0);
    const x = Math.max(8, Math.min(e.clientX, window.innerWidth - menuWidth - 8));
    const y = Math.max(8, Math.min(e.clientY, window.innerHeight - menuHeight - 8));
    setMessageContextMenu({
      x,
      y,
      message: msg,
      selectedText: rawSelected.trim() ? rawSelected : '',
      agent,
    });
  };

  useEffect(() => {
    if (!insertTextRequest || insertTextRequest.seq === lastInsertSeqRef.current) {
      return;
    }
    if (insertTextRequest.paneId && paneId && insertTextRequest.paneId !== paneId) {
      return;
    }
    if (insertTextRequest.roomId && insertTextRequest.roomId !== currentRoomId) {
      return;
    }
    if (!currentRoomId) return;
    lastInsertSeqRef.current = insertTextRequest.seq;

    const rawDraft = draftRef.current;
    const input = inputRef.current;
    const start = input?.selectionStart ?? rawDraft.length;
    const end = input?.selectionEnd ?? rawDraft.length;
    const before = rawDraft.slice(0, start);
    const after = rawDraft.slice(end);
    const needsLeadingSpace = before.length > 0 && !/[\s(\["'`]$/.test(before);
    const needsTrailingSpace = after.length === 0 || !/^[\s)\]"',.;:!?]/.test(after);
    const inserted = `${needsLeadingSpace ? ' ' : ''}${insertTextRequest.text}${needsTrailingSpace ? ' ' : ''}`;
    const nextDraft = `${before}${inserted}${after}`;
    const nextCursor = before.length + inserted.length;

    onDraftChange(currentRoomId, nextDraft);
    onInsertTextHandled?.(insertTextRequest.seq);
    requestAnimationFrame(() => {
      if (!inputRef.current) return;
      inputRef.current.focus();
      inputRef.current.setSelectionRange(nextCursor, nextCursor);
    });
  }, [insertTextRequest, currentRoomId]);

  useEffect(() => {
    if (mentionFilter === null || filteredMentions.length === 0) return;
    mentionButtonRefs.current[activeMentionIndex]?.scrollIntoView({
      block: 'nearest',
    });
  }, [activeMentionIndex, mentionFilter, filteredMentions.length]);

  const dmAgent = room?.kind === 'dm' ? roomMembers[0] : undefined;
  const dmRole = dmAgent?.role.trim();
  const dmStats =
    room && dmAgent
      ? aggregateAgentStats(roomAgentStats, dmAgent.id, room.id)
      : undefined;

  if (!room) {
    return (
      <main className="flex-1 flex items-center justify-center bg-slate-900/50 text-slate-400 text-sm">
        {t.selectOrCreateRoom}
      </main>
    );
  }

  return (
    <main
      onPointerDownCapture={() => onFocusPane?.()}
      className={`flex-1 flex flex-col min-w-0 min-h-0 bg-slate-900/40 relative ${
        paneCount > 1 && isFocused ? 'ring-1 ring-inset ring-blue-500/50' : ''
      }`}
      onDragOver={(e) => {
        if (e.dataTransfer?.types?.includes('Files')) {
          e.preventDefault();
          setIsDraggingFile(true);
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) {
          setIsDraggingFile(false);
        }
      }}
      onDrop={(e) => {
        setIsDraggingFile(false);
        if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
          e.preventDefault();
          appendImageFiles(e.dataTransfer.files);
        }
      }}
    >
      {isDraggingFile && (
        <div className="absolute inset-3 z-30 rounded-2xl border-2 border-dashed border-blue-400 bg-slate-950/80 backdrop-blur-xs flex items-center justify-center pointer-events-none">
          <div className="px-4 py-2 rounded-xl bg-blue-600/20 border border-blue-400/50 text-blue-200 text-sm font-medium">
            {t.dropImagesHint}
          </div>
        </div>
      )}
      {/* Room Header */}
      <header className="@container px-4 py-2.5 border-b border-slate-800/80 bg-slate-900/70 flex flex-wrap items-center justify-between gap-2">
        <div className={`min-w-0 flex-1 ${dmAgent ? 'basis-[28rem]' : 'basis-48'}`}>
          <div className="flex flex-wrap items-center gap-2">
            {room.kind === 'group' ? (
              <Hash className="w-4 h-4 text-blue-400 shrink-0" />
            ) : dmAgent ? (
              <button
                type="button"
                onClick={() => onInspectAgent(dmAgent)}
                title={t.clickToInspectDm(dmAgent.name)}
                className="w-6 h-6 rounded-md flex items-center justify-center text-sm shrink-0 cursor-pointer hover:scale-105 transition-transform"
                style={{
                  backgroundColor: `${dmAgent.color}28`,
                  border: `1px solid ${dmAgent.color}66`,
                }}
              >
                {dmAgent.avatar}
              </button>
            ) : (
              <User className="w-4 h-4 text-emerald-400 shrink-0" />
            )}
            <div className="min-w-0 max-w-full">
              {paneCount > 1 && allRooms && allRooms.length > 0 && onSelectPaneRoom ? (
                <select
                  value={room.id}
                  onChange={(e) => onSelectPaneRoom(e.target.value)}
                  title={t.selectPaneRoom}
                  className="block max-w-[180px] bg-slate-950 border border-slate-700/80 hover:border-blue-500/60 rounded-lg px-2 py-0.5 text-sm font-semibold text-white outline-none cursor-pointer truncate"
                >
                  {allRooms.map((rm) => (
                    <option key={rm.id} value={rm.id}>
                      {rm.kind === 'group' ? `# ${rm.name}` : roomDisplayName(rm)}
                    </option>
                  ))}
                </select>
              ) : (
                <h1 className="text-sm font-semibold text-white truncate">{roomDisplayName(room)}</h1>
              )}
              {dmRole && (
                <p className="max-w-[180px] text-xs text-slate-300 truncate" title={dmRole}>
                  {dmRole}
                </p>
              )}
            </div>
            <span className="text-[11px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-300 shrink-0">
              {room.kind === 'group' ? t.aiCount(roomMembers.length) : t.dmTag}
            </span>
            {room.kind === 'dm' && dmAgent && (
              <>
                <button
                  type="button"
                  onClick={() => onInspectAgent(dmAgent)}
                  title={t.clickToInspectDm(dmAgent.name)}
                  className="text-[11px] px-2 py-0.5 rounded bg-slate-950 border border-slate-700/80 hover:border-blue-500/60 text-slate-300 hover:text-blue-200 font-mono shrink-0 cursor-pointer transition-colors"
                >
                  {dmStats
                    ? `${dmStats.is_estimated ? '~' : ''}ctx ${formatTokenCount(dmStats.last_context_tokens)}/${formatTokenCount(dmStats.context_window)} (${
                        dmStats.context_window > 0
                          ? ((dmStats.last_context_tokens / dmStats.context_window) * 100).toFixed(1)
                          : '0.0'
                      }%) · ${formatTokenCount(dmStats.total_tokens_consumed)} tok`
                    : t.inspectorTabTrace}
                </button>
                {onOpenMemory && (
                  <button
                    type="button"
                    onClick={() => onOpenMemory(dmAgent)}
                    title={t.memoryTitle(dmAgent.name)}
                    className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded bg-slate-950 border border-slate-700/80 hover:border-violet-500/60 text-slate-300 hover:text-violet-200 shrink-0 cursor-pointer transition-colors"
                  >
                    <Brain className="w-3 h-3 text-violet-400" />
                    <span>{t.memoryOpenBtn}</span>
                  </button>
                )}
              </>
            )}
            {room.worktree_branch && (
              <button
                type="button"
                onClick={onOpenGitChanges}
                title={room.worktree_path ?? room.worktree_branch}
                className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full bg-violet-500/20 text-violet-200 border border-violet-500/35 hover:bg-violet-500/30 cursor-pointer shrink-0 font-mono"
              >
                <GitBranch className="w-3 h-3 text-violet-300" />
                <span className="max-w-[140px] truncate">{room.worktree_branch}</span>
              </button>
            )}
            {room.is_paused && (
              <span className="text-[11px] px-2 py-0.5 rounded-full bg-amber-500/20 text-amber-300 border border-amber-500/30">
                {t.pausedBadge}
              </span>
            )}
          </div>
          {room.kind === 'group' && (
            <p className="text-xs text-slate-300 truncate mt-0.5">{room.topic}</p>
          )}
        </div>

        <div className="flex items-center flex-wrap gap-1.5 @max-2xl:[&>button>span]:sr-only">
          <button
            type="button"
            title={`${t.searchRoom} (Ctrl+F / ⌘F)`}
            aria-label={t.searchRoom}
            aria-expanded={searchOpen}
            onClick={searchOpen ? closeSearch : openSearch}
            className={`p-1.5 rounded-lg transition-colors cursor-pointer ${searchOpen
              ? 'text-blue-300 bg-blue-500/20'
              : 'text-slate-400 hover:text-blue-300 hover:bg-slate-800'}`}
          >
            <Search className="w-4 h-4" />
          </button>
          <div ref={setTaskToolbar} className="empty:hidden" />
          {onOpenGitChanges && (
            <button
              type="button"
              onClick={onOpenGitChanges}
              title={t.worktreeSectionTitle}
              className="inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-slate-950 border border-slate-700/80 text-xs text-violet-300 hover:text-white hover:border-violet-500/50 transition-colors cursor-pointer"
            >
              <GitBranch className="w-3.5 h-3.5" />
              <span>{t.worktreeHeaderBtn}</span>
            </button>
          )}
          {room.kind === 'group' && (
            <select
              value={
                room.routing_mode === 'auto_respond'
                  ? `auto_respond:${room.max_auto_turns}`
                  : room.routing_mode
              }
              onChange={(e) => {
                const val = e.target.value;
                if (val.startsWith('auto_respond:')) {
                  const turns = Number(val.split(':')[1]) || 4;
                  onChangeRoutingMode('auto_respond', turns);
                } else {
                  onChangeRoutingMode(val as RoutingMode);
                }
              }}
              title={t.routingPolicyTitle}
              className="@max-lg:max-w-32 bg-slate-950 border border-slate-700/80 rounded-lg px-2 py-1 text-xs text-slate-200 outline-none"
            >
              {[4, 8, 16].map((turns) => (
                <option key={turns} value={`auto_respond:${turns}`}>
                  {t.routingAuto(turns)}
                </option>
              ))}
              {room.routing_mode === 'auto_respond' && ![4, 8, 16].includes(room.max_auto_turns) && (
                <option value={`auto_respond:${room.max_auto_turns}`}>
                  {t.routingAuto(room.max_auto_turns)}
                </option>
              )}
              <option value="mentions_only">{t.routingMentions}</option>
              <option value="round_robin">{t.routingRoundRobin}</option>
            </select>
          )}

          <button
            type="button"
            title={room.is_paused ? t.resumeAi : t.pauseSupervision}
            onClick={() => onTogglePause(!room.is_paused)}
            className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs font-medium border transition-colors cursor-pointer ${
              room.is_paused
                ? 'bg-emerald-600/20 border-emerald-500/40 text-emerald-300 hover:bg-emerald-600/30'
                : 'bg-amber-500/15 border-amber-500/30 text-amber-300 hover:bg-amber-500/25'
            }`}
          >
            {room.is_paused ? (
              <>
                <Play className="w-3.5 h-3.5" />
                <span>{t.resumeAi}</span>
              </>
            ) : (
              <>
                <Pause className="w-3.5 h-3.5" />
                <span>{t.pauseSupervision}</span>
              </>
            )}
          </button>

          {room.kind === 'group' && (
            <button
              type="button"
              onClick={() => onEditRoom(room)}
              title={t.manageMembersTitle}
              className="inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-slate-950 border border-slate-700/80 text-xs text-slate-300 hover:text-white hover:border-slate-500 transition-colors cursor-pointer"
            >
              <Users className="w-3.5 h-3.5" />
              <span>{t.membersBtn}</span>
            </button>
          )}

          {room.kind === 'group' && (
            <button
              type="button"
              onClick={() => onDeleteRoom(room.id)}
              title={t.deleteGroupTitle}
              className="p-1.5 rounded-lg text-slate-400 hover:text-rose-400 hover:bg-slate-800 transition-colors cursor-pointer"
            >
              <Trash2 className="w-4 h-4" />
            </button>
          )}

          {onSplitPane && (
            <div className="flex items-center gap-0.5 pl-1 border-l border-slate-800">
              <button
                type="button"
                onClick={() => onSplitPane('horizontal')}
                title={t.splitHorizontal}
                className="p-1.5 rounded-lg text-slate-400 hover:text-blue-300 hover:bg-slate-800 transition-colors cursor-pointer"
              >
                <Columns2 className="w-4 h-4" />
              </button>
              <button
                type="button"
                onClick={() => onSplitPane('vertical')}
                title={t.splitVertical}
                className="p-1.5 rounded-lg text-slate-400 hover:text-blue-300 hover:bg-slate-800 transition-colors cursor-pointer"
              >
                <Rows2 className="w-4 h-4" />
              </button>
              {paneCount > 1 && onClosePane && (
                <button
                  type="button"
                  onClick={onClosePane}
                  title={t.closePane}
                  className="p-1.5 rounded-lg text-slate-400 hover:text-rose-300 hover:bg-slate-800 transition-colors cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>
              )}
            </div>
          )}
        </div>
      </header>

      {sidebarTarget && (
        <button type="button" onClick={onClearSidebarTarget}
          className="flex items-center justify-center gap-1 py-2 bg-slate-900 text-xs text-blue-300 hover:text-white cursor-pointer">
          <ArrowDown className="w-3.5 h-3.5" />{t.backToLatest}
        </button>
      )}
      {searchOpen && workspaceId && (
        <RoomSearch
          key={room.id}
          lang={lang}
          workspaceId={workspaceId}
          roomId={room.id}
          messages={messages}
          inputRef={searchInputRef}
          target={searchTarget}
          onTarget={setSearchTarget}
          onClose={closeSearch}
        />
      )}

      {/* Pending Approvals Banner */}
      {roomPendingApprovals.length > 0 && (
        <div className="px-4 py-2 bg-rose-950/50 border-b border-rose-500/30 flex items-center justify-between gap-3">
          <div className="flex items-center gap-2 text-xs text-rose-200">
            <ShieldAlert className="w-4 h-4 text-rose-400 shrink-0" />
            <span>{t.pendingBanner(roomPendingApprovals.length)}</span>
          </div>
        </div>
      )}

      {selectedAction && selection && (
        <div className="flex flex-wrap items-center justify-end gap-3 px-4 py-2 bg-slate-900 text-xs">
          <label className="mr-auto flex items-center gap-1.5 text-slate-300 cursor-pointer">
            <input type="checkbox" className="accent-blue-500 cursor-pointer"
              checked={!!selectedMessages.length && selectedMessages.length === selectableMessages.length}
              onChange={e => setSelection({ ...selection, ids: e.target.checked ? selectableMessages.map(m => m.id) : [] })} />
            {t.selectLoadedMessages}
          </label>
          <button onClick={() => setSelection(null)} className="text-slate-300 hover:text-white cursor-pointer">
            {t.cancel}
          </button>
          <button disabled={!selectedMessages.length}
            onClick={() => {
              selectedAction.run(selectedMessages);
              setSelection(null);
            }}
            className="flex items-center gap-1 px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-50 cursor-pointer">
            <selectedAction.Icon size={14} />{selectedAction.action.label} ({selectedMessages.length})
          </button>
        </div>
      )}

      {/* Message List */}
      <div className="flex-1 overflow-y-auto overflow-x-hidden px-4 py-4 space-y-4">
        {visibleMessages.length === 0 ? (
          <div className="text-center py-12 text-slate-500 text-sm">
            {t.emptyMessagesPrefix}
            <code className="text-blue-400">{t.emptyMessagesMention}</code>
            {t.emptyMessagesSuffix}
          </div>
        ) : (
          visibleMessages.map((msg) => {
            const agent = msg.sender_id
              ? agents.find((a) => a.id === msg.sender_id)
              : undefined;
            const isUser = msg.sender_kind === 'user';
            const isSystem = msg.sender_kind === 'system';
            const isHighlighted = msg.id === target?.id;
            const highlight = isHighlighted ? target?.query : undefined;
            const brief = workspaceId && msg.sender_kind === 'agent' ? parseTaskBrief(msg.content) : undefined;
            const msgApprovals = roomPendingApprovals.filter((a) => a.message_id === msg.id);

            const selectionCheckbox = selectedAction && selection && msg.content.trim() && (
              <input type="checkbox" aria-label={selectedAction.action.multiLabel + ' · ' + msg.sender_name}
                className="mr-1 shrink-0 cursor-pointer accent-blue-500" checked={selectedIds.has(msg.id)}
                onChange={e => setSelection({ ...selection, ids: e.target.checked
                  ? [...selection.ids, msg.id] : selection.ids.filter(id => id !== msg.id) })} />
            );

            if (isSystem) {
              return (
                <div
                  key={msg.id}
                  ref={isHighlighted ? highlightedRef : undefined}
                  onContextMenu={actions.length ? e => handleBubbleContextMenu(e, msg) : undefined}
                  className={`mx-auto max-w-2xl px-3.5 py-2 rounded-xl bg-slate-800/50 border border-slate-700/50 text-xs text-slate-300 text-center ${isHighlighted ? 'ring-1 ring-blue-400/50' : ''}`}
                >
                  {selectionCheckbox}
                  {highlightMatches(msg.content, highlight)}
                </div>
              );
            }

            return (
              <div
                key={msg.id}
                ref={isHighlighted ? highlightedRef : undefined}
                className={`flex gap-3 min-w-0 rounded-xl p-2 transition-colors ${
                  isUser ? 'flex-row-reverse' : ''
                } ${isHighlighted ? 'bg-blue-500/15 ring-1 ring-blue-400/50' : ''}`}
              >
                {/* Avatar */}
                {isUser ? (
                  <div className="w-9 h-9 rounded-xl bg-blue-600 text-white flex items-center justify-center text-xs font-bold shrink-0">
                    {t.you}
                  </div>
                ) : (
                  <button
                    type="button"
                    onClick={() => {
                      if (!agent) return;
                      if (room.kind === 'dm') {
                        onInspectAgent(agent, msg.id);
                      } else {
                        onSelectDmAgent(agent);
                      }
                    }}
                    title={
                      agent
                        ? room.kind === 'dm'
                          ? t.clickToInspectDm(agent.name)
                          : t.clickToDm(agent.name)
                        : undefined
                    }
                    className="w-9 h-9 rounded-xl flex items-center justify-center text-base shrink-0 cursor-pointer hover:scale-105 transition-transform"
                    style={{
                      backgroundColor: `${agent?.color ?? '#64748b'}28`,
                      border: `1px solid ${agent?.color ?? '#64748b'}66`,
                    }}
                  >
                    {agent?.avatar ?? '🤖'}
                  </button>
                )}

                {/* Bubble */}
                <div
                  className={`max-w-[78%] min-w-0 flex flex-col ${
                    isUser ? 'items-end' : 'items-start'
                  }`}
                >
                  <div className="flex items-center gap-2 mb-1 px-1">
                    {selectionCheckbox}
                    <span className="text-xs font-semibold text-slate-200">
                      {highlightMatches(msg.sender_name, sidebarTarget && isHighlighted ? highlight : undefined)}
                    </span>
                    {agent && (
                      <span className="text-[10px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-400">
                        {agent.role}
                      </span>
                    )}
                    <span className="text-[10px] text-slate-400">
                      {new Date(msg.created_at).toLocaleTimeString([], {
                        hour: '2-digit',
                        minute: '2-digit',
                        second: '2-digit',
                      })}
                    </span>
                  </div>

                  <div
                    onContextMenu={(e) => handleBubbleContextMenu(e, msg, agent)}
                    className={`max-w-full min-w-0 rounded-2xl px-3.5 py-2.5 shadow-sm ${
                      isUser
                        ? 'bg-blue-600/90 text-white rounded-tr-sm'
                        : 'bg-slate-800/85 border border-slate-700/70 text-slate-100 rounded-tl-sm'
                    }`}
                  >
                    {brief ? <>
                      {brief.introduction && <MarkdownText content={brief.introduction} uiLang={lang} highlight={highlight} />}
                      <BmadTaskCard agents={agents} lang={lang} spec={brief.spec} dm={room.kind === 'dm'}
                        highlight={highlight} onOpen={() => openTaskDraft(msg.content)} />
                    </> : msg.content ? (
                      <MarkdownText
                        content={msg.sender_kind === 'agent' ? formatBmadReport(msg.content, lang) : msg.content}
                        uiLang={lang}
                        highlight={highlight}
                      />
                    ) : (msg.attachments?.length ?? 0) > 0 ? null : (
                      <span className="text-xs text-slate-400 italic">{t.thinkingPlaceholder}</span>
                    )}

                    {workspaceId && onOpenPanel && !brief && Object.entries(panels).map(([id, { info }]) =>
                      info.messageDecorations?.({ id: msg.id, sender_name: msg.sender_name, sender_kind: msg.sender_kind, content: msg.content }).map(({ label, detail, target }, i) =>
                        <button type="button" key={id + ':' + i} onClick={() => onOpenPanel(id, target)}
                          className="flex mt-2 max-w-full gap-1.5 items-center text-xs cursor-pointer text-teal-200 bg-teal-950/60 hover:bg-teal-900 rounded-md px-2 py-1.5">
                          <span className="shrink-0">{label}</span>
                          <span className="truncate text-teal-400" title={detail}>{detail}</span>
                        </button>))}
                    {/* Attachments */}
                    {msg.attachments && msg.attachments.length > 0 && (
                      <div className="mt-2 flex flex-wrap gap-2">
                        {msg.attachments.map((att) =>
                          att.data_url ? (
                            <button
                              key={att.id}
                              type="button"
                              onClick={() =>
                                setLightboxImage({ url: att.data_url!, name: att.name })
                              }
                              title={att.rel_path}
                              className="group relative rounded-lg overflow-hidden border border-slate-700/80 hover:border-blue-400 bg-slate-950 cursor-pointer transition-colors"
                            >
                              <img
                                src={att.data_url}
                                alt={att.name}
                                className="max-h-48 max-w-[260px] object-contain block"
                              />
                            </button>
                          ) : (
                            <span
                              key={att.id}
                              className="inline-flex max-w-full flex-col gap-1 break-all px-2 py-1 rounded bg-slate-900 text-[11px] text-slate-300 border border-slate-700"
                            >
                              {att.name}
                              {att.kind === 'file' && (
                                <code className="select-all text-slate-400">{att.rel_path}</code>
                              )}
                            </span>
                          ),
                        )}
                      </div>
                    )}

                    {/* Tool Calls */}
                    {msg.tool_calls.length > 0 && (
                      <div className="mt-2.5 border-t border-slate-700/60 pt-2">
                        <ToolCallsGroup toolCalls={msg.tool_calls} lang={lang} />
                      </div>
                    )}

                    {/* Inline Approval & Interactive Choice Cards */}
                    {msgApprovals.map((app) => (
                      <InteractionCard
                        key={app.id}
                        lang={lang}
                        approval={app}
                        onResolve={onResolveApproval}
                      />
                    ))}
                  </div>
                </div>
              </div>
            );
          })
        )}
        <div ref={endRef} />
      </div>

      {/* Composer */}
      <div className="p-3 pt-1.5 border-t border-slate-800/80 bg-slate-900/70 relative">
        <div
          role="separator"
          aria-orientation="horizontal"
          title={t.resizeComposer}
          onPointerDown={(e) => {
            const startH = composerHeight;
            const maxH = Math.min(440, Math.max(220, Math.floor(window.innerHeight * 0.55)));
            startPointerResize(
              e,
              'y',
              (deltaY) => {
                const next = clampNumber(startH - deltaY, 84, maxH);
                setComposerHeight(next);
                return next;
              },
              (finalH) => saveStoredValue('airoom_composer_height', String(finalH)),
            );
          }}
          className="group h-2.5 -mt-1.5 mb-1 flex items-center justify-center cursor-row-resize select-none"
        >
          <span className="w-12 h-1 rounded-full bg-slate-700/80 group-hover:bg-blue-400 transition-colors" />
        </div>
        {workspaceId && (
          <BmadPanel
            providerKinds={providerKinds}
            key={workspaceId + ':' + room.id}
            lang={lang}
            workspaceId={workspaceId}
            room={room}
            members={roomMembers}
            agents={agents}
            serialProviders={serialProviders}
            toolbar={taskToolbar}
            update={bmadUpdate}
            draft={draft}
            seed={onOpenBmadHandled ? {} : taskSeed?.room === room.id ? taskSeed : null}
            clearSeed={onOpenBmadHandled ?? (() => setTaskSeed(null))}
            waiting={roomPendingApprovals.length > 0}
          />
        )}
        {mentionFilter !== null && filteredMentions.length > 0 && (
          <div
            role="listbox"
            className="absolute bottom-full left-4 mb-2 w-60 max-h-56 overflow-y-auto rounded-xl bg-slate-950 border border-slate-700 shadow-2xl z-20"
          >
            <div className="px-2.5 py-1 text-[10px] text-slate-400 border-b border-slate-800 sticky top-0 bg-slate-950">
              {t.mentionPickerTitle}
            </div>
            {filteredMentions.map((a, idx) => {
              const isActive = idx === activeMentionIndex;
              return (
                <button
                  key={a.id}
                  ref={(el) => {
                    mentionButtonRefs.current[idx] = el;
                  }}
                  type="button"
                  role="option"
                  aria-selected={isActive}
                  onMouseEnter={() => setMentionIndex(idx)}
                  onMouseDown={(e) => {
                    // Prevent textarea blur before selection completes
                    e.preventDefault();
                  }}
                  onClick={() => insertMention(a.name)}
                  className={`w-full flex items-center gap-2 px-3 py-1.5 text-xs text-left cursor-pointer transition-colors ${
                    isActive
                      ? 'bg-blue-600/35 text-white'
                      : 'text-slate-200 hover:bg-blue-600/20'
                  }`}
                >
                  <span>{a.avatar}</span>
                  <span className="font-medium">{a.name}</span>
                  <span className="text-[10px] text-slate-400 truncate">{a.role}</span>
                </button>
              );
            })}
          </div>
        )}

        {imageError && (
          <div className="mb-2 text-xs text-rose-300 bg-rose-950/60 border border-rose-500/40 rounded-lg px-2.5 py-1.5 flex items-center justify-between">
            <span>{imageError}</span>
            <button
              type="button"
              onClick={() => setImageError(null)}
              className="text-rose-300 hover:text-white cursor-pointer"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        {pendingImages.length > 0 && (
          <div className="mb-2 flex flex-wrap gap-2">
            {pendingImages.map((img) => (
              <div
                key={img.id}
                className="relative group rounded-lg border border-slate-700 bg-slate-950 p-1 flex items-center gap-1.5"
              >
                <img
                  src={img.dataUrl}
                  alt={img.name}
                  className="w-12 h-12 rounded object-cover"
                />
                <span className="text-[11px] text-slate-300 max-w-[110px] truncate pr-4">
                  {img.name}
                </span>
                <button
                  type="button"
                  title={t.removeImage}
                  onClick={() =>
                    updateRoomImages(currentRoomId, (prev) =>
                      prev.filter((item) => item.id !== img.id),
                    )
                  }
                  className="absolute -top-1.5 -right-1.5 w-4 h-4 rounded-full bg-slate-800 border border-slate-600 text-slate-200 hover:bg-rose-600 flex items-center justify-center cursor-pointer"
                >
                  <X className="w-2.5 h-2.5" />
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="flex items-end gap-2 bg-slate-950 border border-slate-800 focus-within:border-blue-500/70 rounded-xl p-2">
          <input
            ref={fileInputRef}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif"
            multiple
            className="hidden"
            onChange={(e) => {
              if (e.target.files && e.target.files.length > 0) {
                appendImageFiles(e.target.files);
              }
              e.target.value = '';
            }}
          />
          <button
            type="button"
            title={t.attachImageTooltip}
            onClick={() => fileInputRef.current?.click()}
            className="p-2 rounded-lg bg-slate-900 hover:bg-slate-800 text-slate-300 hover:text-white border border-slate-700/80 cursor-pointer shrink-0 transition-colors"
          >
            <ImagePlus className="w-4 h-4" />
          </button>
          <textarea
            ref={inputRef}
            value={draft}
            style={{ height: `${composerHeight}px` }}
            onChange={(e) => handleDraftChange(e.target.value)}
            onPointerDown={resetHistory}
            onBlur={resetHistory}
            onCompositionStart={resetHistory}
            onPaste={handlePaste}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
              if (mentionFilter !== null && filteredMentions.length > 0) {
                if (e.key === 'ArrowDown') {
                  e.preventDefault();
                  setMentionIndex((prev) => (prev + 1) % filteredMentions.length);
                  return;
                }
                if (e.key === 'ArrowUp') {
                  e.preventDefault();
                  setMentionIndex(
                    (prev) =>
                      (prev - 1 + filteredMentions.length) %
                      filteredMentions.length,
                  );
                  return;
                }
                if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') {
                  e.preventDefault();
                  const selected = filteredMentions[activeMentionIndex];
                  if (selected) insertMention(selected.name);
                  return;
                }
                if (e.key === 'Escape') {
                  e.preventDefault();
                  setMentionFilter(null);
                  return;
                }
              }
              if (
                (e.key === 'ArrowUp' || e.key === 'ArrowDown') &&
                !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && !sending &&
                e.currentTarget.selectionStart === draft.length &&
                (historyRef.current?.current === draft || (!draft && e.key === 'ArrowUp'))
              ) {
                e.preventDefault();
                void browseHistory(e.key);
                return;
              }
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                void submit();
              }
            }}
            placeholder={
              room.kind === 'group'
                ? t.groupPlaceholder
                : t.dmPlaceholder(roomDisplayName(room))
            }
            className="flex-1 bg-slate-950 text-sm leading-5 text-white placeholder-slate-400 outline-none resize-none px-1.5 py-1 overflow-y-auto"
          />
          {isRunning && onStopExecution && (
            <button
              type="button"
              title={t.stopBtnTitle}
              onClick={onStopExecution}
              className="px-3 py-2 rounded-lg bg-rose-600/90 hover:bg-rose-500 text-white text-xs font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0 transition-colors"
            >
              <Square className="w-3.5 h-3.5 fill-current" />
              <span>{t.stopBtn}</span>
            </button>
          )}
          <button
            type="button"
            disabled={(!draft.trim() && pendingImages.length === 0) || sending}
            onClick={() => void submit()}
            className="px-3.5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white text-xs font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0 transition-colors"
          >
            <Send className="w-3.5 h-3.5" />
            <span>{t.send}</span>
          </button>
        </div>
      </div>

      {workspaceId && room.kind === 'dm' && transferText !== null && (
        <TransferDialog
          key={workspaceId + ':' + room.id}
          lang={lang}
          workspaceId={workspaceId}
          rooms={allRooms ?? []}
          agents={agents}
          serialProviders={serialProviders}
          text={transferText}
          onCancel={() => setTransferText(null)}
          onCreateGroup={() => { setTransferText(null); onCreateGroup(); }}
          onCreated={roomId => {
            setTransferText(null);
            setTaskSeed({ room: roomId });
            onSelectPaneRoom?.(roomId);
          }}
        />
      )}
      {messageContextMenu && (
        <div
          style={{ left: messageContextMenu.x, top: messageContextMenu.y }}
          onClick={(e) => e.stopPropagation()}
          onContextMenu={(e) => e.preventDefault()}
          data-message-menu
          className="fixed z-50 w-52 max-h-[calc(100vh-1rem)] overflow-y-auto rounded-xl bg-slate-900 border border-slate-700 shadow-2xl py-1 text-xs text-slate-200"
        >
          {workspaceId && !selection && (messageContextMenu.selectedText || messageContextMenu.message.content.trim()) &&
            actions.map(({ key, action, Icon, run }) => (
              <React.Fragment key={key}>
                <button type="button" className="w-full flex items-center gap-2 px-3 py-2 text-amber-200 hover:bg-slate-800 cursor-pointer"
                  onClick={() => {
                    const { message, selectedText } = messageContextMenu;
                    setMessageContextMenu(null);
                    run([message], selectedText);
                  }}>
                  <Icon size={14} />{messageContextMenu.selectedText && action.selectionLabel || action.label}
                </button>
                {action.multiLabel && messageContextMenu.message.content.trim() && (
                  <button type="button" className="w-full flex items-center gap-2 px-3 py-2 hover:bg-slate-800 cursor-pointer"
                    onClick={() => {
                      setSelection({ key, ids: [messageContextMenu.message.id] });
                      setMessageContextMenu(null);
                    }}>
                    <ListChecks size={14} />{action.multiLabel}
                  </button>
                )}
              </React.Fragment>
            ))}
          {workspaceId && messageContextMenu.message.sender_kind !== 'system' && (messageContextMenu.selectedText || messageContextMenu.message.content.trim()) && (
            <button
              type="button"
              className="w-full text-left px-3 py-2 text-sky-300 hover:bg-slate-800 cursor-pointer"
              onClick={() => {
                const { message, selectedText } = messageContextMenu;
                const text = message.sender_kind === 'agent'
                  ? message.content.replace(/\n\s*\[BMAD_(OK|FIX|BLOCKED|CONFIRM)\]\s*$/, '')
                  : message.content;
                openTaskDraft(selectedText || text);
              }}
            >
              {room.kind === 'dm'
                ? (lang.startsWith('zh') ? '转交群聊处理' : 'Hand off to group')
                : (lang.startsWith('zh') ? '转为 BMAD 任务' : 'Create BMAD task')}
            </button>
          )}
          {messageContextMenu.selectedText && (
            <>
              <button
                type="button"
                onClick={() => {
                  const selected = messageContextMenu.selectedText;
                  setMessageContextMenu(null);
                  triggerCopyFeedback(selected);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
              >
                <Copy className="w-3.5 h-3.5 text-sky-400 shrink-0" />
                <span className="truncate">{t.copySelection}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  const { message, selectedText, agent } = messageContextMenu;
                  setMessageContextMenu(null);
                  const mentionName =
                    room?.kind === 'group' && message.sender_kind === 'agent'
                      ? (agent?.name ?? message.sender_name)
                      : undefined;
                  insertSnippetIntoComposer(
                    formatQuotedSnippet(message.sender_name, selectedText, mentionName),
                    true,
                  );
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
              >
                <Quote className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                <span className="truncate">{t.quoteSelection}</span>
              </button>
              <div className="my-1 border-t border-slate-800" />
            </>
          )}

          {messageContextMenu.message.content.trim() && (
            <>
              <button
                type="button"
                onClick={() => {
                  const content = messageContextMenu.message.content;
                  setMessageContextMenu(null);
                  triggerCopyFeedback(content);
                }}
                className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-slate-800 text-left cursor-pointer"
              >
                <Copy className="w-3.5 h-3.5 text-slate-300 shrink-0" />
                <span className="truncate">{t.copyFullMessage}</span>
              </button>
              {!messageContextMenu.selectedText && (
                <button
                  type="button"
                  onClick={() => {
                    const { message, agent } = messageContextMenu;
                    setMessageContextMenu(null);
                    const mentionName =
                      room?.kind === 'group' && message.sender_kind === 'agent'
                        ? (agent?.name ?? message.sender_name)
                        : undefined;
                    insertSnippetIntoComposer(
                      formatQuotedSnippet(message.sender_name, message.content, mentionName),
                      true,
                    );
                  }}
                  className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
                >
                  <Quote className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                  <span className="truncate">{t.quoteMessage}</span>
                </button>
              )}
            </>
          )}

          {room?.kind === 'group' &&
            messageContextMenu.message.sender_kind === 'agent' &&
            messageContextMenu.agent && (
              <>
                {messageContextMenu.message.content.trim() && (
                  <div className="my-1 border-t border-slate-800" />
                )}
                <button
                  type="button"
                  onClick={() => {
                    const targetName = messageContextMenu.agent?.name;
                    setMessageContextMenu(null);
                    if (!targetName) return;
                    insertSnippetIntoComposer(`@${targetName} `, false);
                  }}
                  className="w-full flex items-center gap-2 px-3 py-1.5 hover:bg-blue-600/30 text-left cursor-pointer"
                >
                  <AtSign className="w-3.5 h-3.5 text-blue-400 shrink-0" />
                  <span className="truncate">
                    {t.mentionSender(messageContextMenu.agent.name)}
                  </span>
                </button>
              </>
            )}
        </div>
      )}

      {copyToastVisible && (
        <div className="fixed bottom-20 left-1/2 -translate-x-1/2 z-50 px-3 py-1.5 rounded-lg bg-slate-800 border border-emerald-500/50 text-xs text-emerald-300 shadow-xl flex items-center gap-1.5 pointer-events-none">
          <Check className="w-3.5 h-3.5" />
          <span>{t.copiedNotice}</span>
        </div>
      )}

      {lightboxImage && (
        <div
          className="fixed inset-0 z-50 bg-black/85 backdrop-blur-xs flex flex-col items-center justify-center p-6"
          onClick={() => setLightboxImage(null)}
        >
          <div
            className="max-w-5xl max-h-full flex flex-col items-center gap-3"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="w-full flex items-center justify-between text-xs text-slate-200 px-1">
              <span className="truncate font-medium">{lightboxImage.name}</span>
              <button
                type="button"
                title={t.closePreview}
                onClick={() => setLightboxImage(null)}
                className="p-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200 cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <img
              src={lightboxImage.url}
              alt={lightboxImage.name}
              className="max-h-[82vh] max-w-full rounded-xl border border-slate-700 shadow-2xl object-contain bg-slate-950"
            />
          </div>
        </div>
      )}
    </main>
  );
};

const InteractionCard: React.FC<{
  lang: Lang;
  approval: ApprovalRequest;
  onResolve: (
    approvalId: string,
    approved: boolean,
    selectedOption?: string | null,
  ) => void;
}> = ({ lang, approval, onResolve }) => {
  const t = getT(lang);
  const [customText, setCustomText] = useState('');
  const isChoice = approval.kind === 'choice';
  const options = approval.options ?? [];

  if (isChoice) {
    return (
      <div className="mt-3 p-3 rounded-xl bg-indigo-950/60 border border-indigo-500/40 space-y-2.5">
        <div className="flex items-center gap-2 text-xs font-semibold text-indigo-200">
          <AlertTriangle className="w-4 h-4 text-indigo-400 shrink-0" />
          <span>{approval.description}</span>
        </div>

        {options.length > 0 && (
          <div className="space-y-1.5">
            {options.map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() =>
                  onResolve(
                    approval.id,
                    true,
                    approval.tool_name === 'acp_permission' ? opt.id : opt.label,
                  )
                }
                className="w-full text-left px-3 py-2 rounded-lg bg-slate-900/90 hover:bg-indigo-600/40 border border-slate-700 hover:border-indigo-400 transition-colors cursor-pointer"
              >
                <div className="text-xs font-medium text-white">{opt.label}</div>
                {opt.description && (
                  <div className="text-[11px] text-slate-400 mt-0.5">{opt.description}</div>
                )}
              </button>
            ))}
          </div>
        )}

        <div className="flex items-center gap-1.5">
          <input
            type="text"
            value={customText}
            onChange={(e) => setCustomText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && customText.trim()) {
                onResolve(approval.id, true, customText.trim());
              }
            }}
            placeholder={t.customChoicePlaceholder}
            className="flex-1 bg-slate-950 border border-slate-700 rounded-lg px-2.5 py-1.5 text-xs text-slate-100 outline-none"
          />
          <button
            type="button"
            disabled={!customText.trim()}
            onClick={() => onResolve(approval.id, true, customText.trim())}
            className="px-3 py-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 text-white text-xs font-medium cursor-pointer"
          >
            {t.submit}
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="mt-3 p-3 rounded-xl bg-rose-950/60 border border-rose-500/40 space-y-2">
      <div className="flex items-center gap-2 text-xs font-semibold text-rose-200">
        <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0" />
        <span>
          {t.approvalTitle} {approval.description}
        </span>
      </div>
      <pre className="text-[11px] font-mono bg-slate-950/80 p-2 rounded-lg text-slate-300 overflow-x-auto max-h-40">
        {JSON.stringify(approval.arguments, null, 2)}
      </pre>
      <div className="flex flex-wrap items-center gap-2">
        {options.length > 0 ? (
          options.map((opt) => (
            <button
              key={opt.id}
              type="button"
              onClick={() => onResolve(approval.id, !opt.id.includes('reject'), opt.id)}
              className={`inline-flex items-center gap-1 px-3 py-1 rounded-lg text-white text-xs font-medium cursor-pointer ${
                opt.id.includes('reject')
                  ? 'bg-slate-800 hover:bg-rose-600/80'
                  : 'bg-emerald-600 hover:bg-emerald-500'
              }`}
            >
              <span>{opt.label}</span>
            </button>
          ))
        ) : (
          <>
            <button
              type="button"
              onClick={() => onResolve(approval.id, true, null)}
              className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-emerald-600 hover:bg-emerald-500 text-white text-xs font-medium cursor-pointer"
            >
              <Check className="w-3.5 h-3.5" />
              <span>{t.approveBtn}</span>
            </button>
            <button
              type="button"
              onClick={() => onResolve(approval.id, false, null)}
              className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-slate-800 hover:bg-rose-600/80 text-slate-200 text-xs font-medium cursor-pointer"
            >
              <X className="w-3.5 h-3.5" />
              <span>{t.rejectBtn}</span>
            </button>
          </>
        )}
      </div>
    </div>
  );
};

function toolStatusStyle(status: string): string {
  if (status === 'completed') {
    return 'text-emerald-300 border-emerald-500/30 bg-emerald-500/10';
  }
  if (status === 'pending_approval') {
    return 'text-rose-300 border-rose-500/30 bg-rose-500/10';
  }
  if (status === 'rejected' || status === 'error') {
    return 'text-amber-300 border-amber-500/30 bg-amber-500/10';
  }
  return 'text-blue-300 border-blue-500/30 bg-blue-500/10';
}

const TOOL_STATUS_ORDER = ['running', 'pending_approval', 'completed', 'rejected', 'error'];

const ToolCallsGroup: React.FC<{ toolCalls: ToolCallRecord[]; lang: Lang }> = ({
  toolCalls,
  lang,
}) => {
  const t = getT(lang);
  const [expanded, setExpanded] = useState(false);

  if (toolCalls.length === 1) {
    return <ToolCallBadge record={toolCalls[0]} lang={lang} />;
  }

  const counts = new Map<string, number>();
  for (const tc of toolCalls) {
    counts.set(tc.status, (counts.get(tc.status) ?? 0) + 1);
  }
  const orderedStatuses = [
    ...TOOL_STATUS_ORDER.filter((s) => counts.has(s)),
    ...Array.from(counts.keys()).filter((s) => !TOOL_STATUS_ORDER.includes(s)),
  ];

  return (
    <div className="rounded-lg border border-slate-700/70 bg-slate-950/60 overflow-hidden text-xs">
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="w-full flex items-center justify-between gap-2 px-2.5 py-1.5 hover:bg-slate-800/50 cursor-pointer"
      >
        <span className="flex items-center gap-1.5 text-slate-200 shrink-0">
          {expanded ? (
            <ChevronDown className="w-3.5 h-3.5" />
          ) : (
            <ChevronRight className="w-3.5 h-3.5" />
          )}
          <Wrench className="w-3 h-3 text-slate-400" />
          <span className="font-medium">{t.toolCallsSummaryTitle(toolCalls.length)}</span>
        </span>
        <span className="flex items-center gap-1 flex-wrap justify-end">
          {orderedStatuses.map((status) => (
            <span
              key={status}
              className={`text-[10px] px-1.5 py-0.5 rounded border font-mono ${toolStatusStyle(status)}`}
            >
              {counts.get(status)} {status}
            </span>
          ))}
        </span>
      </button>
      {expanded && (
        <div className="p-1.5 space-y-1.5 border-t border-slate-800/80 bg-slate-950/30">
          {toolCalls.map((tc) => (
            <ToolCallBadge key={tc.id} record={tc} lang={lang} />
          ))}
        </div>
      )}
    </div>
  );
};

const ToolCallBadge: React.FC<{ record: ToolCallRecord; lang: Lang }> = ({ record, lang }) => {
  const t = getT(lang);
  const [open, setOpen] = useState(false);

  return (
    <div className="rounded-lg border border-slate-700/70 bg-slate-950/60 overflow-hidden text-xs">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="w-full flex items-center justify-between px-2.5 py-1.5 hover:bg-slate-800/50 cursor-pointer"
      >
        <span className="flex items-center gap-1.5 text-slate-300">
          {open ? <ChevronDown className="w-3.5 h-3.5" /> : <ChevronRight className="w-3.5 h-3.5" />}
          <Wrench className="w-3 h-3 text-slate-400" />
          <span className="font-mono">{record.name}</span>
        </span>
        <span className={`text-[10px] px-1.5 py-0.5 rounded border ${toolStatusStyle(record.status)}`}>
          {record.status}
        </span>
      </button>
      {open && (
        <div className="px-2.5 pb-2 pt-1 border-t border-slate-800 space-y-1 font-mono text-[11px]">
          <div className="text-slate-400">
            {t.toolArgsLabel} {JSON.stringify(record.arguments)}
          </div>
          {record.result && (
            <pre className="p-2 rounded bg-slate-900 text-slate-200 overflow-x-auto max-h-40">
              {record.result}
            </pre>
          )}
        </div>
      )}
    </div>
  );
};
