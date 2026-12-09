import React, { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Hash,
  Pause,
  Play,
  Send,
  ShieldAlert,
  Trash2,
  User,
  Users,
  Wrench,
  X,
} from 'lucide-react';
import { getT, type Lang } from '../i18n';
import type { Agent, ApprovalRequest, Message, Room, RoutingMode, ToolCallRecord } from '../types';
import { MarkdownText } from './MarkdownText';

interface ChatAreaProps {
  lang: Lang;
  room: Room | null;
  agents: Agent[];
  messages: Message[];
  pendingApprovals: ApprovalRequest[];
  highlightedMessageId: string | null;
  onSendMessage: (content: string) => Promise<void>;
  onTogglePause: (paused: boolean) => void;
  onChangeRoutingMode: (mode: RoutingMode) => void;
  onEditRoom: (room: Room) => void;
  onDeleteRoom: (roomId: string) => void;
  onResolveApproval: (
    approvalId: string,
    approved: boolean,
    selectedOption?: string | null,
  ) => void;
  onSelectDmAgent: (agent: Agent) => void;
}

export const ChatArea: React.FC<ChatAreaProps> = ({
  lang,
  room,
  agents,
  messages,
  pendingApprovals,
  highlightedMessageId,
  onSendMessage,
  onTogglePause,
  onChangeRoutingMode,
  onEditRoom,
  onDeleteRoom,
  onResolveApproval,
  onSelectDmAgent,
}) => {
  const t = getT(lang);
  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);
  const [mentionFilter, setMentionFilter] = useState<string | null>(null);
  const endRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  const roomMembers = room
    ? agents.filter((a) => room.member_ids.includes(a.id))
    : [];

  const roomPendingApprovals = room
    ? pendingApprovals.filter((a) => a.room_id === room.id && a.status === 'pending')
    : [];

  useEffect(() => {
    if (!highlightedMessageId) {
      endRef.current?.scrollIntoView({ behavior: 'smooth' });
    } else {
      const el = document.getElementById(`msg-${highlightedMessageId}`);
      el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
  }, [messages.length, room?.id, highlightedMessageId]);

  const handleDraftChange = (value: string) => {
    setDraft(value);
    const cursor = inputRef.current?.selectionStart ?? value.length;
    const before = value.slice(0, cursor);
    const match = before.match(/@([A-Za-z0-9_\u4e00-\u9fa5-]*)$/);
    setMentionFilter(match ? match[1] : null);
  };

  const insertMention = (agentName: string) => {
    const cursor = inputRef.current?.selectionStart ?? draft.length;
    const before = draft.slice(0, cursor);
    const after = draft.slice(cursor);
    const replaced = before.replace(/@([A-Za-z0-9_\u4e00-\u9fa5-]*)$/, `@${agentName} `);
    setDraft(replaced + after);
    setMentionFilter(null);
    inputRef.current?.focus();
  };

  const submit = async () => {
    const trimmed = draft.trim();
    if (!trimmed || !room || sending) return;
    setSending(true);
    setDraft('');
    setMentionFilter(null);
    try {
      await onSendMessage(trimmed);
    } finally {
      setSending(false);
      inputRef.current?.focus();
    }
  };

  if (!room) {
    return (
      <main className="flex-1 flex items-center justify-center bg-slate-900/50 text-slate-400 text-sm">
        {t.selectOrCreateRoom}
      </main>
    );
  }

  const filteredMentions =
    mentionFilter !== null
      ? roomMembers.filter((a) =>
          a.name.toLowerCase().includes(mentionFilter.toLowerCase()),
        )
      : [];

  return (
    <main className="flex-1 flex flex-col min-w-0 bg-slate-900/40">
      {/* Room Header */}
      <header className="px-4 py-2.5 border-b border-slate-800/80 bg-slate-900/70 flex items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            {room.kind === 'group' ? (
              <Hash className="w-4 h-4 text-blue-400 shrink-0" />
            ) : (
              <User className="w-4 h-4 text-emerald-400 shrink-0" />
            )}
            <h1 className="text-sm font-semibold text-white truncate">{room.name}</h1>
            <span className="text-[11px] px-1.5 py-0.5 rounded bg-slate-800 text-slate-300 shrink-0">
              {room.kind === 'group' ? t.aiCount(roomMembers.length) : t.dmTag}
            </span>
            {room.is_paused && (
              <span className="text-[11px] px-2 py-0.5 rounded-full bg-amber-500/20 text-amber-300 border border-amber-500/30">
                {t.pausedBadge}
              </span>
            )}
          </div>
          <p className="text-xs text-slate-300 truncate mt-0.5">{room.topic}</p>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {room.kind === 'group' && (
            <select
              value={room.routing_mode}
              onChange={(e) => onChangeRoutingMode(e.target.value as RoutingMode)}
              title={t.routingPolicyTitle}
              className="bg-slate-950 border border-slate-700/80 rounded-lg px-2 py-1 text-xs text-slate-200 outline-none"
            >
              <option value="auto_respond">{t.routingAuto(room.max_auto_turns)}</option>
              <option value="mentions_only">{t.routingMentions}</option>
              <option value="round_robin">{t.routingRoundRobin}</option>
            </select>
          )}

          <button
            type="button"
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
        </div>
      </header>

      {/* Pending Approvals Banner */}
      {roomPendingApprovals.length > 0 && (
        <div className="px-4 py-2 bg-rose-950/50 border-b border-rose-500/30 flex items-center justify-between gap-3">
          <div className="flex items-center gap-2 text-xs text-rose-200">
            <ShieldAlert className="w-4 h-4 text-rose-400 shrink-0" />
            <span>{t.pendingBanner(roomPendingApprovals.length)}</span>
          </div>
        </div>
      )}

      {/* Message List */}
      <div className="flex-1 overflow-y-auto px-4 py-4 space-y-4">
        {messages.length === 0 ? (
          <div className="text-center py-12 text-slate-500 text-sm">
            {t.emptyMessagesPrefix}
            <code className="text-blue-400">{t.emptyMessagesMention}</code>
            {t.emptyMessagesSuffix}
          </div>
        ) : (
          messages.map((msg) => {
            const agent = msg.sender_id
              ? agents.find((a) => a.id === msg.sender_id)
              : undefined;
            const isUser = msg.sender_kind === 'user';
            const isSystem = msg.sender_kind === 'system';
            const isHighlighted = msg.id === highlightedMessageId;
            const msgApprovals = roomPendingApprovals.filter((a) => a.message_id === msg.id);

            if (isSystem) {
              return (
                <div
                  key={msg.id}
                  id={`msg-${msg.id}`}
                  className="mx-auto max-w-2xl px-3.5 py-2 rounded-xl bg-slate-800/50 border border-slate-700/50 text-xs text-slate-300 text-center"
                >
                  {msg.content}
                </div>
              );
            }

            return (
              <div
                key={msg.id}
                id={`msg-${msg.id}`}
                className={`flex gap-3 rounded-xl p-2 transition-colors ${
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
                    onClick={() => agent && onSelectDmAgent(agent)}
                    title={agent ? t.clickToDm(agent.name) : undefined}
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
                  className={`max-w-[78%] min-w-[140px] flex flex-col ${
                    isUser ? 'items-end' : 'items-start'
                  }`}
                >
                  <div className="flex items-center gap-2 mb-1 px-1">
                    <span className="text-xs font-semibold text-slate-200">
                      {msg.sender_name}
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
                    className={`rounded-2xl px-3.5 py-2.5 shadow-sm ${
                      isUser
                        ? 'bg-blue-600/90 text-white rounded-tr-sm'
                        : 'bg-slate-800/85 border border-slate-700/70 text-slate-100 rounded-tl-sm'
                    }`}
                  >
                    {msg.content ? (
                      <MarkdownText content={msg.content} uiLang={lang} />
                    ) : (
                      <span className="text-xs text-slate-400 italic">{t.thinkingPlaceholder}</span>
                    )}

                    {/* Tool Calls */}
                    {msg.tool_calls.length > 0 && (
                      <div className="mt-2.5 space-y-1.5 border-t border-slate-700/60 pt-2">
                        {msg.tool_calls.map((tc) => (
                          <ToolCallBadge key={tc.id} record={tc} lang={lang} />
                        ))}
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
      <div className="p-3 border-t border-slate-800/80 bg-slate-900/70 relative">
        {mentionFilter !== null && filteredMentions.length > 0 && (
          <div className="absolute bottom-full left-4 mb-2 w-60 rounded-xl bg-slate-950 border border-slate-700 shadow-2xl overflow-hidden z-20">
            <div className="px-2.5 py-1 text-[10px] text-slate-400 border-b border-slate-800">
              {t.mentionPickerTitle}
            </div>
            {filteredMentions.map((a) => (
              <button
                key={a.id}
                type="button"
                onClick={() => insertMention(a.name)}
                className="w-full flex items-center gap-2 px-3 py-1.5 text-xs text-slate-200 hover:bg-blue-600/30 text-left cursor-pointer"
              >
                <span>{a.avatar}</span>
                <span className="font-medium">{a.name}</span>
                <span className="text-[10px] text-slate-400 truncate">{a.role}</span>
              </button>
            ))}
          </div>
        )}

        <div className="flex items-end gap-2 bg-slate-950 border border-slate-800 focus-within:border-blue-500/70 rounded-xl p-2">
          <textarea
            ref={inputRef}
            rows={2}
            value={draft}
            onChange={(e) => handleDraftChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                void submit();
              }
            }}
            placeholder={
              room.kind === 'group'
                ? t.groupPlaceholder
                : t.dmPlaceholder(room.name.replace(' (私聊)', '').replace(' (DM)', ''))
            }
            className="flex-1 bg-slate-950 text-sm text-white placeholder-slate-400 outline-none resize-none px-1.5 py-1"
          />
          <button
            type="button"
            disabled={!draft.trim() || sending}
            onClick={() => void submit()}
            className="px-3.5 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white text-xs font-medium inline-flex items-center gap-1.5 cursor-pointer shrink-0 transition-colors"
          >
            <Send className="w-3.5 h-3.5" />
            <span>{t.send}</span>
          </button>
        </div>
      </div>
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

const ToolCallBadge: React.FC<{ record: ToolCallRecord; lang: Lang }> = ({ record, lang }) => {
  const t = getT(lang);
  const [open, setOpen] = useState(false);

  const statusColor =
    record.status === 'completed'
      ? 'text-emerald-300 border-emerald-500/30 bg-emerald-500/10'
      : record.status === 'pending_approval'
        ? 'text-rose-300 border-rose-500/30 bg-rose-500/10'
        : record.status === 'rejected' || record.status === 'error'
          ? 'text-amber-300 border-amber-500/30 bg-amber-500/10'
          : 'text-blue-300 border-blue-500/30 bg-blue-500/10';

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
        <span className={`text-[10px] px-1.5 py-0.5 rounded border ${statusColor}`}>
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
