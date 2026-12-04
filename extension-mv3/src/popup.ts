import { LIMITS, type ExtensionSettings } from "./shared/protocol";
import { isDomainInDisabledList, normalizeDomainEntry } from "./shared/storage";
import {
  broadcastRecheckToTabs,
  createCopyFeedbackController,
  createDraftStorageController,
  initTurkishCharBar,
} from "./shared/ui-helpers";

const scratchInput = document.getElementById("scratch-input") as HTMLTextAreaElement;
const popupCharBar = document.getElementById("popup-char-bar") as HTMLDivElement;
const btnToggleChars = document.getElementById("btn-toggle-chars") as HTMLButtonElement;
const btnNormalize = document.getElementById("btn-normalize") as HTMLButtonElement;
const btnDeasciify = document.getElementById("btn-deasciify") as HTMLButtonElement;
const btnCopy = document.getElementById("btn-copy") as HTMLButtonElement;
const btnClear = document.getElementById("btn-clear") as HTMLButtonElement;
const toggleEnabled = document.getElementById("toggle-enabled") as HTMLInputElement;
const siteToggleRow = document.getElementById("site-toggle-row") as HTMLDivElement;
const toggleSiteEnabled = document.getElementById("toggle-site-enabled") as HTMLInputElement;
const siteDomainBadge = document.getElementById("site-domain-badge") as HTMLSpanElement;
const btnOpenSidePanel = document.getElementById("btn-open-sidepanel") as HTMLButtonElement;
const btnOpenSettings = document.getElementById("btn-open-settings") as HTMLButtonElement;

const copyFeedback = createCopyFeedbackController();
const draftStorage = createDraftStorageController(LIMITS.POPUP_MAX_CHARS);
const charBar = initTurkishCharBar({
  barEl: popupCharBar,
  toggleBtn: btnToggleChars,
  textarea: scratchInput,
  onVisibilityChange: (visible) => {
    void chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { showCharBar: visible },
    });
  },
});

let isBusy = false;
let activeSiteHostname: string | null = null;
let cachedDisabledDomains: string[] = [];

function setPopupBusy(busy: boolean): void {
  isBusy = busy;
  btnNormalize.disabled = busy;
  btnDeasciify.disabled = busy;
}

function extractHttpHostname(url: string | undefined): string | null {
  if (!url || (!url.startsWith("http://") && !url.startsWith("https://"))) {
    return null;
  }
  return normalizeDomainEntry(url);
}

async function refreshPopupState(): Promise<void> {
  const [stateResp, savedDraft, activeTabs] = await Promise.all([
    chrome.runtime.sendMessage({ type: "GET_STATE" }),
    draftStorage.loadRaw(),
    chrome.tabs.query({ active: true, currentWindow: true }).catch(() => []),
  ]);

  if (savedDraft !== undefined && !scratchInput.value) {
    // Do not clobber longer Side Panel drafts simply by opening the Popup
    if (savedDraft.length <= LIMITS.POPUP_MAX_CHARS) {
      scratchInput.value = savedDraft;
    } else {
      scratchInput.placeholder =
        "Uzun taslak Yan Panelde kayıtlı (15.000+ karakter)…";
    }
  }

  const host = extractHttpHostname(activeTabs[0]?.url);
  activeSiteHostname = host;

  if (stateResp?.ok) {
    const s = stateResp.settings as ExtensionSettings;
    toggleEnabled.checked = s.enabled;
    charBar.setVisible(Boolean(s.showCharBar));
    cachedDisabledDomains = [...(s.disabledDomains ?? [])];
    if (host) {
      siteDomainBadge.textContent = host;
      toggleSiteEnabled.checked = !isDomainInDisabledList(host, cachedDisabledDomains);
      toggleSiteEnabled.disabled = !s.enabled;
      siteToggleRow.hidden = false;
    } else {
      siteToggleRow.hidden = true;
    }
  }
}

async function runPopupTransform(op: "NORMALIZE" | "DEASCIIFY"): Promise<void> {
  const text = scratchInput.value;
  if (!text.trim() || isBusy) return;
  if (text.length > LIMITS.POPUP_MAX_CHARS) {
    copyFeedback.report(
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
      payload: { type: op, text },
    });
    if (reply?.ok && typeof reply.result === "string") {
      scratchInput.value = reply.result;
      await draftStorage.saveImmediate(scratchInput.value);
    }
  } finally {
    setPopupBusy(false);
  }
}

scratchInput.addEventListener("input", () => {
  draftStorage.scheduleSave(scratchInput.value);
});

toggleEnabled.addEventListener("change", () => {
  void (async () => {
    toggleSiteEnabled.disabled = !toggleEnabled.checked;
    await chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { enabled: toggleEnabled.checked },
    });
    await broadcastRecheckToTabs({ currentWindow: true });
  })();
});

toggleSiteEnabled.addEventListener("change", () => {
  void (async () => {
    if (!activeSiteHostname) return;
    const host = activeSiteHostname;
    const next = toggleSiteEnabled.checked
      ? cachedDisabledDomains.filter((d) => !(host === d || host.endsWith(`.${d}`)))
      : cachedDisabledDomains.includes(host)
        ? cachedDisabledDomains
        : [...cachedDisabledDomains, host];
    const resp = await chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { disabledDomains: next },
    });
    if (resp?.ok && resp.settings) {
      cachedDisabledDomains = [...(resp.settings as ExtensionSettings).disabledDomains];
    }
    await broadcastRecheckToTabs({ currentWindow: true });
  })();
});

btnNormalize.addEventListener("click", () => void runPopupTransform("NORMALIZE"));
btnDeasciify.addEventListener("click", () => void runPopupTransform("DEASCIIFY"));
btnCopy.addEventListener("click", () => void copyFeedback.copyWithFeedback(btnCopy, scratchInput.value));

btnClear.addEventListener("click", () => {
  scratchInput.value = "";
  void draftStorage.clear();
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
