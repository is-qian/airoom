import test from 'node:test';
import assert from 'node:assert/strict';
import { archivePluginId } from '../src/pluginArchive.ts';

test('offline extensions recognize the connected host’s archive with a platform suffix', () => {
  for (const suffix of ['-macos-aarch64', '-linux-x86_64']) {
    assert.equal(archivePluginId('airoom-test-io-2.0.1' + suffix + '.tar.gz'), 'test-io');
  }
  for (const suffix of ['', '-macos-x86_64', '-macos', '-macos-arm64', '-linux', '/test', '-windows']) {
    assert.equal(archivePluginId('airoom-test-io-2.0.1' + suffix + '.tar.gz'), undefined);
  }
  assert.equal(archivePluginId('airoom-test-1.2.3-macos-aarch64.tar.gz.bak'), undefined);
});
