import React from 'react';
import * as jsx from 'react/jsx-runtime';
import { getT } from '../src/i18n';
import { api } from '../src/api';

const entries = import.meta.glob('../.plugins/test-panels/*.js', { query: '?raw', import: 'default' });

export async function fixture(id) {
  globalThis.__airoomSdk = { react: React, jsx, api: { api }, i18n: { getT }, demo: { getDemoScene: () => null } };
  const read = entries['../.plugins/test-panels/' + id + '.js'];
  if (!read) throw Error('Run node tests/preparePanels.mjs first');
  const url = URL.createObjectURL(new Blob([await read()], { type: 'text/javascript' }));
  try {
    return await import(/* @vite-ignore */ url);
  } finally {
    URL.revokeObjectURL(url);
  }
}
