import { useEffect, useRef, useState } from 'react';
import { Forward, X } from 'lucide-react';
import { api } from '../api';
import { transferDraft } from '../transferDraft';
import type { Agent, BmadSpec, Room } from '../types';
import { assignment, initialSpec, recommendedSpec, configureTeam, serialSettings, serialOptOuts } from '../bmadAssignment';
import { BmadFields, bmadLabels, button, field } from './BmadFields';

interface Props {
  lang: string;
  workspaceId: string;
  rooms: Room[];
  agents: Agent[];
  serialProviders: string[];
  text: string;
  onCancel: () => void;
  onCreated: (roomId: string) => void;
  onCreateGroup: () => void;
}

export function TransferDialog({ serialProviders, lang, workspaceId, rooms, agents, text, onCancel, onCreated, onCreateGroup }: Props) {
  const { tr } = bmadLabels(lang);
  const dialog = useRef<HTMLDialogElement>(null);
  const groups = rooms.filter(r => r.kind === 'group');
  const [targetId, setTargetId] = useState('');
  const target = groups.find(r => r.id === targetId);
  const members = agents.filter(a => target?.member_ids.includes(a.id));
  const [draft] = useState(() => transferDraft(text, lang, 'feature'));
  const [form, setForm] = useState(() => recommendedSpec({
    ...initialSpec([], draft.flow, draft.goal), criteria: draft.criteria,
  }, 'recommendedRoles' in draft ? draft.recommendedRoles : undefined, [], agents));
  const [edited, setEdited] = useState(false);
  const [available, setAvailable] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const { demo, mixed, criteria, sameReviewer, valid, tooLong } = assignment(form, members, agents);

  function edit(next: BmadSpec) {
    if (next.criteria !== form.criteria || next.goal !== form.goal) setEdited(true);
    if (next.flow !== form.flow && !edited && !draft.explicit) {
      setForm({ ...next, criteria: transferDraft(text, lang, next.flow).criteria });
    } else {
      setForm(next);
    }
  }

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);

  function selectGroup(id: string) {
    const room = groups.find(r => r.id === id);
    const people = agents.filter(a => room?.member_ids.includes(a.id));
    setTargetId(id);
    setAvailable(false);
    setError('');
    const base = initialSpec(people, form.flow, form.goal);
    setForm(configureTeam({ ...base, criteria: form.criteria, auto_fix_limit: form.auto_fix_limit, ...serialOptOuts(form) }, form.extras ?? [], people, agents));
  }

  useEffect(() => {
    if (!targetId) return;
    let current = true;
    api.bmadTasks(workspaceId, targetId).then(tasks => {
      if (!current) return;
      const occupied = tasks.some(t => t.status !== 'done' && t.status !== 'dropped');
      setAvailable(!occupied);
      if (occupied) {
        setError(tr('该群已有未结束的任务，请选择其他群聊。', 'This group already has an active task. Choose another group.'));
      }
    }).catch(e => { if (current) setError(String(e)); });
    return () => { current = false; };
  }, [targetId, workspaceId]);

  async function create() {
    if (!target || !available || !valid || tooLong || busy) return;
    setBusy(true);
    setError('');
    try {
      await api.bmadCommand(workspaceId, target.id, { action: 'create', spec: { ...form, criteria, ...serialSettings(form, members, serialProviders) } });
      if (dialog.current?.open) onCreated(target.id);
    } catch (e) {
      setBusy(false);
      setError(String(e));
    }
  }

  return <dialog ref={dialog} aria-labelledby="transfer-title"
    onCancel={e => { e.preventDefault(); if (!busy) onCancel(); }}
    className="m-auto w-[min(500px,95vw)] rounded-2xl bg-slate-900 border border-slate-700 shadow-2xl text-xs text-slate-200 backdrop:bg-black/60">
    <div className="flex flex-col max-h-[90vh]">
      <header className="flex items-center gap-2 p-4 border-b border-slate-800">
        <Forward size={18} className="text-sky-300" />
        <h2 id="transfer-title" className="text-base font-semibold">{tr('转交群聊处理', 'Hand off to group')}</h2>
        <button className="ml-auto cursor-pointer p-1" aria-label={tr('关闭', 'Close')} disabled={busy} onClick={onCancel}><X size={18} /></button>
      </header>
      <div className="overflow-y-auto p-5">
        {!groups.length ? <p>{tr('当前工作区没有群聊，请先新建群聊，再从私聊转交。', 'Create a group in this workspace first, then return to the message.')}</p>
        : <fieldset disabled={busy} className="space-y-4 min-w-0">
          <label className="block">{tr('目标群聊', 'Target group')}
            <select className={field} value={target?.id ?? ''} onChange={e => selectGroup(e.target.value)}>
              <option value="">{tr('选择当前工作区的群聊', 'Select a group in this workspace')}</option>
              {groups.map(g => <option key={g.id} value={g.id}>{g.name} · {g.member_ids.length} {tr('名成员', 'members')}</option>)}
            </select>
          </label>
          {target?.worktree_branch && <p className="text-violet-300 break-all">{tr('目标工作树', 'Target worktree')} · {target.worktree_branch}</p>}
          <div className="rounded-lg bg-sky-400/10 p-3 text-sky-200 leading-5">
            <p>{draft.source === 'brief'
              ? tr('已按 BMAD 任务卡填入工作流、任务要求和验收标准，请核对。', 'Check the workflow, goal and criteria from the BMAD task card.')
              : draft.source === 'invalid'
              ? tr('任务卡格式或长度不符合要求，请查看原文手动填写或让架构师重新生成。', 'Invalid or oversized task card. Fill in the form manually or request a new card.')
              : draft.explicit
              ? tr('已从原文提取任务要求和验收标准，请核对。', 'Check the requirements and acceptance criteria extracted from the text.')
              : tr('已在本地生成任务草稿，请核对建议的验收标准。', 'Drafted locally. Please check the suggested acceptance criteria.')}</p>
            <p>{tr('仅转交表单内容，不附带其他私聊记录或附件。创建后由你手动启动。',
              'Only the form is shared, without other DM history or attachments. Start the task manually.')}</p>
            <details className="mt-1">
              <summary className="cursor-pointer">{tr('查看原文', 'View original text')}</summary>
              <p className="mt-1 whitespace-pre-wrap break-words max-h-40 overflow-auto">{text}</p>
            </details>
          </div>
          <BmadFields serialProviders={serialProviders} agents={agents} lang={lang} members={members} form={form} setEditing={edit} />
          {target && !members.length && <p className="text-amber-300">{tr('该群暂无可用成员。', 'No members available.')}</p>}
          {sameReviewer && <p className="text-amber-300">{tr('开发与审查由同一成员负责。', 'The developer also reviews this task.')}</p>}
          {mixed ? <p className="text-amber-300">{tr('演示与真实模型不能混用。', 'Mock and real models cannot be mixed.')}</p>
            : demo && <p className="text-amber-300">{tr('Mock 仅演示流程，不会实际开发或测试。', 'Mock demo only. No build or tests will run.')}</p>}
        </fieldset>}
      </div>
      <footer className="border-t border-slate-800 p-4 space-y-2">
        {tooLong && <p role="alert" className="text-amber-300">{tr(
          '请将任务目标缩短至 12000 字以内，验收标准最多 24 条，每条最多 500 字。',
          'Limit the goal to 12,000 characters and use up to 24 criteria of 500 characters each.')}</p>}
        {error && <p role="alert" className="text-rose-300 break-words">{error}</p>}
        <div className="flex gap-2 justify-end">
          <button className={button + ' bg-slate-800 hover:bg-slate-700'} disabled={busy} onClick={onCancel}>{tr('取消', 'Cancel')}</button>
          {groups.length ? <button className={button + ' bg-blue-600 hover:bg-blue-500 text-white'} disabled={!target || !valid || tooLong || busy || !available} onClick={create}>
            {tr('在群聊创建 BMAD 任务', 'Create BMAD task in group')}
          </button> : <button className={button + ' bg-blue-600 text-white'} onClick={onCreateGroup}>{tr('新建群聊', 'New group')}</button>}
        </div>
      </footer>
    </div>
  </dialog>;
}
