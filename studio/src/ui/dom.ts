/** Tiny vanilla DOM helpers shared by every Ballista Studio UI module. */

export type Child = Node | string | number | false | null | undefined | Child[];

export interface Props {
  [key: string]: unknown;
  class?: string | (string | false | null | undefined)[];
  style?: string | Partial<Record<string, string>>;
  dataset?: Record<string, string>;
}

function appendChildren(el: Node, children: Child[]): void {
  for (const c of children) {
    if (c === null || c === undefined || c === false) continue;
    if (Array.isArray(c)) appendChildren(el, c);
    else if (c instanceof Node) el.appendChild(c);
    else el.appendChild(document.createTextNode(String(c)));
  }
}

function applyProps(el: Element, props: Props | undefined): void {
  if (!props) return;
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === 'class') {
      const cls = Array.isArray(value) ? value.filter(Boolean).join(' ') : String(value);
      if (cls) el.setAttribute('class', cls);
    } else if (key === 'style') {
      if (typeof value === 'string') el.setAttribute('style', value);
      else for (const [k, v] of Object.entries(value as Record<string, string>)) if (v !== undefined) (el as HTMLElement).style.setProperty(k, v);
    } else if (key === 'dataset') {
      for (const [k, v] of Object.entries(value as Record<string, string>)) (el as HTMLElement).dataset[k] = v;
    } else if (key.startsWith('on') && typeof value === 'function') {
      el.addEventListener(key.slice(2).toLowerCase(), value as EventListener);
    } else if (key === 'value' && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement)) {
      el.value = String(value);
    } else if (key === 'checked' && el instanceof HTMLInputElement) {
      el.checked = Boolean(value);
    } else if (key === 'disabled' || key === 'readonly' || key === 'selected' || key === 'open' || key === 'draggable' || key === 'spellcheck' || key === 'multiple') {
      if (key === 'draggable' || key === 'spellcheck') el.setAttribute(key, value ? 'true' : 'false');
      else if (value) el.setAttribute(key, '');
    } else if (value === true) {
      el.setAttribute(key, '');
    } else {
      el.setAttribute(key, String(value));
    }
  }
}

/** Hyperscript element builder: `h('div', { class: 'x', onClick }, child, …)`. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props?: Props | null, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  applyProps(el, props ?? undefined);
  appendChildren(el, children);
  return el;
}

const SVG_NS = 'http://www.w3.org/2000/svg';

export function s<K extends keyof SVGElementTagNameMap>(tag: K, props?: Props | null, ...children: Child[]): SVGElementTagNameMap[K] {
  const el = document.createElementNS(SVG_NS, tag);
  applyProps(el, props ?? undefined);
  appendChildren(el, children);
  return el;
}

/** Parses a trusted, static SVG markup string into an element. */
export function svgFromString(markup: string): SVGSVGElement {
  const tpl = document.createElement('template');
  tpl.innerHTML = markup.trim();
  return tpl.content.firstElementChild as SVGSVGElement;
}

export function clear(el: Element): void {
  while (el.firstChild) el.removeChild(el.firstChild);
}

export function replaceChildren(el: Element, ...children: Child[]): void {
  clear(el);
  appendChildren(el, children);
}

export function debounce<A extends unknown[]>(fn: (...args: A) => void, ms: number): ((...args: A) => void) & { flush: () => void; cancel: () => void } {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let pending: A | undefined;
  const run = (...args: A) => {
    pending = args;
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = undefined;
      const a = pending;
      pending = undefined;
      if (a) fn(...a);
    }, ms);
  };
  run.flush = () => {
    if (timer) clearTimeout(timer);
    timer = undefined;
    const a = pending;
    pending = undefined;
    if (a) fn(...a);
  };
  run.cancel = () => {
    if (timer) clearTimeout(timer);
    timer = undefined;
    pending = undefined;
  };
  return run;
}

/** Coalesces many calls into one per animation frame. */
export function rafThrottle(fn: () => void): () => void {
  let scheduled = false;
  return () => {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      scheduled = false;
      fn();
    });
  };
}

export const storage = {
  get(key: string): string | null {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key: string, value: string): void {
    try {
      window.localStorage.setItem(key, value);
    } catch {
      /* file:// or privacy mode */
    }
  },
};

export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    /* fall through */
  }
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}

export function downloadBlob(name: string, data: string | Uint8Array, type = 'application/octet-stream'): void {
  const blob = new Blob([typeof data === 'string' ? data : new Uint8Array(data)], { type });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1500);
}

export const fmtInt = (n: number): string => Math.round(n).toLocaleString('en-US');

export function shortAddr(addr: string | undefined, head = 4, tail = 4): string {
  if (!addr) return '';
  return addr.length > head + tail + 1 ? `${addr.slice(0, head)}…${addr.slice(-tail)}` : addr;
}

export function slug(text: string): string {
  return (
    text
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '') || 'template'
  );
}

export function isTypingTarget(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  if (t.isContentEditable) return true;
  const tag = t.tagName;
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true;
  if (tag === 'INPUT') {
    const type = (t as HTMLInputElement).type;
    return !['checkbox', 'radio', 'button', 'range', 'color'].includes(type);
  }
  return false;
}

/**
 * Re-renders a container while preserving the focused field (matched by `data-fkey`), its caret,
 * and scroll positions of any `[data-scroll-key]` descendants.
 */
export function renderPreserving(container: HTMLElement, build: () => Child): void {
  const active = document.activeElement;
  let fkey: string | undefined;
  let selStart: number | null = null;
  let selEnd: number | null = null;
  if (active instanceof HTMLElement && container.contains(active)) {
    fkey = active.dataset.fkey;
    if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) {
      try {
        selStart = active.selectionStart;
        selEnd = active.selectionEnd;
      } catch {
        /* number inputs throw */
      }
    }
  }
  const scrolls = new Map<string, number>();
  container.querySelectorAll<HTMLElement>('[data-scroll-key]').forEach((el) => scrolls.set(el.dataset.scrollKey!, el.scrollTop));
  const prevScope = container.firstElementChild instanceof HTMLElement ? container.firstElementChild.dataset.accScope : undefined;
  const prevDetails = new Map<string, { open: boolean; forced: boolean }>();
  container.querySelectorAll<HTMLDetailsElement>('details[data-acc-key]').forEach((el) => {
    prevDetails.set(el.dataset.accKey!, { open: el.open, forced: el.dataset.accForceOpen === 'true' });
  });
  const selfScroll = container.scrollTop;
  replaceChildren(container, build());
  const nextScope = container.firstElementChild instanceof HTMLElement ? container.firstElementChild.dataset.accScope : undefined;
  if (prevScope !== undefined && prevScope === nextScope) {
    container.querySelectorAll<HTMLDetailsElement>('details[data-acc-key]').forEach((el) => {
      const prev = prevDetails.get(el.dataset.accKey!);
      if (!prev) return;
      const nextForced = el.dataset.accForceOpen === 'true';
      if (nextForced && !prev.forced) el.open = true;
      else el.open = prev.open;
    });
  }
  container.scrollTop = selfScroll;
  container.querySelectorAll<HTMLElement>('[data-scroll-key]').forEach((el) => {
    const v = scrolls.get(el.dataset.scrollKey!);
    if (v !== undefined) el.scrollTop = v;
  });
  if (fkey) {
    const next = container.querySelector<HTMLElement>(`[data-fkey="${CSS.escape(fkey)}"]`);
    if (next) {
      next.focus({ preventScroll: true });
      if ((next instanceof HTMLInputElement || next instanceof HTMLTextAreaElement) && selStart !== null) {
        try {
          next.setSelectionRange(selStart, selEnd ?? selStart);
        } catch {
          /* ignore */
        }
      }
    }
  }
}

/**
 * Renders report prose with inline `code` and **bold** spans as DOM nodes. Everything else is
 * inserted as plain text (never parsed as HTML).
 */
export function richText(text: string | undefined): Node[] {
  const out: Node[] = [];
  if (!text) return out;
  const re = /(`[^`\n]+`|\*\*[^*\n]+\*\*)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) out.push(document.createTextNode(text.slice(last, m.index)));
    const tok = m[0];
    if (tok.startsWith('`')) {
      const c = document.createElement('code');
      c.textContent = tok.slice(1, -1);
      out.push(c);
    } else {
      const b = document.createElement('strong');
      b.append(...richText(tok.slice(2, -2)));
      out.push(b);
    }
    last = m.index + tok.length;
  }
  if (last < text.length) out.push(document.createTextNode(text.slice(last)));
  return out;
}

/** Plain-text version of report prose (for title attributes / copy). */
export function plainText(text: string | undefined): string {
  return (text ?? '').replace(/`([^`\n]+)`/g, '$1').replace(/\*\*([^*\n]+)\*\*/g, '$1');
}
