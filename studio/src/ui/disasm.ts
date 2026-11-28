/** Parses the canonical deterministic disassembly into sectioned, clickable lines. */

export interface DisasmLine {
  text: string;
  section: string;
  pc?: number;
  kind: 'comment' | 'section' | 'code' | 'entry';
}

export function parseDisassembly(text: string | undefined): { lines: DisasmLine[]; byPc: Map<number, string> } {
  const lines: DisasmLine[] = [];
  const byPc = new Map<number, string>();
  let section = 'HEADER';
  for (const raw of (text ?? '').split('\n')) {
    if (raw === '' && lines.length && lines[lines.length - 1]!.text === '') continue;
    if (raw.startsWith(';')) {
      lines.push({ text: raw, section: 'HEADER', kind: 'comment' });
      continue;
    }
    const sec = /^([A-Z_]+):\s*$/.exec(raw);
    if (sec) {
      section = sec[1]!;
      lines.push({ text: raw, section, kind: 'section' });
      continue;
    }
    if (section === 'CODE') {
      const m = /^\s*(\d{1,5}):\s?(.*)$/.exec(raw);
      if (m) {
        const pc = Number(m[1]);
        byPc.set(pc, m[2]!.trim());
        lines.push({ text: raw, section, pc, kind: 'code' });
        continue;
      }
    }
    lines.push({ text: raw, section, kind: 'entry' });
  }
  while (lines.length && lines[lines.length - 1]!.text === '') lines.pop();
  return { lines, byPc };
}
