import { resolveUiLanguage, t } from "./i18n";
import { LIMITS, type ResolvedUiLanguage } from "./protocol";

const SCRATCH_DRAFT_KEY = "zmbk_scratch_draft";

export interface CopyFeedbackController {
  report(button: HTMLButtonElement, ok: boolean, customMsg?: string): void;
  copyWithFeedback(button: HTMLButtonElement, text: string): Promise<void>;
}

export function createCopyFeedbackController(
  getLang: () => ResolvedUiLanguage = () => resolveUiLanguage("auto")
): CopyFeedbackController {
  const copyTimers = new WeakMap<HTMLButtonElement, number>();
  let lastCopyMessage = "";

  const report = (button: HTMLButtonElement, ok: boolean, customMsg?: string): void => {
    const tip = button.nextElementSibling as HTMLElement | null;
    const prevTimer = copyTimers.get(button);
    if (prevTimer !== undefined) {
      window.clearTimeout(prevTimer);
    }
    button.removeAttribute("data-copied");
    button.removeAttribute("data-failed");

    let message = customMsg ?? t(getLang(), ok ? "copied" : "copyFailed");
    if (message === lastCopyMessage) {
      message += "\u00A0";
    }
    lastCopyMessage = message;

    if (tip) {
      tip.textContent = "";
    }
    void button.offsetWidth;
    button.setAttribute(ok ? "data-copied" : "data-failed", "");
    if (tip) {
      requestAnimationFrame(() => {
        tip.textContent = message;
      });
    }

    copyTimers.set(
      button,
      window.setTimeout(() => {
        button.removeAttribute("data-copied");
        button.removeAttribute("data-failed");
        if (tip) {
          tip.textContent = "";
        }
      }, 1800)
    );
  };

  const copyWithFeedback = async (button: HTMLButtonElement, text: string): Promise<void> => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      report(button, true);
    } catch {
      report(button, false);
    }
  };

  return { report, copyWithFeedback };
}

export interface DraftStorageController {
  scheduleSave(rawValue: string): void;
  saveImmediate(rawValue: string): Promise<void>;
  clear(): Promise<void>;
  loadRaw(): Promise<string | undefined>;
}

export function createDraftStorageController(maxChars: number): DraftStorageController {
  let timer: number | null = null;

  const clamp = (val: string): string => (val.length > maxChars ? val.slice(0, maxChars) : val);

  const cancelPending = (): void => {
    if (timer !== null) {
      window.clearTimeout(timer);
      timer = null;
    }
  };

  return {
    scheduleSave(rawValue: string): void {
      cancelPending();
      timer = window.setTimeout(() => {
        timer = null;
        void chrome.storage.local.set({ [SCRATCH_DRAFT_KEY]: clamp(rawValue) }).catch(() => null);
      }, LIMITS.DRAFT_SAVE_DEBOUNCE_MS);
    },

    async saveImmediate(rawValue: string): Promise<void> {
      cancelPending();
      try {
        await chrome.storage.local.set({ [SCRATCH_DRAFT_KEY]: clamp(rawValue) });
      } catch {
        // Ignore transient quota errors
      }
    },

    async clear(): Promise<void> {
      cancelPending();
      try {
        await chrome.storage.local.remove(SCRATCH_DRAFT_KEY);
      } catch {
        // Ignore transient storage errors
      }
    },

    async loadRaw(): Promise<string | undefined> {
      const saved = await chrome.storage.local.get(SCRATCH_DRAFT_KEY);
      return typeof saved[SCRATCH_DRAFT_KEY] === "string" ? saved[SCRATCH_DRAFT_KEY] : undefined;
    },
  };
}

export async function broadcastRecheckToTabs(
  queryInfo: { active?: boolean; currentWindow?: boolean } = {}
): Promise<void> {
  const tabs = await chrome.tabs.query(queryInfo);
  await Promise.all(
    tabs.map((tab) =>
      tab.id
        ? chrome.tabs.sendMessage(tab.id, { type: "RECHECK_ALL_EDITORS" }).catch(() => null)
        : Promise.resolve(null)
    )
  );
}

export function renderChipList(
  container: HTMLElement,
  items: readonly string[],
  options: {
    formatAriaLabel: (item: string) => string;
    removeTitle?: string;
    onRemove: (item: string) => void;
  }
): void {
  const titleText = options.removeTitle ?? t(resolveUiLanguage("auto"), "removeTitle");
  const nodes = items.map((item) => {
    const chip = document.createElement("span");
    chip.className = "chip";
    const text = document.createElement("span");
    text.textContent = item;
    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.ariaLabel = options.formatAriaLabel(item);
    delBtn.title = titleText;
    delBtn.textContent = "×";
    delBtn.addEventListener("click", () => options.onRemove(item));
    chip.replaceChildren(text, delBtn);
    return chip;
  });
  container.replaceChildren(...nodes);
}

const TR_CHAR_PAIRS: ReadonlyArray<readonly [lower: string, upper: string]> = [
  ["ç", "Ç"],
  ["ğ", "Ğ"],
  ["ı", "İ"],
  ["ö", "Ö"],
  ["ş", "Ş"],
  ["ü", "Ü"],
];

export interface TurkishCharBarController {
  setVisible(visible: boolean): void;
  isVisible(): boolean;
  setLanguage(lang: ResolvedUiLanguage): void;
}

export function insertTextIntoTextarea(textarea: HTMLTextAreaElement, text: string): void {
  const start = textarea.selectionStart ?? textarea.value.length;
  const end = textarea.selectionEnd ?? start;
  const maxLen = textarea.maxLength;
  if (maxLen > 0 && textarea.value.length - (end - start) + text.length > maxLen) {
    return;
  }

  textarea.focus({ preventScroll: true });
  textarea.setSelectionRange(start, end);

  const beforeVal = textarea.value;
  let insertedByExec = false;
  try {
    insertedByExec = document.execCommand("insertText", false, text);
  } catch {
    insertedByExec = false;
  }

  if (!insertedByExec && textarea.value === beforeVal) {
    textarea.setRangeText(text, start, end, "end");
    textarea.dispatchEvent(
      new InputEvent("input", { bubbles: true, inputType: "insertText", data: text })
    );
  }
}

export function initTurkishCharBar(options: {
  barEl: HTMLElement;
  toggleBtn: HTMLButtonElement;
  textarea: HTMLTextAreaElement;
  initialLang?: ResolvedUiLanguage;
  onVisibilityChange?: (visible: boolean) => void;
}): TurkishCharBarController {
  const { barEl, toggleBtn, textarea, onVisibilityChange } = options;
  let shifted = false;

  const keyButtons: HTMLButtonElement[] = TR_CHAR_PAIRS.map(([lower, upper], idx) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "tr-char-key";
    btn.dataset.trIdx = String(idx);
    btn.textContent = lower;
    btn.title = `${lower} / ${upper}`;
    btn.addEventListener("mousedown", (ev) => {
      ev.preventDefault();
    });
    btn.addEventListener("click", (ev) => {
      const useUpper = ev.shiftKey ? !shifted : shifted;
      insertTextIntoTextarea(textarea, useUpper ? upper : lower);
    });
    return btn;
  });

  const shiftBtn = document.createElement("button");
  shiftBtn.type = "button";
  shiftBtn.className = "tr-char-shift";
  shiftBtn.setAttribute("aria-pressed", "false");
  shiftBtn.textContent = "⇧";
  shiftBtn.addEventListener("mousedown", (ev) => {
    ev.preventDefault();
  });

  const setLanguage = (lang: ResolvedUiLanguage): void => {
    shiftBtn.setAttribute("aria-label", t(lang, "charBarShiftAria"));
    shiftBtn.title = t(lang, "charBarShiftTitle");
  };
  setLanguage(options.initialLang ?? resolveUiLanguage("auto"));

  const syncShiftLabels = (): void => {
    shiftBtn.setAttribute("aria-pressed", String(shifted));
    for (let i = 0; i < TR_CHAR_PAIRS.length; i++) {
      keyButtons[i].textContent = shifted ? TR_CHAR_PAIRS[i][1] : TR_CHAR_PAIRS[i][0];
    }
  };

  shiftBtn.addEventListener("click", () => {
    shifted = !shifted;
    syncShiftLabels();
  });

  barEl.replaceChildren(...keyButtons, shiftBtn);

  const setVisible = (visible: boolean): void => {
    barEl.hidden = !visible;
    toggleBtn.setAttribute("aria-pressed", String(visible));
  };

  toggleBtn.addEventListener("mousedown", (ev) => {
    ev.preventDefault();
  });

  toggleBtn.addEventListener("click", () => {
    const next = barEl.hidden;
    setVisible(next);
    onVisibilityChange?.(next);
  });

  return {
    setVisible,
    isVisible: () => !barEl.hidden,
    setLanguage,
  };
}
