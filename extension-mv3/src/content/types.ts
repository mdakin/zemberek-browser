import type { WasmSpanIssue } from "../wasm/zemberek-client";

export interface TextNodeSlice {
  node: Text;
  startUtf16: number;
  endUtf16: number;
}

export interface ResolvedIssue {
  issue: WasmSpanIssue;
  range: Range | null;
}

export interface LastAutoCorrection {
  wordStart: number;
  originalWord: string;
  convertedWord: string;
  boundaryChar: string;
  caretAfter: number;
}

export interface RecentAutoPair {
  originalLower: string;
  convertedLower: string;
}

export interface TrackedEditor {
  el: HTMLElement;
  kind: "contenteditable" | "textcontrol";
  origSpellcheckAttr: string | null;
  mutatingSpellcheckInTurn: boolean;
  suppressedDescendants: Set<Element>;
  lastSkippedNonTurkish: boolean;
  lastSkippedCode: boolean;
  skippedOversized: boolean;
  hasExcludedSubtrees: boolean;
  lastHash: number;
  lastObservedTextLen: number;
  lastInputAt: number;
  activeWordRange: [number, number] | null;
  graceTimer: number | null;
  debounceTimer: number | null;
  activeReqId: number;
  applyingAutoType: boolean;
  lastAutoCorrection: LastAutoCorrection | null;
  rejectedAutoWords: Set<string>;
  recentAutoPairs: RecentAutoPair[];
  textCacheDirty: boolean;
  cachedText: string;
  cachedSlices: TextNodeSlice[];
  issues: ResolvedIssue[];
  mutationObserver: MutationObserver | null;
  attrObserver: MutationObserver | null;
  resizeObserver: ResizeObserver | null;
  listenerAbort: AbortController;
  mirrorHost: HTMLDivElement | null;
  mirrorContent: HTMLDivElement | null;
}

export const BOUNDARY_DEBOUNCE_MS = 35;
export const PROGRAMMATIC_DEBOUNCE_MS = 120;
export const MID_WORD_DEBOUNCE_MS = 750;
export const HOVER_DWELL_MS = 180;
export const HOVER_HIDE_DELAY_MS = 850;
export const ACTIVE_WORD_GRACE_MS = 2_000;
export const TYPING_HOVER_LOCK_MS = 600;

export const WORD_CHAR_RE = /[\p{L}\p{N}'’´`-]/u;
export const BOUNDARY_COMMIT_CHAR_RE = /[\s.,;:!?…)\]}>"”»/\\—–]/u;
export const INLINE_AUTOTYPE_BOUNDARY_RE = /^[ \u00A0.,;:?!]$/;
