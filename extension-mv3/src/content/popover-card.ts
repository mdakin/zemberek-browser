import { t } from "../shared/i18n";
import { LIMITS, type ResolvedUiLanguage } from "../shared/protocol";
import type { IssueCategory, TokenDisambiguation } from "../wasm/zemberek-client";
import shadowCardCss from "./shadow-card.css";
import {
  createDomRangeForUtf16Span,
  rebuildEditorTextCache,
  replaceContentEditableRange,
  replaceTextControlSpan,
} from "./text-map";
import {
  HOVER_DWELL_MS,
  HOVER_HIDE_DELAY_MS,
  type ResolvedIssue,
  type TrackedEditor,
} from "./types";

export interface PopoverBridge {
  getUiLanguage(): ResolvedUiLanguage;
  requestAnalyze(text: string): Promise<TokenDisambiguation[] | null>;
  requestNormalize(text: string): Promise<string | null>;
  onRecheckEditor(ed: TrackedEditor): void;
  onIgnoreSurface(surface: string): void;
}

const sessionIgnoredSurfaces = new Set<string>();

export function isSessionIgnoredSurface(surface: string): boolean {
  return sessionIgnoredSurfaces.has(surface) || sessionIgnoredSurfaces.has(surface.toLowerCase());
}

export function addSessionIgnoredSurface(surface: string): void {
  const trimmed = surface.trim();
  if (!trimmed) return;
  sessionIgnoredSurfaces.add(trimmed);
  sessionIgnoredSurfaces.add(trimmed.toLowerCase());
}

let uiHost: HTMLDivElement | null = null;
let uiShadow: ShadowRoot | null = null;
let popoverCard: HTMLDivElement | null = null;
let toastEl: HTMLDivElement | null = null;
let toastTimer: number | null = null;
let activeCardContext: {
  editor: TrackedEditor;
  resolved: ResolvedIssue;
  anchorRect: DOMRect;
} | null = null;

let hoverDwellTimer: number | null = null;
let hoverHideTimer: number | null = null;
let isPointerInsideCard = false;
let pendingHoverTarget: {
  ed: TrackedEditor;
  resolved: ResolvedIssue;
  rect: DOMRect;
} | null = null;

function ensureShadowUi(): void {
  if (uiHost && uiShadow) {
    if (!uiHost.isConnected) {
      (document.documentElement || document.body).appendChild(uiHost);
    }
    return;
  }

  uiHost = document.createElement("div");
  uiHost.id = "zmbk-assistant-root";
  uiHost.setAttribute("data-zmbk-ui", "1");
  uiHost.style.cssText =
    "position:fixed!important;inset:0 auto auto 0!important;width:0!important;height:0!important;margin:0!important;padding:0!important;border:0!important;overflow:visible!important;pointer-events:none!important;z-index:2147483647!important;";
  uiShadow = uiHost.attachShadow({ mode: "open" });

  const style = document.createElement("style");
  style.textContent = shadowCardCss;

  popoverCard = document.createElement("div");
  popoverCard.className = "zmbk-card";
  popoverCard.setAttribute("popover", "manual");
  popoverCard.hidden = true;
  popoverCard.addEventListener("mouseenter", () => {
    isPointerInsideCard = true;
    cancelPendingHoverHide();
  });
  popoverCard.addEventListener("mouseleave", () => {
    isPointerInsideCard = false;
    scheduleHoverCardHide();
  });

  toastEl = document.createElement("div");
  toastEl.className = "zmbk-toast";
  toastEl.setAttribute("role", "status");
  toastEl.setAttribute("aria-live", "polite");
  toastEl.hidden = true;

  uiShadow.replaceChildren(style, popoverCard, toastEl);
  (document.documentElement || document.body).appendChild(uiHost);
}

export function showInPageToast(message: string, lang: ResolvedUiLanguage): void {
  ensureShadowUi();
  if (!toastEl) return;
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
  }
  toastEl.lang = lang;
  toastEl.textContent = message;
  toastEl.hidden = false;
  toastTimer = window.setTimeout(() => {
    toastTimer = null;
    if (toastEl) {
      toastEl.hidden = true;
      toastEl.textContent = "";
    }
  }, 2200);
}

export function cancelPendingHoverDwell(): void {
  if (hoverDwellTimer !== null) {
    window.clearTimeout(hoverDwellTimer);
    hoverDwellTimer = null;
  }
  pendingHoverTarget = null;
}

export function cancelPendingHoverHide(): void {
  if (hoverHideTimer !== null) {
    window.clearTimeout(hoverHideTimer);
    hoverHideTimer = null;
  }
}

export function scheduleHoverCardHide(delayMs = HOVER_HIDE_DELAY_MS): void {
  if (!isPopoverOpen() || isPointerInsideCard) {
    return;
  }
  cancelPendingHoverHide();
  hoverHideTimer = window.setTimeout(() => {
    hoverHideTimer = null;
    if (!isPointerInsideCard) {
      hideSuggestionCard();
    }
  }, delayMs);
}

export function hideSuggestionCard(): void {
  cancelPendingHoverDwell();
  cancelPendingHoverHide();
  isPointerInsideCard = false;
  if (popoverCard) {
    if (typeof popoverCard.hidePopover === "function") {
      try {
        if (popoverCard.matches(":popover-open")) {
          popoverCard.hidePopover();
        }
      } catch {
        // Ignore if popover is already closed or unsupported
      }
    }
    popoverCard.hidden = true;
    popoverCard.replaceChildren();
  }
  activeCardContext = null;
}

export function isPopoverOpen(): boolean {
  return Boolean(popoverCard && !popoverCard.hidden);
}

export function getActiveCardEditor(): TrackedEditor | null {
  return activeCardContext?.editor ?? null;
}

export function isActiveCardResolved(resolved: ResolvedIssue): boolean {
  return activeCardContext?.resolved === resolved;
}

export function isEventInsidePopover(ev: Event): boolean {
  return Boolean(uiHost && ev.composedPath().includes(uiHost));
}

export function scheduleHoverCardOpen(
  ed: TrackedEditor,
  resolved: ResolvedIssue,
  rect: DOMRect,
  bridge: PopoverBridge
): void {
  cancelPendingHoverHide();
  if (activeCardContext?.resolved === resolved) {
    cancelPendingHoverDwell();
    return;
  }
  if (pendingHoverTarget?.resolved === resolved) {
    pendingHoverTarget.rect = rect;
    return;
  }
  cancelPendingHoverDwell();
  pendingHoverTarget = { ed, resolved, rect };
  hoverDwellTimer = window.setTimeout(() => {
    const target = pendingHoverTarget;
    hoverDwellTimer = null;
    pendingHoverTarget = null;
    if (target && target.ed.el.isConnected) {
      openSuggestionCard(target.ed, target.resolved, target.rect, bridge);
    }
  }, HOVER_DWELL_MS);
}

function categoryLabel(cat: IssueCategory, lang: ResolvedUiLanguage): string {
  if (cat === "clitic") return t(lang, "cardCatClitic");
  if (cat === "deasc") return t(lang, "cardCatDeasc");
  return t(lang, "cardCatSpelling");
}

function applyIssueReplacement(
  ed: TrackedEditor,
  resolved: ResolvedIssue,
  replacement: string,
  bridge: PopoverBridge
): void {
  const { utf16Start, utf16End } = resolved.issue;

  if (ed.kind === "textcontrol") {
    replaceTextControlSpan(
      ed.el as HTMLTextAreaElement | HTMLInputElement,
      utf16Start,
      utf16End,
      replacement
    );
  } else {
    ed.textCacheDirty = true;
    rebuildEditorTextCache(ed);
    const liveRange =
      createDomRangeForUtf16Span(ed.cachedSlices, utf16Start, utf16End) ??
      resolved.range;
    if (!liveRange) {
      hideSuggestionCard();
      return;
    }
    replaceContentEditableRange(ed.el, liveRange, replacement);
  }

  ed.lastInputAt = 0;
  ed.activeWordRange = null;
  hideSuggestionCard();
  ed.lastHash = 0;
  bridge.onRecheckEditor(ed);
}

export function openSuggestionCard(
  ed: TrackedEditor,
  resolved: ResolvedIssue,
  anchorRect: DOMRect,
  bridge: PopoverBridge,
  options?: { focusFirstButton?: boolean }
): void {
  cancelPendingHoverDwell();
  cancelPendingHoverHide();
  isPointerInsideCard = false;
  ensureShadowUi();
  if (!popoverCard) return;

  activeCardContext = { editor: ed, resolved, anchorRect };
  const lang = bridge.getUiLanguage();
  popoverCard.lang = lang;

  const header = document.createElement("div");
  header.className = "zmbk-header";

  const catBadge = document.createElement("span");
  catBadge.className = `zmbk-cat-badge zmbk-cat-${resolved.issue.category}`;
  catBadge.textContent = categoryLabel(resolved.issue.category, lang);

  const morphBadge = document.createElement("span");
  morphBadge.className = "zmbk-morph-badge";
  morphBadge.textContent = t(lang, "cardAnalyzing");
  header.replaceChildren(catBadge, morphBadge);

  const sugContainer = document.createElement("div");
  sugContainer.className = "zmbk-suggestions";
  let firstSugBtn: HTMLButtonElement | null = null;
  for (const sug of resolved.issue.suggestions) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "zmbk-sug-btn";
    btn.textContent = sug;
    btn.addEventListener("mousedown", (ev) => {
      ev.preventDefault();
    });
    btn.addEventListener("click", (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      applyIssueReplacement(ed, resolved, sug, bridge);
    });
    if (!firstSugBtn) firstSugBtn = btn;
    sugContainer.appendChild(btn);
  }

  const footer = document.createElement("div");
  footer.className = "zmbk-footer";

  const footerLeft = document.createElement("div");
  footerLeft.className = "zmbk-footer-left";

  const rawWord = ed.cachedText
    .slice(resolved.issue.utf16Start, resolved.issue.utf16End)
    .trim();

  const ignoreBtn = document.createElement("button");
  ignoreBtn.type = "button";
  ignoreBtn.className = "zmbk-secondary-btn";
  ignoreBtn.dataset.zmbkAction = "ignore";
  ignoreBtn.textContent = t(lang, "cardIgnore");
  ignoreBtn.addEventListener("click", (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    if (rawWord) {
      sessionIgnoredSurfaces.add(rawWord);
    }
    hideSuggestionCard();
    bridge.onIgnoreSurface(rawWord);
  });

  const addDictBtn = document.createElement("button");
  addDictBtn.type = "button";
  addDictBtn.className = "zmbk-secondary-btn";
  addDictBtn.dataset.zmbkAction = "add-dict";
  addDictBtn.textContent = t(lang, "cardAddDict");
  addDictBtn.addEventListener("click", (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    void (async () => {
      await chrome.runtime.sendMessage({
        type: "ADD_USER_WORD",
        word: rawWord,
      });
      hideSuggestionCard();
      ed.lastHash = 0;
      bridge.onRecheckEditor(ed);
    })();
  });

  footerLeft.replaceChildren(ignoreBtn, addDictBtn);

  if (!ed.hasExcludedSubtrees) {
    const fixAllBtn = document.createElement("button");
    fixAllBtn.type = "button";
    fixAllBtn.className = "zmbk-secondary-btn";
    fixAllBtn.dataset.zmbkAction = "fix-all";
    fixAllBtn.textContent = t(lang, "cardFixAll");
    fixAllBtn.addEventListener("click", (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      void (async () => {
        ed.textCacheDirty = true;
        rebuildEditorTextCache(ed);
        const fullText = ed.cachedText;
        if (!fullText || fullText.length > LIMITS.LIVE_EDITOR_MAX_CHARS) {
          hideSuggestionCard();
          return;
        }
        if (ed.kind === "textcontrol") {
          const normText = await bridge.requestNormalize(fullText);
          if (normText && normText !== fullText) {
            applyIssueReplacement(
              ed,
              {
                issue: {
                  utf16Start: 0,
                  utf16End: fullText.length,
                  utf8Start: 0,
                  utf8End: 0,
                  category: "deasc",
                  replacement: normText,
                  suggestions: [normText],
                },
                range: null,
              },
              normText,
              bridge
            );
          } else {
            hideSuggestionCard();
          }
          return;
        }

        // For rich `contenteditable` surfaces, normalize per-line spans in reverse document order
        // so paragraph `<div>`/`<p>`/`<li>` blocks and empty `<br>` lines are never flattened.
        const lineSpans: Array<{ start: number; end: number; raw: string }> = [];
        let cursor = 0;
        for (const part of fullText.split("\n")) {
          const start = cursor;
          const end = cursor + part.length;
          if (part.trim().length > 0) {
            lineSpans.push({ start, end, raw: part });
          }
          cursor = end + 1;
        }
        if (lineSpans.length === 0) {
          hideSuggestionCard();
          return;
        }
        const rawJoined = lineSpans.map((l) => l.raw).join("\n");
        const normJoined = await bridge.requestNormalize(rawJoined);
        if (!normJoined || normJoined === rawJoined) {
          hideSuggestionCard();
          return;
        }
        const normLines = normJoined.split("\n");
        if (normLines.length !== lineSpans.length) {
          hideSuggestionCard();
          return;
        }
        for (let i = lineSpans.length - 1; i >= 0; i--) {
          if (normLines[i] === lineSpans[i].raw) continue;
          const liveRange = createDomRangeForUtf16Span(
            ed.cachedSlices,
            lineSpans[i].start,
            lineSpans[i].end
          );
          if (liveRange) {
            replaceContentEditableRange(ed.el, liveRange, normLines[i]);
          }
        }
        ed.lastInputAt = 0;
        ed.activeWordRange = null;
        hideSuggestionCard();
        ed.lastHash = 0;
        bridge.onRecheckEditor(ed);
      })();
    });
    footer.replaceChildren(footerLeft, fixAllBtn);
  } else {
    footer.replaceChildren(footerLeft);
  }

  popoverCard.replaceChildren(header, sugContainer, footer);
  popoverCard.hidden = false;
  if (typeof popoverCard.showPopover === "function") {
    try {
      if (!popoverCard.matches(":popover-open")) {
        popoverCard.showPopover();
      }
    } catch {
      // Fallback: fixed z-index: 2147483647 on :host still renders above page modals
    }
  }

  const viewportW = window.innerWidth;
  const viewportH = window.innerHeight;
  const measured = popoverCard.getBoundingClientRect();
  const cardW = measured.width > 0 ? measured.width : 310;
  const cardH = measured.height > 0 ? measured.height : 122;
  const left = Math.max(8, Math.min(anchorRect.left, viewportW - cardW - 12));
  let top = anchorRect.bottom + 6;
  if (top + cardH > viewportH - 8 && anchorRect.top - cardH - 6 > 8) {
    top = anchorRect.top - cardH - 6;
  }
  popoverCard.style.left = `${Math.round(left)}px`;
  popoverCard.style.top = `${Math.round(top)}px`;

  if (options?.focusFirstButton && firstSugBtn) {
    firstSugBtn.focus({ preventScroll: true });
  }

  void (async () => {
    const tokens = await bridge.requestAnalyze(resolved.issue.replacement);
    if (activeCardContext?.resolved !== resolved) return;
    const first = tokens?.[0];
    morphBadge.textContent = first ? `${first.lemma} (${first.pos})` : "";
  })();
}
