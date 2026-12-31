import type {
  CircumflexOption,
  TokenDisambiguation,
  WasmSpanIssue,
} from "../wasm/zemberek-client";

export type FieldScope = "prose" | "all-inputs" | "manual";
export type AutoTypingMode = "off" | "deasciify" | "deasciify-and-typos";
export type UiLanguageOption = "auto" | "tr" | "en";
export type ResolvedUiLanguage = "tr" | "en";

export interface ExtensionSettings {
  enabled: boolean;
  circumflexMode: CircumflexOption;
  autoTypingMode: AutoTypingMode;
  ignoreNonTurkish: boolean;
  suppressNativeSpellcheck: boolean;
  fieldScope: FieldScope;
  disabledDomains: string[];
  showCharBar: boolean;
  uiLanguage: UiLanguageOption;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  enabled: true,
  circumflexMode: "disambiguation",
  autoTypingMode: "off",
  ignoreNonTurkish: true,
  suppressNativeSpellcheck: true,
  fieldScope: "prose",
  disabledDomains: [],
  showCharBar: false,
  uiLanguage: "auto",
};

export const CHECK_PORT_NAME = "zmbk-check";
export const SIDEPANEL_PENDING_INSPECT_KEY = "zmbk_sidepanel_inspect";

export interface PendingSidePanelInspect {
  id: number;
  text: string;
}

/** Shared input, storage, worker, and DOM safety bounds across MV3 surfaces. */
export const LIMITS = {
  SIDE_PANEL_MAX_CHARS: 100_000,
  SIDE_PANEL_ANALYZE_MAX_CHARS: 10_000,
  SIDE_PANEL_MAX_ANALYZE_TOKENS: 1_500,
  SIDE_PANEL_ANALYZE_PAGE_SIZE: 300,
  SIDE_PANEL_ISSUE_PAGE_SIZE: 500,
  POPUP_MAX_CHARS: 15_000,
  DRAFT_STORAGE_MAX_CHARS: 100_000,
  DRAFT_SAVE_DEBOUNCE_MS: 400,
  LIVE_EDITOR_MAX_CHARS: 40_000,
  LIVE_MIRROR_TEXTAREA_MAX_CHARS: 25_000,
  LIVE_MAX_HIGHLIGHTS_CSS: 800,
  LIVE_MAX_HIGHLIGHTS_MIRROR: 500,
  CONTEXT_MENU_MAX_CHARS: 50_000,
  CUSTOM_WORD_MAX_CHARS: 64,
  CUSTOM_DICT_MAX_WORDS: 10_000,
  DISABLED_DOMAINS_MAX: 150,
  DOMAIN_MAX_CHARS: 128,
  MIN_INPUT_WIDTH_PX: 160,
  MIN_EDITOR_WIDTH_PX: 120,
  MIN_EDITOR_HEIGHT_PX: 16,
  WORKER_MAX_TEXT_CHARS: 100_000,
  WORKER_CHUNK_MAX_CHARS: 10_000,
  WORKER_ANALYZE_CHUNK_MAX_CHARS: 1_200,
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

export interface PortAutoTypeRequest {
  type: "AUTOTYPE_WORD";
  reqId: number;
  mode: AutoTypingMode;
  sentencePrefix: string;
  rawWord: string;
}

export type ContentPortRequest =
  | PortCheckRequest
  | PortAnalyzeRequest
  | PortNormalizeRequest
  | PortAutoTypeRequest;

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

export interface PortAutoTypeResponse {
  type: "AUTOTYPE_RESULT";
  reqId: number;
  replacement: string | null;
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
  | PortAutoTypeResponse
  | PortErrorResponse;

export interface WorkerStats {
  activePortCount: number;
  wasmMemoryBytes: number;
  capabilities: number;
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
