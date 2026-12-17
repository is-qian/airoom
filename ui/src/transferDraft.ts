import type { BmadFlow } from './types';
import { parseTaskBrief } from './taskBrief.ts';

const acceptance = /^(?:验收标准|验收条件|验收要求|验收项|验收用例|验收|完成标准|通过标准|预期结果|acceptance criteria|expected results?|definition of done)(?:\s*[:：]\s*(.*))?$/i;
const goal = /^(?:任务目标与约束|任务目标|任务要求|目标|需求描述|需求|任务|goal|requirements?|task)(?:\s*[:：]\s*(.*))?$/i;
const bullet = /^(?:[-*+•]\s+|\d+(?:\.(?!\d)|[、)）])|[一二三四五六七八九十]+、)\s*/;
const checkbox = /^\[[ xX]\]\s*/;

function clean(line: string) {
  return line.trim().replace(/^#{1,6}\s+/, '').replace(bullet, '')
    .replace(checkbox, '').replace(/\*\*([^*]+)\*\*/g, '$1').trim();
}

function checks(lines: string[]) {
  return [...new Set(lines.flatMap(line => line.includes('`') ? [line] : line.split(/[；;]/))
    .map(item => item.trim().replace(bullet, '').replace(checkbox, '')).filter(Boolean))];
}

function request(line: string) {
  return line.replace(/(^|[，,]\s*)(?:能不能|能否|可不可以|是否可以|请)?(?:帮我|帮忙|麻烦|给我)?(?=自动|增加|添加|实现|支持|新增|修复|优化|将|把)/g, '$1');
}

function extract(text: string) {
  const body: string[] = [];
  const explicit: string[] = [];
  const candidates: string[] = [];
  let accepting = false;
  let fence = '';
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (fence || /^(?:```|~~~)/.test(line)) {
      if (!fence) fence = line.slice(0, 3);
      else if (line.startsWith(fence)) fence = '';
      accepting = false;
      body.push(raw);
      continue;
    }
    const value = clean(line);
    const heading = value.match(acceptance);
    if (heading) {
      accepting = true;
      if (heading[1]) explicit.push(heading[1]);
      continue;
    }
    const title = value.match(goal);
    if (title || /^#|^\*\*[^*]+\*\*[:：]?$/.test(line) ||
        /^(?:约束|限制|背景|备注|注意事项|技术方案|实现方案|风险|待确认|constraints?|notes?|risks?)(?:$|[:：])/i.test(value)) {
      accepting = false;
    }
    if (accepting || /^AC[- ]?\d+[:：\s]/i.test(value) || checkbox.test(line.replace(bullet, ''))) {
      if (value) explicit.push(value);
      continue;
    }
    const content = request(title ? title[1] ?? '' : raw);
    body.push(content);
    if (content.trim() && !/^#|^\||[:：]$/.test(line)) candidates.push(clean(content));
  }
  return { goal: body.join('\n').trim() || text.trim(), explicit: checks(explicit), candidates };
}

function suggestedChecks(lines: string[], zh: boolean) {
  const clauses = checks(lines).flatMap(line => line.split(/。|\.\s+|[，,](?=用户|设备|主动|手动|再次|重启|同时|必须|禁止|不能|不得|不允许|不影响|支持|允许|最多|至少)/))
    .map(s => s.trim().replace(/[.?？]$/, ''))
    .filter(s => s && s.length <= 240 && !/^(?:背景|备注|待确认|风险|建议|例如|是否|如何|为什么)/.test(s));
  const outcomes = clauses.filter(s => /支持|能够|可以|允许|禁止|不能|不得|不应|不影响|必须|保留|保持|最多|至少|不超过|自动|后仍|\b(?:must|should|can|when|without)\b/i.test(s));
  const items = outcomes.length ? outcomes : clauses.slice(0, 1);
  return items.map(s => {
    if (!zh) return `Verify: ${s}`;
    if (/^修复/.test(s)) return `按原步骤操作，不再出现${s.slice(2).replace(/的问题$/, '')}`;
    return `验证：${s.replace(/^(?:增加|新增|添加|实现)/, '支持')}`;
  });
}

export function transferDraft(text: string, lang: string, flow: BmadFlow) {
  const brief = parseTaskBrief(text);
  if (brief) return { ...brief.spec, explicit: true, source: 'brief' };
  if (brief === null) return { flow, goal: '', criteria: [], explicit: true, source: 'invalid' };
  return { flow, source: 'text', ...fromText(text, lang, flow) };
}

function fromText(text: string, lang: string, flow: BmadFlow) {
  const { goal, explicit, candidates } = extract(text);
  if (explicit.length) return { goal, criteria: explicit, explicit: true };

  const zh = lang.startsWith('zh');
  if (flow === 'review') {
    return { goal, explicit: false, criteria: zh ? [
      '逐项核对任务要求，说明审查范围和未覆盖的部分',
      '列出问题的位置、触发条件和影响，未发现问题时注明检查依据',
    ] : [
      'Report coverage and gaps against each task requirement',
      'Give locations, triggers and impacts for findings, or explain the checks behind a clean result',
    ] };
  }
  const criteria = suggestedChecks(candidates, zh).slice(0, flow === 'fix' ? 22 : 23);
  if (flow === 'fix') {
    criteria.unshift(zh ? '按原问题的复现步骤验证，修复后问题不再出现' : 'Repeat the original reproduction steps and verify the issue no longer occurs');
  } else if (!criteria.length) {
    criteria.push(zh ? '按任务目标验证主要操作流程，记录预期与实际结果' : 'Check the main workflow against the goal and record expected and actual results');
  }
  criteria.push(zh ? '回归验证受影响的已有功能，提供测试步骤和实际结果' : 'Regression test affected functionality and provide steps and actual results');
  return { goal, criteria, explicit: false };
}
