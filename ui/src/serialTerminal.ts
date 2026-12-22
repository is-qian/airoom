import type { SerialLogEntry } from './types';
import { parseTerminalScreen } from './terminalScreen.ts';

const bytesByEntry = new WeakMap<SerialLogEntry, Uint8Array>();
const encoder = new TextEncoder();
const MAX_SCREEN_BYTES = 64 * 1024;

export function serialHex(entry: SerialLogEntry) {
  if (entry.direction !== 'rx' && entry.direction !== 'tx') return entry.data;
  if (entry.hex != null) return entry.hex;
  if (entry.data.startsWith('[HEX] ')) return entry.data.slice(6);
  // Older direct sessions only supplied text.
  return Array.from(encoder.encode(entry.data), b => b.toString(16).padStart(2, '0')).join(' ').toUpperCase();
}

function packetBytes(entry: SerialLogEntry) {
  const cached = bytesByEntry.get(entry);
  if (cached) return cached;

  // A printable packet has its own hex field, even if the text starts with "[HEX] ".
  const bytes = !entry.hex && entry.data.startsWith('[HEX] ')
    ? Uint8Array.from(entry.data.slice(6).split(' '), b => parseInt(b, 16))
    : encoder.encode(entry.data);
  bytesByEntry.set(entry, bytes);
  return bytes;
}

// An escape or UTF-8 character can continue after traffic in the other direction.
function streamDecoder() {
  const decoder = new TextDecoder();
  let pending = '';
  let start = true;
  return (bytes: Uint8Array) => {
    let text = pending + decoder.decode(bytes, { stream: true });
    pending = text.match(/\x1b(?:\][^\x07\r\n\x1b]*\x1b?|\[[0-?]*[ -/]*|[()])?$/)?.[0] ?? '';
    if (pending) text = text.slice(0, -pending.length);
    if (start) text = text.replace(/^[^\x1b\r\n\x07]*\x1b\\/, '');
    if (text) start = false;
    return text
      .replace(/\x1b\][^\x07\r\n\x1b]*(?:\x07|\x1b\\)?/g, '')
      .replace(/[\x00-\x06\x0b\x0c\x0e-\x1a\x1c-\x1f\ufffd]+/g, '[HEX]');
  };
}

function packetText(text: string) {
  if (/^(?:\r\n?|\n)+$/.test(text)) return text.replace(/\r\n?|\n/g, '↵');
  if (/^[\x08\x7f]+$/.test(text)) return '⌫'.repeat(text.length);

  // Cursor motion must never overwrite a previous event.
  const content = text.replace(/\r\n/g, '\n').replace(/[\r\n]$/, '');
  if (!/[\x1b\x07\x08\x7f\r\t]/.test(content)) return content;
  return parseTerminalScreen(content.replace(/\x7f/g, '⌫')).map(line => line.map(span => span.text).join('')).join('\n');
}

export function serialTerminalEntries(logs: SerialLogEntry[]) {
  let first = logs.length;
  let size = 0;
  while (first > 0 && size < MAX_SCREEN_BYTES) {
    const entry = logs[--first];
    if (entry.direction === 'rx' || entry.direction === 'tx') size += packetBytes(entry).length;
  }

  const entries: SerialLogEntry[] = [];
  let decode = { rx: streamDecoder(), tx: streamDecoder() };
  for (let i = first; i < logs.length; i++) {
    const entry = logs[i];
    if (i > first && logs[i - 1].sequence + 1 < entry.sequence) {
      entries.push({ sequence: entry.sequence - 1, timestamp: '', direction: 'sys', data: '…' });
      decode = { rx: streamDecoder(), tx: streamDecoder() };
    }
    const direction = entry.direction;
    if (direction !== 'rx' && direction !== 'tx') continue;
    const data = packetText(decode[direction](packetBytes(entry)));
    if (data) entries.push({ ...entry, data });
  }
  return entries;
}
