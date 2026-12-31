import { useEffect, useRef, useState } from 'react';
import { projectService } from '../panelServices';
import { useContributions } from '../extensions';
import { allowedInputs, firmwareSnapshot, linkDesign, recommendTeam, removeInput, reviewRows, unusedInputs, validLink, type ProviderKinds } from '../bmadExtensions';
import type { Agent, BmadLink, BmadSpec, BmadTask } from '../types';
import { bmadLabels, button, field } from './BmadFields';

type Scope = { lang: string; workspaceId: string; roomId: string };
const action = button + ' bg-teal-900 text-teal-100 hover:bg-teal-800';
const panel = 'rounded-xl border border-teal-800/70 bg-slate-950/60 p-3 space-y-3 leading-5';

function FirmwareInputs({ lang, inputs, onChange }: {
  lang: string; inputs: string; onChange: (value: string) => void;
}) {
  const { tr } = bmadLabels(lang);
  const [net, setNet] = useState('');
  const [signal, setSignal] = useState('');
  let data;
  try { data = JSON.parse(inputs); } catch { return null; }
  const fw = data?.firmware;
  if (typeof fw?.ioc !== 'string' || (fw.expected && (typeof fw.expected !== 'object' || Array.isArray(fw.expected)))) return null;
  const entries = Object.entries(fw.expected ?? {});
  const count = fw.ioc.split('\n').filter((line: string) => /\.Signal\s*=/.test(line)).length;
  const update = (fields: object) => onChange(JSON.stringify({ ...data, firmware: { ...fw, ...fields } }, null, 2));
  const input = field + ' min-w-0 !mt-0 !p-2';
  return <div className="space-y-2">
    <p className="text-teal-300">{tr(`快照中有 ${count} 条引脚功能配置`, `${count} pin signals in this snapshot`)}</p>
    <label className="flex items-center gap-2">
      <span className="shrink-0">{tr('MCU 位号', 'MCU reference')}</span>
      <input className={input} value={String(fw.ref ?? '')} maxLength={80} onChange={e => update({ ref: e.target.value })} />
    </label>
    <p>{tr('原理图网络与预期引脚功能', 'Schematic net and expected pin function')}</p>
    {entries.map(([key, value]) => <div key={key} className="flex gap-2 items-center">
      <code className="min-w-0 flex-1 text-teal-200">{key} → {String(value)}</code>
      <button type="button" className="cursor-pointer text-rose-300"
        onClick={() => update({ expected: Object.fromEntries(entries.filter(([k]) => k !== key)) })}>
        {tr('移除', 'Remove')}</button>
    </div>)}
    <div className="flex items-center gap-2">
      <input className={input} value={net} aria-label={tr('原理图网络', 'Schematic net')} placeholder="TX485" maxLength={128}
        onChange={e => setNet(e.target.value)} />
      <input className={input} value={signal} aria-label={tr('预期功能', 'Expected signal')} placeholder="USART2_TX" maxLength={128}
        onChange={e => setSignal(e.target.value)} />
      <button type="button" className={action + ' shrink-0'} disabled={!net.trim() || !signal.trim() || entries.length >= 176 || entries.some(([key]) => key === net.trim())}
        onClick={() => {
          update({ expected: { ...fw.expected, [net.trim()]: signal.trim() } });
          setNet('');
          setSignal('');
        }}>{tr('添加', 'Add')}</button>
    </div>
  </div>;
}

export function BmadDesign({ lang, form, setEditing, members, workspaceId, roomId, providerKinds }: Scope & {
  providerKinds: ProviderKinds;
  form: BmadSpec; setEditing: (next: BmadSpec) => void; members: Agent[];
}) {
  const { tr } = bmadLabels(lang);
  const providers = useContributions().filter(p => p.bmad?.workflow?.kind === 'project-review');
  const [preferred, setPreferred] = useState('');
  const plugin = form.extension ? providers.find(p => form.extension?.plugin === p.id)
    : providers.find(p => p.id === preferred) ?? providers[0];
  const kicad = plugin?.id === 'hardware';
  const profile = plugin?.bmad;
  const [track, setTrack] = useState('');
  const [projects, setProjects] = useState<string[]>([]);
  const [error, setError] = useState('');
  const [working, setWorking] = useState(false);
  const request = useRef(0);
  const latest = useRef(form);
  latest.current = form;
  const link = form.extension;
  const accepted = link ? allowedInputs(link, profile) : [];
  const patch = (fields: Partial<BmadLink>) => {
    if (latest.current.extension) setEditing({ ...latest.current, extension: { ...latest.current.extension, ...fields } });
  };

  useEffect(() => {
    setProjects([]);
    setError('');
    if (!link || !profile) return;
    let active = true;
    setWorking(true);
    projectService<{ projects: string[] }>(plugin, workspaceId, roomId, { action: 'discover' })
      .then(data => { if (active) setProjects(data.projects); })
      .catch(e => { if (active) setError(String(e)); })
      .finally(() => { if (active) setWorking(false); });
    return () => { active = false; request.current++; };
  }, [workspaceId, roomId, !!link, plugin?.generation]);

  async function select(path: string) {
    const id = ++request.current;
    patch({ path, revision: '', inputs: path === link?.path ? link.inputs : '' });
    setError('');
    if (!path) return;
    setWorking(true);
    try {
      const result = await projectService<{ revision: string }>(plugin, workspaceId, roomId, { action: 'inspect', path });
      if (id === request.current) {
        if (link && link.revision !== result.revision && path === link.path && link.inputs) {
          patch({ revision: result.revision, inputs: '' });
          setError(tr('工程版本已变化，请重新确认检查输入。', 'Design changed. Supply fresh inputs for this revision.'));
        } else patch({ revision: result.revision });
      }
    } catch (e) {
      if (id === request.current) setError(String(e));
    } finally {
      if (id === request.current) setWorking(false);
    }
  }
  if (!profile && !link) return null;
  return <section className={panel}>
    {!link && providers.length > 1 && <select aria-label={tr('工程插件', 'Project extension')} className={field}
      value={plugin?.id} onChange={e => { setPreferred(e.target.value); setTrack(''); }}>
      {providers.map(p => <option key={p.id} value={p.id}>{p.title ?? p.id}</option>)}
    </select>}
    <label className="flex items-center gap-2 cursor-pointer text-teal-200 font-medium">
      <input type="checkbox" checked={!!link} onChange={e => setEditing(e.target.checked && profile?.workflow
        ? linkDesign(form, profile.checks, plugin!.id, profile.workflow.defaultChecks) : { ...form, extension: undefined })} />
      {kicad ? tr('关联硬件设计', 'Link hardware design') : tr('关联工程', 'Link project') + ' · ' + (plugin?.title ?? link?.plugin)} {plugin?.version}
    </label>
    {link && (!profile ? <p className="text-amber-300">{tr('插件不可用。重新启用或明确取消关联。', 'Extension unavailable. Enable it or unlink explicitly.')}</p> : <>
      <p className="text-slate-400">{tr('限定本群工作树。禁用 airoom 写文件和命令工具，串口另行授权。', 'Bound to this room’s worktree. airoom write and command tools are off. Serial access is separate.')}</p>
      <div className="flex gap-2">
        <select className={field + ' min-w-0 !mt-0'} aria-label={tr('工程', 'Project')} disabled={working}
          value={link.path} onChange={e => void select(e.target.value)}>
          <option value="">{working ? tr('读取中…', 'Loading…') : tr('选择工程', 'Select a project')}</option>
          {Array.from(new Set([...projects, link.path].filter(Boolean))).map(path => <option key={path}>{path}</option>)}
        </select>
        <button type="button" className={action + ' shrink-0'} disabled={!link.path || working}
          onClick={() => void select(link.path)}>{tr('更新基线', 'Rebind')}</button>
      </div>
      {link.revision && <code className="block text-teal-300" title={link.revision}>{tr('基线', 'Baseline')} · {link.revision.slice(0, 16)}</code>}
      <fieldset>
        <legend className="mb-2 text-slate-300">{tr('独立复验必检项', 'Required independent checks')}</legend>
        <div className="flex flex-wrap gap-1.5">{[...new Set([...profile.checks, ...link.checks])].map(check => {
          const selected = link.checks.includes(check);
          return <label key={check} className={'cursor-pointer rounded-md px-2 py-1 flex items-center gap-1.5 ' + (selected ? 'bg-teal-900' : 'bg-slate-800')}>
            <input type="checkbox" checked={selected} onChange={() => patch({ checks: selected
              ? link.checks.filter(c => check !== c) : [...link.checks, check] })} />{check}
          </label>;
        })}</div>
      </fieldset>
      {kicad && link.checks.includes('CubeMX') && <label className="block">
        {tr('导入 .ioc 引脚快照，再核对位号及预期功能', 'Import .ioc pins, then verify the reference and expected signals')}
        <span className={action + ' block mt-2 w-fit'}>{tr('选择配置文件', 'Choose .ioc file')}</span>
        <input type="file" accept=".ioc" className="sr-only" onChange={async e => {
          const file = e.target.files?.[0];
          e.target.value = '';
          if (!file) return;
          try {
            if (file.size > 262144) throw new Error('Max 256 KiB');
            const inputs = firmwareSnapshot(await file.text(), link.inputs);
            if (latest.current.extension === link) patch({ inputs });
            setError('');
          } catch (e) { setError(String(e)); }
        }} />
      </label>}
      {kicad && link.checks.includes('CubeMX') && <FirmwareInputs key={link.path} lang={lang} inputs={link.inputs} onChange={inputs => patch({ inputs })} />}
      {(accepted.length > 0 || link.inputs) && <label className="block">
        {tr('审查参数 JSON', 'Review inputs in JSON')}
        <textarea rows={link.inputs ? 5 : 2} className={field + ' font-mono !text-xs'} value={link.inputs}
          placeholder={kicad ? '{"firmware":{"ref":"U1","ioc":"…","expected":{}}}' : '{}'}
          onChange={e => patch({ inputs: e.target.value })} />
        <span className="text-slate-400">{tr('请勿粘贴凭据。可用参数', 'Omit credentials. Allowed inputs')} · {accepted.join(', ') || '—'}</span>
      </label>}
      {kicad && accepted.includes('power') && !link.checks.includes('Power') && <p className="text-teal-200">
        {tr('可填写 power 提供电源轨电压，整板 Power 不参与验收。', 'Use power to supply rail voltages without requiring the full Power check.')}
      </p>}
      {unusedInputs(link, profile).map(key => <p key={key} className="text-amber-300">
        {tr('未使用的参数，请恢复检查或移除', 'Unused input. Restore its check or remove it')} · {key}
        <button type="button" className={action + ' ml-2'} onClick={() => patch({ inputs: removeInput(link.inputs, key) })}>
          {tr('移除参数', 'Remove input')} {key}
        </button>
      </p>)}
      {(form.flow === 'feature' || !!form.specialist_roles?.length || !!form.plugin_stages?.length) && <label className="flex gap-2">
        <input type="checkbox" checked={link.planning_access} onChange={e => patch({ planning_access: e.target.checked })} />
        {tr('允许需求、方案、专业人员及插件阶段只读查询工程', 'Allow project queries during analysis, design, specialist and plugin stages')}
      </label>}
      {kicad && form.flow !== 'review' && <label className="flex gap-2">
        <input type="checkbox" checked={link.propose} onChange={e => patch({ propose: e.target.checked })} />
        {tr('允许开发阶段预演原理图或 PCB 修改，人工批准另存后再复验', 'Allow schematic or PCB previews during Build. Verify the copy after manual approval.')}
      </label>}
      {link.propose && link.checks.includes('Placement') && <p className={profile.regeneratePlacement ? 'text-teal-200' : 'text-amber-300'}>
        {profile.regeneratePlacement ? tr('生成预览时从修改后的 PCB 重建贴装表，批准后随副本保存。', 'Preview rebuilds placement from the edited PCB. Approval saves it with the copy.')
          : tr('当前插件无法重建贴装表。请更新插件或单独复验贴装。', 'Update the plugin or verify placement separately.')}
      </p>}
      {!validLink(link, profile.checks, profile) && link.path && !working && <p className="text-amber-300">
        {!kicad ? tr('核对版本、必检项和 JSON。', 'Check the baseline, checks and JSON.') : tr('核对版本、必检项和 JSON。CubeMX、装配和仿真需要输入，另存不能沿用原批次。', 'Check the baseline, checks and JSON. CubeMX, assembly and simulation require inputs. A new copy cannot reuse Batch.')}
      </p>}
      <p className="text-slate-400">{form.flow === 'review'
        ? tr('仅验收审查报告。即使报告已验收，设计缺陷仍会保留。', 'Accepting the review acknowledges the report. Design findings remain open.')
        : tr('测试与审查分别复验。提交任务不会自动执行。', 'Test and review rerun checks independently. Creating the task does not start it.')}</p>
      {!!profile.tracks?.length && <select aria-label={tr('专业分工方向', 'Team focus')} className={field}
        value={track} onChange={event => setTrack(event.target.value)}>
        <option value="">{tr('综合硬件设计', 'General hardware design')}</option>
        {profile.tracks.map(t => <option key={t.id} value={t.id}>{tr(t.titleZh, t.title)}</option>)}
      </select>}
      <button type="button" className={action} onClick={() => setEditing(recommendTeam(form, members, providerKinds, profile, {
        ...profile.team, ...profile.tracks?.find(t => t.id === track)?.team,
      }))}>
        {form.flow === 'review' ? tr('按技能推荐审查人', 'Match a reviewer by skills')
          : tr('按群内技能推荐分工并重置串口授权', 'Match team by skills and reset serial grants')}
      </button>
      {error && <p role="alert" className="text-amber-300">{error}</p>}
    </>)}
  </section>;
}

type Preview = {
  proposal: string; project: string;
  placement?: { regenerated: boolean; sha256: string };
  views: { name: string; before: boolean; svg: string }[];
};

function PreviewSheets({ views, lang }: { views: Preview['views']; lang: string }) {
  const { tr } = bmadLabels(lang);
  const dialog = useRef<HTMLDialogElement>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(100);
  const [selected, setSelected] = useState(0);
  const label = (i: number) => (views[i].before ? tr('原版', 'Before') : tr('改后', 'After')) + ' · ' + views[i].name;
  const src = (i: number) => 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(views[i].svg);
  const control = button + ' bg-slate-800 text-slate-100';
  return <>
    <div className="max-h-80 overflow-auto space-y-2">
      {views.map((view, i) => <figure key={i}>
        <button type="button" className="w-full text-left cursor-zoom-in" onClick={() => {
          setSelected(i);
          setZoom(100);
          dialog.current?.showModal();
          viewport.current?.scrollTo(0, 0);
        }}>
          <span className="flex justify-between gap-2 pb-1">{label(i)}
            <span className="shrink-0 text-teal-300">{tr('放大图纸', 'Enlarge')}</span>
          </span>
          <img alt={view.name} className="w-full bg-white" src={src(i)} />
        </button>
      </figure>)}
    </div>
    <dialog ref={dialog} aria-label={tr('图纸对比', 'Compare drawings')} onKeyDown={e => e.stopPropagation()}
      className="m-auto h-[92vh] w-[94vw] rounded-xl bg-slate-900 text-slate-100 backdrop:bg-black/70">
      <div className="flex h-full flex-col p-3 gap-3">
        <div className="flex gap-2 items-center flex-wrap">
          <select className={field + ' flex-1 min-w-32 !mt-0'} aria-label={tr('选择图纸', 'Choose drawing')}
            value={selected} onChange={e => setSelected(Number(e.target.value))}>
            {views.map((_, i) => <option key={i} value={i}>{label(i)}</option>)}
          </select>
          <button className={control} disabled={zoom <= 50} onClick={() => setZoom(zoom / 2)}>−</button>
          <button className={control} onClick={() => setZoom(100)}>{zoom}%</button>
          <button className={control} disabled={zoom >= 800} onClick={() => setZoom(zoom * 2)}>+</button>
          <button className={action} onClick={() => dialog.current?.close()}>{tr('关闭', 'Close')}</button>
        </div>
        <div ref={viewport} className="flex-1 overflow-auto">
          <img className="max-w-none mx-auto bg-white" style={{ width: zoom + '%' }} src={src(selected)} alt={label(selected)} />
        </div>
      </div>
    </dialog>
  </>;
}

export function DesignHistory({ task, lang, workspaceId, roomId, reload }: Scope & {
  task: BmadTask; reload: () => Promise<unknown>;
}) {
  const { tr, labels } = bmadLabels(lang);
  const active = useContributions().find(p => p.id === task.spec.extension?.plugin);
  const [preview, setPreview] = useState<{ result: Preview; version: number }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const binding = task.extension_state;
  const link = task.spec.extension;
  const pending = binding?.pending;
  const current = preview && preview.version === task.version && preview.result.proposal === pending?.preview?.id
    && active?.generation === pending.preview.generation ? preview.result : undefined;
  const records = task.extension_records ?? [];
  if (!link && !records.length) return null;
  async function run(save: boolean) {
    setBusy(true);
    setError('');
    try {
      const response = await projectService<{ result: Preview; version: number }>(active, workspaceId, roomId, {
        action: save ? 'bmad_publish' : 'bmad_preview', task: task.id, version: task.version,
        proposal: save ? current?.proposal : undefined,
      });
      setPreview(save ? undefined : response);
      await reload();
    } catch (e) {
      setPreview(undefined);
      setError(String(e));
      await reload();
    } finally {
      setBusy(false);
    }
  }
  const outcomes = {
    clear: tr('必检项无阻断', 'No blocking findings in required checks'),
    incomplete: tr('待核实', 'Incomplete'), findings: tr('有问题', 'Findings'),
    unavailable: tr('未覆盖', 'Unavailable'), published: tr('已批准另存', 'Copy approved'),
  };
  const statusLabel = (value: unknown) => {
    const labels: Record<string, string> = {
      clear: '无问题', matched: '匹配', screened: '已初筛', findings: '有问题', different: '有差异',
      incomplete: '覆盖不完整', skipped: '跳过', failed: '执行失败', not_applicable: '不适用',
      error: '错误', warning: '警告', unverified: '待核实', info: '提示', exclusion: '豁免',
    };
    return tr(labels[String(value)] ?? String(value), String(value));
  };
  return <section className={panel}>
    <h4 className="font-medium text-teal-200">{tr('工程版本与复验证据', 'Design history and verification')}</h4>
    {link && <>
      <p>{binding?.path} · <code title={binding?.revision}>{binding?.revision.slice(0, 16)}</code></p>
      <p className="text-slate-400">{link.checks.join(' · ')} · {tr('返工轮次', 'Rework round')} {binding?.round}</p>
      {task.spec.flow === 'review' && <p className="text-slate-300">
        {tr('只验收审查报告，设计问题需另行处理。', 'Acceptance applies to the review report. Design findings require separate action.')}
      </p>}
      {link.inputs && <details><summary className="cursor-pointer">{tr('本次输入', 'Review inputs')}</summary>
        <pre className="whitespace-pre-wrap max-h-36 overflow-auto">{link.inputs}</pre></details>}
      {!active && <p className="text-amber-300">{tr('插件不可用，历史记录仍可查看。', 'Extension unavailable. History remains readable.')}</p>}
    </>}
    {pending && task.status === 'awaiting_user' && <>
      <details><summary className="cursor-pointer">{tr('完整修改计划', 'Full change plan')}</summary>
        <pre className="whitespace-pre-wrap max-h-56 overflow-auto">{JSON.stringify(pending.plan, null, 2)}</pre></details>
      <button className={action} disabled={!active || busy} onClick={() => void run(false)}>{tr('生成修改预览', 'Preview changes')}</button>
      {current && <>
        <p>{current.project}</p>
        {current.placement?.regenerated && <p title={current.placement.sha256} className="text-teal-200">
          {tr('已重建并核对贴装表', 'Placement regenerated and verified')} · placement.csv · {current.placement.sha256.slice(0, 16)}
        </p>}
        <PreviewSheets key={current.proposal} views={current.views} lang={lang} />
        <details><summary className="cursor-pointer">{tr('修改差异与检查记录', 'Changes and check results')}</summary>
          <pre className="max-h-72 overflow-auto whitespace-pre-wrap">{JSON.stringify({ ...current, views: undefined }, null, 2)}</pre></details>
        <button className={action} disabled={!active || busy} onClick={() => void run(true)}>
          {tr('批准另存并绑定新版本', 'Approve copy and bind new revision')}</button>
      </>}
      {busy && <p>{tr('等待插件操作完成…', 'Waiting for the extension…')}</p>}
      {error && <p className="text-amber-300">{error}</p>}
    </>}
    {records.slice().reverse().map((r, i) => <details key={records.length - i} className="border-t border-slate-800 pt-2">
      <summary className={'cursor-pointer ' + (['clear','published'].includes(r.outcome) ? 'text-teal-300' : 'text-amber-300')}>
        V{r.task_revision} · {tr('返工轮次', 'Round')} {r.round} · {typeof r.stage === 'string' && labels[r.stage]} · {outcomes[r.outcome]}
      </summary>
      <p className="text-slate-400">{r.plugin} {r.version} · {r.path} · {r.revision.slice(0, 16)}</p>
      {r.result.checkedAt && <time className="text-slate-400" dateTime={r.result.checkedAt}>{new Date(r.result.checkedAt).toLocaleString(lang)}</time>}
      {r.result.project && <p>→ {r.result.project}</p>}
      {r.result.checks?.filter(([name]) => r.checks.includes(name)).map(([name, status, count]) =>
        <div className="flex justify-between" key={name}><strong>{name}</strong><span>{statusLabel(status)} · {count ?? '—'}</span></div>)}
      {!!r.result.rows?.length && <div className="my-2 max-h-56 overflow-auto space-y-1.5">
        {reviewRows(r).map(([check, level, ...fields], i) => <div key={i} className="bg-slate-900 rounded-md px-2 py-1.5">
          <div className={level === 'error' ? 'text-rose-300' : level === 'warning' ? 'text-amber-200' : 'text-slate-400'}>
            {String(check)} · {statusLabel(level)}
          </div>
          <code>{fields.filter(v => v != null && v !== '' && !/^#[a-f0-9]{12}$/.test(String(v)))
            .map(v => typeof v === 'object' ? JSON.stringify(v) : String(v)).join(' · ')}</code>
        </div>)}
      </div>}
      <details><summary className="cursor-pointer">{tr('原始证据', 'Raw evidence')}</summary>
        <pre className="max-h-72 overflow-auto whitespace-pre-wrap">{JSON.stringify(r, null, 2)}</pre>
      </details>
    </details>)}
  </section>;
}
