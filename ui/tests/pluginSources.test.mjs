import test from 'node:test';
import assert from 'node:assert/strict';
import { compareOffer, sourceIdentity, readArchive } from '../src/pluginSources.ts';

const source = { repository: 'sample/weather', publicKey: 'ab'.repeat(32), manifestHash: null };
const current = { source, installed: true, version: '1.2.9' };
const offer = { source, version: '1.2.10' };

test('repository installs compare stable version numbers, including large patches', () => {
  assert.equal(compareOffer(offer), 'install');
  assert.equal(compareOffer(offer, current), 'upgrade');
  assert.equal(compareOffer(current, current), 'current');
  assert.equal(compareOffer(current, { ...current, version: '2.0.0' }), 'older');
  assert.equal(
    compareOffer(
      { ...offer, version: '1.2.9007199254740993' },
      { ...current, version: '1.2.9007199254740992' },
    ),
    'upgrade',
  );
});
test('upgrades are scoped to the original repository and publisher', () => {
  for (const other of [
    null,
    { ...source, repository: 'new/repo' },
    { ...source, publicKey: 'cd'.repeat(32) },
  ]) {
    assert.equal(compareOffer(offer, { ...current, source: other }), 'conflict');
  }
});
test('local builds need new panel approval when the manifest changes', () => {
  const a = { repository: null, publicKey: null, manifestHash: 'a' };
  const b = { ...a, manifestHash: 'b' };
  assert.equal(compareOffer({ ...offer, source: b }, { ...current, source: a }), 'upgrade');
  assert.notEqual(sourceIdentity(a), sourceIdentity(b));
  assert.equal(compareOffer({ ...offer, source: null }, { ...current, source: undefined }), 'upgrade');
});
test('oversized archives are rejected before reading', async () => {
  await assert.rejects(readArchive({ size: 24 * 1024 * 1024 + 1 }), /24 MiB/);
});
