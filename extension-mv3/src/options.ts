import {
  LIMITS,
  type EngineProfile,
  type ExtensionSettings,
  type FieldScope,
} from "./shared/protocol";
import { isValidCustomDictionaryWord, normalizeDomainEntry } from "./shared/storage";
import { broadcastRecheckToTabs, renderChipList } from "./shared/ui-helpers";
import type { CircumflexOption } from "./wasm/zemberek-client";

const profileSelect = document.getElementById("opt-profile") as HTMLSelectElement;
const fieldScopeSelect = document.getElementById("opt-field-scope") as HTMLSelectElement;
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

let statusTimer: number | null = null;
let lastAnnouncement = "";
let currentDisabledDomains: string[] = [];

function showSaved(customMessage = "Ayarlar kaydedildi"): void {
  if (statusTimer !== null) {
    window.clearTimeout(statusTimer);
  }
  let msg = customMessage;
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
  renderChipList(dictChips, words, {
    formatAriaLabel: (word) => `${word} kelimesini kaldır`,
    onRemove: (word) => {
      void (async () => {
        const res = await chrome.runtime.sendMessage({
          type: "REMOVE_USER_WORD",
          word,
        });
        if (res?.ok) {
          renderDictionaryChips(res.userWords ?? []);
          showSaved(`"${word}" özel sözlükten kaldırıldı`);
          await broadcastRecheckToTabs();
        }
      })();
    },
  });
}

function renderDisabledDomainChips(domains: readonly string[]): void {
  currentDisabledDomains = [...domains];
  renderChipList(domainChips, domains, {
    formatAriaLabel: (domain) => `${domain} alan adını kaldır`,
    onRemove: (domain) => {
      void (async () => {
        const next = currentDisabledDomains.filter((d) => d !== domain);
        const res = await chrome.runtime.sendMessage({
          type: "UPDATE_SETTINGS",
          settings: { disabledDomains: next },
        });
        if (res?.ok && res.settings) {
          renderDisabledDomainChips((res.settings as ExtensionSettings).disabledDomains);
          showSaved(`"${domain}" yeniden etkinleştirildi`);
          await broadcastRecheckToTabs();
        }
      })();
    },
  });
}

function syncSettingsControls(s: ExtensionSettings): void {
  profileSelect.value = s.engineProfile;
  fieldScopeSelect.value = s.fieldScope;
  circumflexSelect.value = s.circumflexMode;
  ignoreNonTrCheckbox.checked = s.ignoreNonTurkish;
  suppressNativeCheckbox.checked = s.suppressNativeSpellcheck;
  renderDisabledDomainChips(s.disabledDomains ?? []);
}

async function initOptions(): Promise<void> {
  const resp = await chrome.runtime.sendMessage({ type: "GET_STATE" });
  if (resp?.ok) {
    if (resp.settings) {
      syncSettingsControls(resp.settings as ExtensionSettings);
    }
    renderDictionaryChips(resp.userWords ?? []);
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
      `Geçersiz giriş: boşluksuz tek bir kelime girin (en fazla ${LIMITS.CUSTOM_WORD_MAX_CHARS} karakter)`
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
      showSaved(`"${word}" özel sözlüğe eklendi`);
    } else {
      showSaved(`Özel sözlük sınırı dolu veya kelime eklenemedi`);
    }
    await broadcastRecheckToTabs();
  }
};

const submitNewDomain = async (): Promise<void> => {
  const raw = domainInput.value.trim();
  if (!raw) return;
  const domain = normalizeDomainEntry(raw);
  if (!domain) {
    showSaved("Geçersiz alan adı: örn. github.com şeklinde girin");
    return;
  }
  domainInput.value = "";
  if (currentDisabledDomains.includes(domain)) {
    showSaved(`"${domain}" zaten listede`);
    return;
  }
  if (currentDisabledDomains.length >= LIMITS.DISABLED_DOMAINS_MAX) {
    showSaved(`En fazla ${LIMITS.DISABLED_DOMAINS_MAX} site eklenebilir`);
    return;
  }
  const res = await chrome.runtime.sendMessage({
    type: "UPDATE_SETTINGS",
    settings: { disabledDomains: [...currentDisabledDomains, domain] },
  });
  if (res?.ok && res.settings) {
    renderDisabledDomainChips((res.settings as ExtensionSettings).disabledDomains);
    showSaved(`"${domain}" için denetim duraklatıldı`);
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

profileSelect.addEventListener("change", () => {
  void persistSettings({ engineProfile: profileSelect.value as EngineProfile });
});

fieldScopeSelect.addEventListener("change", () => {
  void persistSettings({ fieldScope: fieldScopeSelect.value as FieldScope });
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
  if (areaName === "session") return;
  if (areaName === "local" && !("zmbk_dict_overflow" in changes)) return;
  void (async () => {
    const resp = await chrome.runtime.sendMessage({ type: "GET_STATE" });
    if (resp?.ok) {
      if (resp.settings) {
        syncSettingsControls(resp.settings as ExtensionSettings);
      }
      renderDictionaryChips(resp.userWords ?? []);
    }
  })();
});

void initOptions();
