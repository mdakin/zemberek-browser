import { LIMITS } from "./shared/protocol";
import type { TokenDisambiguation, WasmSpanIssue } from "./wasm/zemberek-client";

const statusEl = document.getElementById("sp-status") as HTMLSpanElement;
const editorEl = document.getElementById("sp-editor") as HTMLTextAreaElement;
const btnCheck = document.getElementById("sp-btn-check") as HTMLButtonElement;
const btnNormalize = document.getElementById("sp-btn-normalize") as HTMLButtonElement;
const btnDeasc = document.getElementById("sp-btn-deasc") as HTMLButtonElement;
const btnMorph = document.getElementById("sp-btn-morph") as HTMLButtonElement;
const btnCopy = document.getElementById("sp-btn-copy") as HTMLButtonElement;
const btnClear = document.getElementById("sp-btn-clear") as HTMLButtonElement;
const btnSettings = document.getElementById("sp-btn-settings") as HTMLButtonElement;
const issuesContainer = document.getElementById("sp-issues") as HTMLDivElement;
const morphContainer = document.getElementById("sp-morph") as HTMLDivElement;

const copyTimers = new WeakMap<HTMLButtonElement, number>();
let lastCopyMessage = "";
let draftSaveTimer: number | null = null;
let isBusy = false;

function setActionButtonsBusy(busy: boolean): void {
  isBusy = busy;
  btnCheck.disabled = busy;
  btnNormalize.disabled = busy;
  btnDeasc.disabled = busy;
  btnMorph.disabled = busy;
}

function scheduleDraftSave(rawValue: string): void {
  if (draftSaveTimer !== null) {
    window.clearTimeout(draftSaveTimer);
  }
  draftSaveTimer = window.setTimeout(() => {
    draftSaveTimer = null;
    const bounded =
      rawValue.length > LIMITS.DRAFT_STORAGE_MAX_CHARS
        ? rawValue.slice(0, LIMITS.DRAFT_STORAGE_MAX_CHARS)
        : rawValue;
    void chrome.storage.local.set({ zmbk_scratch_draft: bounded }).catch(() => null);
  }, LIMITS.DRAFT_SAVE_DEBOUNCE_MS);
}

function saveDraftImmediate(rawValue: string): Promise<void> {
  if (draftSaveTimer !== null) {
    window.clearTimeout(draftSaveTimer);
    draftSaveTimer = null;
  }
  const bounded =
    rawValue.length > LIMITS.DRAFT_STORAGE_MAX_CHARS
      ? rawValue.slice(0, LIMITS.DRAFT_STORAGE_MAX_CHARS)
      : rawValue;
  return chrome.storage.local
    .set({ zmbk_scratch_draft: bounded })
    .then(() => undefined)
    .catch(() => undefined);
}

function showContainerMessage(container: HTMLElement, text: string): void {
  const span = document.createElement("span");
  span.className = "meta";
  span.textContent = text;
  container.replaceChildren(span);
}

function reportCopyResult(button: HTMLButtonElement, ok: boolean): void {
  const tip = button.nextElementSibling as HTMLElement | null;
  const prevTimer = copyTimers.get(button);
  if (prevTimer !== undefined) {
    window.clearTimeout(prevTimer);
  }
  button.removeAttribute("data-copied");
  button.removeAttribute("data-failed");

  let message = ok ? "Kopyalandı" : "Kopyalanamadı";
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

function resetPanelsToIdle(): void {
  statusEl.textContent = "";
  showContainerMessage(issuesContainer, "Henüz denetim çalıştırılmadı.");
  showContainerMessage(
    morphContainer,
    'Çözümleme görmek için "Çözümle" düğmesine tıklayın.'
  );
}

async function initSidePanel(): Promise<void> {
  const saved = await chrome.storage.local.get("zmbk_scratch_draft");
  if (typeof saved.zmbk_scratch_draft === "string") {
    editorEl.value = saved.zmbk_scratch_draft.slice(0, LIMITS.SIDE_PANEL_MAX_CHARS);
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
    statusEl.textContent = `En fazla ${LIMITS.SIDE_PANEL_MAX_CHARS.toLocaleString("tr-TR")} karakter`;
  }
});

editorEl.addEventListener("input", () => {
  scheduleDraftSave(editorEl.value);
});

function renderIssues(
  text: string,
  issues: readonly WasmSpanIssue[],
  skippedNonTurkish: boolean,
  maxVisible: number = LIMITS.SIDE_PANEL_ISSUE_PAGE_SIZE
): void {
  if (skippedNonTurkish) {
    statusEl.textContent = "";
    showContainerMessage(
      issuesContainer,
      "Metin Türkçe olarak algılanmadığı için öneri gösterilmedi."
    );
    return;
  }

  statusEl.textContent = issues.length > 0 ? `${issues.length} öneri` : "";
  if (issues.length === 0) {
    showContainerMessage(issuesContainer, "Yazım veya ek hatası bulunamadı.");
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
    applyBtn.textContent = "Uygula";
    applyBtn.addEventListener("click", () => {
      editorEl.value =
        editorEl.value.slice(0, iss.utf16Start) +
        iss.replacement +
        editorEl.value.slice(iss.utf16End);
      void saveDraftImmediate(editorEl.value);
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
    moreBtn.textContent = `Daha Fazla Göster (+${step} / toplam ${issues.length})`;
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
    moreBtn.textContent = `Daha Fazla Göster (+${step} / toplam ${allTokens.length})`;
    moreBtn.addEventListener("click", () => {
      renderMorphTokens(
        allTokens,
        selectedMode,
        maxVisible + LIMITS.SIDE_PANEL_ANALYZE_PAGE_SIZE
      );
    });
    rows.push(moreBtn);
  }

  statusEl.textContent = selectedMode ? `Seçim: ${allTokens.length} sözcük` : "";
  morphContainer.replaceChildren(...rows);
}

function checkSidePanelMaxChars(text: string): boolean {
  if (text.length <= LIMITS.SIDE_PANEL_MAX_CHARS) {
    return true;
  }
  const maxFmt = LIMITS.SIDE_PANEL_MAX_CHARS.toLocaleString("tr-TR");
  statusEl.textContent = `En fazla ${maxFmt} karakter`;
  showContainerMessage(
    issuesContainer,
    `Metin çok uzun (${text.length.toLocaleString("tr-TR")} karakter). Tek seferde en fazla ${maxFmt} karakter işlenebilir.`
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
      payload: { type: "CHECK_PARAGRAPH", text },
    });
    if (reply?.ok && Array.isArray(reply.issues)) {
      renderIssues(
        text,
        reply.issues as WasmSpanIssue[],
        Boolean(reply.skippedNonTurkish)
      );
    } else if (reply?.error) {
      statusEl.textContent = "Sınır aşıldı";
      showContainerMessage(issuesContainer, String(reply.error));
    }
  } finally {
    setActionButtonsBusy(false);
  }
}

btnCheck.addEventListener("click", () => void runCheck());

btnNormalize.addEventListener("click", () => {
  void (async () => {
    const text = editorEl.value;
    if (!text.trim() || isBusy) return;
    if (!checkSidePanelMaxChars(text)) return;

    setActionButtonsBusy(true);
    let updated = false;
    try {
      const reply = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "NORMALIZE", text },
      });
      if (reply?.ok && typeof reply.result === "string") {
        editorEl.value = reply.result;
        await saveDraftImmediate(editorEl.value);
        updated = true;
      } else if (reply?.error) {
        statusEl.textContent = "Sınır aşıldı";
        showContainerMessage(issuesContainer, String(reply.error));
      }
    } finally {
      setActionButtonsBusy(false);
    }
    if (updated) {
      if (editorEl.value.length <= LIMITS.POPUP_MAX_CHARS) {
        await runCheck();
      } else {
        statusEl.textContent = "Düzeltildi";
      }
    }
  })();
});

btnDeasc.addEventListener("click", () => {
  void (async () => {
    const text = editorEl.value;
    if (!text.trim() || isBusy) return;
    if (!checkSidePanelMaxChars(text)) return;

    setActionButtonsBusy(true);
    let updated = false;
    try {
      const reply = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "DEASCIIFY", text },
      });
      if (reply?.ok && typeof reply.result === "string") {
        editorEl.value = reply.result;
        await saveDraftImmediate(editorEl.value);
        updated = true;
      } else if (reply?.error) {
        statusEl.textContent = "Sınır aşıldı";
        showContainerMessage(issuesContainer, String(reply.error));
      }
    } finally {
      setActionButtonsBusy(false);
    }
    if (updated) {
      if (editorEl.value.length <= LIMITS.POPUP_MAX_CHARS) {
        await runCheck();
      } else {
        statusEl.textContent = "Tamamlandı";
      }
    }
  })();
});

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
      const maxFmt = LIMITS.SIDE_PANEL_ANALYZE_MAX_CHARS.toLocaleString("tr-TR");
      statusEl.textContent = `En fazla ${maxFmt} karakter`;
      showContainerMessage(
        morphContainer,
        `Çözümle en fazla ${maxFmt} karakter üzerinde çalışır (şu an ${targetText.length.toLocaleString("tr-TR")} karakter). Metni kısaltın veya çözümlemek istediğiniz cümleyi seçip tekrar tıklayın.`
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
        statusEl.textContent = "Sınır aşıldı";
        showContainerMessage(morphContainer, String(reply.error));
      }
    } finally {
      setActionButtonsBusy(false);
    }
  })();
});

btnCopy.addEventListener("click", () => {
  void (async () => {
    if (!editorEl.value) return;
    try {
      await navigator.clipboard.writeText(editorEl.value);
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
  editorEl.value = "";
  void chrome.storage.local.remove("zmbk_scratch_draft").catch(() => null);
  resetPanelsToIdle();
  editorEl.focus();
});

btnSettings.addEventListener("click", () => {
  void chrome.runtime.openOptionsPage();
});

void initSidePanel();
