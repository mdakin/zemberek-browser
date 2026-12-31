import {
  DEFAULT_SETTINGS,
  LIMITS,
  type AutoTypingMode,
  type ExtensionSettings,
  type FieldScope,
  type UiLanguageOption,
} from "./protocol";

export const SETTINGS_KEY = "zmbk_settings";
export const USER_DICT_KEY = "zmbk_user_words";

export function isValidCustomDictionaryWord(raw: string): boolean {
  const trimmed = raw.trim();
  if (trimmed.length < 1 || trimmed.length > LIMITS.CUSTOM_WORD_MAX_CHARS) {
    return false;
  }
  if (/\s/.test(trimmed)) {
    return false;
  }
  return /\p{L}/u.test(trimmed);
}

export function normalizeDomainEntry(raw: string): string | null {
  let candidate = raw.trim().toLowerCase();
  if (!candidate) return null;
  if (candidate.includes("://")) {
    try {
      candidate = new URL(candidate).hostname.toLowerCase();
    } catch {
      return null;
    }
  } else {
    candidate = candidate.split("/")[0]?.split(":")[0]?.trim() ?? "";
  }
  candidate = candidate.replace(/^\.+|\.+$/g, "");
  if (
    !candidate ||
    candidate.length > LIMITS.DOMAIN_MAX_CHARS ||
    /\s/.test(candidate) ||
    !/^[\p{L}\p{N}.-]+$/u.test(candidate)
  ) {
    return null;
  }
  return candidate;
}

export function isDomainInDisabledList(
  hostname: string,
  disabledDomains: readonly string[]
): boolean {
  const host = hostname.trim().toLowerCase().replace(/\.+$/g, "");
  if (!host || disabledDomains.length === 0) return false;
  for (const raw of disabledDomains) {
    const d = raw.trim().toLowerCase();
    if (!d) continue;
    if (host === d || host.endsWith(`.${d}`)) {
      return true;
    }
  }
  return false;
}

function sanitizeFieldScope(val: unknown): FieldScope {
  if (val === "prose" || val === "all-inputs" || val === "manual") {
    return val;
  }
  return DEFAULT_SETTINGS.fieldScope;
}

function sanitizeAutoTypingMode(val: unknown): AutoTypingMode {
  if (val === "off" || val === "deasciify" || val === "deasciify-and-typos") {
    return val;
  }
  return DEFAULT_SETTINGS.autoTypingMode;
}

function sanitizeUiLanguage(val: unknown): UiLanguageOption {
  if (val === "auto" || val === "tr" || val === "en") {
    return val;
  }
  return DEFAULT_SETTINGS.uiLanguage;
}

function sanitizeDisabledDomains(val: unknown): string[] {
  if (!Array.isArray(val)) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const item of val) {
    if (typeof item !== "string") continue;
    const norm = normalizeDomainEntry(item);
    if (norm && !seen.has(norm)) {
      seen.add(norm);
      out.push(norm);
      if (out.length >= LIMITS.DISABLED_DOMAINS_MAX) break;
    }
  }
  return out;
}

export function parseSettings(
  stored: Partial<ExtensionSettings> | undefined,
  fallback: ExtensionSettings = DEFAULT_SETTINGS
): ExtensionSettings {
  const circumflexMode = stored?.circumflexMode ?? fallback.circumflexMode;
  return {
    enabled: Boolean(stored?.enabled ?? fallback.enabled),
    circumflexMode:
      circumflexMode === "none" || circumflexMode === "full" || circumflexMode === "disambiguation"
        ? circumflexMode
        : fallback.circumflexMode,
    autoTypingMode:
      stored?.autoTypingMode !== undefined
        ? sanitizeAutoTypingMode(stored.autoTypingMode)
        : fallback.autoTypingMode,
    ignoreNonTurkish: Boolean(stored?.ignoreNonTurkish ?? fallback.ignoreNonTurkish),
    suppressNativeSpellcheck: Boolean(
      stored?.suppressNativeSpellcheck ?? fallback.suppressNativeSpellcheck
    ),
    fieldScope:
      stored?.fieldScope !== undefined
        ? sanitizeFieldScope(stored.fieldScope)
        : fallback.fieldScope,
    disabledDomains:
      stored?.disabledDomains !== undefined
        ? sanitizeDisabledDomains(stored.disabledDomains)
        : [...fallback.disabledDomains],
    showCharBar: Boolean(stored?.showCharBar ?? fallback.showCharBar),
    uiLanguage:
      stored?.uiLanguage !== undefined
        ? sanitizeUiLanguage(stored.uiLanguage)
        : fallback.uiLanguage,
  };
}

export async function loadSettings(): Promise<ExtensionSettings> {
  const raw = await chrome.storage.local.get(SETTINGS_KEY);
  return parseSettings(raw[SETTINGS_KEY] as Partial<ExtensionSettings> | undefined);
}

export async function saveSettings(
  partial: Partial<ExtensionSettings>
): Promise<ExtensionSettings> {
  const current = await loadSettings();
  const updated = parseSettings(partial, current);
  await chrome.storage.local.set({ [SETTINGS_KEY]: updated });
  return updated;
}

export async function loadUserDictionary(): Promise<string[]> {
  const localObj = await chrome.storage.local.get(USER_DICT_KEY);
  const rawList = localObj[USER_DICT_KEY];
  if (!Array.isArray(rawList)) {
    return [];
  }
  const words: string[] = [];
  for (const w of rawList) {
    if (typeof w === "string") {
      const trimmed = w.trim();
      if (isValidCustomDictionaryWord(trimmed)) {
        words.push(trimmed);
      }
    }
  }
  return Array.from(new Set(words)).slice(0, LIMITS.CUSTOM_DICT_MAX_WORDS);
}

export async function saveUserDictionary(words: readonly string[]): Promise<string[]> {
  const deduped = Array.from(
    new Set(
      words
        .map((w) => w.trim())
        .filter((w) => isValidCustomDictionaryWord(w))
    )
  ).slice(0, LIMITS.CUSTOM_DICT_MAX_WORDS);

  await chrome.storage.local.set({ [USER_DICT_KEY]: deduped });
  return deduped;
}

export async function addWordToDictionary(word: string): Promise<string[]> {
  const trimmed = word.trim();
  if (!isValidCustomDictionaryWord(trimmed)) return loadUserDictionary();
  const existing = await loadUserDictionary();
  if (existing.length >= LIMITS.CUSTOM_DICT_MAX_WORDS) {
    return existing;
  }
  if (!existing.includes(trimmed)) {
    existing.push(trimmed);
    return saveUserDictionary(existing);
  }
  return existing;
}

export async function removeWordFromDictionary(word: string): Promise<string[]> {
  const trimmed = word.trim();
  const existing = await loadUserDictionary();
  return saveUserDictionary(existing.filter((w) => w !== trimmed));
}
