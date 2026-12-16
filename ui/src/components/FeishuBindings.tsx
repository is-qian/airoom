import { useEffect, useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import { api } from '../api';
import { getDemoScene } from '../demoData';
import type { TranslationMessages } from '../i18n';
import type { FeishuChatBinding, FeishuConfig, Room, WorkspaceInfo } from '../types';

interface Props {
  t: TranslationMessages;
  bot: FeishuConfig;
  readOnly: boolean;
  temporary: FeishuChatBinding[];
  workspaces: WorkspaceInfo[];
  knownRooms: Record<string, Room[]>;
  onChange: (changes: Partial<Pick<FeishuConfig, 'bindings' | 'subscriptions'>>) => void;
}

const selectStyle = 'min-w-0 w-full rounded bg-slate-950 border border-slate-700 px-1.5 py-1 disabled:opacity-50';
const ALL = '*';

export function FeishuBindings({ t, bot, readOnly, temporary, workspaces, knownRooms, onChange }: Props) {
  const [editing, setEditing] = useState<string>();
  const [workspace, setWorkspace] = useState('');
  const [room, setRoom] = useState('');
  const [loaded, setLoaded] = useState<Record<string, Room[]>>({});
  const [failed, setFailed] = useState(false);
  const rooms = knownRooms[workspace] ?? loaded[workspace];
  useEffect(() => {
    setFailed(false);
    if (!editing || !workspace || workspace === ALL || rooms || getDemoScene()) return;
    let active = true;
    void api.listRooms(workspace).then((result) => {
      if (active) setLoaded((prev) => ({ ...prev, [workspace]: result }));
    }).catch(() => {
      if (active) setFailed(true);
    });
    return () => { active = false; };
  }, [editing, workspace, rooms]);

  const subscriptions = bot.subscriptions ?? [];
  const chats = new Set([...bot.bindings, ...temporary, ...subscriptions].map((b) => b.chat_id));
  const label = (b: Pick<FeishuChatBinding, 'workspace_id' | 'room_id'> & { label?: string }) => {
    const ws = workspaces.find((w) => w.id === b.workspace_id);
    if (b.workspace_id === ALL) return `${t.feishuAllWorkspaces} / ${t.feishuAllRooms}`;
    if (b.room_id === ALL) return `${ws?.name ?? b.workspace_id} / ${t.feishuAllRooms}`;
    const rm = (knownRooms[b.workspace_id] ?? loaded[b.workspace_id])?.find((r) => r.id === b.room_id);
    return ws && rm ? `${ws.name} / ${rm.name}` : b.label || `${b.workspace_id} / ${b.room_id}`;
  };
  const add = (chat_id: string) => {
    const item = { chat_id, workspace_id: workspace, room_id: room };
    onChange({ subscriptions: [...subscriptions, { ...item, label: label(item) }] });
    setEditing(undefined);
  };
  const removeButton = (binding: FeishuChatBinding, remove: () => void) => (
    <button type="button" aria-label={`${t.deleteBtn} ${label(binding)}`} onClick={remove}
      className="shrink-0 text-slate-400 hover:text-rose-300 cursor-pointer p-1">
      <Trash2 className="w-3.5 h-3.5" />
    </button>
  );

  return (
    <fieldset disabled={readOnly} className="min-w-0 space-y-1.5 text-slate-300 disabled:opacity-70">
      <h4 className="font-semibold">{t.feishuBindingsTitle(chats.size)}</h4>
      <p className="text-[11px] text-slate-400">{chats.size ? t.feishuBindingHint : t.feishuNoBindings}</p>
      {[...chats].map((chat) => {
        const fixed = bot.bindings.find((b) => b.chat_id === chat);
        const primary = fixed ?? temporary.find((b) => b.chat_id === chat);
        const extra = subscriptions.filter((b) => b.chat_id === chat);
        const covered = (id: string) => extra.some((b) => b.workspace_id === id && b.room_id === ALL);
        const available = rooms?.filter((r) =>
          ![primary, ...extra].some((b) => b?.workspace_id === workspace && b.room_id === r.id));
        const canAdd = workspace === ALL || (workspaces.some((w) => w.id === workspace) &&
          !covered(workspace) && (room === ALL || available?.some((r) => r.id === room)));
        return (
          <div key={chat} className="bg-slate-900 border border-slate-800 rounded-lg p-2 space-y-1.5 text-[11px]">
            <div className="flex items-center justify-between gap-2">
              <code className="truncate text-sky-300 select-all" title={chat}>{chat}</code>
              {!covered(ALL) && (
                <button type="button" className="inline-flex items-center gap-1 shrink-0 text-sky-300 cursor-pointer"
                  onClick={() => {
                    setEditing(editing === chat ? undefined : chat);
                    setWorkspace(primary && !covered(primary.workspace_id) ? primary.workspace_id : '');
                    setRoom('');
                  }}>
                  {editing === chat ? t.cancel : <><Plus className="w-3 h-3" />{t.feishuSubscribe}</>}
                </button>
              )}
            </div>
            {primary && (
              <div className="flex gap-2 items-center">
                <span className="text-emerald-300 shrink-0">{fixed ? t.feishuFixed : t.feishuTemporary}</span>
                <span className="flex-1 break-all">{label(primary)}</span>
                {fixed ? removeButton(fixed, () => onChange({
                  bindings: bot.bindings.filter((b) => b.chat_id !== chat),
                })) : (
                  <button type="button" className="text-sky-300 cursor-pointer shrink-0"
                    onClick={() => onChange({ bindings: [...bot.bindings, primary] })}>
                    {t.feishuPin}
                  </button>
                )}
              </div>
            )}
            {extra.map((b) => (
              <div key={`${b.workspace_id}/${b.room_id}`} className="flex gap-2 items-center">
                <span className="text-slate-400 shrink-0">{t.feishuSubscription}</span>
                <span className="flex-1 break-all">{label(b)}</span>
                {removeButton(b, () => onChange({ subscriptions: subscriptions.filter((x) => x !== b) }))}
              </div>
            ))}
            {editing === chat && (
              <div className="grid gap-1.5 sm:grid-cols-[1fr_1fr_auto]">
                <select aria-label={t.feishuChooseWorkspace} className={selectStyle} value={workspace}
                  onChange={(e) => { setWorkspace(e.target.value); setRoom(e.target.value === ALL ? ALL : ''); }}>
                  <option value="">{t.feishuChooseWorkspace}</option>
                  <option value={ALL}>{t.feishuAllWorkspaces}</option>
                  {workspaces.map((w) => <option key={w.id} value={w.id} disabled={covered(w.id)}>{w.name}</option>)}
                </select>
                <select aria-label={t.feishuChooseRoom} className={selectStyle} value={room}
                  disabled={!workspace || workspace === ALL} onChange={(e) => setRoom(e.target.value)}>
                  <option value="">{t.feishuChooseRoom}</option>
                  <option value={ALL}>{t.feishuAllRooms}</option>
                  {available?.map((r) => <option key={r.id} value={r.id}>{r.name}</option>)}
                </select>
                <button type="button" disabled={!canAdd}
                  onClick={() => add(chat)} className="bg-sky-600 text-white rounded px-2 py-1 disabled:opacity-40 cursor-pointer">
                  {t.feishuSubscribe}
                </button>
                {room === ALL && <span className="col-span-full text-amber-300">{t.feishuAllHint}</span>}
                {failed && room !== ALL && <span role="alert" className="col-span-full text-rose-300">{t.feishuLoadFailed}</span>}
              </div>
            )}
          </div>
        );
      })}
    </fieldset>
  );
}
