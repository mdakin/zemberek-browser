import { LIMITS, type EngineProfile, type ExtensionSettings } from "./shared/protocol";
import { isValidCustomDictionaryWord } from "./shared/storage";
import type { CircumflexOption } from "./wasm/zemberek-client";

const profileSelect = document.getElementById("opt-profile") as HTMLSelectElement;
const circumflexSelect = document.getElementById("opt-circumflex") as HTMLSelectElement;
const ignoreNonTrCheckbox = document.getElementById("opt-ignore-non-tr") as HTMLInputElement;
const suppressNativeCheckbox = document.getElementById("opt-suppress-native") as HTMLInputElement;
const dictInput = document.getElementById("dict-word-input") as HTMLInputElement;
const btnAddWord = document.getElementById("btn-add-word") as HTMLButtonElement;
const dictChips = document.getElementById("dict-chips") as HTMLDivElement;
const statusEl = document.getElementById("opt-status") as HTMLDivElement;

let statusTimer: number | null = null;
let lastAnnouncement = "";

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

async function broadcastRecheckAllTabs(): Promise<void> {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id) {
    await chrome.tabs.sendMessage(tab.id, { type: "RECHECK_ALL_EDITORS" }).catch(() => null);
  }
}

function renderChips(words: readonly string[]): void {
  const nodes = words.map((word) => {
    const chip = document.createElement("span");
    chip.className = "chip";
    const text = document.createElement("span");
    text.textContent = word;
    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.ariaLabel = `${word} kelimesini kaldır`;
    delBtn.title = "Kaldır";
    delBtn.textContent = "×";
    delBtn.addEventListener("click", () => {
      void (async () => {
        const res = await chrome.runtime.sendMessage({
          type: "REMOVE_USER_WORD",
          word,
        });
        if (res?.ok) {
          renderChips(res.userWords ?? []);
          showSaved(`"${word}" özel sözlükten kaldırıldı`);
          await broadcastRecheckAllTabs();
        }
      })();
    });
    chip.replaceChildren(text, delBtn);
    return chip;
  });
  dictChips.replaceChildren(...nodes);
}

async function initOptions(): Promise<void> {
  const resp = await chrome.runtime.sendMessage({ type: "GET_STATE" });
  if (resp?.ok) {
    if (resp.settings) {
      const s = resp.settings as ExtensionSettings;
      profileSelect.value = s.engineProfile;
      circumflexSelect.value = s.circumflexMode;
      ignoreNonTrCheckbox.checked = s.ignoreNonTurkish;
      suppressNativeCheckbox.checked = s.suppressNativeSpellcheck;
    }
    renderChips(resp.userWords ?? []);
  }
}

async function persistSettings(partial: Partial<ExtensionSettings>): Promise<void> {
  await chrome.runtime.sendMessage({
    type: "UPDATE_SETTINGS",
    settings: partial,
  });
  showSaved();
  await broadcastRecheckAllTabs();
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
    renderChips(updatedWords);
    if (updatedWords.includes(word)) {
      showSaved(`"${word}" özel sözlüğe eklendi`);
    } else {
      showSaved(`Özel sözlük sınırı dolu veya kelime eklenemedi`);
    }
    await broadcastRecheckAllTabs();
  }
};

btnAddWord.addEventListener("click", () => void submitNewWord());
dictInput.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter") {
    ev.preventDefault();
    void submitNewWord();
  }
});

profileSelect.addEventListener("change", () => {
  void persistSettings({ engineProfile: profileSelect.value as EngineProfile });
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
      renderChips(resp.userWords ?? []);
    }
  })();
});

void initOptions();
