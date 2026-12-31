import { resolveUiLanguage, t } from "./shared/i18n";
import {
  DEFAULT_SETTINGS,
  LIMITS,
  SIDEPANEL_PENDING_INSPECT_KEY,
  type ExtensionSettings,
  type PendingSidePanelInspect,
  type ResolvedUiLanguage,
} from "./shared/protocol";
import {
  SETTINGS_KEY,
  USER_DICT_KEY,
  addWordToDictionary,
  loadSettings,
  loadUserDictionary,
  removeWordFromDictionary,
  saveSettings,
} from "./shared/storage";

const MENU_NORMALIZE = "zmbk-normalize-selection";
const MENU_DEASCIIFY = "zmbk-deasciify-selection";
const MENU_INSPECT_SIDEPANEL = "zmbk-inspect-sidepanel";
const MENU_OPEN_SIDEPANEL = "zmbk-open-sidepanel";
const SESSION_LOCK_KEY = "zmbk_offscreen_lock";

async function hasOffscreenDocument(): Promise<boolean> {
  const contexts = await chrome.runtime.getContexts({
    contextTypes: ["OFFSCREEN_DOCUMENT"],
  });
  return contexts.length > 0;
}

async function pushStateToOffscreen(): Promise<void> {
  const [settings, userWords] = await Promise.all([
    loadSettings(),
    loadUserDictionary(),
  ]);
  try {
    await chrome.runtime.sendMessage({
      target: "offscreen",
      type: "SYNC_STATE",
      settings,
      userWords,
    });
  } catch {
    // Offscreen worker may still be finishing its initial module evaluation; it pulls on boot too.
  }
}

async function ensureOffscreenReady(): Promise<void> {
  if (await hasOffscreenDocument()) {
    return;
  }

  // Guard concurrent tab wakeups via chrome.storage.session transitional state lock
  const sessionData = await chrome.storage.session.get(SESSION_LOCK_KEY);
  if (sessionData[SESSION_LOCK_KEY] === "creating") {
    for (let attempt = 0; attempt < 25; attempt++) {
      await new Promise((r) => setTimeout(r, 20));
      if (await hasOffscreenDocument()) return;
    }
  }

  await chrome.storage.session.set({ [SESSION_LOCK_KEY]: "creating" });
  try {
    if (!(await hasOffscreenDocument())) {
      await chrome.offscreen.createDocument({
        url: "offscreen.html",
        reasons: ["WORKERS"],
        justification:
          "Host shared singleton WebAssembly Worker for Turkish morphological spellchecking and normalization across browser tabs.",
      });
      await pushStateToOffscreen();
    }
  } finally {
    await chrome.storage.session.set({ [SESSION_LOCK_KEY]: "idle" });
  }
}

let activeContextMenuSync: Promise<void> | null = null;
let queuedContextMenuLang: ResolvedUiLanguage | undefined;
let hasQueuedContextMenuSync = false;

async function applyContextMenusOnce(lang?: ResolvedUiLanguage): Promise<void> {
  const resolved = lang ?? resolveUiLanguage((await loadSettings()).uiLanguage);
  await chrome.contextMenus.removeAll();
  const ignoreLastErr = () => {
    void chrome.runtime.lastError;
  };
  chrome.contextMenus.create(
    {
      id: MENU_NORMALIZE,
      title: t(resolved, "ctxNormalize"),
      contexts: ["selection"],
    },
    ignoreLastErr
  );
  chrome.contextMenus.create(
    {
      id: MENU_DEASCIIFY,
      title: t(resolved, "ctxDeasciify"),
      contexts: ["selection"],
    },
    ignoreLastErr
  );
  chrome.contextMenus.create(
    {
      id: MENU_INSPECT_SIDEPANEL,
      title: t(resolved, "ctxInspectSidePanel"),
      contexts: ["selection"],
    },
    ignoreLastErr
  );
  chrome.contextMenus.create(
    {
      id: MENU_OPEN_SIDEPANEL,
      title: t(resolved, "ctxOpenSidePanel"),
      contexts: ["page", "editable"],
    },
    ignoreLastErr
  );
}

async function setupContextMenus(lang?: ResolvedUiLanguage): Promise<void> {
  if (activeContextMenuSync) {
    queuedContextMenuLang = lang;
    hasQueuedContextMenuSync = true;
    await activeContextMenuSync;
    return;
  }
  activeContextMenuSync = (async () => {
    try {
      await applyContextMenusOnce(lang);
      while (hasQueuedContextMenuSync) {
        const nextLang = queuedContextMenuLang;
        hasQueuedContextMenuSync = false;
        queuedContextMenuLang = undefined;
        await applyContextMenusOnce(nextLang);
      }
    } finally {
      activeContextMenuSync = null;
    }
  })();
  await activeContextMenuSync;
}

// ============================================================================
// Top-level synchronous MV3 Service Worker event registration (zero global state)
// ============================================================================

chrome.runtime.onInstalled.addListener((details) => {
  (async () => {
    let settings = await loadSettings();
    if (details.reason === "install") {
      settings = await saveSettings({ ...DEFAULT_SETTINGS, ...settings });
    }
    await setupContextMenus(resolveUiLanguage(settings.uiLanguage));
    await ensureOffscreenReady();
  })().catch((err) => console.error("[Zemberek SW] onInstalled error:", err));
});

chrome.runtime.onStartup.addListener(() => {
  (async () => {
    const settings = await loadSettings();
    await setupContextMenus(resolveUiLanguage(settings.uiLanguage));
    await ensureOffscreenReady();
  })().catch((err) => console.error("[Zemberek SW] onStartup error:", err));
});

chrome.storage.onChanged.addListener((changes, areaName) => {
  // Ignore session lock, scratchpad draft, and sidepanel inspect payloads so typing in
  // Side Panel / Popup never wakes the Service Worker or invalidates Wasm caches across open tabs.
  if (areaName !== "local") return;
  if (!(SETTINGS_KEY in changes) && !(USER_DICT_KEY in changes)) return;
  (async () => {
    if (SETTINGS_KEY in changes) {
      const prevLang = changes[SETTINGS_KEY].oldValue?.uiLanguage;
      const nextLang = changes[SETTINGS_KEY].newValue?.uiLanguage;
      if (prevLang !== nextLang) {
        await setupContextMenus(resolveUiLanguage(nextLang));
      }
    }
    if (await hasOffscreenDocument()) {
      await pushStateToOffscreen();
    }
  })().catch((err) => console.error("[Zemberek SW] storage bridge error:", err));
});

async function readSelectionPreservingLineBreaks(
  info: chrome.contextMenus.OnClickData,
  tab: chrome.tabs.Tab | undefined,
  frameId: number
): Promise<string> {
  if (tab?.id !== undefined) {
    const resp = await chrome.tabs
      .sendMessage(tab.id, { type: "GET_ACTIVE_SELECTION_TEXT" }, { frameId })
      .catch(() => null);
    if (resp?.ok && typeof resp.text === "string" && resp.text.trim().length > 0) {
      return resp.text;
    }
  }
  return info.selectionText ?? "";
}

chrome.commands?.onCommand.addListener((command, cmdTab) => {
  if (command !== "deasciify-active") return;
  (async () => {
    const tab =
      cmdTab?.id !== undefined
        ? cmdTab
        : (await chrome.tabs.query({ active: true, currentWindow: true }))[0];
    if (!tab?.id) return;
    const settings = await loadSettings();
    const targetResp = await chrome.tabs
      .sendMessage(tab.id, { type: "GET_DEASCIIFY_COMMAND_TARGET" })
      .catch(() => null);
    if (!targetResp?.ok || typeof targetResp.text !== "string" || !targetResp.text.trim()) {
      return;
    }
    if (targetResp.text.length > LIMITS.CONTEXT_MENU_MAX_CHARS) {
      return;
    }
    await ensureOffscreenReady();
    const res = await chrome.runtime.sendMessage({
      target: "offscreen",
      type: "DEASCIIFY",
      text: targetResp.text,
      circumflexMode: settings.circumflexMode,
    });
    if (!res?.ok || typeof res.result !== "string") {
      return;
    }
    await chrome.tabs.sendMessage(tab.id, {
      type: "APPLY_DEASCIIFY_COMMAND_RESULT",
      targetKind: targetResp.targetKind,
      original: targetResp.text,
      result: res.result,
    });
  })().catch((err) => console.warn("[Zemberek SW] command error:", err));
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  // Call sidePanel.open synchronously on the first turn so the transient user gesture is preserved
  if (info.menuItemId === MENU_OPEN_SIDEPANEL && tab) {
    void chrome.sidePanel
      .open({ windowId: tab.windowId })
      .catch((err) => console.warn("[Zemberek SW] sidePanel.open error:", err));
    return;
  }

  const frameId = typeof info.frameId === "number" ? info.frameId : 0;

  if (info.menuItemId === MENU_INSPECT_SIDEPANEL && tab) {
    const openTask = chrome.sidePanel.open({ windowId: tab.windowId });
    (async () => {
      const rawSelected = await readSelectionPreservingLineBreaks(info, tab, frameId);
      const selectedText = rawSelected
        .replace(/^\s*\n+|\s+$/g, "")
        .slice(0, LIMITS.SIDE_PANEL_MAX_CHARS);
      const payload: PendingSidePanelInspect = {
        id: Date.now(),
        text: selectedText,
      };
      await chrome.storage.local.set({
        zmbk_scratch_draft: selectedText,
        [SIDEPANEL_PENDING_INSPECT_KEY]: payload,
      });
      await openTask;
      await chrome.runtime
        .sendMessage({ type: "SIDEPANEL_INSPECT_TEXT", payload })
        .catch(() => null);
    })().catch((err) => console.warn("[Zemberek SW] inspect sidepanel error:", err));
    return;
  }

  (async () => {
    if (!tab?.id) return;
    const selected = await readSelectionPreservingLineBreaks(info, tab, frameId);
    if (!selected.trim()) return;

    if (selected.length > LIMITS.CONTEXT_MENU_MAX_CHARS) {
      return;
    }

    await ensureOffscreenReady();
    const settings = await loadSettings();

    const sendOpts = { frameId };

    if (info.menuItemId === MENU_NORMALIZE) {
      const res = await chrome.runtime.sendMessage({
        target: "offscreen",
        type: "NORMALIZE",
        text: selected,
      });
      if (!res?.ok || typeof res.result !== "string") {
        return;
      }
      await chrome.tabs.sendMessage(
        tab.id,
        {
          type: "APPLY_SELECTION_RESULT",
          original: selected,
          result: res.result,
        },
        sendOpts
      );
    } else if (info.menuItemId === MENU_DEASCIIFY) {
      const res = await chrome.runtime.sendMessage({
        target: "offscreen",
        type: "DEASCIIFY",
        text: selected,
        circumflexMode: settings.circumflexMode,
      });
      if (!res?.ok || typeof res.result !== "string") {
        return;
      }
      await chrome.tabs.sendMessage(
        tab.id,
        {
          type: "APPLY_SELECTION_RESULT",
          original: selected,
          result: res.result,
        },
        sendOpts
      );
    }
  })().catch((err) => console.warn("[Zemberek SW] contextMenus action error:", err));
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || message.target === "offscreen") {
    return;
  }

  (async () => {
    switch (message.type) {
      case "ENSURE_OFFSCREEN": {
        await ensureOffscreenReady();
        const [settings, userWords] = await Promise.all([
          loadSettings(),
          loadUserDictionary(),
        ]);
        sendResponse({ ok: true, settings, userWords });
        break;
      }

      case "OFFSCREEN_BOOTED": {
        const [settings, userWords] = await Promise.all([
          loadSettings(),
          loadUserDictionary(),
        ]);
        sendResponse({ ok: true, settings, userWords });
        break;
      }

      case "GET_STATE": {
        await ensureOffscreenReady();
        const [settings, userWords, stats] = await Promise.all([
          loadSettings(),
          loadUserDictionary(),
          chrome.runtime
            .sendMessage({ target: "offscreen", type: "WORKER_STATS" })
            .catch(() => null),
        ]);
        sendResponse({ ok: true, settings, userWords, stats });
        break;
      }

      case "UPDATE_SETTINGS": {
        const settings = await saveSettings(
          (message.settings ?? {}) as Partial<ExtensionSettings>
        );
        await ensureOffscreenReady();
        await pushStateToOffscreen();
        sendResponse({ ok: true, settings });
        break;
      }

      case "ADD_USER_WORD": {
        const userWords = await addWordToDictionary(String(message.word ?? ""));
        await ensureOffscreenReady();
        await pushStateToOffscreen();
        sendResponse({ ok: true, userWords });
        break;
      }

      case "REMOVE_USER_WORD": {
        const userWords = await removeWordFromDictionary(String(message.word ?? ""));
        await ensureOffscreenReady();
        await pushStateToOffscreen();
        sendResponse({ ok: true, userWords });
        break;
      }

      case "PROXY_OFFSCREEN": {
        await ensureOffscreenReady();
        const reply = await chrome.runtime.sendMessage({
          ...message.payload,
          target: "offscreen",
        });
        sendResponse(reply);
        break;
      }

      default:
        sendResponse({ ok: false, error: `Unknown SW message: ${String(message.type)}` });
    }
  })().catch((err) => {
    sendResponse({ ok: false, error: err instanceof Error ? err.message : String(err) });
  });

  return true;
});
