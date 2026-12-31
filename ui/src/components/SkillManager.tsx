import { useEffect, useRef, useState, type ComponentType } from 'react';
import { ArrowLeft, BookOpen, ChevronRight, Download, FolderPlus, Plus, RefreshCw, Search, Trash2, Upload, Users, X } from 'lucide-react';
import { api } from '../api';
import { client } from '../capabilities';
import { useContributions } from '../extensions';
import { getT, type Lang } from '../i18n';
import { libraryItems, newDocument, roleChanges, skillBindings, type LibraryItem } from '../skillLibrary';
import { RoleSkillEditor } from './RoleSkillEditor';
import type { RoleSkills, SkillBinding, SkillDefinition, SkillFile, SkillLibrary, SkillRequest } from '../types';

interface Props {
  lang: Lang;
  onClose: () => void;
  onChange: (skills: SkillDefinition[], deletedId?: string) => void;
  DirectoryPicker: ComponentType<{
    lang: Lang; title: string; selectLabel: string; includeHidden: boolean; onClose: () => void; onSelectPath: (path: string) => Promise<void>;
  }>;
}

type FolderAction = 'import' | 'export' | 'add_root';
type Confirmation = {
  text: string;
  detail?: string;
  action?: string;
  unbind?: SkillBinding[];
  run: () => void;
};
type Editor = { item: LibraryItem; file?: SkillFile } | 'new';
const button = 'inline-flex items-center justify-center gap-1.5 rounded-lg px-3 py-2 bg-slate-800 hover:bg-slate-700 disabled:opacity-45 cursor-pointer';
const primary = button + ' bg-blue-600! hover:bg-blue-500! text-white';
const field = 'w-full rounded-lg bg-slate-950 border border-slate-700 px-3 py-2 focus:border-blue-400 outline-none';

export function SkillManager({ lang, onClose, onChange, DirectoryPicker }: Props) {
  const t = getT(lang);
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const dialog = useRef<HTMLDialogElement>(null);
  const [library, setLibrary] = useState<SkillLibrary>();
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [query, setQuery] = useState('');
  const [category, setCategory] = useState<LibraryItem['source'] | 'all'>('all');
  const [picker, setPicker] = useState<FolderAction>();
  const [editor, setEditor] = useState<Editor>();
  const [roles, setRoles] = useState<RoleSkills[]>();
  const [drafts, setDrafts] = useState<Record<string, string[]>>({});
  const changes = roleChanges(roles ?? [], drafts);
  const roleTitle = tr('默认角色技能', 'Default role skills');
  const inList = !editor && !roles;
  const [raw, setRaw] = useState('');
  const [name, setName] = useState('');
  const [description, setDescription] = useState('');
  const [confirm, setConfirm] = useState<Confirmation>();
  const plugins = useContributions().flatMap(plugin => plugin.bmad!.skills);
  const items = library ? libraryItems(library, plugins) : [];
  const filtered = items.filter(skill => (category === 'all' || category === skill.source)
    && [skill.id, skill.description, ...skill.members].join(' ').toLowerCase().includes(query.trim().toLowerCase()));
  const item = editor && editor !== 'new' ? editor.item : undefined;
  const file = editor && editor !== 'new' ? editor.file : undefined;
  const editable = editor === 'new' || item?.source === 'global';
  const dirty = editor === 'new' ? !!(name || description || raw) : editable && raw !== file?.raw;
  const categories = {
    all: tr('全部', 'All'), global: t.skillSourceGlobal, built_in: t.skillSourceBuiltIn,
    external: t.skillSourceExternal, plugin: tr('插件', 'Extensions'),
  };
  const titles = {
    import: tr('导入含 SKILL.md 的技能文件夹', 'Import a folder containing SKILL.md'),
    export: tr('选择导出目标目录', 'Choose a destination folder'),
    add_root: tr('选择包含多个技能的目录', 'Choose a directory of skills'),
  };
  const add = tr('新建技能', 'New skill');
  const back = tr('返回列表', 'Back to skills');

  function reset() {
    setRoles(undefined);
    setDrafts({});
    setEditor(undefined);
    setName('');
    setDescription('');
    setRaw('');
    setError('');
    setNotice('');
  }

  function leave() {
    if (busy) return;
    if (confirm) setConfirm(undefined);
    else if (picker) setPicker(undefined);
    else if (dirty || changes.length) setConfirm({ text: tr('放弃未保存的更改？', 'Discard unsaved changes?'), run: reset });
    else if (!inList) reset();
    else onClose();
  }

  function apply(next: SkillLibrary, deletedId?: string) {
    setLibrary(next);
    onChange(next.skills, deletedId);
  }

  useEffect(() => {
    dialog.current?.showModal();
    let active = true;
    api.manageSkills({ action: 'list' }).then(data => { if (active) apply(data); })
      .catch(err => { if (active) setError(String(err)); })
      .finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, []);

  async function run(task: () => Promise<void>) {
    setBusy(true);
    setError('');
    setNotice('');
    try { await task(); }
    catch (err) { setError(String(err)); }
    finally { setBusy(false); }
  }

  function editRoles() {
    void run(async () => {
      const data = await api.roleSkills(lang);
      if (!data.length) throw new Error(t.roleTemplateError);
      setRoles(data);
    });
  }

  function saveRoles() {
    void run(async () => {
      setRoles(await api.roleSkills(lang, changes));
      setDrafts({});
      setNotice(tr('已保存默认角色技能', 'Default role skills saved'));
    });
  }

  function requestDelete(previous: SkillFile) {
    void run(async () => {
      const next = await api.manageSkills({ action: 'prepare_delete', previous });
      apply(next);
      const unbind = skillBindings(next, previous.id);
      const current = libraryItems(next, []).find(skill => skill.id === previous.id);
      if (!current || current.source !== 'global') throw new Error(tr('技能已变化，请返回列表刷新。', 'Skill changed. Refresh the list.'));
      setEditor({ item: current, file: previous });
      setConfirm({
        text: tr(`删除技能「${previous.id}」？`, `Delete “${previous.id}”?`),
        detail: unbind.length
          ? tr('请勾选所有绑定的员工。确认后将解除这些绑定，并将技能文件夹移至回收目录。', 'Select all members to unbind them and move the skill folder to trash.')
          : tr('整个技能文件夹将移至回收目录。', 'The entire skill folder will move to trash.'),
        unbind,
        action: unbind.length ? tr('解绑并删除', 'Unbind and delete') : t.delete,
        run: () => void update({ action: 'delete', previous, unbind }),
      });
    });
  }

  function update(request: SkillRequest) {
    return run(async () => {
      const next = await api.manageSkills(request);
      apply(next, request.action === 'delete' ? request.previous.id : undefined);
      const previous = next.conflict;
      if (previous && (request.action === 'save' || request.action === 'import')) {
        const count = skillBindings(next, previous.id).length;
        setConfirm({
          text: tr(`替换同名技能「${previous.id}」？`, `Replace existing skill “${previous.id}”?`),
          detail: (request.action === 'import'
            ? tr('将替换整个文件夹，旧文件夹移至回收目录。', 'The entire folder will be replaced. The old folder will move to trash. ')
            : tr('仅替换 SKILL.md，保留脚本和其他文件。', 'Only SKILL.md will be replaced. Scripts and other files will stay in place. '))
            + tr(`保留现有员工绑定（${count}），新内容从下一轮对话生效。`, `Member bindings (${count}) will stay in place. Changes apply next turn.`),
          action: tr('确认替换', 'Replace'),
          run: () => void update(request.action === 'import' ? { ...request, replace: previous } : { ...request, previous }),
        });
        return;
      }
      if (request.action === 'export') {
        setNotice(tr('已导出', 'Exported') + ' · ' + request.id);
        return;
      }
      reset();
      if (next.selected) {
        setQuery('');
        setCategory('global');
        setNotice(next.selected + ' · ' + (skillBindings(next, next.selected).length
          ? tr('已保存，员工绑定已保留', 'Saved. Member bindings preserved.')
          : tr('已保存，可在员工设置中绑定', 'Saved. Bind it in member settings.')));
      } else if (request.action === 'delete') {
        setQuery('');
        setNotice(tr('已移至回收目录', 'Moved to the trash folder'));
      } else if (request.action === 'add_root') {
        setQuery('');
        setCategory('external');
      }
    });
  }

  function open(skill: LibraryItem) {
    void run(async () => {
      const data = skill.source === 'plugin' ? undefined : await api.readSkill(skill.id);
      setEditor({ item: skill, file: data });
      setRaw(data?.raw ?? '');
    });
  }

  function choose(action: FolderAction) {
    if (!client.nativeDialog) return setPicker(action);
    void run(async () => {
      const path = await api.pickDirectory(titles[action]);
      if (path) await select(action, path);
    });
  }

  function select(action: FolderAction, path: string) {
    return update(action === 'export' ? { action, path, id: item!.id } : { action, path });
  }

  return (
    <dialog ref={dialog} aria-label={t.skillManager} onCancel={event => { event.preventDefault(); leave(); }}
      className="m-auto w-[calc(100%-2rem)] max-w-2xl rounded-2xl border border-slate-700 bg-slate-900 text-xs text-slate-200 shadow-2xl backdrop:bg-black/70">
      <div inert={!!confirm || !!picker} className="flex h-[min(84vh,46rem)] flex-col">
        <header className="flex items-center gap-2 border-b border-slate-800 p-4">
          {!inList ? <button aria-label={back} title={back} onClick={leave} className={button}><ArrowLeft size={15} /></button>
            : <BookOpen size={17} className="text-blue-400" />}
          <h2 className="min-w-0 truncate text-sm font-semibold">{roles ? roleTitle : editor ? item?.id ?? add : t.skillManager}</h2>
          {item && <span className="text-cyan-300">{categories[item.source]}</span>}
          <div className="ml-auto flex gap-2">
            {inList && <button className={button} disabled={busy} title={t.inspectorRefresh} aria-label={t.inspectorRefresh}
              onClick={() => update({ action: 'list' })}><RefreshCw size={14} className={busy ? 'animate-spin' : ''} /></button>}
            <button className={button} disabled={busy} onClick={leave} aria-label={t.close}><X size={15} /></button>
          </div>
        </header>
        {error && <div role="alert" className="break-words bg-rose-950/60 p-3 text-rose-200">{error}</div>}
        {notice && <div role="status" className="break-words bg-teal-950 p-3 text-teal-200">{notice}</div>}
        {roles ? <RoleSkillEditor lang={lang} roles={roles} items={items} drafts={drafts} busy={busy}
          changes={changes} onCancel={leave} onSave={saveRoles} onChange={(id, ids) => {
            setNotice('');
            setDrafts(prev => ({ ...prev, [id]: ids }));
          }} /> : !editor ? <>
          <div className="space-y-3 p-4 pb-2">
            <div className="flex flex-wrap gap-2">
              <button disabled={busy || !library} className={primary} onClick={() => { reset(); setEditor('new'); }}><Plus size={14} />{add}</button>
              <button disabled={busy || !library} className={button} onClick={editRoles}>
                <Users size={14} className="text-blue-300" />{roleTitle}</button>
              <button disabled={busy || !library} className={button} title={titles.import} onClick={() => choose('import')}>
                <Upload size={14} />{tr('导入文件夹', 'Import folder')}</button>
              <button disabled={busy || !library} className={button} title={titles.add_root} onClick={() => choose('add_root')}>
                <FolderPlus size={14} />{tr('添加外部目录', 'Link directory')}</button>
            </div>
            <p className="text-slate-400">{tr('技能在所有项目间共享。导入会复制整个文件夹，外部目录只读。', 'Shared across projects. Import copies the entire folder. Linked directories are read-only.')}</p>
            {!client.nativeDialog && <p className="text-amber-200">{tr('目录操作在运行 airoom 的主机上进行。', 'Folder operations run on the airoom host.')}</p>}
            <div className="relative">
              <Search className="absolute left-3 top-2 text-slate-500" size={15} />
              <input type="search" className={field + ' pl-9!'} placeholder={t.findSkill} aria-label={t.findSkill}
                value={query} onChange={e => setQuery(e.target.value)} />
            </div>
            <div className="flex flex-wrap gap-1">
              {(Object.keys(categories) as (keyof typeof categories)[]).map(key =>
                <button key={key} aria-pressed={key === category} onClick={() => setCategory(key)}
                  className="cursor-pointer rounded-md px-2 py-1.5 text-slate-400 hover:text-white aria-pressed:bg-blue-500/20 aria-pressed:text-blue-200">
                  {categories[key]} · {key === 'all' ? items.length : items.filter(s => s.source === key).length}
                </button>)}
            </div>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto border-t border-slate-800 bg-slate-950 px-4">
            {library?.roots.map(path => <div key={path} className="flex items-center gap-2 border-b border-slate-800 py-2">
              <span className="break-all text-slate-400">{path}</span>
              <button className={button + ' ml-auto shrink-0'} disabled={busy} onClick={() => setConfirm({
                text: tr('移除目录关联？源文件会保留。', 'Unlink this directory? Files will be preserved.') + ' ' + path,
                run: () => void update({ action: 'remove_root', path }),
              })}>{tr('移除关联', 'Unlink')}</button>
            </div>)}
            {!!library?.warnings.length && <details className="break-words py-2 text-amber-300">
              <summary className="cursor-pointer">{tr('加载提醒', 'Warnings')} · {library.warnings.length}</summary>
              {library.warnings.map((w, i) => <p key={i}>{w}</p>)}
            </details>}
            {filtered.map(skill => <button key={skill.id} disabled={busy} onClick={() => open(skill)}
              className="flex w-full cursor-pointer items-center gap-2 border-b border-slate-800 py-3 text-left hover:bg-slate-900">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <code className="truncate font-semibold text-slate-100">{skill.id}</code>
                  <span className="shrink-0 text-cyan-300">{categories[skill.source]}</span>
                </div>
                <p className={'mt-1 line-clamp-2 break-words ' + (skill.error ? 'text-rose-300' : 'text-slate-400')}>{skill.error || skill.description}</p>
                {!!skill.members.length && <p className="mt-1 truncate text-blue-300">{skill.members.join(' / ')}</p>}
              </div>
              <ChevronRight size={15} className="text-slate-500" />
            </button>)}
            {!filtered.length && !busy && <p className="py-8 text-center text-slate-400">{t.noMatchingSkills}</p>}
          </div>
        </> : <>
          <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
            {item && <div className="max-h-32 shrink-0 overflow-y-auto break-words text-slate-400">
              <p className="text-blue-300">{tr('直接绑定的员工', 'Explicit member bindings')} · {item.members.join(' / ') || tr('暂无', 'None')}</p>
              {item.source === 'external' && <p>{library?.external[item.id]}</p>}
              {item.error && <p className="text-rose-300">{item.error}</p>}
            </div>}
            {item?.source === 'plugin' ? <>
              <p>{item.description}</p>
              <p className="text-slate-400">{tr('插件还可按基础技能、阶段和工具权限自动匹配。', 'Extensions may also match base skills, stages and available tools automatically.')}</p>
              <p>{item.bind.join(' · ')}</p>
            </> : <>
              {editor === 'new' && <>
                <label>{tr('名称', 'Name')}<input className={field + ' mt-1'} value={name} maxLength={64}
                  placeholder="my-review" onChange={e => setName(e.target.value)} /></label>
                <label>{tr('描述', 'Description')}<input className={field + ' mt-1'} value={description}
                  onChange={e => setDescription(e.target.value)} /></label>
              </>}
              {editable && <p className="text-slate-400">{tr('名称限 64 个小写字母、数字和单连字符。保存后从下一轮对话生效。', 'Use up to 64 lowercase letters, digits and single hyphens. Changes apply on the next turn.')}</p>}
              {item && editable && <p className="text-slate-400">{tr('在文件头编辑 name 和 description。改名前需解除绑定。', 'Edit name and description in the header. Unbind before renaming.')}</p>}
              <label htmlFor="skill-document">{editor === 'new' ? tr('Markdown 正文', 'Markdown body') : 'SKILL.md'}</label>
              <textarea id="skill-document" className={field + ' min-h-36 flex-1 resize-none font-mono leading-relaxed'}
                spellCheck={false} value={raw} readOnly={!editable || busy} onChange={e => setRaw(e.target.value)} />
            </>}
          </div>
          <footer className="flex flex-wrap items-center justify-end gap-2 border-t border-slate-800 p-3">
            {file && editable && <button className={button + ' mr-auto text-rose-300'} disabled={busy || dirty}
              onClick={() => requestDelete(file)}><Trash2 size={14} />{t.delete}</button>}
            {file && !item?.error && <button disabled={busy || dirty} className={button} onClick={() => choose('export')}>
              <Download size={14} />{tr('导出文件夹', 'Export folder')}</button>}
            <button disabled={busy} className={button} onClick={leave}>{editable ? t.cancel : back}</button>
            {editable && <button disabled={busy || !dirty || !raw.trim() || (editor === 'new' && (!name.trim() || !description.trim()))}
              className={primary} onClick={() => update({ action: 'save', raw: file ? raw : newDocument(name, description, raw), previous: file })}>
              {busy ? t.saving : t.save}</button>}
          </footer>
        </>}
      </div>
      {picker && <DirectoryPicker includeHidden lang={lang} title={titles[picker]} selectLabel={tr('选择此目录', 'Select folder')}
        onSelectPath={path => select(picker, path)} onClose={() => setPicker(undefined)} />}
      {confirm && <ConfirmSkillAction lang={lang} confirm={confirm} close={() => setConfirm(undefined)} />}
    </dialog>
  );
}

function ConfirmSkillAction({ lang, confirm, close }: { lang: Lang; confirm: Confirmation; close: () => void }) {
  const tr = (zh: string, en: string) => lang.startsWith('zh') ? zh : en;
  const members = confirm.unbind ?? [];
  const [checked, setChecked] = useState<Set<SkillBinding>>(new Set());
  const all = checked.size === members.length;
  return (
    <div className="absolute inset-0 flex items-center justify-center bg-black/70 p-4">
      <div role="alertdialog" aria-modal="true" aria-labelledby="skill-confirm-title"
        className="flex max-h-full w-full max-w-md flex-col gap-4 overflow-y-auto rounded-xl border border-slate-700 bg-slate-900 p-4">
        <h3 id="skill-confirm-title" className="break-all text-sm font-semibold">{confirm.text}</h3>
        {confirm.detail && <p className="leading-relaxed text-slate-300">{confirm.detail}</p>}
        {members.length > 0 && <div className="min-h-24 overflow-y-auto rounded-lg border border-slate-700 bg-slate-950">
          <label className="sticky top-0 flex cursor-pointer items-center gap-2 bg-slate-800 p-3">
            <input type="checkbox" checked={all} ref={el => { if (el) el.indeterminate = !all && checked.size > 0; }}
              onChange={() => setChecked(new Set(all ? [] : members))} />
            {tr('全选', 'Select all')}
            <span className="ml-auto text-slate-300">{checked.size} / {members.length}</span>
          </label>
          {members.map(member => <label key={JSON.stringify([member.workspace_id, member.agent_id])}
            className="flex cursor-pointer items-center gap-2 border-t border-slate-800 p-3 hover:bg-slate-800/60">
            <input type="checkbox" checked={checked.has(member)} onChange={() => {
              const next = new Set(checked);
              if (!next.delete(member)) next.add(member);
              setChecked(next);
            }} />
            <span className="min-w-0 break-all">{member.agent_name}</span>
            <span className="ml-auto min-w-0 break-all text-right text-slate-400">{member.workspace_name}</span>
          </label>)}
        </div>}
        <div className="flex justify-end gap-2">
          <button autoFocus className={button} onClick={close}>{getT(lang).cancel}</button>
          <button disabled={!all} className={button + ' text-rose-300'} onClick={() => { close(); confirm.run(); }}>
            {confirm.action ?? tr('确认', 'Confirm')}
          </button>
        </div>
      </div>
    </div>
  );
}
