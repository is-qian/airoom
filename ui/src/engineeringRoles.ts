import type { AgentTemplate } from './types';

export const hardwareRole = (template: Pick<AgentTemplate, 'id'>) => template.id.startsWith('hw-');
export function suggestedHardwareRole(templates: AgentTemplate[], role: string, ids: string[]) {
  const roles = templates.filter(hardwareRole);
  return roles.find(t => t.role === role) ?? roles.find(t => t.skill_ids.some(id =>
    ['kicad-schematic', 'kicad-pcb-layout', 'mechanical-design', 'hardware-architecture', 'hardware-review'].includes(id)
    && ids.includes(id)));
}
