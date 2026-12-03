import { LIMITS } from "../shared/protocol";
import mirrorOverlayCss from "./mirror-overlay.css";
import {
  getActiveTypingWordSpan,
  getDeepActiveElement,
  hasStaleContentEditableRange,
  isIssueTouchingActiveWord,
  rebindContentEditableIssueRanges,
  shouldUseMirrorForTextControl,
  supportsOpaqueValueRange,
} from "./text-map";
import type { ResolvedIssue, TrackedEditor } from "./types";

let rafHighlightScheduled = false;

export function scheduleHighlightFlush(
  trackedEditors: ReadonlyMap<HTMLElement, TrackedEditor>,
  onBeforeFlush?: () => void
): void {
  if (rafHighlightScheduled) return;
  rafHighlightScheduled = true;
  requestAnimationFrame(() => {
    rafHighlightScheduled = false;
    onBeforeFlush?.();
    flushAllHighlights(trackedEditors);
  });
}

function ensureTextareaMirror(ed: TrackedEditor): void {
  if (ed.mirrorHost && ed.mirrorContent) return;
  const host = document.createElement("div");
  host.setAttribute("data-zmbk-mirror", "1");
  host.style.cssText =
    "position:fixed!important;margin:0!important;padding:0!important;border:0!important;pointer-events:none!important;overflow:hidden!important;z-index:2147483640!important;";
  const shadow = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = mirrorOverlayCss;
  const surface = document.createElement("div");
  surface.className = "zmbk-mirror-surface";
  shadow.replaceChildren(style, surface);
  (document.documentElement || document.body).appendChild(host);
  ed.mirrorHost = host;
  ed.mirrorContent = surface;
}

interface MirrorReadSnapshot {
  ed: TrackedEditor;
  rect: DOMRect;
  computed: CSSStyleDeclaration;
  scrollTop: number;
  scrollLeft: number;
  isSingleLine: boolean;
  activeWordSpan: [number, number] | null;
}

function flushAllHighlights(
  trackedEditors: ReadonlyMap<HTMLElement, TrackedEditor>
): void {
  const spellingRanges: AbstractRange[] = [];
  const cliticRanges: AbstractRange[] = [];
  const deascRanges: AbstractRange[] = [];
  const mirrorReads: MirrorReadSnapshot[] = [];

  // Phase 1: Batch all DOM geometry/style READS first (zero layout thrashing!)
  for (const ed of trackedEditors.values()) {
    if (!ed.el.isConnected) continue;
    const activeWordSpan = getActiveTypingWordSpan(ed);

    if (ed.kind === "contenteditable") {
      if (hasStaleContentEditableRange(ed)) {
        rebindContentEditableIssueRanges(ed);
      }
      for (const item of ed.issues) {
        if (!item.range || isIssueTouchingActiveWord(item.issue, activeWordSpan)) continue;
        if (item.issue.category === "clitic") cliticRanges.push(item.range);
        else if (item.issue.category === "deasc") deascRanges.push(item.range);
        else spellingRanges.push(item.range);
      }
    } else if (!shouldUseMirrorForTextControl(ed.el) && supportsOpaqueValueRange(ed.el)) {
      if (ed.mirrorHost) {
        ed.mirrorHost.style.display = "none";
      }
      for (const item of ed.issues) {
        if (isIssueTouchingActiveWord(item.issue, activeWordSpan)) continue;
        try {
          const opaqueRange: AbstractRange = (ed.el as any).createValueRange(
            item.issue.utf16Start,
            item.issue.utf16End
          );
          if (item.issue.category === "clitic") cliticRanges.push(opaqueRange);
          else if (item.issue.category === "deasc") deascRanges.push(opaqueRange);
          else spellingRanges.push(opaqueRange);
        } catch {
          // Ignore stale offset
        }
      }
    } else {
      mirrorReads.push({
        ed,
        rect: ed.el.getBoundingClientRect(),
        computed: window.getComputedStyle(ed.el),
        scrollTop: (ed.el as HTMLTextAreaElement).scrollTop ?? 0,
        scrollLeft: (ed.el as HTMLTextAreaElement).scrollLeft ?? 0,
        isSingleLine: ed.el.tagName === "INPUT",
        activeWordSpan,
      });
    }
  }

  // Phase 2: Batch all `CSS.highlights` & Shadow-DOM mirror WRITES
  if (typeof CSS !== "undefined" && CSS.highlights && typeof Highlight !== "undefined") {
    CSS.highlights.delete("zmbk-spelling");
    CSS.highlights.delete("zmbk-clitic");
    CSS.highlights.delete("zmbk-deasc");

    if (spellingRanges.length > 0) {
      const h = new Highlight(...spellingRanges);
      h.priority = 3;
      CSS.highlights.set("zmbk-spelling", h);
    }
    if (cliticRanges.length > 0) {
      const h = new Highlight(...cliticRanges);
      h.priority = 2;
      CSS.highlights.set("zmbk-clitic", h);
    }
    if (deascRanges.length > 0) {
      const h = new Highlight(...deascRanges);
      h.priority = 1;
      CSS.highlights.set("zmbk-deasc", h);
    }
  }

  for (const snap of mirrorReads) {
    const { ed, rect, computed, scrollTop, scrollLeft, isSingleLine, activeWordSpan } = snap;
    const minW = isSingleLine ? LIMITS.MIN_INPUT_WIDTH_PX : LIMITS.MIN_EDITOR_WIDTH_PX;
    const visibleIssues =
      activeWordSpan === null
        ? ed.issues
        : ed.issues.filter((it) => !isIssueTouchingActiveWord(it.issue, activeWordSpan));

    if (
      visibleIssues.length === 0 ||
      rect.width < minW ||
      rect.height < LIMITS.MIN_EDITOR_HEIGHT_PX ||
      computed.visibility === "hidden" ||
      computed.display === "none"
    ) {
      if (ed.mirrorHost) {
        ed.mirrorHost.style.display = "none";
      }
      continue;
    }

    ensureTextareaMirror(ed);
    const host = ed.mirrorHost!;
    const surface = ed.mirrorContent!;

    const extraBottom = isSingleLine
      ? Math.max(0, 4 - (parseFloat(computed.paddingBottom) || 0))
      : 0;

    host.style.display = "block";
    host.style.left = `${rect.left}px`;
    host.style.top = `${rect.top}px`;
    host.style.width = `${rect.width}px`;
    host.style.height = `${rect.height + extraBottom}px`;

    surface.style.font = computed.font;
    surface.style.letterSpacing = computed.letterSpacing;
    surface.style.lineHeight = computed.lineHeight;
    surface.style.padding = computed.padding;
    surface.style.borderWidth = computed.borderWidth;
    surface.style.borderStyle = "solid";
    surface.style.borderColor = "transparent";
    surface.style.textAlign = computed.textAlign;
    surface.style.direction = computed.direction;
    surface.style.display = isSingleLine ? "flex" : "block";
    surface.style.alignItems = isSingleLine ? "center" : "";
    surface.style.whiteSpace = isSingleLine ? "pre" : "pre-wrap";
    surface.style.width = `${rect.width}px`;
    surface.style.height = isSingleLine ? `${rect.height}px` : "";
    surface.style.minHeight = `${rect.height}px`;
    surface.style.transform = `translate(${-scrollLeft}px, ${-scrollTop}px)`;

    const text = (ed.el as HTMLTextAreaElement | HTMLInputElement).value ?? "";
    const sorted = visibleIssues.toSorted(
      (a, b) => a.issue.utf16Start - b.issue.utf16Start
    );
    const nodes: Node[] = [];
    let pos = 0;

    for (const item of sorted) {
      const { utf16Start, utf16End, category } = item.issue;
      if (utf16Start < pos || utf16End > text.length) continue;
      if (utf16Start > pos) {
        nodes.push(document.createTextNode(text.slice(pos, utf16Start)));
      }
      const mark = document.createElement("span");
      mark.className = `zmbk-mark zmbk-mark-${category}`;
      mark.dataset.zmbkStart = String(utf16Start);
      mark.dataset.zmbkEnd = String(utf16End);
      mark.textContent = text.slice(utf16Start, utf16End);
      nodes.push(mark);
      pos = utf16End;
    }
    if (pos < text.length) {
      nodes.push(document.createTextNode(text.slice(pos)));
    }
    if (isSingleLine) {
      const lineWrap = document.createElement("span");
      lineWrap.style.whiteSpace = "pre";
      lineWrap.replaceChildren(...nodes);
      surface.replaceChildren(lineWrap);
    } else {
      surface.replaceChildren(...nodes);
    }
  }
}

export function hitTestEditorIssue(
  ed: TrackedEditor,
  clientX: number,
  clientY: number
): { resolved: ResolvedIssue; rect: DOMRect } | null {
  if (ed.issues.length === 0) return null;

  // Keyboard context-menu invocation (`Shift+F10` / Menu key dispatches clientX=0, clientY=0)
  if (clientX === 0 && clientY === 0 && getDeepActiveElement() === ed.el) {
    if (ed.kind === "textcontrol") {
      const ctrl = ed.el as HTMLTextAreaElement | HTMLInputElement;
      const caret = ctrl.selectionStart ?? -1;
      if (caret >= 0) {
        const hit = ed.issues.find(
          (it) => caret >= it.issue.utf16Start && caret <= it.issue.utf16End
        );
        if (hit) return { resolved: hit, rect: ed.el.getBoundingClientRect() };
      }
    } else {
      const sel = window.getSelection();
      if (sel && sel.anchorNode?.nodeType === Node.TEXT_NODE) {
        const slice = ed.cachedSlices.find((s) => s.node === sel.anchorNode);
        if (slice) {
          const globalUtf16 = slice.startUtf16 + sel.anchorOffset;
          const hit = ed.issues.find(
            (it) => globalUtf16 >= it.issue.utf16Start && globalUtf16 <= it.issue.utf16End
          );
          if (hit?.range) {
            return { resolved: hit, rect: hit.range.getBoundingClientRect() };
          }
        }
      }
    }
  }

  if (ed.kind === "contenteditable") {
    if (hasStaleContentEditableRange(ed)) {
      rebindContentEditableIssueRanges(ed);
    }
    for (const res of ed.issues) {
      if (!res.range) continue;
      const rects = res.range.getClientRects();
      for (let i = 0; i < rects.length; i++) {
        const r = rects[i];
        if (
          clientX >= r.left - 2 &&
          clientX <= r.right + 2 &&
          clientY >= r.top - 2 &&
          clientY <= r.bottom + 2
        ) {
          return { resolved: res, rect: r };
        }
      }
    }

    if (typeof document.caretPositionFromPoint === "function") {
      const pos = document.caretPositionFromPoint(clientX, clientY);
      if (pos && pos.offsetNode.nodeType === Node.TEXT_NODE) {
        const slice = ed.cachedSlices.find((s) => s.node === pos.offsetNode);
        if (slice) {
          const globalUtf16 = slice.startUtf16 + pos.offset;
          const hit = ed.issues.find(
            (it) =>
              globalUtf16 >= it.issue.utf16Start &&
              globalUtf16 <= it.issue.utf16End
          );
          if (hit?.range) {
            return { resolved: hit, rect: hit.range.getBoundingClientRect() };
          }
        }
      }
    }
    return null;
  }

  if (ed.mirrorHost && ed.mirrorHost.style.display !== "none" && ed.mirrorContent) {
    const marks = ed.mirrorContent.querySelectorAll<HTMLSpanElement>(".zmbk-mark");
    for (let i = 0; i < marks.length; i++) {
      const m = marks[i];
      const r = m.getBoundingClientRect();
      if (
        clientX >= r.left - 2 &&
        clientX <= r.right + 4 &&
        clientY >= r.top - 2 &&
        clientY <= r.bottom + 4
      ) {
        const start = Number(m.dataset.zmbkStart);
        const end = Number(m.dataset.zmbkEnd);
        const hit = ed.issues.find(
          (it) => it.issue.utf16Start === start && it.issue.utf16End === end
        );
        if (hit) {
          return { resolved: hit, rect: r };
        }
      }
    }
    return null;
  }

  if (supportsOpaqueValueRange(ed.el)) {
    for (const res of ed.issues) {
      try {
        const opaque = (ed.el as any).createValueRange(
          res.issue.utf16Start,
          res.issue.utf16End
        );
        if (typeof opaque?.getClientRects === "function") {
          const rects: DOMRectList = opaque.getClientRects();
          for (let i = 0; i < rects.length; i++) {
            const r = rects[i];
            if (
              clientX >= r.left - 2 &&
              clientX <= r.right + 4 &&
              clientY >= r.top - 2 &&
              clientY <= r.bottom + 4
            ) {
              return { resolved: res, rect: r };
            }
          }
        }
      } catch {
        // Ignore stale range
      }
    }
  }
  return null;
}
