export interface PluginSource {
  repository: string | null;
  publicKey: string | null;
  manifestHash: string | null;
}

export interface Offer {
  id: string;
  version: string;
  title: string;
  sha256: string;
  source: PluginSource | null;
}

export interface Confirmation {
  offer: Offer;
  archive?: string;
}

export function sourceIdentity(source: PluginSource) {
  return JSON.stringify([source.repository, source.publicKey, source.manifestHash]);
}

export function compareOffer(
  offer: Offer,
  installed?: { installed: boolean; source?: PluginSource | null; version: string | null },
) {
  if (!installed?.installed) return 'install';
  const previous = installed.source;
  if (previous?.repository !== offer.source?.repository || previous?.publicKey !== offer.source?.publicKey)
    return 'conflict';
  if (!installed.version) return 'conflict';
  const current = installed.version.split('.').map(BigInt);
  for (const [i, v] of offer.version.split('.').map(BigInt).entries()) {
    if (v !== current[i]) return v > current[i] ? 'upgrade' : 'older';
  }
  return 'current';
}

export function readArchive(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    if (file.size > 24 * 1024 * 1024) return reject(new Error('Package exceeds 24 MiB'));
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error);
    reader.onload = () => resolve(String(reader.result).split(',')[1]);
    reader.readAsDataURL(file);
  });
}
