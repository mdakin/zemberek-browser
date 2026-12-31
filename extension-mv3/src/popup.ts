import {
  applyDocumentTranslations,
  formatLocaleNumber,
  resolveUiLanguage,
  t,
} from "./shared/i18n";
import {
  LIMITS,
  type AutoTypingMode,
  type ExtensionSettings,
  type ResolvedUiLanguage,
} from "./shared/protocol";
import {
  SETTINGS_KEY,
  isDomainInDisabledList,
  normalizeDomainEntry,
  parseSettings,
} from "./shared/storage";
import {
  broadcastRecheckToTabs,
  createCopyFeedbackController,
  createDraftStorageController,
  createTextUndoController,
  initTurkishCharBar,
} from "./shared/ui-helpers";

const scratchInput = document.getElementById("scratch-input") as HTMLTextAreaElement;
const popupCharBar = document.getElementById("popup-char-bar") as HTMLDivElement;
const btnToggleChars = document.getElementById("btn-toggle-chars") as HTMLButtonElement;
const btnNormalize = document.getElementById("btn-normalize") as HTMLButtonElement;
const btnDeasciify = document.getElementById("btn-deasciify") as HTMLButtonElement;
const btnUndo = document.getElementById("btn-undo") as HTMLButtonElement;
const btnCopy = document.getElementById("btn-copy") as HTMLButtonElement;
const btnClear = document.getElementById("btn-clear") as HTMLButtonElement;
const toggleEnabled = document.getElementById("toggle-enabled") as HTMLInputElement;
const siteToggleRow = document.getElementById("site-toggle-row") as HTMLDivElement;
const toggleSiteEnabled = document.getElementById("toggle-site-enabled") as HTMLInputElement;
const siteDomainBadge = document.getElementById("site-domain-badge") as HTMLSpanElement;
const popupAutoTypingSelect = document.getElementById("popup-auto-typing") as HTMLSelectElement;
const btnOpenSidePanel = document.getElementById("btn-open-sidepanel") as HTMLButtonElement;
const btnOpenSettings = document.getElementById("btn-open-settings") as HTMLButtonElement;

let currentLang: ResolvedUiLanguage = resolveUiLanguage("auto");
let hasLongSidePanelDraft = false;

const copyFeedback = createCopyFeedbackController(() => currentLang);
const draftStorage = createDraftStorageController(LIMITS.POPUP_MAX_CHARS);
const undoCtrl = createTextUndoController({
  textarea: scratchInput,
  undoBtn: btnUndo,
  onUndo: (restored) => {
    hasLongSidePanelDraft = false;
    void draftStorage.saveImmediate(restored);
  },
});
const charBar = initTurkishCharBar({
  barEl: popupCharBar,
  toggleBtn: btnToggleChars,
  textarea: scratchInput,
  initialLang: currentLang,
  onVisibilityChange: (visible) => {
    void chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { showCharBar: visible },
    });
  },
});

function applyPopupLanguage(lang: ResolvedUiLanguage): void {
  currentLang = lang;
  applyDocumentTranslations(document, lang);
  charBar.setLanguage(lang);
  if (hasLongSidePanelDraft && !scratchInput.value) {
    scratchInput.placeholder = t(lang, "popupLongDraftPlaceholder", {
      max: formatLocaleNumber(LIMITS.POPUP_MAX_CHARS, lang),
    });
  }
}

applyPopupLanguage(currentLang);

let isBusy = false;
let activeSiteHostname: string | null = null;
let cachedDisabledDomains: string[] = [];

function setPopupBusy(busy: boolean): void {
  isBusy = busy;
  btnNormalize.disabled = busy;
  btnDeasciify.disabled = busy;
  undoCtrl.syncButton(busy);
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

  if (stateResp?.ok && stateResp.settings) {
    const s = stateResp.settings as ExtensionSettings;
    applyPopupLanguage(resolveUiLanguage(s.uiLanguage));
    toggleEnabled.checked = s.enabled;
    popupAutoTypingSelect.value = s.autoTypingMode;
    popupAutoTypingSelect.disabled = !s.enabled;
    charBar.setVisible(Boolean(s.showCharBar));
    cachedDisabledDomains = [...(s.disabledDomains ?? [])];
  }

  if (savedDraft !== undefined && !scratchInput.value) {
    // Do not clobber longer Side Panel drafts simply by opening the Popup
    if (savedDraft.length <= LIMITS.POPUP_MAX_CHARS) {
      hasLongSidePanelDraft = false;
      scratchInput.value = savedDraft;
    } else {
      hasLongSidePanelDraft = true;
      scratchInput.placeholder = t(currentLang, "popupLongDraftPlaceholder", {
        max: formatLocaleNumber(LIMITS.POPUP_MAX_CHARS, currentLang),
      });
    }
  }

  const host = extractHttpHostname(activeTabs[0]?.url);
  activeSiteHostname = host;

  if (stateResp?.ok && stateResp.settings) {
    const s = stateResp.settings as ExtensionSettings;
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
      t(currentLang, "maxCharsBadge", {
        max: formatLocaleNumber(LIMITS.POPUP_MAX_CHARS, currentLang),
      })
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
      undoCtrl.applyProgrammaticChange(reply.result);
      await draftStorage.saveImmediate(scratchInput.value);
    }
  } finally {
    setPopupBusy(false);
  }
}

scratchInput.addEventListener("input", () => {
  hasLongSidePanelDraft = false;
  draftStorage.scheduleSave(scratchInput.value);
});

toggleEnabled.addEventListener("change", () => {
  void (async () => {
    toggleSiteEnabled.disabled = !toggleEnabled.checked;
    popupAutoTypingSelect.disabled = !toggleEnabled.checked;
    await chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { enabled: toggleEnabled.checked },
    });
    await broadcastRecheckToTabs({ currentWindow: true });
  })();
});

popupAutoTypingSelect.addEventListener("change", () => {
  void (async () => {
    await chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { autoTypingMode: popupAutoTypingSelect.value as AutoTypingMode },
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
  hasLongSidePanelDraft = false;
  undoCtrl.clearHistory();
  scratchInput.value = "";
  scratchInput.placeholder = t(currentLang, "popupPlaceholder");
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

chrome.storage.onChanged.addListener((changes, areaName) => {
  if (areaName !== "local" || !changes[SETTINGS_KEY]?.newValue) return;
  const parsed = parseSettings(changes[SETTINGS_KEY].newValue as Partial<ExtensionSettings>);
  applyPopupLanguage(resolveUiLanguage(parsed.uiLanguage));
  toggleEnabled.checked = parsed.enabled;
  popupAutoTypingSelect.value = parsed.autoTypingMode;
  popupAutoTypingSelect.disabled = !parsed.enabled;
  charBar.setVisible(parsed.showCharBar);
  cachedDisabledDomains = [...parsed.disabledDomains];
  if (activeSiteHostname) {
    toggleSiteEnabled.checked = !isDomainInDisabledList(activeSiteHostname, cachedDisabledDomains);
    toggleSiteEnabled.disabled = !parsed.enabled;
  }
});

document.addEventListener("keydown", (ev) => {
  if (ev.altKey && ev.shiftKey && !ev.ctrlKey && !ev.metaKey && ev.code === "KeyD") {
    ev.preventDefault();
    void runPopupTransform("DEASCIIFY");
  }
});

void refreshPopupState();
