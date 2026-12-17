interface TermSpan {
  text: string;
  fg?: string;
  bold?: boolean;
}

const ANSI_COLORS: Record<number, string> = {
  30: '#64748b',
  31: '#f87171',
  32: '#4ade80',
  33: '#facc15',
  34: '#60a5fa',
  35: '#c084fc',
  36: '#22d3ee',
  37: '#e2e8f0',
  90: '#94a3b8',
  91: '#fca5a5',
  92: '#86efac',
  93: '#fde047',
  94: '#93c5fd',
  95: '#d8b4fe',
  96: '#67e8f9',
  97: '#ffffff',
};

const MAX_RENDER_LINES = 500;
// Bound padding from untrusted cursor position commands.
const MAX_CURSOR_COLUMN = 4096;

interface TermCell {
  ch: string;
  fg?: string;
  bold?: boolean;
}

/** Parses PTY output including ANSI SGR colors, CR line overwrite, BS, and screen clear. */
export function parseTerminalScreen(raw: string): TermSpan[][] {
  let lines: TermCell[][] = [[]];
  let row = 0;
  let col = 0;
  let fg: string | undefined;
  let bold = false;

  const ensureRow = (r: number) => {
    while (lines.length <= r) lines.push([]);
  };

  const putChar = (ch: string) => {
    ensureRow(row);
    const line = lines[row];
    while (line.length < col) line.push({ ch: ' ' });
    line[col] = { ch, fg, bold };
    col += 1;
  };

  let i = 0;
  while (i < raw.length) {
    const ch = raw[i];

    // Escape sequences
    if (ch === '\x1b') {
      const next = raw[i + 1];
      if (next === '[') {
        // CSI sequence: \x1b[ ... <final byte 0x40..0x7E>
        let j = i + 2;
        while (j < raw.length) {
          const code = raw.charCodeAt(j);
          if (code >= 0x40 && code <= 0x7e) {
            break;
          }
          j += 1;
        }
        const params = raw.slice(i + 2, j);
        const cmd = raw[j] ?? '';
        if (cmd === 'm') {
          const parts = params === '' ? [0] : params.split(';').map((p) => Number(p) || 0);
          for (const code of parts) {
            if (code === 0) {
              fg = undefined;
              bold = false;
            } else if (code === 1) {
              bold = true;
            } else if (code === 22) {
              bold = false;
            } else if (code === 39) {
              fg = undefined;
            } else if (ANSI_COLORS[code]) {
              fg = ANSI_COLORS[code];
            }
          }
        } else if (cmd === 'K') {
          ensureRow(row);
          if (params === '' || params === '0') {
            lines[row].splice(col);
          } else if (params === '2') {
            lines[row] = [];
            col = 0;
          }
        } else if (cmd === 'J' && (params === '2' || params === '3')) {
          lines = [[]];
          row = 0;
          col = 0;
        } else if (cmd === 'H' && (params === '' || params === '1;1')) {
          row = 0;
          col = 0;
        } else if (cmd === 'G') {
          const targetCol = Math.max(0, (Number(params) || 1) - 1);
          col = Math.min(targetCol, MAX_CURSOR_COLUMN);
        } else if (cmd === 'C') {
          const distance = Math.max(1, Number(params) || 1);
          if (col < MAX_CURSOR_COLUMN) col = Math.min(col + distance, MAX_CURSOR_COLUMN);
        } else if (cmd === 'D') {
          col = Math.max(0, col - Math.max(1, Number(params) || 1));
        }
        i = j + 1;
        continue;
      }
      if (next === ']') {
        // OSC sequence: terminated by \x07 (BEL) or \x1b\\ (ST)
        let j = i + 2;
        while (j < raw.length) {
          if (raw[j] === '\n' || raw[j] === '\r') break;
          if (raw[j] === '\x07') {
            j += 1;
            break;
          }
          if (raw[j] === '\x1b' && raw[j + 1] === '\\') {
            j += 2;
            break;
          }
          j += 1;
        }
        i = j;
        continue;
      }
      if (next === '(' || next === ')') {
        i += 3;
        continue;
      }
      i += 2;
      continue;
    }

    if (ch === '\r') {
      col = 0;
      i += 1;
      continue;
    }

    if (ch === '\n') {
      row += 1;
      col = 0;
      ensureRow(row);
      if (lines.length > MAX_RENDER_LINES + 100) {
        const drop = lines.length - MAX_RENDER_LINES;
        lines.splice(0, drop);
        row = Math.max(0, row - drop);
      }
      i += 1;
      continue;
    }

    if (ch === '\x08') {
      col = Math.max(0, col - 1);
      i += 1;
      continue;
    }

    if (ch === '\x07') {
      i += 1;
      continue;
    }

    if (ch === '\t') {
      const spaces = 4 - (col % 4);
      for (let s = 0; s < spaces; s += 1) putChar(' ');
      i += 1;
      continue;
    }

    const code = ch.charCodeAt(0);
    if (code >= 0x20 || ch === '\u00a0') {
      putChar(ch);
    }
    i += 1;
  }

  const visible = lines.slice(-MAX_RENDER_LINES);
  return visible.map((cells) => {
    const spans: TermSpan[] = [];
    for (const { ch, fg, bold } of cells) {
      const last = spans[spans.length - 1];
      if (last && fg === last.fg && bold === last.bold) {
        last.text += ch;
      } else {
        spans.push({ text: ch, fg, bold });
      }
    }
    return spans;
  });
}
