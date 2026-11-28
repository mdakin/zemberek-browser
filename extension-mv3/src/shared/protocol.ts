import type {
  CircumflexOption,
  TokenDisambiguation,
  WasmSpanIssue,
} from "../wasm/zemberek-client";

export type EngineProfile = "studio" | "lite";

export interface ExtensionSettings {
  enabled: boolean;
  engineProfile: EngineProfile;
  circumflexMode: CircumflexOption;
  ignoreNonTurkish: boolean;
  suppressNativeSpellcheck: boolean;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  enabled: true,
  engineProfile: "studio",
  circumflexMode: "disambiguation",
  ignoreNonTurkish: true,
  suppressNativeSpellcheck: true,
};

export const CHECK_PORT_NAME = "zmbk-check";

/** Shared input, storage, worker, and DOM safety bounds across MV3 surfaces. */
export const LIMITS = {
  SIDE_PANEL_MAX_CHARS: 20_000,
  SIDE_PANEL_ANALYZE_MAX_CHARS: 1_500,
  SIDE_PANEL_MAX_ANALYZE_TOKENS: 200,
  SIDE_PANEL_MAX_ISSUE_ROWS: 250,
  POPUP_MAX_CHARS: 5_000,
  DRAFT_STORAGE_MAX_CHARS: 20_000,
  DRAFT_SAVE_DEBOUNCE_MS: 400,
  LIVE_EDITOR_MAX_CHARS: 15_000,
  LIVE_MIRROR_TEXTAREA_MAX_CHARS: 5_000,
  LIVE_MAX_HIGHLIGHTS_PER_EDITOR: 300,
  CONTEXT_MENU_MAX_CHARS: 10_000,
  CUSTOM_WORD_MAX_CHARS: 64,
  CUSTOM_DICT_MAX_WORDS: 10_000,
  WORKER_MAX_TEXT_CHARS: 25_000,
  WORKER_CHUNK_MAX_CHARS: 10_000,
} as const;

export interface PortCheckRequest {
  type: "CHECK_PARAGRAPH";
  reqId: number;
  paragraphHash: number;
  text: string;
}

export interface PortAnalyzeRequest {
  type: "ANALYZE_TOKEN";
  reqId: number;
  text: string;
}

export interface PortNormalizeRequest {
  type: "NORMALIZE_TEXT";
  reqId: number;
  text: string;
}

export type ContentPortRequest =
  | PortCheckRequest
  | PortAnalyzeRequest
  | PortNormalizeRequest;

export interface PortCheckResponse {
  type: "CHECK_RESULT";
  reqId: number;
  paragraphHash: number;
  issues: WasmSpanIssue[];
  elapsedMs: number;
  skippedNonTurkish?: boolean;
}

export interface PortAnalyzeResponse {
  type: "ANALYZE_RESULT";
  reqId: number;
  tokens: TokenDisambiguation[];
}

export interface PortNormalizeResponse {
  type: "NORMALIZE_RESULT";
  reqId: number;
  result: string;
}

export interface PortErrorResponse {
  type: "ERROR_RESULT";
  reqId: number;
  error: string;
}

export type ContentPortResponse =
  | PortCheckResponse
  | PortAnalyzeResponse
  | PortNormalizeResponse
  | PortErrorResponse;

export interface WorkerStats {
  activePortCount: number;
  wasmMemoryBytes: number;
  capabilities: number;
  engineProfile: EngineProfile;
  userWordCount: number;
}

/** Fast deterministic 32-bit FNV-1a hash for skipping unchanged paragraphs on the client. */
export function fnv1a32(str: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}
