/** Small pure-TS syntax highlighter for generated TypeScript (keywords, strings, numbers, comments). */

export type TokenKind = 'kw' | 'str' | 'num' | 'com' | 'fn' | 'type' | 'sdk' | 'punc' | 'prop' | 'text' | 'tpl';

const KEYWORDS = new Set(
  'import export from const let var function return if else for while of in new await async as type interface extends implements class true false null undefined void typeof keyof readonly default throw try catch finally switch case break continue this'.split(
    ' ',
  ),
);
const SDK = new Set(['expression', 'step', 'account', 'input', 'template', 'program', 'cpi', 'require', 'invoke', 'guard', 'forEach', 'repeat', 'ifElse', 'emit', 'literal', 'encoded', 'build', 'compile', 'defineTemplate', 'TemplateBuilder', 'pda', 'postCondition', 'lighthouse']);

export interface Token {
  kind: TokenKind;
  text: string;
}

/** Tokenizes TypeScript source into a flat list (newlines stay inside `text` tokens). */
export function tokenizeTs(src: string): Token[] {
  const out: Token[] = [];
  let i = 0;
  const n = src.length;
  const push = (kind: TokenKind, text: string) => {
    const last = out[out.length - 1];
    if (last && last.kind === kind && (kind === 'text' || kind === 'punc')) last.text += text;
    else out.push({ kind, text });
  };
  while (i < n) {
    const ch = src[i]!;
    const next = src[i + 1];
    if (ch === '/' && next === '/') {
      let j = src.indexOf('\n', i);
      if (j < 0) j = n;
      push('com', src.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '/' && next === '*') {
      let j = src.indexOf('*/', i + 2);
      j = j < 0 ? n : j + 2;
      push('com', src.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === '`') {
      let j = i + 1;
      while (j < n && src[j] !== ch) {
        if (src[j] === '\\') j += 1;
        if (ch !== '`' && src[j] === '\n') break;
        j += 1;
      }
      j = Math.min(n, j + 1);
      push(ch === '`' ? 'tpl' : 'str', src.slice(i, j));
      i = j;
      continue;
    }
    if (/[0-9]/.test(ch) || (ch === '.' && next !== undefined && /[0-9]/.test(next))) {
      const m = /^(0x[0-9a-fA-F_]+n?|0b[01_]+n?|[0-9][0-9_]*(\.[0-9_]+)?([eE][+-]?[0-9]+)?n?)/.exec(src.slice(i, i + 80));
      const t = m?.[0] ?? ch;
      push('num', t);
      i += t.length;
      continue;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      let j = i + 1;
      while (j < n && /[A-Za-z0-9_$]/.test(src[j]!)) j += 1;
      const word = src.slice(i, j);
      let k = j;
      while (k < n && src[k] === ' ') k += 1;
      const prev = out[out.length - 1];
      const afterDot = prev?.text.endsWith('.') ?? false;
      let kind: TokenKind = 'text';
      if (KEYWORDS.has(word) && !afterDot) kind = 'kw';
      else if (SDK.has(word)) kind = 'sdk';
      else if (src[k] === '(') kind = 'fn';
      else if (/^[A-Z]/.test(word)) kind = 'type';
      else if (afterDot) kind = 'prop';
      else if (src[k] === ':' && src[k + 1] !== ':') kind = 'prop';
      push(kind, word);
      i = j;
      continue;
    }
    if ('{}()[];,.:=<>+-*/%!&|?^~@'.includes(ch)) {
      push('punc', ch);
      i += 1;
      continue;
    }
    push('text', ch);
    i += 1;
  }
  return out;
}

/** Renders highlighted source as an array of line elements (`<div class="code-line">`). */
export function highlightLines(src: string): HTMLElement[] {
  const lines: HTMLElement[] = [];
  let cur = document.createElement('div');
  cur.className = 'code-line';
  const flush = () => {
    if (!cur.firstChild) cur.append('​');
    lines.push(cur);
    cur = document.createElement('div');
    cur.className = 'code-line';
  };
  for (const tok of tokenizeTs(src)) {
    const parts = tok.text.split('\n');
    parts.forEach((p, idx) => {
      if (idx > 0) flush();
      if (!p) return;
      if (tok.kind === 'text') cur.append(p);
      else {
        const span = document.createElement('span');
        span.className = `tk-${tok.kind}`;
        span.textContent = p;
        cur.append(span);
      }
    });
  }
  flush();
  return lines;
}
