import assert from 'node:assert/strict';
import test from 'node:test';
import { serialHex, serialTerminalEntries } from '../src/serialTerminal.ts';
import { parseTerminalScreen } from '../src/terminalScreen.ts';

function serialTerminalText(logs) {
  return serialTerminalEntries(logs).map(entry => entry.data).join('\n');
}

function labeled(logs) {
  return serialTerminalEntries(logs).map(({ direction, data }) =>
    '[' + direction.toUpperCase() + ']' + data).join('\n');
}

const tx = data => ({ direction: 'tx', data });
const rx = (data) => ({ direction: 'rx', data });
const hex = bytes => rx('[HEX] ' + [...bytes].map(b => b.toString(16).padStart(2, '0')).join(' '));
const packet = text => hex(Buffer.from(text));

test('HEX view uses wire bytes, handles older text entries and preserves system messages', () => {
  assert.equal(serialHex({ ...tx('AT'), hex: '41 54 0D 0A' }), '41 54 0D 0A');
  assert.equal(serialHex(rx('[HEX] 00 FF')), '00 FF');
  assert.equal(serialHex({ ...rx('[HEX] 41'), hex: '5B 48 45 58 5D 20 34 31' }), '5B 48 45 58 5D 20 34 31');
  assert.equal(serialHex(rx('中\n')), 'E4 B8 AD 0A');
  assert.equal(serialHex({ direction: 'sys', data: 'Connected' }), 'Connected');
});

test('monitor displays both command and device echo without OSC 3008', () => {
  const logs = [
    { direction: 'sys', data: 'Monitoring' },
    packet('\x1b]3008;start=a;type=shell\x1b\\'),
    rx('$ '), { direction: 'tx', data: 'ls' }, rx('ls'),
    { direction: 'tx', data: '[HEX] 0D' }, rx('[HEX] 0D 0A'),
    packet('\x1b]3008;start=b;type=command\x1b\\file\r\n\x1b]3008;end=b;exit=success\x07'),
    rx('$ '),
  ];
  const original = structuredClone(logs);
  assert.equal(labeled(logs), '[RX]$ \n[TX]ls\n[RX]ls\n[TX]↵\n[RX]↵\n[RX]file\n[RX]$ ');
  assert.deepEqual(logs, original);
});

test('UTF-8, OSC, SGR and CRLF can split at every byte boundary', () => {
  const data = Buffer.from('提示> \x1b]3008;start=a\x1b\\\x1b[32m成功\x1b[0m\r\n');
  assert.equal(serialTerminalText([...data].map(b => hex([b]))), '提\n示\n>\n \n成\n功\n↵\n↵');
  assert.equal(serialTerminalText([packet('ok\x1b]3008;start=')]), 'ok');
  assert.equal(serialTerminalText([packet('tail\x1b\\ok')]), 'ok');
  assert.equal(serialTerminalText([packet('ok\x1b]broken\r\nnext')]), 'ok\nnext');
});

test('literal HEX text, binary bytes, backspace and progress updates stay distinct', () => {
  assert.equal(serialTerminalText([{ ...rx('[HEX] 41'), hex: '5B 48 45 58 5D 20 34 31' }]), '[HEX] 41');
  assert.equal(serialTerminalText([rx('[HEX] 00 FF'), rx('OK')]), '[HEX]\nOK');
  assert.equal(serialTerminalText([packet('10%\r90%\r\nax\x08b')]), '90%\nab');
});

test('TX is visible without echo and a shared prefix is not an echo', () => {
  assert.equal(labeled([tx('ls')]), '[TX]ls');
  assert.equal(labeled([tx('[HEX] 0D'), rx('[HEX] 0D 0A'), rx('$ ')]), '[TX]↵\n[RX]↵\n[RX]$ ');
  assert.equal(labeled([tx('[HEX] 00'), rx('[HEX] FF')]), '[TX][HEX]\n[RX][HEX]');
  assert.equal(labeled([tx('AT'), rx('ATLAS')]), '[TX]AT\n[RX]ATLAS');
  assert.equal(labeled([tx('AT\r'), rx('OK\r\n')]), '[TX]AT\n[RX]OK');
});

test('typing and echoes are visible immediately and never regrouped', () => {
  const events = [rx('$ '), tx('l'), rx('l'), tx('s'), rx('s'), tx('\r'), rx('\r\n')];
  const expected = ['[RX]$ ', '[TX]l', '[RX]l', '[TX]s', '[RX]s', '[TX]↵', '[RX]↵'];
  for (let i = 1; i <= events.length; i++) {
    assert.equal(labeled(events.slice(0, i)), expected.slice(0, i).join('\n'));
  }
});

test('consecutive writes and reads retain their boundaries and timestamps', () => {
  const logs = [tx('l'), tx('s'), rx('l'), rx('s')].map((entry, i) => ({
    ...entry, sequence: i + 1, timestamp: new Date(i).toISOString(),
  }));
  assert.deepEqual(serialTerminalEntries(logs), logs);
  assert.equal(labeled([tx('ls\r\n'), rx('ls\r\nls\r\n')]), '[TX]ls\n[RX]ls\nls');
});

test('editing or clearing the terminal cannot erase prior traffic', () => {
  assert.equal(labeled([tx('x'), rx('x'), tx('[HEX] 7F'), rx('\b'), packet('\x1b[2Jready')]),
    '[TX]x\n[RX]x\n[TX]⌫\n[RX]⌫\n[RX]ready');
});

test('repeated exchanges each keep a TX and an RX label', () => {
  assert.equal(labeled([tx('AT'), rx('AT'), tx('AT'), rx('AT')]),
    '[TX]AT\n[RX]AT\n[TX]AT\n[RX]AT');
  assert.equal(labeled([tx('ls'), rx('ls')]), '[TX]ls\n[RX]ls');
});

test('interleaved streams decode independently and retain labels through terminal edits', () => {
  assert.equal(labeled([packet('\x1b]3008;start='), tx('go\r'), packet('a\x1b\\10%\r90%')]),
    '[TX]go\n[RX]90%');
  assert.equal(labeled([hex([0xe4, 0xb8]), tx('go\r'), hex([0xad])]), '[TX]go\n[RX]中');
  assert.equal(labeled([tx('[HEX] E4'), tx('[HEX] B8 AD'), rx('中')]), '[TX]中\n[RX]中');
  assert.equal(labeled([rx('$ '), tx('ab\x08c'), rx('\r\nok')]), '[RX]$ \n[TX]ac\n[RX]\nok');
});

test('shared terminal parser retains styles and bounds cursor padding', () => {
  const lines = parseTerminalScreen('\x1b[1;31mred\x1b[0m\n\x1b[999999999Gx');
  assert.deepEqual(lines[0], [{ text: 'red', fg: '#f87171', bold: true }]);
  assert.equal(lines[1].map(span => span.text).join(''), ' '.repeat(4096) + 'x');
});

test('missing events cannot join unrelated text or swallow the next prompt', () => {
  const logs = [
    { ...packet('prev\x1b]3008;start=a'), sequence: 1 },
    { direction: 'tx', data: 'ls', sequence: 3 },
    { ...rx('$ '), sequence: 4 },
  ];
  assert.equal(serialTerminalText(logs), 'prev\n…\nls\n$ ');
});
