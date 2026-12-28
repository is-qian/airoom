import type { Agent, BmadLink, BmadRecord, BmadSpec, BmadTask } from './types';
import { taskStages } from './bmadAssignment.ts';

export function setPreference(ids: string[], id: string, mode: string) {
  const other = ids.filter(key => key !== id && key !== '!' + id);
  return mode === 'auto' ? other : [...other, mode === 'off' ? '!' + id : id];
}

export function linkDesign(form: BmadSpec, checks: string[]): BmadSpec {
  return {
    ...form, build_serial: !!form.build_serial, test_serial: !!form.test_serial,
    extension: { plugin: 'hardware', path: '', revision: '', inputs: '', propose: false, planning_access: false,
      checks: checks.filter(c => c === 'ERC' || c === 'DRC') },
  };
}

export function currentDesign({ spec, extension_state }: BmadTask): BmadSpec {
  if (!spec.extension || !extension_state) return spec;
  const { path, revision } = extension_state;
  return { ...spec, extension: { ...spec.extension, path, revision } };
}

export function reviewRows(record: BmadRecord) {
  const severity = ['error', 'warning', 'unverified', 'info', 'exclusion'];
  const order = (row: unknown[]) => {
    const i = severity.indexOf(String(row[1]));
    return i < 0 ? severity.length : i;
  };
  return (record.result.rows ?? []).filter(row => record.checks.includes(String(row[0])))
    .sort((a, b) => order(a) - order(b));
}

export function validLink(link: BmadLink | undefined, checks?: string[]) {
  if (!link) return true;
  if (!link.path || !link.revision || !link.checks.length || !link.checks.every(c => checks?.includes(c))
    || (link.propose && link.checks.includes('Batch'))) return false;
  try {
    const data = JSON.parse(link.inputs.trim() || '{}');
    const mapping: Record<string, string> = { power: 'Power', firmware: 'CubeMX', i2c: 'I2C', mosfet: 'MOSFET', assembly: 'Assembly', simulation: 'Simulation' };
    return !!data && typeof data === 'object' && !Array.isArray(data) && new TextEncoder().encode(link.inputs).length <= 65536
      && Object.entries(data).every(([k, v]) => link.checks.includes(mapping[k]) && !!v && typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length > 0)
      && (!link.checks.includes('Simulation') || !!data.simulation)
      && (!link.checks.includes('Assembly') || !!data.assembly)
      && (!link.checks.includes('CubeMX') || (typeof data.firmware?.ioc === 'string' && !!data.firmware.ioc.trim()
        && typeof data.firmware.ref === 'string' && !!data.firmware.ref.trim()));
  } catch {
    return false;
  }
}

export function recommendTeam(form: BmadSpec, members: Agent[], team?: Record<string, string[]> | null): BmadSpec {
  const order = taskStages(form);
  const ids = [...form.members];
  const used = new Set<string>();
  const available = members.filter(a => a.provider_id !== 'mock' && a.can_use_fs);
  const defaults = {
    analyze: ['architecture-design'], design: ['hardware-architecture', 'architecture-design'],
    build: ['kicad-schematic', 'kicad-pcb-layout', 'hardware-design'],
    test: ['independent-testing', 'test-design'], review: ['hardware-review', 'code-review'],
  };
  for (const step of ['build', 'test', 'review', 'design', 'analyze'] as const) {
    const index = order.indexOf(step);
    if (index < 0) continue;
    const separate = !['design', 'analyze'].includes(step);
    const candidates = available.filter(a => !separate || !used.has(a.id));
    const hints = team?.[step] ?? defaults[step];
    const best = hints.flatMap(skill => candidates.filter(a => a.skill_ids.includes(skill)))[0];
    ids[index] = best?.id ?? candidates.find(a => a.id === ids[index])?.id ?? candidates[0]?.id ?? ids[index];
    if (separate) used.add(ids[index]);
  }
  return { ...form, members: ids, build_serial: false, test_serial: false };
}

export function firmwareSnapshot(text: string, inputs: string) {
  const ioc = text.split(/\r?\n/).map(line => line.trim()).filter(line =>
    /^(Mcu\.(Name|CPN|Package)|P[A-K](?:1[0-5]|[0-9])(?:[ (\/-][^=]*)?\.(?:Signal|GPIO_Label))\s*=/.test(line)).join('\n');
  if (!/\.Signal\s*=/.test(ioc)) throw new Error('Missing GPIO Signal');
  const data = JSON.parse(inputs.trim() || '{}');
  if (!data || Array.isArray(data) || typeof data !== 'object') throw new Error('Invalid JSON');
  return JSON.stringify({ ...data, firmware: { ref: 'U1', expected: {}, ...data.firmware, ioc } }, null, 2);
}
