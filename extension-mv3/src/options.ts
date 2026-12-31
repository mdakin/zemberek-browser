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
  type FieldScope,
  type ResolvedUiLanguage,
  type UiLanguageOption,
} from "./shared/protocol";
import {
  SETTINGS_KEY,
  USER_DICT_KEY,
  isValidCustomDictionaryWord,
  normalizeDomainEntry,
} from "./shared/storage";
import { broadcastRecheckToTabs, renderChipList } from "./shared/ui-helpers";
import type { CircumflexOption } from "./wasm/zemberek-client";

const uiLangSelect = document.getElementById("opt-ui-lang") as HTMLSelectElement;
const fieldScopeSelect = document.getElementById("opt-field-scope") as HTMLSelectElement;
const autoTypingSelect = document.getElementById("opt-auto-typing") as HTMLSelectElement;
const circumflexSelect = document.getElementById("opt-circumflex") as HTMLSelectElement;
const ignoreNonTrCheckbox = document.getElementById("opt-ignore-non-tr") as HTMLInputElement;
const suppressNativeCheckbox = document.getElementById("opt-suppress-native") as HTMLInputElement;
const dictInput = document.getElementById("dict-word-input") as HTMLInputElement;
const btnAddWord = document.getElementById("btn-add-word") as HTMLButtonElement;
const dictChips = document.getElementById("dict-chips") as HTMLDivElement;
const domainInput = document.getElementById("domain-input") as HTMLInputElement;
const btnAddDomain = document.getElementById("btn-add-domain") as HTMLButtonElement;
const domainChips = document.getElementById("domain-chips") as HTMLDivElement;
const statusEl = document.getElementById("opt-status") as HTMLDivElement;

let currentLang: ResolvedUiLanguage = resolveUiLanguage("auto");
let statusTimer: number | null = null;
let lastAnnouncement = "";
let currentUserWords: string[] = [];
let currentDisabledDomains: string[] = [];

applyDocumentTranslations(document, currentLang);

function showSaved(customMessage?: string): void {
  if (statusTimer !== null) {
    window.clearTimeout(statusTimer);
  }
  let msg = customMessage ?? t(currentLang, "optSaved");
  if (msg === lastAnnouncement) {
    msg += "\u00A0";
  }
  lastAnnouncement = msg;
  statusEl.textContent = msg;
  statusTimer = window.setTimeout(() => {
    statusEl.textContent = "";
  }, 1800);
}

function renderDictionaryChips(words: readonly string[]): void {
  currentUserWords = [...words];
  renderChipList(dictChips, words, {
    formatAriaLabel: (word) => t(currentLang, "optRemoveWordAria", { word }),
    removeTitle: t(currentLang, "removeTitle"),
    onRemove: (word) => {
      void (async () => {
        const res = await chrome.runtime.sendMessage({
          type: "REMOVE_USER_WORD",
          word,
        });
        if (res?.ok) {
          renderDictionaryChips(res.userWords ?? []);
          showSaved(t(currentLang, "optWordRemoved", { word }));
          await broadcastRecheckToTabs();
        }
      })();
    },
  });
}

function renderDisabledDomainChips(domains: readonly string[]): void {
  currentDisabledDomains = [...domains];
  renderChipList(domainChips, domains, {
    formatAriaLabel: (domain) => t(currentLang, "optRemoveDomainAria", { domain }),
    removeTitle: t(currentLang, "removeTitle"),
    onRemove: (domain) => {
      void (async () => {
        const next = currentDisabledDomains.filter((d) => d !== domain);
        const res = await chrome.runtime.sendMessage({
          type: "UPDATE_SETTINGS",
          settings: { disabledDomains: next },
        });
        if (res?.ok && res.settings) {
          renderDisabledDomainChips((res.settings as ExtensionSettings).disabledDomains);
          showSaved(t(currentLang, "optDomainReenabled", { domain }));
          await broadcastRecheckToTabs();
        }
      })();
    },
  });
}

function syncSettingsControls(s: ExtensionSettings): void {
  const nextLang = resolveUiLanguage(s.uiLanguage);
  const langChanged = nextLang !== currentLang;
  currentLang = nextLang;
  applyDocumentTranslations(document, currentLang);

  uiLangSelect.value = s.uiLanguage;
  fieldScopeSelect.value = s.fieldScope;
  autoTypingSelect.value = s.autoTypingMode;
  circumflexSelect.value = s.circumflexMode;
  ignoreNonTrCheckbox.checked = s.ignoreNonTurkish;
  suppressNativeCheckbox.checked = s.suppressNativeSpellcheck;
  renderDisabledDomainChips(s.disabledDomains ?? []);
  if (langChanged) {
    renderDictionaryChips(currentUserWords);
  }
}

async function initOptions(): Promise<void> {
  const resp = await chrome.runtime.sendMessage({ type: "GET_STATE" });
  if (resp?.ok) {
    currentUserWords = [...(resp.userWords ?? [])];
    if (resp.settings) {
      syncSettingsControls(resp.settings as ExtensionSettings);
    }
    renderDictionaryChips(currentUserWords);
  }
}

async function persistSettings(partial: Partial<ExtensionSettings>): Promise<void> {
  const res = await chrome.runtime.sendMessage({
    type: "UPDATE_SETTINGS",
    settings: partial,
  });
  if (res?.ok && res.settings) {
    syncSettingsControls(res.settings as ExtensionSettings);
  }
  showSaved();
  await broadcastRecheckToTabs();
}

const submitNewWord = async (): Promise<void> => {
  const word = dictInput.value.trim();
  if (!word) return;
  if (!isValidCustomDictionaryWord(word)) {
    showSaved(
      t(currentLang, "optInvalidWord", {
        max: formatLocaleNumber(LIMITS.CUSTOM_WORD_MAX_CHARS, currentLang),
      })
    );
    return;
  }
  dictInput.value = "";
  const res = await chrome.runtime.sendMessage({
    type: "ADD_USER_WORD",
    word,
  });
  if (res?.ok) {
    const updatedWords: string[] = res.userWords ?? [];
    renderDictionaryChips(updatedWords);
    if (updatedWords.includes(word)) {
      showSaved(t(currentLang, "optWordAdded", { word }));
    } else {
      showSaved(t(currentLang, "optDictLimitReached"));
    }
    await broadcastRecheckToTabs();
  }
};

const submitNewDomain = async (): Promise<void> => {
  const raw = domainInput.value.trim();
  if (!raw) return;
  const domain = normalizeDomainEntry(raw);
  if (!domain) {
    showSaved(t(currentLang, "optInvalidDomain"));
    return;
  }
  domainInput.value = "";
  if (currentDisabledDomains.includes(domain)) {
    showSaved(t(currentLang, "optDomainAlreadyListed", { domain }));
    return;
  }
  if (currentDisabledDomains.length >= LIMITS.DISABLED_DOMAINS_MAX) {
    showSaved(
      t(currentLang, "optDomainLimitReached", {
        max: formatLocaleNumber(LIMITS.DISABLED_DOMAINS_MAX, currentLang),
      })
    );
    return;
  }
  const res = await chrome.runtime.sendMessage({
    type: "UPDATE_SETTINGS",
    settings: { disabledDomains: [...currentDisabledDomains, domain] },
  });
  if (res?.ok && res.settings) {
    renderDisabledDomainChips((res.settings as ExtensionSettings).disabledDomains);
    showSaved(t(currentLang, "optDomainPaused", { domain }));
    await broadcastRecheckToTabs();
  }
};

function bindImeSafeEnter(input: HTMLInputElement, onSubmit: () => Promise<void>): void {
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      if (ev.isComposing || ev.keyCode === 229) return;
      void onSubmit();
    }
  });
}

btnAddWord.addEventListener("click", () => void submitNewWord());
bindImeSafeEnter(dictInput, submitNewWord);

btnAddDomain.addEventListener("click", () => void submitNewDomain());
bindImeSafeEnter(domainInput, submitNewDomain);

uiLangSelect.addEventListener("change", () => {
  void persistSettings({ uiLanguage: uiLangSelect.value as UiLanguageOption });
});

fieldScopeSelect.addEventListener("change", () => {
  void persistSettings({ fieldScope: fieldScopeSelect.value as FieldScope });
});

autoTypingSelect.addEventListener("change", () => {
  void persistSettings({ autoTypingMode: autoTypingSelect.value as AutoTypingMode });
});

circumflexSelect.addEventListener("change", () => {
  void persistSettings({ circumflexMode: circumflexSelect.value as CircumflexOption });
});

ignoreNonTrCheckbox.addEventListener("change", () => {
  void persistSettings({ ignoreNonTurkish: ignoreNonTrCheckbox.checked });
});

suppressNativeCheckbox.addEventListener("change", () => {
  void persistSettings({ suppressNativeSpellcheck: suppressNativeCheckbox.checked });
});

chrome.storage.onChanged.addListener((changes, areaName) => {
  if (areaName !== "local") return;
  if (!(SETTINGS_KEY in changes) && !(USER_DICT_KEY in changes)) return;
  void (async () => {
    const resp = await chrome.runtime.sendMessage({ type: "GET_STATE" });
    if (resp?.ok) {
      currentUserWords = [...(resp.userWords ?? [])];
      if (resp.settings) {
        syncSettingsControls(resp.settings as ExtensionSettings);
      }
      renderDictionaryChips(currentUserWords);
    }
  })();
});

void initOptions();
