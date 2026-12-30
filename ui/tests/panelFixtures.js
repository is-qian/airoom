import { api } from '../src/api';
import { loadPanel } from '../src/extensions';
import { sourceIdentity } from '../src/pluginSources';
import { storagePrefix } from '../src/ssh';

const entries = import.meta.glob('../.plugins/test-panels/*.js', { query: '?raw', import: 'default' });

async function digest(text) {
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return Array.from(new Uint8Array(hash), byte => byte.toString(16).padStart(2, '0')).join('');
}

export async function loadFixture(id, code, panelApi) {
  const version = '1.0.0';
  const manifest = JSON.stringify({
    id, version, api: 1, panelApi, packageAssets: [], sha256: { 'panel.js': await digest(code) },
  });
  const source = { manifestHash: await digest(manifest) };
  const key = storagePrefix + 'airoom:panel:' + id;
  const previous = localStorage.getItem(key);
  const manage = api.managePlugin;
  try {
    localStorage.setItem(key, sourceIdentity(source));
    api.managePlugin = async () => ({ manifest, code });
    return await loadPanel({ id, version, source });
  } finally {
    api.managePlugin = manage;
    if (previous == null) localStorage.removeItem(key);
    else localStorage.setItem(key, previous);
  }
}

export async function fixture(id) {
  const read = entries['../.plugins/test-panels/' + id + '.js'];
  if (!read) throw Error('Run node tests/preparePanels.mjs first');
  return loadFixture(id, await read(), 2);
}
