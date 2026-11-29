/** Shared application context passed to every UI module. */

import type { CompileResult } from '../graph/compiler.js';
import type { NaturalLanguageReport } from '../nl/types.js';
import type { StudioEditor } from '../state/editor.js';

export interface CanvasApi {
  fitView(animate?: boolean): void;
  focusNodes(ids: string[], options?: { select?: boolean }): void;
  zoomBy(factor: number): void;
  setZoom(z: number): void;
  getZoom(): number;
  /** World coordinates at the visible viewport center. */
  viewportCenter(): { x: number; y: number };
  clientToWorld(clientX: number, clientY: number): { x: number; y: number };
}

export interface Derived {
  version: number;
  compile: CompileResult;
  report: NaturalLanguageReport;
  /** Node ids flagged by CRITICAL warnings. */
  criticalNodes: Set<string>;
  /** Node ids flagged by HIGH / MEDIUM warnings. */
  warnNodes: Map<string, string[]>;
  errorNodes: Map<string, string[]>;
  compileWarnNodes: Map<string, string[]>;
}

export type DerivedListener = (d: Derived) => void;

export interface AppContext {
  editor: StudioEditor;
  canvas: CanvasApi;
  derived(): Derived;
  onDerived(fn: DerivedListener): void;
  /** Forces derived recomputation now (bypassing the debounce). */
  refreshDerived(): void;
  setRightTab(tab: RightTab): void;
}

export type RightTab = 'signing' | 'decode' | 'sdk' | 'bytecode';
