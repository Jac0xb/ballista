/**
 * URL query parameters for deep links and automated screenshots (pure, DOM-free so it is testable):
 *
 * - `?template=<id>` opens a library template (e.g. `?template=jupiter-oracle-swap`).
 * - `?theme=light` / `?theme=dark` overrides the saved theme for this page load.
 */

export type ThemeName = 'light' | 'dark';

function params(search: string | URLSearchParams | undefined): URLSearchParams {
  if (search instanceof URLSearchParams) return search;
  return new URLSearchParams(search ?? '');
}

/** The requested template id, if any (trimmed; empty values ignored). */
export function templateFromQuery(search: string | URLSearchParams | undefined): string | undefined {
  const id = params(search).get('template')?.trim();
  return id ? id : undefined;
}

/** The requested theme, if it is exactly `light` or `dark` (case-insensitive). */
export function themeFromQuery(search: string | URLSearchParams | undefined): ThemeName | undefined {
  const t = params(search).get('theme')?.trim().toLowerCase();
  return t === 'light' || t === 'dark' ? t : undefined;
}

/** Current page query string, or `''` outside a browser. */
export function currentSearch(): string {
  return typeof location !== 'undefined' ? location.search : '';
}
