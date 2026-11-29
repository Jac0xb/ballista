// Minimal Node typings for the test suite (Studio has no @types/node dependency).
declare module 'node:child_process' {
  export function execFileSync(
    file: string,
    args: readonly string[],
    options?: { input?: string; encoding?: 'utf8'; cwd?: string; stdio?: unknown },
  ): string;
}
declare module 'node:fs' {
  export function mkdirSync(path: string, options?: { recursive?: boolean }): void;
  export function writeFileSync(path: string, data: string): void;
  export function rmSync(path: string, options?: { recursive?: boolean; force?: boolean }): void;
}
