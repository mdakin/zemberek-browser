import { LIMITS } from "./protocol";

const SCRATCH_DRAFT_KEY = "zmbk_scratch_draft";

export interface CopyFeedbackController {
  report(button: HTMLButtonElement, ok: boolean, customMsg?: string): void;
  copyWithFeedback(button: HTMLButtonElement, text: string): Promise<void>;
}

export function createCopyFeedbackController(): CopyFeedbackController {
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

    let message = customMsg ?? (ok ? "Kopyalandı" : "Kopyalanamadı");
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

    saveImmediate(rawValue: string): Promise<void> {
      cancelPending();
      return chrome.storage.local
        .set({ [SCRATCH_DRAFT_KEY]: clamp(rawValue) })
        .then(() => undefined)
        .catch(() => undefined);
    },

    clear(): Promise<void> {
      cancelPending();
      return chrome.storage.local
        .remove(SCRATCH_DRAFT_KEY)
        .then(() => undefined)
        .catch(() => undefined);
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
    onRemove: (item: string) => void;
  }
): void {
  const nodes = items.map((item) => {
    const chip = document.createElement("span");
    chip.className = "chip";
    const text = document.createElement("span");
    text.textContent = item;
    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.ariaLabel = options.formatAriaLabel(item);
    delBtn.title = "Kaldır";
    delBtn.textContent = "×";
    delBtn.addEventListener("click", () => options.onRemove(item));
    chip.replaceChildren(text, delBtn);
    return chip;
  });
  container.replaceChildren(...nodes);
}
