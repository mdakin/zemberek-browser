import { fnv1a32, LIMITS } from "../shared/protocol";
import type { WasmSpanIssue } from "../wasm/zemberek-client";
import {
  isExcludedRichSubtreeElement,
  isSensitiveTextControl,
  maskMarkdownCodeSpansPreservingOffsets,
} from "./eligibility";
import {
  ACTIVE_WORD_GRACE_MS,
  WORD_CHAR_RE,
  type ResolvedIssue,
  type TextNodeSlice,
  type TrackedEditor,
} from "./types";

const BLOCK_SEPARATOR_TAGS = new Set([
  "DIV", "P", "LI", "BR", "TR", "H1", "H2", "H3", "H4", "H5", "H6", "BLOCKQUOTE", "HR",
]);

export function getDeepActiveElement(): Element | null {
  let active: Element | null = document.activeElement;
  while (active && active.shadowRoot?.activeElement) {
    active = active.shadowRoot.activeElement;
  }
  return active;
}

export function supportsOpaqueValueRange(el: HTMLElement): boolean {
  return typeof (el as any).createValueRange === "function";
}

export function shouldUseMirrorForTextControl(el: HTMLElement): boolean {
  const valLen = ((el as HTMLTextAreaElement | HTMLInputElement).value ?? "").length;
  if (valLen <= LIMITS.LIVE_MIRROR_TEXTAREA_MAX_CHARS) {
    return true;
  }
  return !supportsOpaqueValueRange(el);
}

export function rebuildEditorTextCache(ed: TrackedEditor): void {
  if (!ed.textCacheDirty) return;

  if (ed.kind === "textcontrol") {
    const input = ed.el as HTMLTextAreaElement | HTMLInputElement;
    const rawVal = input.value ?? "";
    const maxLen =
      input instanceof HTMLTextAreaElement && !supportsOpaqueValueRange(ed.el)
        ? LIMITS.LIVE_MIRROR_TEXTAREA_MAX_CHARS
        : LIMITS.LIVE_EDITOR_MAX_CHARS;
    if (rawVal.length > maxLen) {
      ed.cachedText = "";
      ed.lastObservedTextLen = 0;
      ed.cachedSlices = [];
      ed.hasExcludedSubtrees = false;
      ed.skippedOversized = true;
      ed.textCacheDirty = false;
      return;
    }
    ed.skippedOversized = false;
    if (input instanceof HTMLTextAreaElement) {
      const { masked, didMask } = maskMarkdownCodeSpansPreservingOffsets(rawVal);
      ed.cachedText = masked;
      ed.hasExcludedSubtrees = didMask;
    } else {
      ed.cachedText = rawVal;
      ed.hasExcludedSubtrees = false;
    }
    ed.lastObservedTextLen = ed.cachedText.length;
    ed.cachedSlices = [];
    ed.textCacheDirty = false;
    return;
  }

  // MANDATORY (`highlight-text-ranges`): Use TreeWalker to collect text nodes — never touch innerHTML.
  let skippedAnySubtree = false;
  let pendingSeparator: "" | " " | "\n" = "";

  const walker = document.createTreeWalker(
    ed.el,
    NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT,
    {
      acceptNode(node: Node): number {
        if (node.nodeType === Node.ELEMENT_NODE) {
          const elem = node as Element;
          if (
            elem !== ed.el &&
            elem.getAttribute("aria-hidden")?.trim().toLowerCase() === "true"
          ) {
            return NodeFilter.FILTER_REJECT;
          }
          if (elem !== ed.el && isExcludedRichSubtreeElement(elem)) {
            skippedAnySubtree = true;
            if (pendingSeparator !== "\n") {
              pendingSeparator = " ";
            }
            return NodeFilter.FILTER_REJECT;
          }
          if (elem !== ed.el && BLOCK_SEPARATOR_TAGS.has(elem.tagName)) {
            pendingSeparator = "\n";
          }
          return NodeFilter.FILTER_SKIP;
        }
        return NodeFilter.FILTER_ACCEPT;
      },
    }
  );

  const slices: TextNodeSlice[] = [];
  const chunks: string[] = [];
  let cursorUtf16 = 0;
  let lastBlockContainer: Element | null = null;

  let current = walker.nextNode();
  while (current) {
    const textNode = current as Text;
    const val = textNode.nodeValue ?? "";
    if (val.length > 0) {
      let blockParent: Element | null = textNode.parentElement;
      while (
        blockParent &&
        blockParent !== ed.el &&
        !BLOCK_SEPARATOR_TAGS.has(blockParent.tagName)
      ) {
        blockParent = blockParent.parentElement;
      }
      if (
        lastBlockContainer !== null &&
        blockParent !== lastBlockContainer &&
        pendingSeparator === ""
      ) {
        pendingSeparator = "\n";
      }
      lastBlockContainer = blockParent;

      if (pendingSeparator) {
        if (cursorUtf16 > 0) {
          chunks.push(pendingSeparator);
          cursorUtf16 += 1;
        }
        pendingSeparator = "";
      }
      if (cursorUtf16 + val.length > LIMITS.LIVE_EDITOR_MAX_CHARS) {
        ed.cachedText = "";
        ed.lastObservedTextLen = 0;
        ed.cachedSlices = [];
        ed.hasExcludedSubtrees = false;
        ed.skippedOversized = true;
        ed.textCacheDirty = false;
        return;
      }
      slices.push({
        node: textNode,
        startUtf16: cursorUtf16,
        endUtf16: cursorUtf16 + val.length,
      });
      chunks.push(val);
      cursorUtf16 += val.length;
    }
    current = walker.nextNode();
  }

  ed.skippedOversized = false;
  ed.hasExcludedSubtrees = skippedAnySubtree;
  ed.cachedText = chunks.join("");
  ed.lastObservedTextLen = ed.cachedText.length;
  ed.cachedSlices = slices;
  ed.textCacheDirty = false;
}

function locateSliceIndex(slices: readonly TextNodeSlice[], utf16Offset: number): number {
  let lo = 0;
  let hi = slices.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    const s = slices[mid];
    if (utf16Offset < s.startUtf16) {
      hi = mid - 1;
    } else if (utf16Offset > s.endUtf16) {
      lo = mid + 1;
    } else {
      if (
        utf16Offset === s.endUtf16 &&
        mid + 1 < slices.length &&
        slices[mid + 1].startUtf16 === utf16Offset
      ) {
        return mid + 1;
      }
      return mid;
    }
  }
  return -1;
}

export function createDomRangeForUtf16Span(
  slices: readonly TextNodeSlice[],
  utf16Start: number,
  utf16End: number
): Range | null {
  if (slices.length === 0 || utf16End <= utf16Start) return null;
  const startIdx = locateSliceIndex(slices, utf16Start);
  if (startIdx < 0) return null;

  let endIdx = locateSliceIndex(slices, utf16End);
  if (endIdx < 0) endIdx = slices.length - 1;
  if (
    endIdx > 0 &&
    utf16End === slices[endIdx].startUtf16 &&
    slices[endIdx - 1].endUtf16 === utf16End
  ) {
    endIdx -= 1;
  }

  const startSlice = slices[startIdx];
  const endSlice = slices[endIdx];
  const localStart = Math.max(
    0,
    Math.min(startSlice.node.length, utf16Start - startSlice.startUtf16)
  );
  const localEnd = Math.max(
    0,
    Math.min(endSlice.node.length, utf16End - endSlice.startUtf16)
  );

  // MANDATORY (`highlight-text-ranges`): Set range start/end on Text nodes, not Element nodes.
  const range = new Range();
  range.setStart(startSlice.node, localStart);
  range.setEnd(endSlice.node, localEnd);
  return range;
}

/**
 * Detects when an inline-modifying rich editor (such as Gmail Compose's built-in spellcheck or
 * Smart Compose) wraps words in `<span>` or calls `splitText()` without changing the plain text,
 * detaching, collapsing, or truncating existing `CSS.highlights` `Range` objects.
 */
export function hasStaleContentEditableRange(ed: TrackedEditor): boolean {
  if (ed.kind !== "contenteditable" || ed.issues.length === 0) return false;
  for (const item of ed.issues) {
    const r = item.range;
    if (!r || r.collapsed || !r.startContainer.isConnected || !r.endContainer.isConnected) {
      return true;
    }
    const expectedLen = item.issue.utf16End - item.issue.utf16Start;
    if (r.toString().length !== expectedLen) {
      return true;
    }
  }
  return false;
}

export function rebindContentEditableIssueRanges(ed: TrackedEditor): boolean {
  if (ed.kind !== "contenteditable" || ed.issues.length === 0) return false;
  if (ed.textCacheDirty) {
    rebuildEditorTextCache(ed);
  }
  if (fnv1a32(ed.cachedText) !== ed.lastHash) {
    return false;
  }
  let reboundAny = false;
  for (const item of ed.issues) {
    const nextRange = createDomRangeForUtf16Span(
      ed.cachedSlices,
      item.issue.utf16Start,
      item.issue.utf16End
    );
    if (nextRange) {
      item.range = nextRange;
      reboundAny = true;
    }
  }
  return reboundAny;
}

export function isEditorFocused(ed: TrackedEditor): boolean {
  const active = getDeepActiveElement();
  return Boolean(active && (active === ed.el || ed.el.contains(active)));
}

export function resolveEditorCaretUtf16(ed: TrackedEditor): number | null {
  if (!isEditorFocused(ed)) return null;
  if (ed.textCacheDirty) {
    rebuildEditorTextCache(ed);
  }

  if (ed.kind === "textcontrol") {
    const ctrl = ed.el as HTMLTextAreaElement | HTMLInputElement;
    const start = ctrl.selectionStart;
    const end = ctrl.selectionEnd;
    return start !== null && start === end ? start : null;
  }

  const sel = window.getSelection();
  if (!sel || !sel.isCollapsed || !sel.anchorNode || !ed.el.contains(sel.anchorNode)) {
    return null;
  }

  const { anchorNode, anchorOffset } = sel;
  if (anchorNode.nodeType === Node.TEXT_NODE) {
    const slice = ed.cachedSlices.find((s) => s.node === anchorNode);
    return slice ? slice.startUtf16 + anchorOffset : null;
  }

  if (anchorNode.nodeType === Node.ELEMENT_NODE) {
    const elem = anchorNode as Element;
    if (anchorOffset > 0 && elem.childNodes.length > 0) {
      const prevChild = elem.childNodes[Math.min(anchorOffset - 1, elem.childNodes.length - 1)];
      for (let i = ed.cachedSlices.length - 1; i >= 0; i--) {
        const s = ed.cachedSlices[i];
        if (prevChild === s.node || prevChild.contains(s.node)) {
          return s.endUtf16;
        }
      }
    }
    if (elem.childNodes.length > 0) {
      const nextChild = elem.childNodes[Math.min(anchorOffset, elem.childNodes.length - 1)];
      for (let i = 0; i < ed.cachedSlices.length; i++) {
        const s = ed.cachedSlices[i];
        if (nextChild === s.node || nextChild.contains(s.node)) {
          return s.startUtf16;
        }
      }
    }
    return ed.cachedText.length;
  }

  return null;
}

export function getWordSpanAroundOffset(text: string, offset: number): [number, number] {
  const clamped = Math.max(0, Math.min(text.length, offset));
  let start = clamped;
  while (start > 0 && WORD_CHAR_RE.test(text[start - 1])) {
    start--;
  }
  let end = clamped;
  while (end < text.length && WORD_CHAR_RE.test(text[end])) {
    end++;
  }
  return [start, end];
}

export function getActiveTypingWordSpan(ed: TrackedEditor): [number, number] | null {
  if (ed.lastInputAt <= 0) return null;
  if (performance.now() - ed.lastInputAt >= ACTIVE_WORD_GRACE_MS) return null;
  const caret = resolveEditorCaretUtf16(ed);
  if (caret === null) return null;
  const span = getWordSpanAroundOffset(ed.cachedText, caret);
  return span[1] > span[0] ? span : null;
}

export function isIssueTouchingActiveWord(
  issue: WasmSpanIssue,
  activeWordSpan: [number, number] | null
): boolean {
  if (!activeWordSpan) return false;
  return issue.utf16End >= activeWordSpan[0] && issue.utf16Start <= activeWordSpan[1];
}

/**
 * Drops any cached issue overlapping the token currently being edited so stale underlines never
 * flash on `selectionchange`, and shifts downstream `textcontrol` issue coordinates into post-edit space.
 */
export function pruneAndShiftIssuesOnInput(
  ed: TrackedEditor,
  prevLen: number,
  caretUtf16: number | null,
  onChanged: () => void
): void {
  if (ed.issues.length === 0) return;
  const newLen = ed.cachedText.length;
  const delta = newLen - prevLen;

  if (caretUtf16 === null) {
    if (delta !== 0) onChanged();
    return;
  }

  const [wordStart, wordEnd] = getWordSpanAroundOffset(ed.cachedText, caretUtf16);
  const oldEditStart = delta > 0 ? Math.max(0, caretUtf16 - delta) : caretUtf16;
  const oldEditEnd = delta < 0 ? caretUtf16 - delta : oldEditStart;

  let mutated = false;
  const nextIssues: ResolvedIssue[] = [];

  for (const item of ed.issues) {
    const { utf16Start, utf16End } = item.issue;

    if (utf16End > oldEditStart && utf16Start < oldEditEnd) {
      mutated = true;
      continue;
    }

    let mappedStart = utf16Start;
    let mappedEnd = utf16End;
    if (delta !== 0 && utf16Start > oldEditEnd) {
      mappedStart = Math.max(0, utf16Start + delta);
      mappedEnd = Math.max(mappedStart, utf16End + delta);
      mutated = true;
    }

    if (wordEnd > wordStart && mappedEnd >= wordStart && mappedStart <= wordEnd) {
      mutated = true;
      continue;
    }

    if (ed.kind === "textcontrol") {
      if (mappedEnd <= newLen) {
        nextIssues.push(
          mappedStart !== utf16Start || mappedEnd !== utf16End
            ? {
                ...item,
                issue: {
                  ...item.issue,
                  utf16Start: mappedStart,
                  utf16End: mappedEnd,
                },
              }
            : item
        );
      } else {
        mutated = true;
      }
    } else {
      nextIssues.push(item);
    }
  }

  if (mutated) {
    ed.issues = nextIssues;
    onChanged();
  }
}

// ============================================================================
// Shared Undo-Preserving & Framework-Compatible Text Replacement
// ============================================================================

export function replaceTextControlSpan(
  ctrl: HTMLTextAreaElement | HTMLInputElement,
  utf16Start: number,
  utf16End: number,
  replacement: string
): void {
  ctrl.focus();
  ctrl.setSelectionRange(utf16Start, utf16End);

  const beforeVal = ctrl.value;
  let applied = false;
  try {
    applied = document.execCommand("insertText", false, replacement);
  } catch {
    applied = false;
  }

  if (!applied || ctrl.value === beforeVal) {
    const proto =
      ctrl instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype;
    const nativeSetter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
    const updated =
      beforeVal.slice(0, utf16Start) + replacement + beforeVal.slice(utf16End);
    if (nativeSetter) {
      nativeSetter.call(ctrl, updated);
    } else {
      ctrl.value = updated;
    }
    const caret = utf16Start + replacement.length;
    ctrl.setSelectionRange(caret, caret);
    ctrl.dispatchEvent(
      new InputEvent("input", {
        bubbles: true,
        composed: true,
        inputType: "insertReplacementText",
        data: replacement,
      })
    );
  }
}

export function replaceContentEditableRange(
  rootEl: HTMLElement,
  range: Range | null,
  replacement: string
): void {
  rootEl.focus();
  if (range) {
    const sel = window.getSelection();
    if (sel) {
      sel.removeAllRanges();
      sel.addRange(range);
    }
  }

  const snapshotBefore = rootEl.textContent ?? "";
  const beforeInputEv = new InputEvent("beforeinput", {
    inputType: "insertReplacementText",
    data: replacement,
    bubbles: true,
    cancelable: true,
    composed: true,
  });
  const notCancelled = rootEl.dispatchEvent(beforeInputEv);

  // ProseMirror / plain contenteditable let `beforeinput` proceed to native `insertText`;
  // Lexical / Slate intercept `beforeinput` directly when focused.
  if (notCancelled && (rootEl.textContent ?? "") === snapshotBefore) {
    document.execCommand("insertText", false, replacement);
  }
}

function copyTextSafeWithExecFallback(text: string): void {
  const execFallback = (): void => {
    const sel = window.getSelection();
    const savedRanges: Range[] = [];
    if (sel) {
      for (let i = 0; i < sel.rangeCount; i++) {
        savedRanges.push(sel.getRangeAt(i).cloneRange());
      }
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.setAttribute("data-zmbk-ignore", "true");
    ta.style.cssText = "position:fixed;left:-9999px;top:0;opacity:0;pointer-events:none;";
    (document.body || document.documentElement).appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
    } catch {
      // Ignore if blocked by page policy
    }
    ta.remove();
    if (sel) {
      sel.removeAllRanges();
      for (const r of savedRanges) {
        sel.addRange(r);
      }
    }
  };

  if (document.hasFocus() && navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(text).catch(() => {
      execFallback();
    });
  } else {
    execFallback();
  }
}

export type SelectionApplyOutcome = "replaced" | "copied" | "unchanged" | "noop";

/**
 * Reads the active page selection directly from `<textarea>` / `<input>` or `window.getSelection()`
 * so line breaks (`\n`, `\r\n`, blank lines, and trailing triple-click newlines) stripped by
 * Chromium's `chrome.contextMenus` `info.selectionText` are preserved verbatim.
 */
export function getActiveSelectionTextInPage(): string | null {
  const active = getDeepActiveElement();
  if (
    (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) &&
    isSensitiveTextControl(active)
  ) {
    return null;
  }
  if (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) {
    const start = active.selectionStart ?? 0;
    const end = active.selectionEnd ?? start;
    if (end > start) {
      const slice = active.value.slice(start, end);
      return slice.trim().length > 0 ? slice : null;
    }
  }

  const sel = window.getSelection();
  if (sel && sel.rangeCount > 0 && !sel.isCollapsed) {
    const raw = sel.toString();
    if (raw.trim().length > 0) {
      return raw;
    }
  }
  return null;
}

export function replaceActiveSelectionInPage(
  resultText: string,
  originalText?: string
): SelectionApplyOutcome {
  const active = getDeepActiveElement();
  if (
    (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) &&
    isSensitiveTextControl(active)
  ) {
    return "noop";
  }
  if (active instanceof HTMLTextAreaElement || active instanceof HTMLInputElement) {
    const start = active.selectionStart ?? 0;
    const end = active.selectionEnd ?? start;
    if (end > start) {
      const currentSlice = active.value.slice(start, end);
      if (currentSlice === resultText) {
        return "unchanged";
      }
      replaceTextControlSpan(active, start, end, resultText);
      return "replaced";
    }
    return "noop";
  }

  const sel = window.getSelection();
  if (active instanceof HTMLElement && active.isContentEditable) {
    if (originalText !== undefined && originalText === resultText) {
      return "unchanged";
    }
    let root: HTMLElement = active;
    while (root.parentElement && root.parentElement.isContentEditable) {
      root = root.parentElement;
    }
    replaceContentEditableRange(root, null, resultText);
    return "replaced";
  }

  // Native context menus can temporarily move `activeElement` to `<body>` while `Selection` remains inside a `contenteditable`
  if (sel && sel.rangeCount > 0 && !sel.isCollapsed) {
    const range = sel.getRangeAt(0).cloneRange();
    const anchorEl =
      sel.anchorNode instanceof HTMLElement ? sel.anchorNode : sel.anchorNode?.parentElement ?? null;
    if (anchorEl && anchorEl.isContentEditable) {
      if (originalText !== undefined && originalText === resultText) {
        return "unchanged";
      }
      let root: HTMLElement = anchorEl;
      while (root.parentElement && root.parentElement.isContentEditable) {
        root = root.parentElement;
      }
      replaceContentEditableRange(root, range, resultText);
      return "replaced";
    }
    if (sel.toString().trim().length > 0) {
      copyTextSafeWithExecFallback(resultText);
      return "copied";
    }
  }

  return "noop";
}
