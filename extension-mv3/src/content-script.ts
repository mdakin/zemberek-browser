import {
  CANDIDATE_SELECTOR,
  findEditableRoot,
  findSafeManualEditableRoot,
  isEligibleEditableRoot,
  isLiveCheckingAllowed,
  isSafeManualCommandTarget,
  looksLikeRawCodeOrStructuredData,
  markInputAsPasswordPermanent,
  recordPasswordInputsInSubtree,
} from "./content/eligibility";
import { hitTestEditorIssue, scheduleHighlightFlush } from "./content/highlights";
import {
  addSessionIgnoredSurface,
  cancelPendingHoverDwell,
  cancelPendingHoverHide,
  getActiveCardEditor,
  hideSuggestionCard,
  isActiveCardResolved,
  isEventInsidePopover,
  isPopoverOpen,
  isSessionIgnoredSurface,
  openSuggestionCard,
  scheduleHoverCardHide,
  scheduleHoverCardOpen,
  showInPageToast,
  type PopoverBridge,
} from "./content/popover-card";
import {
  restoreElementNativeSpellcheck,
  shouldSuppressNativeForEditor,
  suppressEditorDescendantSpellcheck,
  syncNativeSpellcheckState,
} from "./content/spellcheck-guard";
import {
  createDomRangeForUtf16Span,
  getActiveSelectionTextInPage,
  getDeepActiveElement,
  getWordSpanAroundOffset,
  hasStaleContentEditableRange,
  isEditorFocused,
  pruneAndShiftIssuesOnInput,
  rebindContentEditableIssueRanges,
  rebuildEditorTextCache,
  replaceActiveSelectionInPage,
  replaceContentEditableRange,
  replaceTextControlSpan,
  resolveEditorCaretUtf16,
  shouldUseMirrorForTextControl,
} from "./content/text-map";
import {
  ACTIVE_WORD_GRACE_MS,
  BOUNDARY_COMMIT_CHAR_RE,
  BOUNDARY_DEBOUNCE_MS,
  INLINE_AUTOTYPE_BOUNDARY_RE,
  MID_WORD_DEBOUNCE_MS,
  PROGRAMMATIC_DEBOUNCE_MS,
  TYPING_HOVER_LOCK_MS,
  type TrackedEditor,
} from "./content/types";
import { resolveUiLanguage, t } from "./shared/i18n";
import { classifyTextOrthography, hasTurkishDiacritics } from "./shared/language-gate";
import {
  CHECK_PORT_NAME,
  DEFAULT_SETTINGS,
  fnv1a32,
  LIMITS,
  type AutoTypingMode,
  type ContentPortResponse,
  type ExtensionSettings,
  type PortCheckResponse,
} from "./shared/protocol";
import { SETTINGS_KEY, isDomainInDisabledList, loadSettings, parseSettings } from "./shared/storage";
import type { TokenDisambiguation } from "./wasm/zemberek-client";

const CONTEXT_MENU_HOVER_LOCK_MS = 800;

const trackedEditors = new Map<HTMLElement, TrackedEditor>();
let clientSettings: ExtensionSettings = { ...DEFAULT_SETTINGS };
let isImeComposing = false;
let lastContextMenuAt = 0;

const requestFlush = (): void => scheduleHighlightFlush(trackedEditors, gcDisconnectedEditors);

// ============================================================================
// Optional Client-Side Non-Turkish Fast Gate (`LanguageDetector` + `chrome.i18n`)
// ============================================================================

interface BuiltInLanguageDetector {
  detect(input: string): Promise<Array<{ detectedLanguage: string; confidence: number }>>;
}
let webLanguageDetector: BuiltInLanguageDetector | null = null;
let webDetectorInitAttempted = false;

function tryInitWebLanguageDetectorOnUserGesture(): void {
  if (webDetectorInitAttempted) return;
  const ldGlobal = (globalThis as Record<string, any>).LanguageDetector;
  if (!ldGlobal || typeof ldGlobal.availability !== "function") {
    webDetectorInitAttempted = true;
    return;
  }
  webDetectorInitAttempted = true;
  void (async () => {
    try {
      if ((await ldGlobal.availability()) === "available") {
        webLanguageDetector = await ldGlobal.create();
      }
    } catch {
      webLanguageDetector = null;
    }
  })();
}

const CLIENT_SENTENCE_RE = /[^.!?\n]+(?:[.!?]+|\n|$)/g;

async function detectConfidentNonTurkishClientSide(text: string): Promise<boolean> {
  if (text.length < 35 || hasTurkishDiacritics(text)) return false;

  const sentences = text.match(CLIENT_SENTENCE_RE)?.map((s) => s.trim()).filter(Boolean) ?? [];
  if (sentences.length === 0) return false;

  if (sentences.every((s) => classifyTextOrthography(s) === "non-tr")) return true;
  if (sentences.length > 1 || sentences.some((s) => classifyTextOrthography(s) === "tr")) {
    return false;
  }

  if (webLanguageDetector) {
    try {
      const top = (await webLanguageDetector.detect(text))?.[0];
      if (
        top &&
        top.detectedLanguage !== "tr" &&
        top.detectedLanguage !== "az" &&
        top.detectedLanguage !== "und" &&
        top.confidence >= 0.94
      ) {
        return true;
      }
    } catch {
      // Fall through to chrome.i18n.detectLanguage
    }
  }

  if (typeof chrome !== "undefined" && typeof chrome.i18n?.detectLanguage === "function") {
    try {
      const cld = await chrome.i18n.detectLanguage(text);
      const top = cld?.languages?.[0];
      if (
        cld?.isReliable &&
        top &&
        top.language !== "tr" &&
        top.language !== "az" &&
        top.language !== "und" &&
        top.percentage >= 94
      ) {
        return true;
      }
    } catch {
      // Worker language gate still guards all sentences downstream
    }
  }

  return false;
}

// ============================================================================
// Singleton Offscreen Port Connection & Popover Bridge
// ============================================================================

let port: chrome.runtime.Port | null = null;
let portConnecting: Promise<chrome.runtime.Port | null> | null = null;
let nextReqId = 1;
const reqToEditor = new Map<number, HTMLElement>();
const pendingAnalyzeCallbacks = new Map<number, (tokens: TokenDisambiguation[]) => void>();
const pendingNormalizeCallbacks = new Map<number, (result: string) => void>();
const pendingAutoTypeCallbacks = new Map<number, (replacement: string | null) => void>();

const BILINGUAL_ASCII_HOMOGRAPHS = new Set<string>([
  "in", "on", "at", "an", "is", "us", "or", "once", "her", "his", "not",
  "son", "ton", "der", "dem", "sans", "dans", "plan", "stop", "test",
  "set", "net", "mod", "rol", "gol", "sol", "kol",
]);

function syncAllEditorsSpellcheck(): void {
  for (const ed of trackedEditors.values()) {
    if (ed.el.isConnected) {
      syncNativeSpellcheckState(ed, clientSettings);
    }
  }
}

async function getOrConnectPort(): Promise<chrome.runtime.Port | null> {
  if (port) return port;
  if (portConnecting) return portConnecting;

  portConnecting = (async () => {
    try {
      const bootResp = await chrome.runtime.sendMessage({ type: "ENSURE_OFFSCREEN" });
      if (bootResp?.settings) {
        clientSettings = parseSettings(bootResp.settings, clientSettings);
        syncAllEditorsSpellcheck();
      }
      const connected = chrome.runtime.connect({ name: CHECK_PORT_NAME });
      connected.onMessage.addListener(handlePortMessage);
      connected.onDisconnect.addListener(() => {
        void chrome.runtime.lastError;
        if (port === connected) port = null;
        reqToEditor.clear();
        for (const cb of pendingAnalyzeCallbacks.values()) cb([]);
        pendingAnalyzeCallbacks.clear();
        for (const cb of pendingNormalizeCallbacks.values()) cb("");
        pendingNormalizeCallbacks.clear();
        for (const cb of pendingAutoTypeCallbacks.values()) cb(null);
        pendingAutoTypeCallbacks.clear();
      });
      port = connected;
      return connected;
    } catch {
      return null;
    } finally {
      portConnecting = null;
    }
  })();

  return portConnecting;
}

function handlePortMessage(msg: ContentPortResponse): void {
  if (!msg) return;

  if (msg.type === "CHECK_RESULT") {
    const el = reqToEditor.get(msg.reqId);
    reqToEditor.delete(msg.reqId);
    if (!el) return;
    const ed = trackedEditors.get(el);
    if (ed && ed.activeReqId === msg.reqId) {
      applyCheckResponse(ed, msg);
    }
    return;
  }

  if (msg.type === "ANALYZE_RESULT") {
    const cb = pendingAnalyzeCallbacks.get(msg.reqId);
    pendingAnalyzeCallbacks.delete(msg.reqId);
    cb?.(msg.tokens);
    return;
  }

  if (msg.type === "NORMALIZE_RESULT") {
    const cb = pendingNormalizeCallbacks.get(msg.reqId);
    pendingNormalizeCallbacks.delete(msg.reqId);
    cb?.(msg.result);
    return;
  }

  if (msg.type === "AUTOTYPE_RESULT") {
    const cb = pendingAutoTypeCallbacks.get(msg.reqId);
    pendingAutoTypeCallbacks.delete(msg.reqId);
    cb?.(msg.replacement);
    return;
  }

  if (msg.type === "ERROR_RESULT") {
    reqToEditor.delete(msg.reqId);
    pendingAnalyzeCallbacks.delete(msg.reqId);
    pendingNormalizeCallbacks.delete(msg.reqId);
    const autoCb = pendingAutoTypeCallbacks.get(msg.reqId);
    pendingAutoTypeCallbacks.delete(msg.reqId);
    autoCb?.(null);
  }
}

const popoverBridge: PopoverBridge = {
  getUiLanguage() {
    return resolveUiLanguage(clientSettings.uiLanguage);
  },

  async requestAnalyze(text: string): Promise<TokenDisambiguation[] | null> {
    const activePort = await getOrConnectPort();
    if (!activePort) return null;
    const reqId = nextReqId++;
    return new Promise((resolve) => {
      pendingAnalyzeCallbacks.set(reqId, resolve);
      activePort.postMessage({ type: "ANALYZE_TOKEN", reqId, text });
    });
  },

  async requestNormalize(text: string): Promise<string | null> {
    const activePort = await getOrConnectPort();
    if (!activePort) return null;
    const reqId = nextReqId++;
    return new Promise((resolve) => {
      pendingNormalizeCallbacks.set(reqId, resolve);
      activePort.postMessage({ type: "NORMALIZE_TEXT", reqId, text });
    });
  },

  onRecheckEditor(ed: TrackedEditor): void {
    scheduleEditorCheck(ed, true);
  },

  onIgnoreSurface(surface: string): void {
    for (const tracked of trackedEditors.values()) {
      tracked.issues = tracked.issues.filter((it) => {
        const surf = tracked.cachedText
          .slice(it.issue.utf16Start, it.issue.utf16End)
          .trim();
        return surf !== surface;
      });
      tracked.el.setAttribute("data-zmbk-issue-count", String(tracked.issues.length));
    }
    requestFlush();
  },
};

// ============================================================================
// Check Dispatch & Result Application
// ============================================================================

function clearEditorIssues(ed: TrackedEditor, nonTrFlag?: boolean): void {
  ed.issues = [];
  syncNativeSpellcheckState(ed, clientSettings);
  ed.el.setAttribute("data-zmbk-issue-count", "0");
  if (nonTrFlag !== undefined) {
    ed.el.setAttribute("data-zmbk-non-tr", nonTrFlag ? "1" : "0");
  }
  requestFlush();
}

function applyCheckResponse(ed: TrackedEditor, resp: PortCheckResponse): void {
  if (ed.kind === "contenteditable") {
    ed.textCacheDirty = true;
  }
  rebuildEditorTextCache(ed);
  if (fnv1a32(ed.cachedText) !== resp.paragraphHash) return;

  ed.lastSkippedNonTurkish = Boolean(resp.skippedNonTurkish);
  ed.lastSkippedCode = false;
  syncNativeSpellcheckState(ed, clientSettings);

  const maxHighlights =
    ed.kind === "textcontrol" && shouldUseMirrorForTextControl(ed.el)
      ? LIMITS.LIVE_MAX_HIGHLIGHTS_MIRROR
      : LIMITS.LIVE_MAX_HIGHLIGHTS_CSS;

  const filteredIssues = resp.issues.filter((iss) => {
    const surface = ed.cachedText.slice(iss.utf16Start, iss.utf16End).trim();
    return !isSessionIgnoredSurface(surface);
  });

  ed.issues = filteredIssues.slice(0, maxHighlights).map((iss) => ({
    issue: iss,
    range:
      ed.kind === "contenteditable"
        ? createDomRangeForUtf16Span(ed.cachedSlices, iss.utf16Start, iss.utf16End)
        : null,
  }));

  ed.el.setAttribute("data-zmbk-issue-count", String(ed.issues.length));
  ed.el.setAttribute("data-zmbk-non-tr", ed.lastSkippedNonTurkish ? "1" : "0");
  ed.el.removeAttribute("data-zmbk-oversized");
  ed.el.dispatchEvent(
    new CustomEvent("zmbk:issues-updated", {
      detail: {
        count: ed.issues.length,
        elapsedMs: resp.elapsedMs,
        skippedNonTurkish: ed.lastSkippedNonTurkish,
      },
      bubbles: true,
      composed: true,
    })
  );

  requestFlush();
}

function scheduleEditorCheck(
  ed: TrackedEditor,
  immediate = false,
  delayMs = PROGRAMMATIC_DEBOUNCE_MS
): void {
  if (isImeComposing) return;
  if (ed.debounceTimer !== null) {
    window.clearTimeout(ed.debounceTimer);
    ed.debounceTimer = null;
  }

  const run = async () => {
    ed.debounceTimer = null;
    if (isImeComposing || !ed.el.isConnected) return;

    if (!isLiveCheckingAllowed(clientSettings)) {
      ed.lastHash = 0;
      clearEditorIssues(ed);
      return;
    }

    if (!isEligibleEditableRoot(ed.el, clientSettings, trackedEditors)) {
      detachEditor(ed);
      return;
    }

    ed.textCacheDirty = true;
    rebuildEditorTextCache(ed);
    if (ed.skippedOversized) {
      ed.lastHash = 0;
      ed.el.setAttribute("data-zmbk-oversized", "1");
      clearEditorIssues(ed);
      return;
    }
    ed.el.removeAttribute("data-zmbk-oversized");
    const text = ed.cachedText;

    if (!text.trim()) {
      ed.lastHash = 0;
      ed.lastSkippedNonTurkish = false;
      ed.lastSkippedCode = false;
      clearEditorIssues(ed, false);
      return;
    }

    if (looksLikeRawCodeOrStructuredData(text)) {
      ed.lastHash = fnv1a32(text);
      ed.lastSkippedCode = true;
      clearEditorIssues(ed);
      return;
    }
    ed.lastSkippedCode = false;

    const hash = fnv1a32(text);
    if (!immediate && hash === ed.lastHash) {
      if (hasStaleContentEditableRange(ed) && rebindContentEditableIssueRanges(ed)) {
        requestFlush();
      }
      return;
    }
    ed.lastHash = hash;

    if (clientSettings.ignoreNonTurkish) {
      if (await detectConfidentNonTurkishClientSide(text)) {
        ed.lastSkippedNonTurkish = true;
        clearEditorIssues(ed, true);
        return;
      }
    }

    let activePort = await getOrConnectPort();
    if (!activePort) {
      ed.lastHash = 0;
      return;
    }

    const reqId = nextReqId++;
    ed.activeReqId = reqId;
    reqToEditor.set(reqId, ed.el);
    const payload = {
      type: "CHECK_PARAGRAPH" as const,
      reqId,
      paragraphHash: hash,
      text,
    };
    try {
      activePort.postMessage(payload);
    } catch {
      port = null;
      activePort = await getOrConnectPort();
      if (!activePort) {
        reqToEditor.delete(reqId);
        ed.lastHash = 0;
        return;
      }
      try {
        activePort.postMessage(payload);
      } catch {
        reqToEditor.delete(reqId);
        ed.lastHash = 0;
      }
    }
  };

  if (immediate) {
    void run();
  } else {
    ed.debounceTimer = window.setTimeout(() => void run(), delayMs);
  }
}

// ============================================================================
// Editor Lifecycle: Input Cadence, Attach/Detach, & Observers
// ============================================================================

function cleanupEditorResources(ed: TrackedEditor): void {
  if (ed.debounceTimer !== null) {
    window.clearTimeout(ed.debounceTimer);
    ed.debounceTimer = null;
  }
  if (ed.graceTimer !== null) {
    window.clearTimeout(ed.graceTimer);
    ed.graceTimer = null;
  }
  ed.listenerAbort.abort();
  ed.mutationObserver?.disconnect();
  ed.mutationObserver = null;
  ed.attrObserver?.disconnect();
  ed.attrObserver = null;
  ed.resizeObserver?.disconnect();
  ed.resizeObserver = null;
  if (ed.mirrorHost) {
    ed.mirrorHost.remove();
    ed.mirrorHost = null;
    ed.mirrorContent = null;
  }
  if (getActiveCardEditor() === ed) {
    hideSuggestionCard();
  }
}

function detachEditor(ed: TrackedEditor): void {
  cleanupEditorResources(ed);
  ed.issues = [];
  if (ed.el.isConnected) {
    restoreElementNativeSpellcheck(ed);
    ed.el.removeAttribute("data-zmbk-issue-count");
    ed.el.removeAttribute("data-zmbk-non-tr");
    ed.el.removeAttribute("data-zmbk-oversized");
  }
  trackedEditors.delete(ed.el);
  requestFlush();
}

function gcDisconnectedEditors(): void {
  for (const [el, ed] of trackedEditors) {
    if (!el.isConnected) {
      cleanupEditorResources(ed);
      trackedEditors.delete(el);
    }
  }
}

function hasActiveAutocompletePopup(el: HTMLElement): boolean {
  if (el.getAttribute("aria-expanded") === "true") return true;
  const activeDesc = el.getAttribute("aria-activedescendant");
  if (activeDesc && document.getElementById(activeDesc)) return true;
  return false;
}

function rejectAutoWord(ed: TrackedEditor, rawWord: string): void {
  const trimmed = rawWord.trim();
  if (!trimmed) return;
  ed.rejectedAutoWords.add(trimmed);
  ed.rejectedAutoWords.add(trimmed.toLowerCase());
  addSessionIgnoredSurface(trimmed);
  popoverBridge.onIgnoreSurface(trimmed);
}

function isWordRejectedForAutoType(ed: TrackedEditor, rawWord: string): boolean {
  return (
    ed.rejectedAutoWords.has(rawWord) ||
    ed.rejectedAutoWords.has(rawWord.toLowerCase()) ||
    isSessionIgnoredSurface(rawWord)
  );
}

function extractCurrentSentencePrefix(text: string, wordEnd: number): string {
  const minBound = Math.max(0, wordEnd - 400);
  let start = wordEnd;
  while (start > minBound) {
    const ch = text[start - 1];
    if (ch === "\n" || ch === "\r" || ch === "." || ch === "!" || ch === "?") {
      break;
    }
    start--;
  }
  while (start < wordEnd && /\s/.test(text[start])) {
    start++;
  }
  return text.slice(start, wordEnd);
}

async function requestWorkerAutoType(
  mode: AutoTypingMode,
  sentencePrefix: string,
  rawWord: string
): Promise<string | null> {
  const activePort = await getOrConnectPort();
  if (!activePort) return null;
  const reqId = nextReqId++;
  return new Promise((resolve) => {
    pendingAutoTypeCallbacks.set(reqId, resolve);
    try {
      activePort.postMessage({
        type: "AUTOTYPE_WORD",
        reqId,
        mode,
        sentencePrefix,
        rawWord,
      });
    } catch {
      pendingAutoTypeCallbacks.delete(reqId);
      resolve(null);
    }
  });
}

function maybeRunLiveAutoType(
  ed: TrackedEditor,
  caretUtf16: number,
  boundaryChar: string
): void {
  const mode = clientSettings.autoTypingMode;
  if (
    mode === "off" ||
    !isLiveCheckingAllowed(clientSettings) ||
    isImeComposing ||
    ed.applyingAutoType ||
    ed.skippedOversized ||
    ed.lastSkippedCode ||
    caretUtf16 < 3 ||
    hasActiveAutocompletePopup(ed.el)
  ) {
    return;
  }

  const [wordStart, wordEnd] = getWordSpanAroundOffset(ed.cachedText, caretUtf16 - 1);
  if (wordEnd !== caretUtf16 - 1 || wordEnd - wordStart < 2 || wordEnd - wordStart > 48) {
    return;
  }
  const rawWord = ed.cachedText.slice(wordStart, wordEnd);
  if (!/^\p{L}+(?:'\p{L}+)*$/u.test(rawWord) || /[wqxWQX]/.test(rawWord)) {
    return;
  }
  const isLowerOrTitle =
    rawWord === rawWord.toLowerCase() ||
    rawWord.slice(1) === rawWord.slice(1).toLowerCase();
  if (!isLowerOrTitle || isWordRejectedForAutoType(ed, rawWord)) {
    return;
  }

  if (ed.kind === "textcontrol" && ed.hasExcludedSubtrees) {
    const rawCtrlVal = (ed.el as HTMLTextAreaElement | HTMLInputElement).value ?? "";
    if (rawCtrlVal.slice(wordStart, wordEnd) !== rawWord) {
      return;
    }
  } else if (ed.kind === "contenteditable" && ed.hasExcludedSubtrees) {
    if (!createDomRangeForUtf16Span(ed.cachedSlices, wordStart, caretUtf16)) {
      return;
    }
  }

  const sentencePrefix = extractCurrentSentencePrefix(ed.cachedText, wordEnd);
  if (!sentencePrefix.endsWith(rawWord)) {
    return;
  }
  if (clientSettings.ignoreNonTurkish && classifyTextOrthography(sentencePrefix) === "non-tr") {
    return;
  }
  if (BILINGUAL_ASCII_HOMOGRAPHS.has(rawWord.toLowerCase())) {
    const beforeWord = sentencePrefix.slice(0, sentencePrefix.length - rawWord.length);
    if (!hasTurkishDiacritics(beforeWord) && classifyTextOrthography(beforeWord) !== "tr") {
      return;
    }
  }

  const normalizedBoundary = boundaryChar === "\u00A0" ? " " : boundaryChar;

  void (async () => {
    const replacement = await requestWorkerAutoType(mode, sentencePrefix, rawWord);
    if (!replacement || replacement === rawWord) return;
    if (
      !ed.el.isConnected ||
      !isEditorFocused(ed) ||
      isImeComposing ||
      ed.applyingAutoType ||
      isWordRejectedForAutoType(ed, rawWord)
    ) {
      return;
    }

    ed.textCacheDirty = true;
    rebuildEditorTextCache(ed);
    if (resolveEditorCaretUtf16(ed) !== caretUtf16) {
      return;
    }
    const curSpan = ed.cachedText.slice(wordStart, caretUtf16).replace(/\u00A0/g, " ");
    if (curSpan !== rawWord + normalizedBoundary) {
      return;
    }

    const replacementWithBoundary = replacement + normalizedBoundary;
    ed.applyingAutoType = true;
    try {
      if (ed.kind === "textcontrol") {
        replaceTextControlSpan(
          ed.el as HTMLTextAreaElement | HTMLInputElement,
          wordStart,
          caretUtf16,
          replacementWithBoundary
        );
      } else {
        const liveRange = createDomRangeForUtf16Span(ed.cachedSlices, wordStart, caretUtf16);
        if (!liveRange) return;
        replaceContentEditableRange(ed.el, liveRange, replacementWithBoundary);
      }
    } finally {
      ed.applyingAutoType = false;
    }

    ed.lastAutoCorrection = {
      wordStart,
      originalWord: rawWord,
      convertedWord: replacement,
      boundaryChar: normalizedBoundary,
      caretAfter: wordStart + replacementWithBoundary.length,
    };
    ed.recentAutoPairs.push({
      originalLower: rawWord.toLowerCase(),
      convertedLower: replacement.toLowerCase(),
    });
    if (ed.recentAutoPairs.length > 32) {
      ed.recentAutoPairs.shift();
    }

    ed.textCacheDirty = true;
    rebuildEditorTextCache(ed);
    ed.lastHash = 0;
    scheduleEditorCheck(ed, true);
  })();
}

function handleEditorInputEvent(ed: TrackedEditor, ev: Event): void {
  if (getActiveCardEditor() === ed) {
    hideSuggestionCard();
  }
  cancelPendingHoverDwell();

  const prevLen = ed.lastObservedTextLen;
  ed.textCacheDirty = true;
  rebuildEditorTextCache(ed);

  const focused = isEditorFocused(ed);
  const caretUtf16 = focused ? resolveEditorCaretUtf16(ed) : null;
  pruneAndShiftIssuesOnInput(ed, prevLen, caretUtf16, requestFlush);

  if (ed.applyingAutoType) {
    return;
  }

  const inputEv = typeof InputEvent !== "undefined" && ev instanceof InputEvent ? ev : null;
  const inputType = inputEv?.inputType ?? "";
  const data = inputEv?.data ?? null;

  // Path 2 rejection memory: Ctrl+Z / Cmd+Z (`historyUndo`) immediately after an auto-correction
  if (inputType === "historyUndo" && ed.lastAutoCorrection) {
    rejectAutoWord(ed, ed.lastAutoCorrection.originalWord);
    ed.lastAutoCorrection = null;
    ed.lastHash = 0;
    scheduleEditorCheck(ed, false, BOUNDARY_DEBOUNCE_MS);
    requestFlush();
    return;
  }

  if (ed.lastAutoCorrection && caretUtf16 !== ed.lastAutoCorrection.caretAfter) {
    ed.lastAutoCorrection = null;
  }

  // Path 3 rejection memory: user manually edits a converted word back to its original ASCII/raw form
  if (ed.recentAutoPairs.length > 0 && caretUtf16 !== null) {
    const probeOffsets =
      caretUtf16 > 0 && INLINE_AUTOTYPE_BOUNDARY_RE.test(ed.cachedText[caretUtf16 - 1] ?? "")
        ? [caretUtf16, caretUtf16 - 1]
        : [caretUtf16];
    for (const off of probeOffsets) {
      const [ws, we] = getWordSpanAroundOffset(ed.cachedText, off);
      if (we > ws) {
        const curWord = ed.cachedText.slice(ws, we);
        const curLow = curWord.toLowerCase();
        if (ed.recentAutoPairs.some((p) => p.originalLower === curLow)) {
          rejectAutoWord(ed, curWord);
        }
      }
    }
  }

  let isBoundaryCommit = false;
  if (
    inputType === "insertParagraph" ||
    inputType === "insertLineBreak" ||
    inputType === "insertFromPaste" ||
    inputType === "insertFromDrop" ||
    inputType === "insertReplacementText" ||
    inputType.startsWith("history")
  ) {
    isBoundaryCommit = true;
  } else if (typeof data === "string" && data.length > 0) {
    isBoundaryCommit = BOUNDARY_COMMIT_CHAR_RE.test(data[data.length - 1]);
  } else if (!inputType && !focused) {
    isBoundaryCommit = true;
  } else if ((!inputType || inputType === "insertText") && caretUtf16 !== null) {
    const [ws, we] = getWordSpanAroundOffset(ed.cachedText, caretUtf16);
    isBoundaryCommit = we <= ws;
  }

  if (isBoundaryCommit) {
    if (ed.graceTimer !== null) {
      window.clearTimeout(ed.graceTimer);
      ed.graceTimer = null;
    }
    ed.lastInputAt = 0;
    ed.activeWordRange = null;

    if (focused && caretUtf16 !== null && caretUtf16 >= 3) {
      const actualBoundary = ed.cachedText[caretUtf16 - 1] ?? "";
      const typedSingleBoundary =
        (typeof data === "string" &&
          data.length === 1 &&
          INLINE_AUTOTYPE_BOUNDARY_RE.test(data)) ||
        ((!inputType || inputType === "insertText") &&
          INLINE_AUTOTYPE_BOUNDARY_RE.test(actualBoundary));
      if (typedSingleBoundary && INLINE_AUTOTYPE_BOUNDARY_RE.test(actualBoundary)) {
        maybeRunLiveAutoType(ed, caretUtf16, actualBoundary);
      }
    }

    scheduleEditorCheck(ed, false, BOUNDARY_DEBOUNCE_MS);
    requestFlush();
    return;
  }

  if (focused && caretUtf16 !== null) {
    const span = getWordSpanAroundOffset(ed.cachedText, caretUtf16);
    ed.lastInputAt = performance.now();
    ed.activeWordRange = span[1] > span[0] ? span : null;
    if (ed.graceTimer !== null) {
      window.clearTimeout(ed.graceTimer);
    }
    ed.graceTimer = window.setTimeout(() => {
      ed.graceTimer = null;
      ed.activeWordRange = null;
      requestFlush();
    }, ACTIVE_WORD_GRACE_MS + 25);
  }

  scheduleEditorCheck(ed, false, MID_WORD_DEBOUNCE_MS);
}

function attachEditor(el: HTMLElement, skipImmediateCheck = false): TrackedEditor {
  const existing = trackedEditors.get(el);
  if (existing) return existing;

  const kind: "contenteditable" | "textcontrol" =
    el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement
      ? "textcontrol"
      : "contenteditable";

  const listenerAbort = new AbortController();
  const { signal } = listenerAbort;

  const ed: TrackedEditor = {
    el,
    kind,
    origSpellcheckAttr: el.getAttribute("spellcheck"),
    mutatingSpellcheckInTurn: false,
    suppressedDescendants: new Set(),
    lastSkippedNonTurkish: false,
    lastSkippedCode: false,
    skippedOversized: false,
    hasExcludedSubtrees: false,
    lastHash: 0,
    lastObservedTextLen: 0,
    lastInputAt: 0,
    activeWordRange: null,
    graceTimer: null,
    debounceTimer: null,
    activeReqId: 0,
    applyingAutoType: false,
    lastAutoCorrection: null,
    rejectedAutoWords: new Set(),
    recentAutoPairs: [],
    textCacheDirty: true,
    cachedText: "",
    cachedSlices: [],
    issues: [],
    mutationObserver: null,
    attrObserver: null,
    resizeObserver: null,
    listenerAbort,
    mirrorHost: null,
    mirrorContent: null,
  };

  rebuildEditorTextCache(ed);
  trackedEditors.set(el, ed);
  syncNativeSpellcheckState(ed, clientSettings);

  const attrMo = new MutationObserver((records) => {
    if (!ed.el.isConnected) {
      detachEditor(ed);
      return;
    }
    for (const rec of records) {
      if (rec.attributeName === "type" && ed.el instanceof HTMLInputElement) {
        const newType = (ed.el.getAttribute("type") ?? "text").trim().toLowerCase();
        if (newType === "password" || ed.el.type === "password") {
          markInputAsPasswordPermanent(ed.el);
          detachEditor(ed);
          return;
        }
      }
      if (rec.attributeName === "spellcheck" && !ed.mutatingSpellcheckInTurn) {
        if (shouldSuppressNativeForEditor(ed, clientSettings)) {
          if (ed.el.getAttribute("spellcheck") !== "false" || ed.el.spellcheck !== false) {
            syncNativeSpellcheckState(ed, clientSettings);
          }
        } else {
          ed.origSpellcheckAttr = ed.el.getAttribute("spellcheck");
        }
      }
    }
    if (!isEligibleEditableRoot(ed.el, clientSettings, trackedEditors)) {
      detachEditor(ed);
    }
  });
  attrMo.observe(el, {
    attributes: true,
    attributeFilter: ["spellcheck", "type", "readonly", "disabled", "contenteditable"],
  });
  ed.attrObserver = attrMo;

  if (kind === "contenteditable") {
    const mo = new MutationObserver(() => {
      ed.textCacheDirty = true;
      if (shouldSuppressNativeForEditor(ed, clientSettings)) {
        suppressEditorDescendantSpellcheck(ed);
      }
      if (hasStaleContentEditableRange(ed) && rebindContentEditableIssueRanges(ed)) {
        requestFlush();
      }
      if (ed.debounceTimer === null) {
        const isTypingHoldActive =
          ed.lastInputAt > 0 && performance.now() - ed.lastInputAt < MID_WORD_DEBOUNCE_MS;
        scheduleEditorCheck(
          ed,
          false,
          isTypingHoldActive ? MID_WORD_DEBOUNCE_MS : PROGRAMMATIC_DEBOUNCE_MS
        );
      }
    });
    mo.observe(el, { subtree: true, childList: true, characterData: true });
    ed.mutationObserver = mo;
  } else {
    el.addEventListener("scroll", requestFlush, { passive: true, signal });
  }

  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(requestFlush);
    ro.observe(el);
    ed.resizeObserver = ro;
  }

  el.addEventListener(
    "keydown",
    (ev: KeyboardEvent) => {
      if (
        ev.key !== "Backspace" ||
        ev.ctrlKey ||
        ev.metaKey ||
        ev.altKey ||
        ev.shiftKey ||
        isImeComposing ||
        !ed.lastAutoCorrection
      ) {
        return;
      }
      ed.textCacheDirty = true;
      rebuildEditorTextCache(ed);
      const caret = resolveEditorCaretUtf16(ed);
      const ac = ed.lastAutoCorrection;
      if (!ac || caret !== ac.caretAfter) return;
      const curSpan = ed.cachedText.slice(ac.wordStart, ac.caretAfter).replace(/\u00A0/g, " ");
      if (curSpan !== ac.convertedWord + ac.boundaryChar) return;

      // Path 1 rejection memory: immediate Backspace reverts to original word (keeping boundary space) and blacklists it
      ev.preventDefault();
      ev.stopPropagation();
      ed.lastAutoCorrection = null;
      rejectAutoWord(ed, ac.originalWord);

      const restoredWithBoundary = ac.originalWord + ac.boundaryChar;
      ed.applyingAutoType = true;
      try {
        if (ed.kind === "textcontrol") {
          replaceTextControlSpan(
            ed.el as HTMLTextAreaElement | HTMLInputElement,
            ac.wordStart,
            ac.caretAfter,
            restoredWithBoundary
          );
        } else {
          const liveRange = createDomRangeForUtf16Span(
            ed.cachedSlices,
            ac.wordStart,
            ac.caretAfter
          );
          if (liveRange) {
            replaceContentEditableRange(ed.el, liveRange, restoredWithBoundary);
          }
        }
      } finally {
        ed.applyingAutoType = false;
      }

      ed.textCacheDirty = true;
      rebuildEditorTextCache(ed);
      ed.lastHash = 0;
      scheduleEditorCheck(ed, true);
    },
    { capture: true, signal }
  );

  el.addEventListener("input", (ev: Event) => handleEditorInputEvent(ed, ev), { signal });

  el.addEventListener(
    "blur",
    () => {
      if (ed.graceTimer !== null) {
        window.clearTimeout(ed.graceTimer);
        ed.graceTimer = null;
      }
      const hadHold = ed.lastInputAt > 0;
      ed.lastInputAt = 0;
      ed.activeWordRange = null;
      if (ed.debounceTimer !== null) {
        scheduleEditorCheck(ed, false, BOUNDARY_DEBOUNCE_MS);
      }
      if (hadHold) requestFlush();
    },
    { signal }
  );

  el.addEventListener(
    "mousemove",
    (ev: MouseEvent) => {
      const now = performance.now();
      if (
        (ed.lastInputAt > 0 && now - ed.lastInputAt < TYPING_HOVER_LOCK_MS) ||
        (lastContextMenuAt > 0 && now - lastContextMenuAt < CONTEXT_MENU_HOVER_LOCK_MS)
      ) {
        cancelPendingHoverDwell();
        return;
      }
      const hit = hitTestEditorIssue(ed, ev.clientX, ev.clientY);
      if (!hit) {
        cancelPendingHoverDwell();
        if (getActiveCardEditor() === ed) {
          scheduleHoverCardHide();
        }
        return;
      }
      cancelPendingHoverHide();
      scheduleHoverCardOpen(ed, hit.resolved, hit.rect, popoverBridge);
    },
    { passive: true, signal }
  );

  el.addEventListener(
    "mouseleave",
    () => {
      cancelPendingHoverDwell();
      if (getActiveCardEditor() === ed) {
        scheduleHoverCardHide();
      }
    },
    { passive: true, signal }
  );

  el.addEventListener(
    "click",
    (ev: MouseEvent) => {
      if (ev.button !== 0) return;
      cancelPendingHoverDwell();
      const hit = hitTestEditorIssue(ed, ev.clientX, ev.clientY);
      if (hit && !isActiveCardResolved(hit.resolved)) {
        openSuggestionCard(ed, hit.resolved, hit.rect, popoverBridge);
      }
    },
    { signal }
  );

  if (!skipImmediateCheck) {
    scheduleEditorCheck(ed, true);
  }
  return ed;
}

// ============================================================================
// Viewport Discovery, Reconciliation, & Global Listeners
// ============================================================================

const locateRoot = (target: EventTarget | null): HTMLElement | null =>
  findEditableRoot(target, clientSettings, trackedEditors);

const viewportObserver =
  typeof IntersectionObserver !== "undefined"
    ? new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            viewportObserver?.unobserve(entry.target);
            if (!isLiveCheckingAllowed(clientSettings)) continue;
            const root = locateRoot(entry.target);
            if (root) attachEditor(root);
          }
        },
        { rootMargin: "120px" }
      )
    : null;

function observeCandidateEditablesInSubtree(root: ParentNode): void {
  recordPasswordInputsInSubtree(root);
  if (!isLiveCheckingAllowed(clientSettings)) return;

  const candidates = root.querySelectorAll?.<HTMLElement>(CANDIDATE_SELECTOR);
  if (!candidates) return;
  for (let i = 0; i < candidates.length; i++) {
    const el = candidates[i];
    if (trackedEditors.has(el)) continue;
    const editableRoot = locateRoot(el);
    if (editableRoot) attachEditor(editableRoot);
    else viewportObserver?.observe(el);
  }
}

function reconcileAllEditorsWithSettings(): void {
  gcDisconnectedEditors();

  if (!isLiveCheckingAllowed(clientSettings)) {
    hideSuggestionCard();
    for (const ed of Array.from(trackedEditors.values())) {
      detachEditor(ed);
    }
    return;
  }

  for (const ed of Array.from(trackedEditors.values())) {
    if (!isEligibleEditableRoot(ed.el, clientSettings, trackedEditors)) {
      detachEditor(ed);
    } else {
      syncNativeSpellcheckState(ed, clientSettings);
      ed.lastHash = 0;
      scheduleEditorCheck(ed, true);
    }
  }

  observeCandidateEditablesInSubtree(document);
}

let domScanTimer: number | null = null;
const pendingAddedRoots = new Set<ParentNode>();

const documentStructureObserver = new MutationObserver((records) => {
  for (const rec of records) {
    for (let i = 0; i < rec.addedNodes.length; i++) {
      const n = rec.addedNodes[i];
      if (
        n instanceof HTMLElement &&
        !n.hasAttribute("data-zmbk-mirror") &&
        n.id !== "zmbk-assistant-root"
      ) {
        recordPasswordInputsInSubtree(n);
        pendingAddedRoots.add(n);
      }
    }
  }
  if (domScanTimer !== null) return;
  domScanTimer = window.setTimeout(() => {
    domScanTimer = null;
    gcDisconnectedEditors();
    if (isLiveCheckingAllowed(clientSettings)) {
      for (const node of pendingAddedRoots) {
        if (node instanceof Element && node.isConnected) {
          if (node.matches(CANDIDATE_SELECTOR)) {
            const root = locateRoot(node);
            if (root) attachEditor(root);
            else viewportObserver?.observe(node);
          }
          observeCandidateEditablesInSubtree(node);
        }
      }
    }
    pendingAddedRoots.clear();
  }, 200);
});

function getEventOriginTarget(ev: Event): EventTarget | null {
  const path = typeof ev.composedPath === "function" ? ev.composedPath() : null;
  return path && path.length > 0 ? path[0] : ev.target;
}

document.addEventListener("compositionstart", () => { isImeComposing = true; }, true);

document.addEventListener(
  "compositionend",
  (ev) => {
    isImeComposing = false;
    const root = locateRoot(getEventOriginTarget(ev));
    if (root) {
      scheduleEditorCheck(attachEditor(root), false, PROGRAMMATIC_DEBOUNCE_MS);
    }
  },
  true
);

document.addEventListener(
  "focusin",
  (ev) => {
    const root = locateRoot(getEventOriginTarget(ev));
    if (root) attachEditor(root);
  },
  true
);

document.addEventListener(
  "input",
  (ev) => {
    const root = locateRoot(getEventOriginTarget(ev));
    if (root && !trackedEditors.has(root)) {
      attachEditor(root, true);
    }
  },
  true
);

document.addEventListener(
  "pointerdown",
  (ev) => {
    tryInitWebLanguageDetectorOnUserGesture();
    if (ev.button === 2) {
      lastContextMenuAt = performance.now();
      hideSuggestionCard();
      return;
    }
    if (isLiveCheckingAllowed(clientSettings)) {
      const root = locateRoot(getEventOriginTarget(ev));
      if (root && !trackedEditors.has(root)) attachEditor(root);
    }
    if (isPopoverOpen() && !isEventInsidePopover(ev)) {
      hideSuggestionCard();
    }
  },
  true
);

document.addEventListener(
  "contextmenu",
  () => {
    lastContextMenuAt = performance.now();
    hideSuggestionCard();
  },
  true
);

document.addEventListener(
  "keydown",
  (ev) => {
    tryInitWebLanguageDetectorOnUserGesture();
    if (ev.key === "Escape" && isPopoverOpen()) {
      hideSuggestionCard();
    }
  },
  true
);

document.addEventListener(
  "selectionchange",
  () => {
    const active = getDeepActiveElement();
    if (!(active instanceof HTMLElement)) return;
    const root = locateRoot(active) ?? active;
    const ed = trackedEditors.get(root);
    if (!ed || ed.lastInputAt <= 0) return;

    if (performance.now() - ed.lastInputAt < ACTIVE_WORD_GRACE_MS) {
      const caret = resolveEditorCaretUtf16(ed);
      if (
        ed.activeWordRange &&
        caret !== null &&
        (caret < ed.activeWordRange[0] || caret > ed.activeWordRange[1])
      ) {
        ed.lastInputAt = 0;
        ed.activeWordRange = null;
        if (ed.debounceTimer !== null) {
          scheduleEditorCheck(ed, false, BOUNDARY_DEBOUNCE_MS);
        }
      }
      requestFlush();
    }
  },
  { passive: true }
);

if (typeof chrome !== "undefined" && chrome.storage?.onChanged) {
  chrome.storage.onChanged.addListener((changes, areaName) => {
    if (areaName === "local" && changes[SETTINGS_KEY]?.newValue) {
      clientSettings = parseSettings(
        changes[SETTINGS_KEY].newValue as Partial<ExtensionSettings>,
        clientSettings
      );
      reconcileAllEditorsWithSettings();
    }
  });
}

window.addEventListener("scroll", requestFlush, { passive: true, capture: true });
window.addEventListener("resize", requestFlush, { passive: true });

window.addEventListener("pagehide", () => {
  if (port) {
    try {
      port.disconnect();
    } catch {
      // Ignore already-closed channel
    }
    port = null;
  }
});

window.addEventListener("pageshow", (ev) => {
  if (ev.persisted) reconcileAllEditorsWithSettings();
});

function isFrameActiveInTab(): boolean {
  const active = getDeepActiveElement();
  if (active instanceof HTMLIFrameElement) {
    return false;
  }
  if (window === window.top) {
    return true;
  }
  try {
    if (window.frameElement) {
      return window.parent.document.activeElement === window.frameElement;
    }
  } catch {
    // Cross-origin parent frame: fall back to document.hasFocus()
  }
  return document.hasFocus();
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "GET_ACTIVE_SELECTION_TEXT") {
    sendResponse({ ok: true, text: getActiveSelectionTextInPage() });
    return;
  }

  if (message?.type === "GET_DEASCIIFY_COMMAND_TARGET") {
    if (
      !clientSettings.enabled ||
      isDomainInDisabledList(window.location.hostname || "", clientSettings.disabledDomains) ||
      !isFrameActiveInTab()
    ) {
      return;
    }
    const selText = getActiveSelectionTextInPage();
    if (selText) {
      sendResponse({ ok: true, targetKind: "selection", text: selText });
      return;
    }
    const active = getDeepActiveElement();
    if (
      (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) &&
      isSafeManualCommandTarget(active)
    ) {
      const val = active.value ?? "";
      if (
        val.trim().length > 0 &&
        val.length <= LIMITS.LIVE_EDITOR_MAX_CHARS &&
        !looksLikeRawCodeOrStructuredData(val)
      ) {
        sendResponse({ ok: true, targetKind: "textcontrol-full", text: val });
      }
      return;
    }
    const root = active instanceof HTMLElement ? findSafeManualEditableRoot(active) : null;
    if (root && root.isContentEditable) {
      const wasTracked = trackedEditors.has(root);
      const ed = attachEditor(root, true);
      ed.textCacheDirty = true;
      rebuildEditorTextCache(ed);
      const text = ed.cachedText;
      const eligible =
        text.trim().length > 0 &&
        !ed.skippedOversized &&
        !ed.hasExcludedSubtrees &&
        !looksLikeRawCodeOrStructuredData(text);
      if (!wasTracked && !isLiveCheckingAllowed(clientSettings)) {
        detachEditor(ed);
      }
      if (eligible) {
        sendResponse({ ok: true, targetKind: "contenteditable-lines", text });
      }
    }
    return;
  }

  if (message?.type === "APPLY_DEASCIIFY_COMMAND_RESULT") {
    if (!isFrameActiveInTab()) {
      return;
    }
    const result = String(message.result ?? "");
    const original = typeof message.original === "string" ? message.original : "";
    const lang = resolveUiLanguage(clientSettings.uiLanguage);

    if (message.targetKind === "selection") {
      const outcome = replaceActiveSelectionInPage(result, original);
      if (outcome === "copied") {
        showInPageToast(t(lang, "toastCopiedToClipboard"), lang);
      } else if (outcome === "unchanged") {
        showInPageToast(t(lang, "toastNoChangesNeeded"), lang);
      }
      sendResponse({ ok: true, outcome });
      return;
    }

    if (message.targetKind === "textcontrol-full") {
      const active = getDeepActiveElement();
      if (
        (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) &&
        isSafeManualCommandTarget(active)
      ) {
        if (active.value === result) {
          showInPageToast(t(lang, "toastNoChangesNeeded"), lang);
          sendResponse({ ok: true, outcome: "unchanged" });
          return;
        }
        const prevCaret = active.selectionEnd ?? active.value.length;
        replaceTextControlSpan(active, 0, active.value.length, result);
        const restoredCaret = Math.min(prevCaret, result.length);
        active.setSelectionRange(restoredCaret, restoredCaret);
        sendResponse({ ok: true, outcome: "replaced" });
        return;
      }
    }

    if (message.targetKind === "contenteditable-lines") {
      const active = getDeepActiveElement();
      const root = active instanceof HTMLElement ? findSafeManualEditableRoot(active) : null;
      if (root && root.isContentEditable) {
        const wasTracked = trackedEditors.has(root);
        const ed = attachEditor(root, true);
        ed.textCacheDirty = true;
        rebuildEditorTextCache(ed);
        if (ed.cachedText === result) {
          if (!wasTracked && !isLiveCheckingAllowed(clientSettings)) {
            detachEditor(ed);
          }
          showInPageToast(t(lang, "toastNoChangesNeeded"), lang);
          sendResponse({ ok: true, outcome: "unchanged" });
          return;
        }
        const origLines = ed.cachedText.split("\n");
        const resLines = result.split("\n");
        if (origLines.length === resLines.length) {
          const spans: Array<{ start: number; end: number; idx: number }> = [];
          let cursor = 0;
          for (let i = 0; i < origLines.length; i++) {
            const len = origLines[i].length;
            if (len > 0 && origLines[i] !== resLines[i]) {
              spans.push({ start: cursor, end: cursor + len, idx: i });
            }
            cursor += len + 1;
          }
          for (let k = spans.length - 1; k >= 0; k--) {
            const sp = spans[k];
            const range = createDomRangeForUtf16Span(ed.cachedSlices, sp.start, sp.end);
            if (range) {
              replaceContentEditableRange(ed.el, range, resLines[sp.idx]);
            }
          }
          if (!wasTracked && !isLiveCheckingAllowed(clientSettings)) {
            detachEditor(ed);
          } else {
            ed.lastHash = 0;
            scheduleEditorCheck(ed, true);
          }
          sendResponse({ ok: true, outcome: "replaced" });
          return;
        }
        if (!wasTracked && !isLiveCheckingAllowed(clientSettings)) {
          detachEditor(ed);
        }
      }
    }

    sendResponse({ ok: false, outcome: "noop" });
    return;
  }

  if (message?.type === "APPLY_SELECTION_RESULT") {
    const original = typeof message.original === "string" ? message.original : undefined;
    const outcome = replaceActiveSelectionInPage(String(message.result ?? ""), original);
    const lang = resolveUiLanguage(clientSettings.uiLanguage);
    if (outcome === "copied") {
      showInPageToast(t(lang, "toastCopiedToClipboard"), lang);
    } else if (outcome === "unchanged") {
      showInPageToast(t(lang, "toastNoChangesNeeded"), lang);
    }
    sendResponse({ ok: true, outcome });
    return;
  }

  if (message?.type === "RECHECK_ALL_EDITORS") {
    void (async () => {
      try {
        clientSettings = await loadSettings();
      } catch {
        // Keep current cached settings
      }
      reconcileAllEditorsWithSettings();
      sendResponse({ ok: true });
    })();
    return true;
  }
});

async function bootstrapContentScript(): Promise<void> {
  recordPasswordInputsInSubtree(document);
  if (document.documentElement) {
    documentStructureObserver.observe(document.documentElement, {
      childList: true,
      subtree: true,
    });
  }
  try {
    clientSettings = await loadSettings();
  } catch {
    // Fall back to DEFAULT_SETTINGS if local storage is unavailable
  }
  if (isLiveCheckingAllowed(clientSettings)) {
    observeCandidateEditablesInSubtree(document);
  }
}

void bootstrapContentScript();
