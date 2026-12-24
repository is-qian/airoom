export type ValueEdit = { reference: string; before: string; after: string };
export type HardwareTarget = {
  file: string;
  proposal?: { text: string; author: string };
  native?: { revision?: string; plan: object };
  enclosure?: { revision: string; plan: object };
  change?: { revision: string; edit?: ValueEdit; edits?: ValueEdit[] };
};
