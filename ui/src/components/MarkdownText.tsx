import React, { useState } from 'react';
import { Check, Copy, WrapText } from 'lucide-react';

import { getT, type Lang } from '../i18n';

interface MarkdownTextProps {
  content: string;
  uiLang?: Lang;
  highlight?: string;
}

export function highlightMatches(text: string, query?: string): React.ReactNode {
  if (!query) return text;
  const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return text.split(new RegExp('(' + escaped + ')', 'gi')).map((part, i) =>
    i % 2 ? <mark key={i} className="rounded-sm bg-amber-300 text-slate-950">{part}</mark> : part,
  );
}

const TEXT_LIKE_LANGUAGES = new Set([
  'text',
  'txt',
  'plain',
  'plaintext',
  'md',
  'markdown',
  'log',
  'output',
  'console',
]);

export const MarkdownText: React.FC<MarkdownTextProps> = ({ content, uiLang = 'en', highlight }) => {
  // Split fenced code blocks ```lang ... ```
  const parts = content.split(/(```[\s\S]*?```)/g);

  return (
    <div className="min-w-0 max-w-full space-y-2 text-sm leading-relaxed break-words [overflow-wrap:anywhere]">
      {parts.map((part, idx) => {
        if (part.startsWith('```') && part.endsWith('```')) {
          const inner = part.slice(3, -3);
          const firstNewline = inner.indexOf('\n');
          const lang = firstNewline >= 0 ? inner.slice(0, firstNewline).trim() : 'text';
          const code = firstNewline >= 0 ? inner.slice(firstNewline + 1) : inner;
          return <CodeBlock key={idx} lang={lang || 'text'} code={code} uiLang={uiLang} highlight={highlight} />;
        }

        if (!part.trim()) return null;

        return (
          <div key={idx} className="min-w-0 space-y-1.5">
            {renderTextWithBlockquotes(part, highlight)}
          </div>
        );
      })}
    </div>
  );
};

function renderTextWithBlockquotes(text: string, highlight?: string): React.ReactNode[] {
  const lines = text.split('\n');
  const blocks: Array<{ kind: 'quote' | 'text'; lines: string[] }> = [];

  for (const line of lines) {
    const isQuote = /^\s*>\s?/.test(line);
    const kind = isQuote ? 'quote' : 'text';
    const cleaned = isQuote ? line.replace(/^\s*>\s?/, '') : line;
    const prev = blocks[blocks.length - 1];
    if (prev && prev.kind === kind) {
      prev.lines.push(cleaned);
    } else {
      blocks.push({ kind, lines: [cleaned] });
    }
  }

  return blocks.map((block, idx) => {
    const joined = block.lines.join('\n');
    if (block.kind === 'quote') {
      return (
        <blockquote
          key={idx}
          className="min-w-0 border-l-2 border-sky-400/70 bg-slate-900/55 rounded-r-lg pl-2.5 pr-2 py-1 text-xs text-slate-300 whitespace-pre-wrap [overflow-wrap:anywhere]"
        >
          {renderInlineSegments(joined, highlight)}
        </blockquote>
      );
    }
    if (!joined.trim() && blocks.length > 1) return null;
    return (
      <div key={idx} className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
        {renderInlineSegments(joined, highlight)}
      </div>
    );
  });
}

const CodeBlock: React.FC<{ lang: string; code: string; uiLang: Lang; highlight?: string }> = ({
  lang,
  code,
  uiLang,
  highlight,
}) => {
  const t = getT(uiLang);
  const [copied, setCopied] = useState(false);
  const [wrapped, setWrapped] = useState(() =>
    TEXT_LIKE_LANGUAGES.has(lang.trim().toLowerCase()),
  );

  const handleCopy = () => {
    void navigator.clipboard?.writeText(code).catch(() => {});
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  return (
    <div className="min-w-0 max-w-full rounded-lg border border-slate-700/80 bg-slate-950/90 overflow-hidden my-1">
      <div className="flex items-center justify-between gap-2 px-3 py-1.5 bg-slate-900/90 border-b border-slate-800 text-xs text-slate-400">
        <span className="font-mono truncate">{lang}</span>
        <div className="flex items-center gap-2.5 shrink-0">
          <button
            type="button"
            onClick={() => setWrapped((prev) => !prev)}
            className={`inline-flex items-center gap-1 transition-colors cursor-pointer ${
              wrapped ? 'text-sky-300' : 'hover:text-slate-200'
            }`}
          >
            <WrapText className="w-3.5 h-3.5" />
            <span>{t.wrapLinesBtn}</span>
          </button>
          <button
            type="button"
            onClick={handleCopy}
            className="inline-flex items-center gap-1 hover:text-slate-200 transition-colors cursor-pointer"
          >
            {copied ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" />
            ) : (
              <Copy className="w-3.5 h-3.5" />
            )}
            <span>{copied ? t.copied : t.copy}</span>
          </button>
        </div>
      </div>
      <pre
        className={`p-3 text-xs font-mono text-slate-200 leading-relaxed ${
          wrapped ? 'whitespace-pre-wrap [overflow-wrap:anywhere]' : 'overflow-x-auto'
        }`}
      >
        <code>{highlightMatches(code, highlight)}</code>
      </pre>
    </div>
  );
};

function renderInlineSegments(text: string, highlight?: string): React.ReactNode[] {
  // Highlight inline `code`, **bold**, and @mentions
  const tokens = text.split(/(`[^`]+`|\*\*[^*]+\*\*|@[A-Za-z0-9_\u4e00-\u9fa5-]+)/g);
  return tokens.map((tok, i) => {
    if (tok.startsWith('`') && tok.endsWith('`') && tok.length >= 2) {
      return (
        <code
          key={i}
          className="px-1.5 py-0.5 rounded bg-slate-800 text-amber-300 font-mono text-xs [overflow-wrap:anywhere]"
        >
          {highlightMatches(tok.slice(1, -1), highlight)}
        </code>
      );
    }
    if (tok.startsWith('**') && tok.endsWith('**') && tok.length >= 4) {
      return (
        <strong key={i} className="font-semibold text-white">
          {highlightMatches(tok.slice(2, -2), highlight)}
        </strong>
      );
    }
    if (tok.startsWith('@') && tok.length > 1) {
      return (
        <span
          key={i}
          className="px-1 py-0.5 rounded bg-blue-500/20 text-blue-300 font-medium"
        >
          {highlightMatches(tok, highlight)}
        </span>
      );
    }
    return <React.Fragment key={i}>{highlightMatches(tok, highlight)}</React.Fragment>;
  });
}
