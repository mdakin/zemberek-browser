import { LIMITS, type ExtensionSettings } from "./shared/protocol";

const scratchInput = document.getElementById("scratch-input") as HTMLTextAreaElement;
const btnNormalize = document.getElementById("btn-normalize") as HTMLButtonElement;
const btnDeasciify = document.getElementById("btn-deasciify") as HTMLButtonElement;
const btnCopy = document.getElementById("btn-copy") as HTMLButtonElement;
const btnClear = document.getElementById("btn-clear") as HTMLButtonElement;
const toggleEnabled = document.getElementById("toggle-enabled") as HTMLInputElement;
const btnOpenSidePanel = document.getElementById("btn-open-sidepanel") as HTMLButtonElement;
const btnOpenSettings = document.getElementById("btn-open-settings") as HTMLButtonElement;

const copyTimers = new WeakMap<HTMLButtonElement, number>();
let lastCopyMessage = "";
let draftSaveTimer: number | null = null;
let isBusy = false;

function setPopupBusy(busy: boolean): void {
  isBusy = busy;
  btnNormalize.disabled = busy;
  btnDeasciify.disabled = busy;
}

function schedulePopupDraftSave(val: string): void {
  if (draftSaveTimer !== null) {
    window.clearTimeout(draftSaveTimer);
  }
  draftSaveTimer = window.setTimeout(() => {
    draftSaveTimer = null;
    const bounded =
      val.length > LIMITS.POPUP_MAX_CHARS
        ? val.slice(0, LIMITS.POPUP_MAX_CHARS)
        : val;
    void chrome.storage.local.set({ zmbk_scratch_draft: bounded }).catch(() => null);
  }, LIMITS.DRAFT_SAVE_DEBOUNCE_MS);
}

function reportCopyResult(button: HTMLButtonElement, ok: boolean, customMsg?: string): void {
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
}

async function broadcastRecheck(): Promise<void> {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id) {
    await chrome.tabs.sendMessage(tab.id, { type: "RECHECK_ALL_EDITORS" }).catch(() => null);
  }
}

async function refreshPopupState(): Promise<void> {
  const [stateResp, savedDraft] = await Promise.all([
    chrome.runtime.sendMessage({ type: "GET_STATE" }),
    chrome.storage.local.get("zmbk_scratch_draft"),
  ]);

  if (typeof savedDraft.zmbk_scratch_draft === "string" && !scratchInput.value) {
    // Do not clobber longer Side Panel drafts simply by opening the Popup
    if (savedDraft.zmbk_scratch_draft.length <= LIMITS.POPUP_MAX_CHARS) {
      scratchInput.value = savedDraft.zmbk_scratch_draft;
    } else {
      scratchInput.placeholder =
        "Uzun taslak Yan Panelde kayıtlı (15.000+ karakter)…";
    }
  }

  if (stateResp?.ok) {
    const s = stateResp.settings as ExtensionSettings;
    toggleEnabled.checked = s.enabled;
  }
}

scratchInput.addEventListener("input", () => {
  schedulePopupDraftSave(scratchInput.value);
});

toggleEnabled.addEventListener("change", () => {
  void (async () => {
    await chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { enabled: toggleEnabled.checked },
    });
    await broadcastRecheck();
  })();
});

btnNormalize.addEventListener("click", () => {
  void (async () => {
    const text = scratchInput.value;
    if (!text.trim() || isBusy) return;
    if (text.length > LIMITS.POPUP_MAX_CHARS) {
      reportCopyResult(
        btnCopy,
        false,
        `En fazla ${LIMITS.POPUP_MAX_CHARS.toLocaleString("tr-TR")} karakter`
      );
      return;
    }
    setPopupBusy(true);
    try {
      const reply = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "NORMALIZE", text },
      });
      if (reply?.ok && typeof reply.result === "string") {
        scratchInput.value = reply.result;
        if (draftSaveTimer !== null) {
          window.clearTimeout(draftSaveTimer);
          draftSaveTimer = null;
        }
        await chrome.storage.local
          .set({ zmbk_scratch_draft: scratchInput.value.slice(0, LIMITS.POPUP_MAX_CHARS) })
          .catch(() => null);
      }
    } finally {
      setPopupBusy(false);
    }
  })();
});

btnDeasciify.addEventListener("click", () => {
  void (async () => {
    const text = scratchInput.value;
    if (!text.trim() || isBusy) return;
    if (text.length > LIMITS.POPUP_MAX_CHARS) {
      reportCopyResult(
        btnCopy,
        false,
        `En fazla ${LIMITS.POPUP_MAX_CHARS.toLocaleString("tr-TR")} karakter`
      );
      return;
    }
    setPopupBusy(true);
    try {
      const reply = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: {
          type: "DEASCIIFY",
          text,
        },
      });
      if (reply?.ok && typeof reply.result === "string") {
        scratchInput.value = reply.result;
        if (draftSaveTimer !== null) {
          window.clearTimeout(draftSaveTimer);
          draftSaveTimer = null;
        }
        await chrome.storage.local
          .set({ zmbk_scratch_draft: scratchInput.value.slice(0, LIMITS.POPUP_MAX_CHARS) })
          .catch(() => null);
      }
    } finally {
      setPopupBusy(false);
    }
  })();
});

btnCopy.addEventListener("click", () => {
  void (async () => {
    if (!scratchInput.value) return;
    try {
      await navigator.clipboard.writeText(scratchInput.value);
      reportCopyResult(btnCopy, true);
    } catch {
      reportCopyResult(btnCopy, false);
    }
  })();
});

btnClear.addEventListener("click", () => {
  if (draftSaveTimer !== null) {
    window.clearTimeout(draftSaveTimer);
    draftSaveTimer = null;
  }
  scratchInput.value = "";
  void chrome.storage.local.remove("zmbk_scratch_draft").catch(() => null);
  scratchInput.focus();
});

btnOpenSettings.addEventListener("click", () => {
  void chrome.runtime.openOptionsPage();
});

// Explicit Side Panel open trigger from Popup (`chrome-extensions` Mandatory Rule #2)
btnOpenSidePanel.addEventListener("click", () => {
  void (async () => {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab) {
      await chrome.sidePanel.open({ windowId: tab.windowId });
      window.close();
    }
  })();
});

void refreshPopupState();
