import type { ExtensionSettings } from "../shared/protocol";
import { isLiveCheckingAllowed } from "./eligibility";
import type { TrackedEditor } from "./types";

const origDescendantSpellcheck = new WeakMap<Element, string>();

function markSpellcheckMutationTurn(ed: TrackedEditor): void {
  if (ed.mutatingSpellcheckInTurn) return;
  ed.mutatingSpellcheckInTurn = true;
  queueMicrotask(() => {
    ed.mutatingSpellcheckInTurn = false;
  });
}

export function suppressEditorDescendantSpellcheck(ed: TrackedEditor): void {
  if (ed.kind !== "contenteditable") return;
  const explicitTrueNodes = ed.el.querySelectorAll('[spellcheck="true"]');
  for (let i = 0; i < explicitTrueNodes.length; i++) {
    const child = explicitTrueNodes[i];
    if (!origDescendantSpellcheck.has(child)) {
      origDescendantSpellcheck.set(child, child.getAttribute("spellcheck") ?? "true");
    }
    child.setAttribute("data-zmbk-suppress-native", "1");
    child.setAttribute("spellcheck", "false");
    if (child instanceof HTMLElement) {
      child.spellcheck = false;
    }
    ed.suppressedDescendants.add(child);
  }
}

function restoreEditorDescendantSpellcheck(ed: TrackedEditor): void {
  if (ed.suppressedDescendants.size === 0) return;
  for (const child of ed.suppressedDescendants) {
    child.removeAttribute("data-zmbk-suppress-native");
    const orig = origDescendantSpellcheck.get(child);
    if (orig !== undefined) {
      child.setAttribute("spellcheck", orig);
      if (child instanceof HTMLElement) {
        child.spellcheck = orig.toLowerCase() !== "false";
      }
      origDescendantSpellcheck.delete(child);
    }
  }
  ed.suppressedDescendants.clear();
}

export function restoreElementNativeSpellcheck(ed: TrackedEditor): void {
  markSpellcheckMutationTurn(ed);
  ed.el.removeAttribute("data-zmbk-suppress-native");
  if (ed.origSpellcheckAttr === null) {
    ed.el.removeAttribute("spellcheck");
    ed.el.spellcheck = true;
  } else {
    ed.el.setAttribute("spellcheck", ed.origSpellcheckAttr);
    ed.el.spellcheck = ed.origSpellcheckAttr.toLowerCase() !== "false";
  }
  restoreEditorDescendantSpellcheck(ed);
}

export function shouldSuppressNativeForEditor(
  ed: TrackedEditor,
  settings: ExtensionSettings
): boolean {
  return (
    isLiveCheckingAllowed(settings) &&
    settings.suppressNativeSpellcheck &&
    !ed.lastSkippedNonTurkish &&
    !ed.lastSkippedCode &&
    !ed.skippedOversized
  );
}

export function syncNativeSpellcheckState(
  ed: TrackedEditor,
  settings: ExtensionSettings
): void {
  if (shouldSuppressNativeForEditor(ed, settings)) {
    markSpellcheckMutationTurn(ed);
    if (ed.el.getAttribute("data-zmbk-suppress-native") !== "1") {
      ed.el.setAttribute("data-zmbk-suppress-native", "1");
    }
    if (ed.el.getAttribute("spellcheck") !== "false") {
      ed.el.setAttribute("spellcheck", "false");
    }
    if (ed.el.spellcheck !== false) {
      ed.el.spellcheck = false;
    }
    suppressEditorDescendantSpellcheck(ed);
  } else {
    restoreElementNativeSpellcheck(ed);
  }
}
