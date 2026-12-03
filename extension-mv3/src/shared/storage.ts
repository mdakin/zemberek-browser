import {
  DEFAULT_SETTINGS,
  LIMITS,
  type ExtensionSettings,
  type FieldScope,
} from "./protocol";

const SETTINGS_KEY = "zmbk_settings";
const SYNC_CHUNK_PREFIX = "zmbk_dict_chunk_";
const SYNC_META_KEY = "zmbk_dict_meta";
const LOCAL_OVERFLOW_KEY = "zmbk_dict_overflow";

// Stay safely inside chrome.storage.sync QUOTA_BYTES_PER_ITEM (8,192 B) and 100 KB total
const MAX_SYNC_CHUNKS = 10;
const MAX_BYTES_PER_CHUNK = 7_000;

const utf8Encoder = new TextEncoder();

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
  const engineProfile = stored?.engineProfile ?? fallback.engineProfile;
  const circumflexMode = stored?.circumflexMode ?? fallback.circumflexMode;
  return {
    enabled: Boolean(stored?.enabled ?? fallback.enabled),
    engineProfile: engineProfile === "lite" ? "lite" : "studio",
    circumflexMode:
      circumflexMode === "none" || circumflexMode === "full" || circumflexMode === "disambiguation"
        ? circumflexMode
        : fallback.circumflexMode,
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
  };
}

export async function loadSettings(): Promise<ExtensionSettings> {
  const raw = await chrome.storage.sync.get(SETTINGS_KEY);
  return parseSettings(raw[SETTINGS_KEY] as Partial<ExtensionSettings> | undefined);
}

export async function saveSettings(partial: Partial<ExtensionSettings>): Promise<ExtensionSettings> {
  const current = await loadSettings();
  const updated = parseSettings(partial, current);
  await chrome.storage.sync.set({ [SETTINGS_KEY]: updated });
  return updated;
}

export async function loadUserDictionary(): Promise<string[]> {
  const metaObj = await chrome.storage.sync.get(SYNC_META_KEY);
  const chunkCount = Number(metaObj[SYNC_META_KEY]?.chunkCount ?? 0);
  const hasOverflow = Boolean(metaObj[SYNC_META_KEY]?.hasOverflow);

  const words: string[] = [];
  if (chunkCount > 0) {
    const keys = Array.from(
      { length: Math.min(chunkCount, MAX_SYNC_CHUNKS) },
      (_, i) => `${SYNC_CHUNK_PREFIX}${i}`
    );
    const chunkData = await chrome.storage.sync.get(keys);
    for (const key of keys) {
      const arr = chunkData[key];
      if (Array.isArray(arr)) {
        for (const w of arr) {
          if (typeof w === "string" && w.trim()) {
            words.push(w.trim());
          }
        }
      }
    }
  }

  if (hasOverflow) {
    const localObj = await chrome.storage.local.get(LOCAL_OVERFLOW_KEY);
    const overflow = localObj[LOCAL_OVERFLOW_KEY];
    if (Array.isArray(overflow)) {
      for (const w of overflow) {
        if (typeof w === "string" && w.trim()) {
          words.push(w.trim());
        }
      }
    }
  }

  return Array.from(new Set(words));
}

export async function saveUserDictionary(words: readonly string[]): Promise<string[]> {
  const deduped = Array.from(
    new Set(
      words
        .map((w) => w.trim())
        .filter((w) => isValidCustomDictionaryWord(w))
    )
  ).slice(0, LIMITS.CUSTOM_DICT_MAX_WORDS);

  const chunks: string[][] = [];
  const overflow: string[] = [];
  let currentChunk: string[] = [];
  let currentBytes = 2; // "[]"

  for (const word of deduped) {
    const wordJsonBytes = utf8Encoder.encode(JSON.stringify(word)).byteLength + 1;
    if (currentBytes + wordJsonBytes > MAX_BYTES_PER_CHUNK && currentChunk.length > 0) {
      if (chunks.length < MAX_SYNC_CHUNKS) {
        chunks.push(currentChunk);
        currentChunk = [];
        currentBytes = 2;
      }
    }

    if (chunks.length >= MAX_SYNC_CHUNKS) {
      overflow.push(word);
    } else {
      currentChunk.push(word);
      currentBytes += wordJsonBytes;
      if (currentBytes > MAX_BYTES_PER_CHUNK) {
        chunks.push(currentChunk);
        currentChunk = [];
        currentBytes = 2;
      }
    }
  }
  if (currentChunk.length > 0) {
    if (chunks.length < MAX_SYNC_CHUNKS) {
      chunks.push(currentChunk);
    } else {
      overflow.push(...currentChunk);
    }
  }

  const prevMeta = await chrome.storage.sync.get(SYNC_META_KEY);
  const prevCount = Number(prevMeta[SYNC_META_KEY]?.chunkCount ?? 0);

  const syncPayload: Record<string, unknown> = {
    [SYNC_META_KEY]: {
      chunkCount: chunks.length,
      hasOverflow: overflow.length > 0,
    },
  };
  for (let i = 0; i < chunks.length; i++) {
    syncPayload[`${SYNC_CHUNK_PREFIX}${i}`] = chunks[i];
  }
  await chrome.storage.sync.set(syncPayload);

  if (prevCount > chunks.length) {
    const staleKeys: string[] = [];
    for (let i = chunks.length; i < prevCount; i++) {
      staleKeys.push(`${SYNC_CHUNK_PREFIX}${i}`);
    }
    await chrome.storage.sync.remove(staleKeys);
  }

  if (overflow.length > 0) {
    await chrome.storage.local.set({ [LOCAL_OVERFLOW_KEY]: overflow });
  } else {
    await chrome.storage.local.remove(LOCAL_OVERFLOW_KEY);
  }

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
