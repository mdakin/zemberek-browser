import { formatLocaleNumber, resolveUiLanguage, t } from "./shared/i18n";
import { classifyTextOrthography, isSentenceLikelyTurkish } from "./shared/language-gate";
import {
  DEFAULT_SETTINGS,
  LIMITS,
  type AutoTypingMode,
  type ContentPortRequest,
  type ContentPortResponse,
  type ExtensionSettings,
} from "./shared/protocol";
import {
  CHECK_FLAG_FORCE_LITE,
  ZemberekWasmClient,
  type CircumflexOption,
  type TokenDisambiguation,
  type WasmSpanIssue,
} from "./wasm/zemberek-client";

const utf8Encoder = new TextEncoder();

function assertWithinWorkerTextLimit(
  text: string,
  maxChars: number = LIMITS.WORKER_MAX_TEXT_CHARS
): void {
  if (text.length > maxChars) {
    const lang = resolveUiLanguage(settings.uiLanguage);
    throw new Error(
      t(lang, "workerTooLongMax", {
        max: formatLocaleNumber(maxChars, lang),
      })
    );
  }
}

/**
 * Splits a multi-paragraph input (`<= WORKER_MAX_TEXT_CHARS`) into safe `<= WORKER_CHUNK_MAX_CHARS`
 * chunks along newline or whitespace boundaries so neither the `64 KiB` Wasm input buffer nor the
 * `128 KiB` output buffer can ever overflow even on dense UTF-8 text.
 */
function splitIntoSafeWasmChunks(
  text: string,
  maxChunkChars: number = LIMITS.WORKER_CHUNK_MAX_CHARS
): string[] {
  if (text.length <= maxChunkChars) {
    return [text];
  }
  const chunks: string[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    if (text.length - cursor <= maxChunkChars) {
      chunks.push(text.slice(cursor));
      break;
    }
    let cut = cursor + maxChunkChars;
    const nl = text.lastIndexOf("\n", cut);
    if (nl > cursor + (maxChunkChars >> 1)) {
      cut = nl + 1;
    } else {
      const sp = text.lastIndexOf(" ", cut);
      if (sp > cursor + (maxChunkChars >> 1)) {
        cut = sp + 1;
      }
    }
    // Avoid splitting an astral UTF-16 surrogate pair
    const prevCode = text.charCodeAt(cut - 1);
    if (prevCode >= 0xd800 && prevCode <= 0xdbff && cut < text.length) {
      cut += 1;
    }
    chunks.push(text.slice(cursor, cut));
    cursor = cut;
  }
  return chunks;
}

function normalizeSafe(client: ZemberekWasmClient, text: string): string {
  assertWithinWorkerTextLimit(text);
  if (!text) return "";
  const chunks = splitIntoSafeWasmChunks(text);
  if (chunks.length === 1) {
    return client.normalize(text);
  }
  return chunks.map((c) => client.normalize(c)).join("");
}

function deasciifySafe(
  client: ZemberekWasmClient,
  text: string,
  mode: CircumflexOption
): string {
  assertWithinWorkerTextLimit(text);
  if (!text) return "";
  const chunks = splitIntoSafeWasmChunks(text);
  if (chunks.length === 1) {
    return client.deasciify(text, mode);
  }
  return chunks.map((c) => client.deasciify(c, mode)).join("");
}

function analyzeSafe(
  client: ZemberekWasmClient,
  text: string
): TokenDisambiguation[] {
  assertWithinWorkerTextLimit(text, LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS);
  if (!text.trim()) return [];
  const chunks = splitIntoSafeWasmChunks(text, LIMITS.WORKER_ANALYZE_CHUNK_MAX_CHARS);
  if (chunks.length === 1) {
    return client.analyzeDisambiguate(text).slice(0, LIMITS.SIDE_PANEL_MAX_ANALYZE_TOKENS);
  }
  const merged: TokenDisambiguation[] = [];
  for (const chunk of chunks) {
    if (!chunk.trim()) continue;
    const part = client.analyzeDisambiguate(chunk);
    for (const tok of part) {
      merged.push(tok);
      if (merged.length >= LIMITS.SIDE_PANEL_MAX_ANALYZE_TOKENS) {
        return merged;
      }
    }
  }
  return merged;
}

let enginePromise: Promise<ZemberekWasmClient> | null = null;
let settings: ExtensionSettings = { ...DEFAULT_SETTINGS };
let cachedUserWords: string[] = [];

interface Utf16SentenceSpan {
  start: number;
  end: number;
  slice: string;
}

const SENTENCE_SPLIT_RE = /[^.!?\n]+(?:[.!?]+|\n|$)/g;

function splitRoughSentencesUtf16(text: string): Utf16SentenceSpan[] {
  const spans: Utf16SentenceSpan[] = [];
  SENTENCE_SPLIT_RE.lastIndex = 0;
  let m = SENTENCE_SPLIT_RE.exec(text);
  while (m) {
    const slice = m[0];
    if (slice.trim().length > 0) {
      spans.push({
        start: m.index,
        end: m.index + slice.length,
        slice,
      });
    }
    m = SENTENCE_SPLIT_RE.exec(text);
  }
  return spans;
}

function checkSingleChunkWithLanguageGate(
  client: ZemberekWasmClient,
  text: string,
  flags: number,
  ignoreNonTurkish: boolean,
  strictForeignOnly: boolean = false
): { issues: WasmSpanIssue[]; skippedNonTurkish: boolean } {
  // UTF-8 is at most 3 bytes per UTF-16 code unit; skip allocating a UTF-8 buffer when guaranteed <= capacity
  if (
    text.length * 3 > client.inputCapacity &&
    utf8Encoder.encode(text).byteLength > client.inputCapacity
  ) {
    throw new Error(t(resolveUiLanguage(settings.uiLanguage), "workerWasmCapExceeded"));
  }

  if (!ignoreNonTurkish) {
    return {
      issues: client.checkParagraph(text, flags),
      skippedNonTurkish: false,
    };
  }

  const sentences = splitRoughSentencesUtf16(text);
  if (sentences.length === 0) {
    return { issues: [], skippedNonTurkish: false };
  }

  const turkishMask = sentences.map((s) =>
    strictForeignOnly
      ? classifyTextOrthography(s.slice) !== "non-tr"
      : isSentenceLikelyTurkish(s.slice, client)
  );
  const trCount = turkishMask.filter(Boolean).length;

  if (trCount === 0) {
    return { issues: [], skippedNonTurkish: true };
  }

  const allIssues = client.checkParagraph(text, flags);
  if (trCount === sentences.length) {
    return { issues: allIssues, skippedNonTurkish: false };
  }

  // Mixed-language paragraph (e.g. Turkish + English sentences): keep issues only inside Turkish spans
  const filtered = allIssues.filter((iss) => {
    for (let i = 0; i < sentences.length; i++) {
      const s = sentences[i];
      if (iss.utf16Start >= s.start && iss.utf16Start < s.end) {
        return turkishMask[i];
      }
    }
    return true;
  });

  return { issues: filtered, skippedNonTurkish: false };
}

function checkParagraphWithLanguageGate(
  client: ZemberekWasmClient,
  text: string,
  flags: number,
  ignoreNonTurkish: boolean,
  strictForeignOnly: boolean = false
): { issues: WasmSpanIssue[]; skippedNonTurkish: boolean } {
  // Guard size BEFORE splitting sentences or running per-sentence language gate so oversized
  // pastes fail fast (<0.1 ms) instead of blocking the shared singleton Worker across open tabs!
  assertWithinWorkerTextLimit(text);
  const chunks = splitIntoSafeWasmChunks(text);
  if (chunks.length === 1) {
    return checkSingleChunkWithLanguageGate(
      client,
      text,
      flags,
      ignoreNonTurkish,
      strictForeignOnly
    );
  }

  const merged: WasmSpanIssue[] = [];
  let utf16Offset = 0;
  let utf8Offset = 0;
  let allSkippedNonTr = true;

  for (const chunk of chunks) {
    const res = checkSingleChunkWithLanguageGate(
      client,
      chunk,
      flags,
      ignoreNonTurkish,
      strictForeignOnly
    );
    if (!res.skippedNonTurkish) {
      allSkippedNonTr = false;
    }
    for (const iss of res.issues) {
      merged.push({
        ...iss,
        utf16Start: iss.utf16Start + utf16Offset,
        utf16End: iss.utf16End + utf16Offset,
        utf8Start: iss.utf8Start + utf8Offset,
        utf8End: iss.utf8End + utf8Offset,
      });
    }
    utf16Offset += chunk.length;
    utf8Offset += utf8Encoder.encode(chunk).byteLength;
  }

  return {
    issues: merged,
    skippedNonTurkish: allSkippedNonTr,
  };
}

function resolveBaseAssetUrl(filename: string): string {
  return new URL(filename, self.location.href).href;
}

async function ensureEngineLoaded(): Promise<ZemberekWasmClient> {
  if (!enginePromise) {
    enginePromise = (async () => {
      const [wasmResp, packResp] = await Promise.all([
        fetch(resolveBaseAssetUrl("zemberek_wasm.wasm")),
        fetch(resolveBaseAssetUrl("zemberek_studio.zmbk")),
      ]);
      if (!wasmResp.ok) {
        throw new Error(`Failed to fetch zemberek_wasm.wasm: HTTP ${wasmResp.status}`);
      }
      if (!packResp.ok) {
        throw new Error(`Failed to fetch zemberek_studio.zmbk: HTTP ${packResp.status}`);
      }
      const client = await ZemberekWasmClient.instantiate(wasmResp);
      await client.loadPackFromResponse(packResp, false);
      if (cachedUserWords.length > 0) {
        client.syncUserWords(cachedUserWords);
      }
      return client;
    })().catch((err) => {
      enginePromise = null;
      throw err;
    });
  }
  return enginePromise;
}

function runCheckOperation(
  client: ZemberekWasmClient,
  text: string,
  strictForeignOnly: boolean = false
): { issues: WasmSpanIssue[]; skippedNonTurkish: boolean; elapsedMs: number } {
  const t0 = performance.now();
  const { issues, skippedNonTurkish } = checkParagraphWithLanguageGate(
    client,
    text,
    0,
    settings.ignoreNonTurkish,
    strictForeignOnly
  );
  return {
    issues,
    skippedNonTurkish,
    elapsedMs: Number((performance.now() - t0).toFixed(3)),
  };
}

function computeAutoTypeReplacement(
  client: ZemberekWasmClient,
  mode: AutoTypingMode,
  sentencePrefix: string,
  rawWord: string
): string | null {
  if (
    mode === "off" ||
    !rawWord ||
    rawWord.length < 2 ||
    rawWord.length > 48 ||
    !sentencePrefix ||
    sentencePrefix.length > 600 ||
    !sentencePrefix.endsWith(rawWord)
  ) {
    return null;
  }
  if (settings.ignoreNonTurkish && classifyTextOrthography(sentencePrefix) === "non-tr") {
    return null;
  }

  const wordStart = sentencePrefix.length - rawWord.length;

  if (mode === "deasciify-and-typos") {
    const issues = client.checkParagraph(sentencePrefix, 0);
    const trailingIssue = issues.find(
      (iss) => iss.utf16Start === wordStart && iss.utf16End === sentencePrefix.length
    );
    if (trailingIssue?.highConfidence && trailingIssue.replacement !== rawWord) {
      return trailingIssue.replacement;
    }
  }

  if (/[cgiosuCGIOSU]/.test(rawWord)) {
    const deascPrefix = client.deasciify(sentencePrefix, settings.circumflexMode);
    if (deascPrefix.length === sentencePrefix.length) {
      const deascWord = deascPrefix.slice(wordStart);
      if (deascWord !== rawWord) {
        const toks = client.analyzeDisambiguate(deascWord);
        if (
          toks.length >= 1 &&
          toks.every((tk) => tk.known) &&
          client.checkParagraph(deascWord, CHECK_FLAG_FORCE_LITE).length === 0
        ) {
          return deascWord;
        }
        if (mode === "deasciify-and-typos") {
          const deascIssues = client.checkParagraph(deascPrefix, 0);
          const deascTrailing = deascIssues.find(
            (iss) => iss.utf16Start === wordStart && iss.utf16End === deascPrefix.length
          );
          if (deascTrailing?.highConfidence && deascTrailing.replacement !== rawWord) {
            return deascTrailing.replacement;
          }
        }
      }
    }
  }

  return null;
}

async function handlePortRequest(req: ContentPortRequest): Promise<ContentPortResponse> {
  const client = await ensureEngineLoaded();

  switch (req.type) {
    case "CHECK_PARAGRAPH": {
      const { issues, skippedNonTurkish, elapsedMs } = runCheckOperation(client, req.text);
      return {
        type: "CHECK_RESULT",
        reqId: req.reqId,
        paragraphHash: req.paragraphHash,
        issues,
        elapsedMs,
        skippedNonTurkish,
      };
    }

    case "ANALYZE_TOKEN":
      return {
        type: "ANALYZE_RESULT",
        reqId: req.reqId,
        tokens: analyzeSafe(client, req.text),
      };

    case "NORMALIZE_TEXT":
      return {
        type: "NORMALIZE_RESULT",
        reqId: req.reqId,
        result: normalizeSafe(client, req.text),
      };

    case "AUTOTYPE_WORD":
      return {
        type: "AUTOTYPE_RESULT",
        reqId: req.reqId,
        replacement: computeAutoTypeReplacement(
          client,
          req.mode,
          req.sentencePrefix,
          req.rawWord
        ),
      };
  }
}

self.addEventListener("message", (event: MessageEvent) => {
  const msg = event.data;
  if (!msg) return;

  if (msg.kind === "PORT_REQ") {
    const portId = Number(msg.portId);
    const req = msg.request as ContentPortRequest;
    (async () => {
      try {
        const response = await handlePortRequest(req);
        self.postMessage({ kind: "PORT_REPLY", portId, response });
      } catch (err) {
        self.postMessage({
          kind: "PORT_REPLY",
          portId,
          response: {
            type: "ERROR_RESULT",
            reqId: req.reqId,
            error: err instanceof Error ? err.message : String(err),
          } satisfies ContentPortResponse,
        });
      }
    })();
    return;
  }

  if (msg.kind === "RPC") {
    const rpcId = Number(msg.rpcId);
    (async () => {
      try {
        const client = await ensureEngineLoaded();
        let result: Record<string, unknown>;

        switch (msg.op) {
          case "SYNC_STATE": {
            if (msg.settings) {
              settings = { ...settings, ...msg.settings };
            }
            if (Array.isArray(msg.userWords)) {
              cachedUserWords = msg.userWords.map(String);
            }
            client.syncUserWords(cachedUserWords);
            result = {
              capabilities: client.capabilities,
              wasmMemoryBytes: client.memoryBytes,
            };
            break;
          }

          case "NORMALIZE":
            result = { result: normalizeSafe(client, String(msg.text ?? "")) };
            break;

          case "DEASCIIFY": {
            const mode = (msg.circumflexMode ?? settings.circumflexMode) as CircumflexOption;
            result = { result: deasciifySafe(client, String(msg.text ?? ""), mode) };
            break;
          }

          case "CHECK_PARAGRAPH":
            result = runCheckOperation(
              client,
              String(msg.text ?? ""),
              Boolean(msg.strictForeignOnly)
            );
            break;

          case "ANALYZE":
            result = { tokens: analyzeSafe(client, String(msg.text ?? "")) };
            break;

          case "STATS":
            result = {
              wasmMemoryBytes: client.memoryBytes,
              capabilities: client.capabilities,
              userWordCount: cachedUserWords.length,
            };
            break;

          default:
            throw new Error(`Unsupported worker op: ${String(msg.op)}`);
        }

        self.postMessage({ kind: "RPC_REPLY", rpcId, result });
      } catch (err) {
        self.postMessage({
          kind: "RPC_REPLY",
          rpcId,
          error: err instanceof Error ? err.message : String(err),
        });
      }
    })();
  }
});
