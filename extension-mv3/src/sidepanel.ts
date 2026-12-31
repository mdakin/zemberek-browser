import {
  applyDocumentTranslations,
  formatLocaleNumber,
  resolveUiLanguage,
  t,
  type MessageKey,
} from "./shared/i18n";
import {
  LIMITS,
  SIDEPANEL_PENDING_INSPECT_KEY,
  type ExtensionSettings,
  type PendingSidePanelInspect,
  type ResolvedUiLanguage,
} from "./shared/protocol";
import { SETTINGS_KEY, parseSettings } from "./shared/storage";
import {
  createCopyFeedbackController,
  createDraftStorageController,
  createTextUndoController,
  initTurkishCharBar,
} from "./shared/ui-helpers";
import type { TokenDisambiguation, WasmSpanIssue } from "./wasm/zemberek-client";

const statusEl = document.getElementById("sp-status") as HTMLSpanElement;
const editorEl = document.getElementById("sp-editor") as HTMLTextAreaElement;
const spCharBar = document.getElementById("sp-char-bar") as HTMLDivElement;
const btnToggleChars = document.getElementById("sp-btn-toggle-chars") as HTMLButtonElement;
const btnCheck = document.getElementById("sp-btn-check") as HTMLButtonElement;
const btnNormalize = document.getElementById("sp-btn-normalize") as HTMLButtonElement;
const btnDeasc = document.getElementById("sp-btn-deasc") as HTMLButtonElement;
const btnMorph = document.getElementById("sp-btn-morph") as HTMLButtonElement;
const btnUndo = document.getElementById("sp-btn-undo") as HTMLButtonElement;
const btnCopy = document.getElementById("sp-btn-copy") as HTMLButtonElement;
const btnClear = document.getElementById("sp-btn-clear") as HTMLButtonElement;
const btnSettings = document.getElementById("sp-btn-settings") as HTMLButtonElement;
const issuesContainer = document.getElementById("sp-issues") as HTMLDivElement;
const morphContainer = document.getElementById("sp-morph") as HTMLDivElement;

let currentLang: ResolvedUiLanguage = resolveUiLanguage("auto");

type IssuesViewState =
  | { kind: "idle" }
  | {
      kind: "issues";
      text: string;
      issues: readonly WasmSpanIssue[];
      skippedNonTurkish: boolean;
      maxVisible: number;
    }
  | { kind: "oversize"; currentLen: number };

type MorphViewState =
  | { kind: "idle" }
  | {
      kind: "tokens";
      tokens: readonly TokenDisambiguation[];
      selectedMode: boolean;
      maxVisible: number;
    }
  | { kind: "oversize"; currentLen: number };

let lastIssuesView: IssuesViewState = { kind: "idle" };
let lastMorphView: MorphViewState = { kind: "idle" };

const copyFeedback = createCopyFeedbackController(() => currentLang);
const draftStorage = createDraftStorageController(LIMITS.DRAFT_STORAGE_MAX_CHARS);
const undoCtrl = createTextUndoController({
  textarea: editorEl,
  undoBtn: btnUndo,
  onUndo: (restored) => {
    void (async () => {
      await draftStorage.saveImmediate(restored);
      if (!restored.trim()) {
        resetPanelsToIdle();
      } else if (restored.length <= LIMITS.POPUP_MAX_CHARS) {
        await runCheck();
      } else {
        statusEl.textContent = "";
      }
    })();
  },
});
const charBar = initTurkishCharBar({
  barEl: spCharBar,
  toggleBtn: btnToggleChars,
  textarea: editorEl,
  initialLang: currentLang,
  onVisibilityChange: (visible) => {
    void chrome.runtime.sendMessage({
      type: "UPDATE_SETTINGS",
      settings: { showCharBar: visible },
    });
  },
});

let isBusy = false;
let lastHandledInspectId = 0;

function setActionButtonsBusy(busy: boolean): void {
  isBusy = busy;
  btnCheck.disabled = busy;
  btnNormalize.disabled = busy;
  btnDeasc.disabled = busy;
  btnMorph.disabled = busy;
  undoCtrl.syncButton(busy);
}

function showContainerMessage(container: HTMLElement, text: string): void {
  const span = document.createElement("span");
  span.className = "meta";
  span.textContent = text;
  container.replaceChildren(span);
}

function resetPanelsToIdle(): void {
  lastIssuesView = { kind: "idle" };
  lastMorphView = { kind: "idle" };
  statusEl.textContent = "";
  showContainerMessage(issuesContainer, t(currentLang, "spIssuesIdle"));
  showContainerMessage(morphContainer, t(currentLang, "spMorphIdle"));
}

function applySidePanelLanguage(lang: ResolvedUiLanguage): void {
  currentLang = lang;
  applyDocumentTranslations(document, lang);
  charBar.setLanguage(lang);

  if (lastIssuesView.kind === "idle") {
    showContainerMessage(issuesContainer, t(lang, "spIssuesIdle"));
  } else if (lastIssuesView.kind === "issues") {
    renderIssues(
      lastIssuesView.text,
      lastIssuesView.issues,
      lastIssuesView.skippedNonTurkish,
      lastIssuesView.maxVisible
    );
  } else if (lastIssuesView.kind === "oversize") {
    const maxFmt = formatLocaleNumber(LIMITS.SIDE_PANEL_MAX_CHARS, lang);
    statusEl.textContent = t(lang, "maxCharsBadge", { max: maxFmt });
    showContainerMessage(
      issuesContainer,
      t(lang, "spOversizeTextError", {
        current: formatLocaleNumber(lastIssuesView.currentLen, lang),
        max: maxFmt,
      })
    );
  }

  if (lastMorphView.kind === "idle") {
    showContainerMessage(morphContainer, t(lang, "spMorphIdle"));
  } else if (lastMorphView.kind === "tokens") {
    renderMorphTokens(
      lastMorphView.tokens,
      lastMorphView.selectedMode,
      lastMorphView.maxVisible
    );
  } else if (lastMorphView.kind === "oversize") {
    const maxFmt = formatLocaleNumber(LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS, lang);
    statusEl.textContent = t(lang, "maxCharsBadge", { max: maxFmt });
    showContainerMessage(
      morphContainer,
      t(lang, "spOversizeAnalyzeError", {
        current: formatLocaleNumber(lastMorphView.currentLen, lang),
        max: maxFmt,
      })
    );
  }
}

applyDocumentTranslations(document, currentLang);

async function applyInspectPayload(payload: PendingSidePanelInspect | undefined): Promise<void> {
  if (!payload || typeof payload.text !== "string" || payload.id === lastHandledInspectId) {
    return;
  }
  lastHandledInspectId = payload.id;
  await chrome.storage.local.remove(SIDEPANEL_PENDING_INSPECT_KEY).catch(() => null);

  const clipped = payload.text.slice(0, LIMITS.SIDE_PANEL_MAX_CHARS);
  undoCtrl.clearHistory();
  editorEl.value = clipped;
  await draftStorage.saveImmediate(clipped);

  if (!clipped.trim()) {
    resetPanelsToIdle();
    return;
  }

  if (isBusy) return;
  setActionButtonsBusy(true);
  try {
    const canAnalyze = clipped.length <= LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS;
    const [checkReply, morphReply] = await Promise.all([
      chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "CHECK_PARAGRAPH", text: clipped, strictForeignOnly: true },
      }),
      canAnalyze
        ? chrome.runtime.sendMessage({
            type: "PROXY_OFFSCREEN",
            payload: { type: "ANALYZE", text: clipped },
          })
        : Promise.resolve(null),
    ]);

    if (canAnalyze && morphReply?.ok && Array.isArray(morphReply.tokens)) {
      renderMorphTokens(morphReply.tokens as TokenDisambiguation[], false);
    } else {
      lastMorphView = { kind: "idle" };
      showContainerMessage(morphContainer, t(currentLang, "spMorphIdle"));
    }

    if (checkReply?.ok && Array.isArray(checkReply.issues)) {
      renderIssues(
        clipped,
        checkReply.issues as WasmSpanIssue[],
        Boolean(checkReply.skippedNonTurkish)
      );
    } else if (checkReply?.error) {
      statusEl.textContent = t(currentLang, "spLimitExceeded");
      showContainerMessage(issuesContainer, String(checkReply.error));
    }
  } finally {
    setActionButtonsBusy(false);
  }
}

async function initSidePanel(): Promise<void> {
  const [stateResp, pendingRaw] = await Promise.all([
    chrome.runtime.sendMessage({ type: "GET_STATE" }).catch(() => null),
    chrome.storage.local
      .get(SIDEPANEL_PENDING_INSPECT_KEY)
      .catch(() => ({} as Record<string, unknown>)),
  ]);
  if (stateResp?.ok && stateResp.settings) {
    const s = stateResp.settings as ExtensionSettings;
    applySidePanelLanguage(resolveUiLanguage(s.uiLanguage));
    charBar.setVisible(Boolean(s.showCharBar));
  }
  const pending = pendingRaw[SIDEPANEL_PENDING_INSPECT_KEY] as
    | PendingSidePanelInspect
    | undefined;
  if (pending && typeof pending.text === "string") {
    await applyInspectPayload(pending);
    return;
  }

  const saved = await draftStorage.loadRaw();
  if (saved !== undefined) {
    editorEl.value = saved.slice(0, LIMITS.SIDE_PANEL_MAX_CHARS);
  }
}

editorEl.addEventListener("paste", (ev) => {
  const pasted = ev.clipboardData?.getData("text") ?? "";
  if (!pasted) return;
  const selLen = Math.max(
    0,
    (editorEl.selectionEnd ?? 0) - (editorEl.selectionStart ?? 0)
  );
  const projected = editorEl.value.length - selLen + pasted.length;
  if (projected > LIMITS.SIDE_PANEL_MAX_CHARS) {
    statusEl.textContent = t(currentLang, "maxCharsBadge", {
      max: formatLocaleNumber(LIMITS.SIDE_PANEL_MAX_CHARS, currentLang),
    });
  }
});

editorEl.addEventListener("input", () => {
  draftStorage.scheduleSave(editorEl.value);
});

function renderIssues(
  text: string,
  issues: readonly WasmSpanIssue[],
  skippedNonTurkish: boolean,
  maxVisible: number = LIMITS.SIDE_PANEL_ISSUE_PAGE_SIZE
): void {
  lastIssuesView = { kind: "issues", text, issues, skippedNonTurkish, maxVisible };

  if (skippedNonTurkish) {
    statusEl.textContent = "";
    showContainerMessage(issuesContainer, t(currentLang, "spSkippedNonTurkish"));
    return;
  }

  statusEl.textContent =
    issues.length === 1
      ? t(currentLang, "spIssueCountOne")
      : issues.length > 1
        ? t(currentLang, "spIssueCountMany", {
            count: formatLocaleNumber(issues.length, currentLang),
          })
        : "";
  if (issues.length === 0) {
    showContainerMessage(issuesContainer, t(currentLang, "spNoIssuesFound"));
    return;
  }

  const visibleIssues = issues.slice(0, maxVisible);
  const rows: HTMLElement[] = visibleIssues.map((iss) => {
    const row = document.createElement("div");
    row.className = "issue-row";

    const label = document.createElement("span");
    label.className = "issue-label";
    const rawSlice = text.slice(iss.utf16Start, iss.utf16End);
    label.textContent = `${rawSlice} → ${iss.replacement}`;

    const applyBtn = document.createElement("button");
    applyBtn.type = "button";
    applyBtn.textContent = t(currentLang, "btnApply");
    applyBtn.addEventListener("click", () => {
      // Guard against stale UTF-16 offsets if the user manually edited `#sp-editor` after running Denetle
      if (editorEl.value.slice(iss.utf16Start, iss.utf16End) !== rawSlice) {
        void runCheck();
        return;
      }
      const nextVal =
        editorEl.value.slice(0, iss.utf16Start) +
        iss.replacement +
        editorEl.value.slice(iss.utf16End);
      undoCtrl.applyProgrammaticChange(nextVal);
      void draftStorage.saveImmediate(editorEl.value);
      void runCheck();
    });

    row.replaceChildren(label, applyBtn);
    return row;
  });

  if (issues.length > visibleIssues.length) {
    const remaining = issues.length - visibleIssues.length;
    const step = Math.min(LIMITS.SIDE_PANEL_ISSUE_PAGE_SIZE, remaining);
    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "adv-btn";
    moreBtn.textContent = t(currentLang, "spShowMore", {
      step: formatLocaleNumber(step, currentLang),
      total: formatLocaleNumber(issues.length, currentLang),
    });
    moreBtn.addEventListener("click", () => {
      renderIssues(
        text,
        issues,
        skippedNonTurkish,
        maxVisible + LIMITS.SIDE_PANEL_ISSUE_PAGE_SIZE
      );
    });
    rows.push(moreBtn);
  }

  issuesContainer.replaceChildren(...rows);
}

function renderMorphTokens(
  allTokens: readonly TokenDisambiguation[],
  selectedMode: boolean,
  maxVisible: number = LIMITS.SIDE_PANEL_ANALYZE_PAGE_SIZE
): void {
  lastMorphView = { kind: "tokens", tokens: allTokens, selectedMode, maxVisible };

  const visibleTokens = allTokens.slice(0, maxVisible);
  const rows: HTMLElement[] = visibleTokens.map((tok) => {
    const row = document.createElement("div");
    row.className = "morph-row";

    const head = document.createElement("div");
    head.className = "morph-head";

    const title = document.createElement("strong");
    title.textContent = `${tok.surface} → ${tok.lemma}`;

    const posBadge = document.createElement("span");
    posBadge.className = "pos-pill";
    posBadge.textContent = tok.secondaryPos
      ? `${tok.pos} · ${tok.secondaryPos}`
      : tok.pos;

    head.replaceChildren(title, posBadge);

    const detail = document.createElement("div");
    detail.className = "mono";
    // Insert zero-width break opportunities after '+' and '|' so long agglutinative chains wrap cleanly at morpheme boundaries
    detail.textContent = tok.analysis.replace(/([+|])/g, "$1\u200B");

    row.replaceChildren(head, detail);
    return row;
  });

  if (allTokens.length > visibleTokens.length) {
    const remaining = allTokens.length - visibleTokens.length;
    const step = Math.min(LIMITS.SIDE_PANEL_ANALYZE_PAGE_SIZE, remaining);
    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "adv-btn";
    moreBtn.id = "sp-btn-morph-more";
    moreBtn.textContent = t(currentLang, "spShowMore", {
      step: formatLocaleNumber(step, currentLang),
      total: formatLocaleNumber(allTokens.length, currentLang),
    });
    moreBtn.addEventListener("click", () => {
      renderMorphTokens(
        allTokens,
        selectedMode,
        maxVisible + LIMITS.SIDE_PANEL_ANALYZE_PAGE_SIZE
      );
    });
    rows.push(moreBtn);
  }

  statusEl.textContent = selectedMode
    ? t(currentLang, "spSelectedWordCount", {
        count: formatLocaleNumber(allTokens.length, currentLang),
      })
    : "";
  morphContainer.replaceChildren(...rows);
}

function checkSidePanelMaxChars(text: string): boolean {
  if (text.length <= LIMITS.SIDE_PANEL_MAX_CHARS) {
    return true;
  }
  lastIssuesView = { kind: "oversize", currentLen: text.length };
  const maxFmt = formatLocaleNumber(LIMITS.SIDE_PANEL_MAX_CHARS, currentLang);
  statusEl.textContent = t(currentLang, "maxCharsBadge", { max: maxFmt });
  showContainerMessage(
    issuesContainer,
    t(currentLang, "spOversizeTextError", {
      current: formatLocaleNumber(text.length, currentLang),
      max: maxFmt,
    })
  );
  return false;
}

async function runCheck(): Promise<void> {
  const text = editorEl.value;
  if (!text.trim() || isBusy) return;
  if (!checkSidePanelMaxChars(text)) return;

  setActionButtonsBusy(true);
  try {
    const reply = await chrome.runtime.sendMessage({
      type: "PROXY_OFFSCREEN",
      payload: { type: "CHECK_PARAGRAPH", text, strictForeignOnly: true },
    });
    if (reply?.ok && Array.isArray(reply.issues)) {
      renderIssues(
        text,
        reply.issues as WasmSpanIssue[],
        Boolean(reply.skippedNonTurkish)
      );
    } else if (reply?.error) {
      statusEl.textContent = t(currentLang, "spLimitExceeded");
      showContainerMessage(issuesContainer, String(reply.error));
    }
  } finally {
    setActionButtonsBusy(false);
  }
}

async function runSidePanelTransform(
  op: "NORMALIZE" | "DEASCIIFY",
  doneKey: MessageKey
): Promise<void> {
  const text = editorEl.value;
  if (!text.trim() || isBusy) return;
  if (!checkSidePanelMaxChars(text)) return;

  setActionButtonsBusy(true);
  let updated = false;
  try {
    const reply = await chrome.runtime.sendMessage({
      type: "PROXY_OFFSCREEN",
      payload: { type: op, text },
    });
    if (reply?.ok && typeof reply.result === "string") {
      undoCtrl.applyProgrammaticChange(reply.result);
      await draftStorage.saveImmediate(editorEl.value);
      updated = true;
    } else if (reply?.error) {
      statusEl.textContent = t(currentLang, "spLimitExceeded");
      showContainerMessage(issuesContainer, String(reply.error));
    }
  } finally {
    setActionButtonsBusy(false);
  }
  if (updated) {
    if (editorEl.value.length <= LIMITS.POPUP_MAX_CHARS) {
      await runCheck();
    } else {
      statusEl.textContent = t(currentLang, doneKey);
    }
  }
}

btnCheck.addEventListener("click", () => void runCheck());
btnNormalize.addEventListener("click", () =>
  void runSidePanelTransform("NORMALIZE", "spNormalizedDone")
);
btnDeasc.addEventListener("click", () =>
  void runSidePanelTransform("DEASCIIFY", "spDeasciifiedDone")
);

btnMorph.addEventListener("click", () => {
  void (async () => {
    if (isBusy) return;
    const selStart = editorEl.selectionStart ?? 0;
    const selEnd = editorEl.selectionEnd ?? 0;
    const selectedText =
      selEnd > selStart ? editorEl.value.slice(selStart, selEnd) : "";
    const targetText = selectedText.trim() ? selectedText : editorEl.value;
    if (!targetText.trim()) return;

    if (targetText.length > LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS) {
      lastMorphView = { kind: "oversize", currentLen: targetText.length };
      const maxFmt = formatLocaleNumber(LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS, currentLang);
      statusEl.textContent = t(currentLang, "maxCharsBadge", { max: maxFmt });
      showContainerMessage(
        morphContainer,
        t(currentLang, "spOversizeAnalyzeError", {
          current: formatLocaleNumber(targetText.length, currentLang),
          max: maxFmt,
        })
      );
      return;
    }

    setActionButtonsBusy(true);
    try {
      const reply = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "ANALYZE", text: targetText },
      });
      if (reply?.ok && Array.isArray(reply.tokens)) {
        renderMorphTokens(
          reply.tokens as TokenDisambiguation[],
          Boolean(selectedText.trim())
        );
      } else if (reply?.error) {
        statusEl.textContent = t(currentLang, "spLimitExceeded");
        showContainerMessage(morphContainer, String(reply.error));
      }
    } finally {
      setActionButtonsBusy(false);
    }
  })();
});

btnCopy.addEventListener("click", () => void copyFeedback.copyWithFeedback(btnCopy, editorEl.value));

btnClear.addEventListener("click", () => {
  undoCtrl.clearHistory();
  editorEl.value = "";
  void draftStorage.clear();
  resetPanelsToIdle();
  editorEl.focus();
});

btnSettings.addEventListener("click", () => {
  void chrome.runtime.openOptionsPage();
});

document.addEventListener("keydown", (ev) => {
  if (ev.altKey && ev.shiftKey && !ev.ctrlKey && !ev.metaKey && ev.code === "KeyD") {
    ev.preventDefault();
    void runSidePanelTransform("DEASCIIFY", "spDeasciifiedDone");
  }
});

chrome.runtime.onMessage.addListener((message) => {
  if (message?.type === "SIDEPANEL_INSPECT_TEXT" && message.payload) {
    void applyInspectPayload(message.payload as PendingSidePanelInspect);
  }
});

chrome.storage.onChanged.addListener((changes, areaName) => {
  if (areaName !== "local") return;
  if (changes[SETTINGS_KEY]?.newValue) {
    const parsed = parseSettings(changes[SETTINGS_KEY].newValue as Partial<ExtensionSettings>);
    const nextLang = resolveUiLanguage(parsed.uiLanguage);
    if (nextLang !== currentLang) {
      applySidePanelLanguage(nextLang);
    }
    charBar.setVisible(parsed.showCharBar);
  }
  if (changes[SIDEPANEL_PENDING_INSPECT_KEY]?.newValue) {
    void applyInspectPayload(
      changes[SIDEPANEL_PENDING_INSPECT_KEY].newValue as PendingSidePanelInspect
    );
  }
});

void initSidePanel();
