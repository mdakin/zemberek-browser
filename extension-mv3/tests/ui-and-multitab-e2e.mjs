import assert from "node:assert/strict";
import { evalInSession, waitForCondition } from "./cdp-harness.mjs";

export async function verifyExtensionSurfacesAndMultiTab(cdp, extId, tab1Session, fixtureUrl) {
  // 1. Popup UI & Custom Dictionary + Orthography/Vulgarity Parity
  const { targetId: popupTarget } = await cdp.send("Target.createTarget", {
    url: `chrome-extension://${extId}/popup.html`,
  });
  const { sessionId: popupSession } = await cdp.send("Target.attachToTarget", {
    targetId: popupTarget,
    flatten: true,
  });
  await cdp.send("Runtime.enable", {}, popupSession);

  const popupUiCheck = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      popupSession,
      `(() => {
        if (document.readyState !== "complete") return null;
        const normBtn = document.getElementById("btn-normalize");
        const deascBtn = document.getElementById("btn-deasciify");
        const copyBtn = document.getElementById("btn-copy");
        const spBtn = document.getElementById("btn-open-sidepanel");
        const setBtn = document.getElementById("btn-open-settings");
        const cb = document.getElementById("toggle-enabled");
        const autoSel = document.getElementById("popup-auto-typing");
        const lbl = cb?.closest("label");
        if (!normBtn || !deascBtn || !copyBtn || !spBtn || !setBtn || !cb || !autoSel || !lbl) return null;
        const cbRect = cb.getBoundingClientRect();
        const lblRect = lbl.getBoundingClientRect();
        const centerDeltaPx = Math.abs((cbRect.top + cbRect.height / 2) - (lblRect.top + lblRect.height / 2));
        const normStyle = getComputedStyle(normBtn);
        const deascStyle = getComputedStyle(deascBtn);
        return {
          hasRemovedControls:
            !document.getElementById("profile-select") &&
            !document.getElementById("circumflex-select") &&
            !document.getElementById("dict-word-input"),
          hasRemovedStats: !document.getElementById("worker-stats") && !document.body.textContent.includes("MiB"),
          htmlLang: document.documentElement.lang,
          scratchLang: document.getElementById("scratch-input")?.lang,
          popupAutoTyping: autoSel.value,
          popupNoHorizontalOverflow: document.documentElement.scrollWidth <= document.documentElement.clientWidth,
          normText: normBtn.textContent.trim(),
          deascText: deascBtn.textContent.trim(),
          copyHasSvg: !!copyBtn.querySelector("svg"),
          spHasSvg: !!spBtn.querySelector("svg"),
          centerDeltaPx,
          normBgSameAsDeasc: normStyle.backgroundColor === deascStyle.backgroundColor,
          isPillButton: parseFloat(normStyle.borderTopLeftRadius) >= 999,
          isMaterialSwitch: cb.getAttribute("role") === "switch",
        };
      })()`
    );
  }, 10000);
  assert.equal(popupUiCheck.hasRemovedControls, true);
  assert.equal(popupUiCheck.hasRemovedStats, true);
  assert.equal(popupUiCheck.scratchLang, "tr");
  assert.equal(popupUiCheck.popupAutoTyping, "off");
  assert.equal(popupUiCheck.popupNoHorizontalOverflow, true);
  assert.ok(popupUiCheck.htmlLang === "en" || popupUiCheck.htmlLang === "tr");
  assert.equal(popupUiCheck.normText, popupUiCheck.htmlLang === "en" ? "Correct" : "Düzelt");
  assert.equal(popupUiCheck.deascText, "Deasciify");
  assert.equal(popupUiCheck.copyHasSvg, true);
  assert.equal(popupUiCheck.spHasSvg, true);
  assert.equal(popupUiCheck.normBgSameAsDeasc, true);
  assert.equal(popupUiCheck.isPillButton, true);
  assert.equal(popupUiCheck.isMaterialSwitch, true);
  assert.ok(popupUiCheck.centerDeltaPx <= 2.0, `Switch misaligned by ${popupUiCheck.centerDeltaPx}px`);

  // Verify toggleable Turkish character bar (ç ğ ı ö ş ü + ⇧ -> Ç Ğ İ Ö Ş Ü, caret insert + Ctrl+Z undo)
  const popupCharBarCheck = await evalInSession(
    cdp,
    popupSession,
    `(async () => {
      const ta = document.getElementById("scratch-input");
      const bar = document.getElementById("popup-char-bar");
      const toggle = document.getElementById("btn-toggle-chars");
      const initiallyHidden = bar.hidden;
      toggle.click();
      const visibleAfterToggle = !bar.hidden && toggle.getAttribute("aria-pressed") === "true";
      const keys = [...bar.querySelectorAll(".tr-char-key")];
      const shift = bar.querySelector(".tr-char-shift");
      const lowerLabels = keys.map((k) => k.textContent).join("");

      ta.focus();
      ta.value = "ab";
      ta.setSelectionRange(1, 1);
      keys[0].click(); // 'ç'
      keys[1].click(); // 'ğ'
      const afterLowerInsert = ta.value;

      shift.click();
      const upperLabels = keys.map((k) => k.textContent).join("");
      keys[2].click(); // 'İ'
      const afterUpperInsert = ta.value;

      document.execCommand("undo");
      const afterUndo = ta.value;
      document.getElementById("btn-clear").click();
      await new Promise((r) => setTimeout(r, 80));
      return {
        initiallyHidden,
        visibleAfterToggle,
        lowerLabels,
        upperLabels,
        afterLowerInsert,
        afterUpperInsert,
        afterUndo,
      };
    })()`
  );
  assert.equal(popupCharBarCheck.initiallyHidden, true);
  assert.equal(popupCharBarCheck.visibleAfterToggle, true);
  assert.equal(popupCharBarCheck.lowerLabels, "çğıöşü");
  assert.equal(popupCharBarCheck.upperLabels, "ÇĞİÖŞÜ");
  assert.equal(popupCharBarCheck.afterLowerInsert, "açğb");
  assert.equal(popupCharBarCheck.afterUpperInsert, "açğİb");
  assert.notEqual(popupCharBarCheck.afterUndo, "açğİb");

  // Verify Popup Düzelt -> Geri Al (Undo) round-trip
  const popupUndoCheck = await evalInSession(
    cdp,
    popupSession,
    `(async () => {
      const ta = document.getElementById("scratch-input");
      const normBtn = document.getElementById("btn-normalize");
      const undoBtn = document.getElementById("btn-undo");
      const initiallyDisabled = undoBtn.disabled;
      ta.value = "braya giderken otobüsü diil metroyu kulan";
      normBtn.click();
      while (normBtn.disabled) {
        await new Promise((r) => setTimeout(r, 20));
      }
      const afterNorm = ta.value;
      const enabledAfterNorm = !undoBtn.disabled;
      undoBtn.click();
      await new Promise((r) => setTimeout(r, 40));
      const afterUndo = ta.value;
      const disabledAfterUndo = undoBtn.disabled;
      document.getElementById("btn-clear").click();
      await new Promise((r) => setTimeout(r, 40));
      return {
        initiallyDisabled,
        afterNorm,
        enabledAfterNorm,
        afterUndo,
        disabledAfterUndo,
      };
    })()`
  );
  assert.equal(popupUndoCheck.initiallyDisabled, true);
  assert.equal(popupUndoCheck.afterNorm, "buraya giderken otobüsü değil metroyu kullan");
  assert.equal(popupUndoCheck.enabledAfterNorm, true);
  assert.equal(popupUndoCheck.afterUndo, "braya giderken otobüsü diil metroyu kulan");
  assert.equal(popupUndoCheck.disabledAfterUndo, true);

  const dictResult = await evalInSession(
    cdp,
    popupSession,
    `(async () => {
      const res = await chrome.runtime.sendMessage({ type: "ADD_USER_WORD", word: "Gökbörü" });
      const check = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "CHECK_PARAGRAPH", text: "Gökbörü'de toplantı hazır." }
      });
      const konrolStandalone = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "CHECK_PARAGRAPH", text: "konrol" }
      });
      const konrolSentNorm = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "NORMALIZE", text: "Hemen konrol yapalım." }
      });
      const sikAnalyze = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "ANALYZE", text: "elmanın suyunu sık. " }
      });
      const siktiAnalyze = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "ANALYZE", text: "elmanın suyunu sıktı." }
      });
      const sikNorm = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "NORMALIZE", text: "elmanin suyunu sik." }
      });
      const vulgarTyposCheck = await chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "CHECK_PARAGRAPH", text: "sikmk orosp pezevnk gotun tasak." }
      });
      return {
        words: res.userWords,
        issueCount: check.issues.length,
        konrolRep: konrolStandalone.issues[0]?.replacement,
        konrolSentNorm: konrolSentNorm.result,
        sikTok: sikAnalyze.tokens?.find((t) => t.surface === "sık"),
        siktiTok: siktiAnalyze.tokens?.find((t) => t.surface === "sıktı"),
        sikNorm: sikNorm.result,
        vulgarTypoSuggestions: (vulgarTyposCheck.issues || []).flatMap((i) => i.suggestions || []),
      };
    })()`
  );
  assert.ok(dictResult.words.includes("Gökbörü"));
  assert.equal(dictResult.issueCount, 0);
  assert.equal(dictResult.konrolRep, "kontrol");
  assert.equal(dictResult.konrolSentNorm, "Hemen kontrol yapalım.");
  assert.notEqual(dictResult.sikTok?.lemma, "sikmek");
  assert.ok(!dictResult.sikTok?.analysis?.includes("sikmek"));
  assert.equal(dictResult.siktiTok?.lemma, "sıkmak");
  assert.equal(dictResult.siktiTok?.pos, "Verb");
  assert.equal(dictResult.sikNorm, "elmanın suyunu sık.");
  for (const banned of ["sikmek", "orospu", "pezevenk", "götün", "taşak"]) {
    assert.ok(!dictResult.vulgarTypoSuggestions.map((s) => s.toLowerCase()).includes(banned));
  }

  // 2. Options UI + Live Settings Reconciliation (fieldScope & disabledDomains)
  const { targetId: optTarget } = await cdp.send("Target.createTarget", {
    url: `chrome-extension://${extId}/options.html`,
  });
  const { sessionId: optSession } = await cdp.send("Target.attachToTarget", {
    targetId: optTarget,
    flatten: true,
  });
  await cdp.send("Runtime.enable", {}, optSession);

  const optionsLoaded = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      optSession,
      `(() => {
        const p = document.getElementById("opt-profile");
        const ul = document.getElementById("opt-ui-lang");
        const fs = document.getElementById("opt-field-scope");
        const at = document.getElementById("opt-auto-typing");
        const c = document.getElementById("opt-circumflex");
        const ig = document.getElementById("opt-ignore-non-tr");
        const sup = document.getElementById("opt-suppress-native");
        const dictIn = document.getElementById("dict-word-input");
        const dictBtn = document.getElementById("btn-add-word");
        const domIn = document.getElementById("domain-input");
        const domBtn = document.getElementById("btn-add-domain");
        const chips = document.getElementById("dict-chips");
        if (!ul || !fs || !at || !c || !ig || !sup || !dictIn || !dictBtn || !domIn || !domBtn || !chips) return null;
        if (!chips.textContent.includes("Gökbörü")) return null;
        return {
          hasRemovedProfileSelect: !p,
          uiLanguage: ul.value,
          fieldScope: fs.value,
          autoTypingMode: at.value,
          ignoreNonTr: ig.checked,
          suppressNative: sup.checked,
          hasRemovedContextTakeover: !document.getElementById("opt-takeover-contextmenu"),
          hasCustomWordChip: chips.textContent.includes("Gökbörü"),
          customDictWithoutYoksay: !chips.textContent.includes("Yarin"),
        };
      })()`
    );
  }, 10000);
  assert.equal(optionsLoaded.hasRemovedProfileSelect, true);
  assert.equal(optionsLoaded.uiLanguage, "auto");
  assert.equal(optionsLoaded.fieldScope, "prose");
  assert.equal(optionsLoaded.autoTypingMode, "off");
  assert.equal(optionsLoaded.ignoreNonTr, true);
  assert.equal(optionsLoaded.suppressNative, true);
  assert.equal(optionsLoaded.hasRemovedContextTakeover, true);
  assert.equal(optionsLoaded.hasCustomWordChip, true);
  assert.equal(optionsLoaded.customDictWithoutYoksay, true);

  // Verify live English <-> Turkish UI language switching across Options, Popup, and Hover Card
  await evalInSession(
    cdp,
    optSession,
    `(() => {
      const sel = document.getElementById("opt-ui-lang");
      sel.value = "en";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    })()`
  );
  const enUiState = await waitForCondition(async () => {
    const popupEn = await evalInSession(
      cdp,
      popupSession,
      `(() => ({
        lang: document.documentElement.lang,
        norm: document.getElementById("btn-normalize")?.textContent.trim(),
      }))()`
    );
    const optEn = await evalInSession(
      cdp,
      optSession,
      `(() => ({
        lang: document.documentElement.lang,
        heading: document.querySelector("h1 span")?.textContent.trim(),
      }))()`
    );
    if (popupEn.lang !== "en" || optEn.lang !== "en") return null;
    return { popupEn, optEn };
  }, 8000);
  assert.equal(enUiState.popupEn.norm, "Correct");
  assert.equal(enUiState.optEn.heading, "Zemberek Extension Settings");

  // Switch UI language to Turkish ("tr") via Options dropdown and verify live propagation
  await evalInSession(
    cdp,
    optSession,
    `(() => {
      const sel = document.getElementById("opt-ui-lang");
      sel.value = "tr";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    })()`
  );
  const trUiState = await waitForCondition(async () => {
    const popupTr = await evalInSession(
      cdp,
      popupSession,
      `(() => ({
        lang: document.documentElement.lang,
        norm: document.getElementById("btn-normalize")?.textContent.trim(),
      }))()`
    );
    const optTr = await evalInSession(
      cdp,
      optSession,
      `(() => ({
        lang: document.documentElement.lang,
        heading: document.querySelector("h1 span")?.textContent.trim(),
      }))()`
    );
    if (popupTr.lang !== "tr" || optTr.lang !== "tr") return null;
    return { popupTr, optTr };
  }, 8000);
  assert.equal(trUiState.popupTr.norm, "Düzelt");
  assert.equal(trUiState.optTr.heading, "Zemberek Eklenti Ayarları");

  await evalInSession(
    cdp,
    optSession,
    `chrome.runtime.sendMessage({ type: "UPDATE_SETTINGS", settings: { fieldScope: "all-inputs" } })`
  );
  const allInputsScopeState = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const gen = document.getElementById("in-generic");
        const cnt = Number(gen?.getAttribute("data-zmbk-issue-count") || -1);
        if (cnt <= 0) return null;
        return {
          genericChecked: cnt > 0,
          passwordToggleStillBlocked: document.getElementById("in-pass-eye")?.getAttribute("data-zmbk-issue-count") === null,
          searchStillBlocked: document.getElementById("in-search")?.getAttribute("data-zmbk-issue-count") === null,
          loginStillBlocked: document.getElementById("in-login")?.getAttribute("data-zmbk-issue-count") === null,
        };
      })()`
    );
  }, 8000);
  assert.equal(allInputsScopeState.genericChecked, true);
  assert.equal(allInputsScopeState.passwordToggleStillBlocked, true);
  assert.equal(allInputsScopeState.searchStillBlocked, true);
  assert.equal(allInputsScopeState.loginStillBlocked, true);

  await evalInSession(
    cdp,
    optSession,
    `chrome.runtime.sendMessage({ type: "UPDATE_SETTINGS", settings: { fieldScope: "prose", disabledDomains: ["127.0.0.1"] } })`
  );
  const pausedDomainState = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const ta = document.getElementById("ta-editor");
        if (ta.getAttribute("data-zmbk-suppress-native") !== null) return null;
        return {
          taSpellcheckRestored: ta.spellcheck === true,
          taIssueAttrRemoved: ta.getAttribute("data-zmbk-issue-count") === null,
        };
      })()`
    );
  }, 8000);
  assert.equal(pausedDomainState.taSpellcheckRestored, true);
  assert.equal(pausedDomainState.taIssueAttrRemoved, true);

  await evalInSession(
    cdp,
    optSession,
    `chrome.runtime.sendMessage({ type: "UPDATE_SETTINGS", settings: { disabledDomains: [] } })`
  );
  await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `Number(document.getElementById("ta-editor")?.getAttribute("data-zmbk-issue-count") || 0) > 0`
    );
  }, 8000);

  const optionsInvalidDict = await evalInSession(
    cdp,
    optSession,
    `(async () => {
      const dictIn = document.getElementById("dict-word-input");
      const dictBtn = document.getElementById("btn-add-word");
      dictIn.value = "cok uzun birden fazla kelime";
      dictBtn.click();
      await new Promise((r) => setTimeout(r, 80));
      return {
        maxLength: dictIn.maxLength,
        statusText: document.getElementById("opt-status")?.textContent || "",
        chipsText: document.getElementById("dict-chips")?.textContent || "",
      };
    })()`
  );
  assert.equal(optionsInvalidDict.maxLength, 64);
  assert.ok(optionsInvalidDict.statusText.includes("Geçersiz"));
  assert.ok(!optionsInvalidDict.chipsText.includes("birden fazla"));

  // 3. Side Panel UI, Cold/Warm "Yan Panelde İncele", Stale Uygula Guard, Pagination, & Chunked 28k Normalize
  await evalInSession(
    cdp,
    optSession,
    `chrome.storage.local.set({
      zmbk_scratch_draft: "Yarin kitablar hazir olucak.",
      zmbk_sidepanel_inspect: { id: 1001, text: "Yarin kitablar hazir olucak." }
    })`
  );

  const { targetId: spTarget } = await cdp.send("Target.createTarget", {
    url: `chrome-extension://${extId}/sidepanel.html`,
  });
  const { sessionId: spSession } = await cdp.send("Target.attachToTarget", {
    targetId: spTarget,
    flatten: true,
  });
  await cdp.send("Runtime.enable", {}, spSession);
  await cdp.send(
    "Emulation.setDeviceMetricsOverride",
    { width: 340, height: 720, deviceScaleFactor: 2, mobile: false },
    spSession
  );

  const spColdInspect = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      spSession,
      `(() => {
        if (document.readyState !== "complete") return null;
        const ed = document.getElementById("sp-editor");
        const issueRows = document.querySelectorAll("#sp-issues .issue-row").length;
        const morphRows = document.querySelectorAll("#sp-morph .morph-row").length;
        if (!ed || ed.value !== "Yarin kitablar hazir olucak." || issueRows < 2 || morphRows < 3) {
          return null;
        }
        return { text: ed.value, issueRows, morphRows };
      })()`
    );
  }, 8000);
  assert.equal(spColdInspect.text, "Yarin kitablar hazir olucak.");
  assert.ok(spColdInspect.issueRows >= 2);
  assert.ok(spColdInspect.morphRows >= 3);

  // Warm "Yan Panelde İncele" while Side Panel is already open
  await evalInSession(
    cdp,
    optSession,
    `(async () => {
      const payload = { id: 1002, text: "Bende toplantiya katilicam." };
      await chrome.storage.local.set({ zmbk_scratch_draft: payload.text, zmbk_sidepanel_inspect: payload });
      await chrome.runtime.sendMessage({ type: "SIDEPANEL_INSPECT_TEXT", payload }).catch(() => null);
    })()`
  );
  const spWarmInspect = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      spSession,
      `(() => {
        const ed = document.getElementById("sp-editor");
        const issueRows = document.querySelectorAll("#sp-issues .issue-row").length;
        const morphRows = document.querySelectorAll("#sp-morph .morph-row").length;
        if (!ed || ed.value !== "Bende toplantiya katilicam." || issueRows < 2 || morphRows < 3) {
          return null;
        }
        return { text: ed.value, issueRows, morphRows };
      })()`
    );
  }, 8000);
  assert.equal(spWarmInspect.text, "Bende toplantiya katilicam.");

  await evalInSession(
    cdp,
    spSession,
    `(() => {
      // Confirm synced showCharBar=true from Popup opened #sp-char-bar, then toggle closed for baseline height test
      const spBar = document.getElementById("sp-char-bar");
      if (spBar && !spBar.hidden) {
        document.getElementById("sp-btn-toggle-chars").click();
      }
      document.getElementById("sp-btn-clear").click();
    })()`
  );

  const spInitialScroll = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      spSession,
      `(() => {
        if (document.readyState !== "complete") return null;
        const ed = document.getElementById("sp-editor");
        if (!ed) return null;
        ed.value = "";
        return {
          scrollHeight: document.documentElement.scrollHeight,
          clientHeight: document.documentElement.clientHeight,
        };
      })()`
    );
  }, 5000);
  assert.ok(spInitialScroll.scrollHeight <= spInitialScroll.clientHeight);

  const spResult = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      spSession,
      `(async () => {
        const ed = document.getElementById("sp-editor");
        if (!ed) return null;
        const noWasmBadge =
          !document.body.textContent.includes("MiB") &&
          !document.body.textContent.includes("Wasm") &&
          !document.body.textContent.includes("Yazım Stüdyosu");
        const normRect = document.getElementById("sp-btn-normalize").getBoundingClientRect();
        const copyRect = document.getElementById("sp-btn-copy").getBoundingClientRect();
        const clearRect = document.getElementById("sp-btn-clear").getBoundingClientRect();
        const checkRect = document.getElementById("sp-btn-check").getBoundingClientRect();
        const morphRect = document.getElementById("sp-btn-morph").getBoundingClientRect();
        const copyClearSameRow =
          Math.abs(copyRect.top - normRect.top) <= 2 &&
          Math.abs(clearRect.top - normRect.top) <= 2;
        const advancedSeparateRow =
          checkRect.top >= normRect.bottom &&
          Math.abs(checkRect.top - morphRect.top) <= 2;

        // Verify stale Uygula offset guard: run Denetle, prepend text shifting offsets, click Uygula -> must NOT mis-splice!
        ed.value = "kitablar guzel.";
        document.getElementById("sp-btn-check").click();
        while (document.getElementById("sp-btn-check").disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const applyBtn = document.querySelector("#sp-issues .issue-row button");
        ed.value = "Önsöz: kitablar guzel.";
        if (applyBtn) applyBtn.click();
        while (document.getElementById("sp-btn-check").disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const staleGuardPreservedText = ed.value === "Önsöz: kitablar guzel.";

        ed.value = "Slm bugun geliyomusun? yarin 14te gorusuruz.";
        document.getElementById("sp-btn-normalize").click();
        while (document.getElementById("sp-btn-normalize").disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        if (!ed.value.includes("Selam")) return null;
        const normVal = ed.value;
        const undoEnabledAfterNorm = !document.getElementById("sp-btn-undo").disabled;
        document.getElementById("sp-btn-undo").click();
        while (document.getElementById("sp-btn-check").disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const restoredAfterUndo = ed.value;

        // Verify Side Panel Denetle on a single-word ASCII Turkish typo never falsely skips as non-Turkish
        ed.value = "braya";
        document.getElementById("sp-btn-check").click();
        while (document.getElementById("sp-btn-check").disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const singleWordIssueText = document.getElementById("sp-issues")?.textContent || "";

        ed.value = "Sürdürülebilirliklerimizden ve farkındalıklarımızdan bahsediyoruz.";
        document.getElementById("sp-btn-morph").click();
        await new Promise((r) => setTimeout(r, 180));
        const rows = [...document.querySelectorAll(".morph-row")];
        if (rows.length < 3) return null;
        const card = document.getElementById("sp-morph").parentElement;
        const overflowPx = Math.max(
          document.documentElement.scrollWidth - document.documentElement.clientWidth,
          card.scrollWidth - card.clientWidth,
          ...rows.map((r) => r.scrollWidth - r.clientWidth)
        );
        const hasCopyAndClear = !!document.querySelector("#sp-btn-copy svg") && !!document.querySelector("#sp-btn-clear svg");
        return {
          noWasmBadge,
          copyClearSameRow,
          advancedSeparateRow,
          staleGuardPreservedText,
          normVal,
          undoEnabledAfterNorm,
          restoredAfterUndo,
          singleWordIssueText,
          overflowPx,
          hasCopyAndClear,
        };
      })()`
    );
  }, 10000);
  assert.equal(spResult.noWasmBadge, true);
  assert.equal(spResult.copyClearSameRow, true);
  assert.equal(spResult.advancedSeparateRow, true);
  assert.equal(spResult.staleGuardPreservedText, true, "Stale Uygula button must re-check instead of splicing shifted text");
  assert.equal(spResult.normVal, "Selam bugün geliyor musun? Yarın 14'te görüşürüz.");
  assert.equal(spResult.undoEnabledAfterNorm, true);
  assert.equal(spResult.restoredAfterUndo, "Slm bugun geliyomusun? yarin 14te gorusuruz.");
  assert.ok(
    spResult.singleWordIssueText.includes("buraya"),
    `Expected single-word Side Panel check to suggest 'buraya', got: ${spResult.singleWordIssueText}`
  );
  assert.equal(spResult.hasCopyAndClear, true);
  assert.ok(spResult.overflowPx <= 0);

  const abuseGuardChecks = await evalInSession(
    cdp,
    spSession,
    `(async () => {
      const ed = document.getElementById("sp-editor");
      const maxLengthAttr = ed.maxLength;
      const morphBtn = document.getElementById("sp-btn-morph");
      const normBtn = document.getElementById("sp-btn-normalize");

      ed.value = "Yarın sabah kütüphaneye gideceğim. ".repeat(128);
      ed.setSelectionRange(0, 0);
      morphBtn.click();
      while (morphBtn.disabled) {
        await new Promise((r) => setTimeout(r, 20));
      }
      const initialMorphRows = document.querySelectorAll(".morph-row").length;
      const moreBtn = document.getElementById("sp-btn-morph-more");
      const hadMoreBtn = !!moreBtn;
      if (moreBtn) moreBtn.click();
      const expandedMorphRows = document.querySelectorAll(".morph-row").length;

      ed.value = "Yarın kütüphaneye gideceğim. ".repeat(430);
      ed.setSelectionRange(0, 0);
      morphBtn.click();
      await new Promise((r) => setTimeout(r, 50));
      const morphOversizeMsg = document.getElementById("sp-morph").textContent || "";
      const morphOversizeStatus = document.getElementById("sp-status").textContent || "";

      ed.setSelectionRange(0, 28);
      morphBtn.click();
      while (morphBtn.disabled) {
        await new Promise((r) => setTimeout(r, 20));
      }
      const selectedMorphRows = document.querySelectorAll(".morph-row").length;
      const selectedMorphStatus = document.getElementById("sp-status").textContent || "";

      ed.value = "Slm bugun geliyomusun? yarin 14te gorusuruz.\\n".repeat(620);
      ed.setSelectionRange(0, 0);
      normBtn.click();
      while (normBtn.disabled) {
        await new Promise((r) => setTimeout(r, 30));
      }
      const chunkedNormOk = ed.value.startsWith(
        "Selam bugün geliyor musun? Yarın 14'te görüşürüz."
      );

      ed.value = "kitablar ".repeat(12000);
      normBtn.click();
      await new Promise((r) => setTimeout(r, 50));
      const normOversizeStatus = document.getElementById("sp-status").textContent || "";

      document.getElementById("sp-btn-clear").click();
      return {
        maxLengthAttr,
        initialMorphRows,
        hadMoreBtn,
        expandedMorphRows,
        morphOversizeMsg,
        morphOversizeStatus,
        selectedMorphRows,
        selectedMorphStatus,
        chunkedNormOk,
        normOversizeStatus,
      };
    })()`
  );
  assert.equal(abuseGuardChecks.maxLengthAttr, 100000);
  assert.equal(abuseGuardChecks.initialMorphRows, 300);
  assert.equal(abuseGuardChecks.hadMoreBtn, true);
  assert.ok(abuseGuardChecks.expandedMorphRows > 300);
  assert.ok(abuseGuardChecks.morphOversizeMsg.includes("10.000"));
  assert.ok(abuseGuardChecks.morphOversizeStatus.includes("10.000"));
  assert.equal(abuseGuardChecks.selectedMorphRows, 4);
  assert.ok(abuseGuardChecks.selectedMorphStatus.includes("Seçim:"));
  assert.equal(abuseGuardChecks.chunkedNormOk, true);
  assert.ok(abuseGuardChecks.normOversizeStatus.includes("100.000"));

  // Verify Side Panel live re-render when switching uiLanguage to English ("en")
  await evalInSession(
    cdp,
    optSession,
    `chrome.runtime.sendMessage({ type: "UPDATE_SETTINGS", settings: { uiLanguage: "en" } })`
  );
  const spEnglishState = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      spSession,
      `(() => {
        if (document.documentElement.lang !== "en") return null;
        return {
          normBtn: document.getElementById("sp-btn-normalize")?.textContent.trim(),
          analyzeBtn: document.getElementById("sp-btn-morph")?.textContent.trim(),
          issuesHeading: document.querySelectorAll(".panel-card h2")[0]?.textContent.trim(),
          idleMsg: document.getElementById("sp-issues")?.textContent.trim(),
        };
      })()`
    );
  }, 8000);
  assert.equal(spEnglishState.normBtn, "Correct");
  assert.equal(spEnglishState.analyzeBtn, "Analyze");
  assert.equal(spEnglishState.issuesHeading, "Suggestions");
  assert.equal(spEnglishState.idleMsg, "No check has been run yet.");

  // Verify right-click APPLY_SELECTION_RESULT on read-only page text copies and shows localized Shadow-DOM toast
  const readOnlyToastCheck = await evalInSession(
    cdp,
    optSession,
    `(async () => {
      const tabs = await chrome.tabs.query({});
      const fixTab = tabs.find((t) => t.url && t.url.startsWith(${JSON.stringify(fixtureUrl)}));
      if (!fixTab?.id) return { ok: false };
      await chrome.tabs.sendMessage(fixTab.id, { type: "RECHECK_ALL_EDITORS" });
      return { tabId: fixTab.id };
    })()`
  );
  if (readOnlyToastCheck.tabId) {
    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const p = document.createElement("p");
        p.id = "zmbk-readonly-sample";
        p.textContent = "Bugun kitablar cok guzel.";
        document.body.appendChild(p);
        document.activeElement?.blur?.();
        const sel = window.getSelection();
        const r = document.createRange();
        r.selectNodeContents(p);
        sel.removeAllRanges();
        sel.addRange(r);
      })()`
    );
    const applyResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, {
        type: "APPLY_SELECTION_RESULT",
        original: "Bugun kitablar cok guzel.",
        result: "Bugün kitaplar çok güzel."
      })`
    );
    assert.equal(applyResp?.outcome, "copied");
    const toastText = await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const toast = document.getElementById("zmbk-assistant-root")?.shadowRoot?.querySelector(".zmbk-toast");
        const txt = toast && !toast.hidden ? toast.textContent : "";
        document.getElementById("zmbk-readonly-sample")?.remove();
        window.getSelection()?.removeAllRanges();
        return txt;
      })()`
    );
    assert.equal(toastText, "Result copied to clipboard");

    // Verify multi-line line breaks (\n, \n\n, trailing \n, and <div><br></div>) survive:
    // (a) Popup Düzelt, (b) Side Panel Düzelt, (c) GET_ACTIVE_SELECTION_TEXT + APPLY_SELECTION_RESULT,
    // and (d) Hover Card "Tümünü Düzelt" (fix-all) on multi-block contenteditable!
    const popupMultiline = await evalInSession(
      cdp,
      popupSession,
      `(async () => {
        const ta = document.getElementById("scratch-input");
        const normBtn = document.getElementById("btn-normalize");
        ta.value = "merhaba nasilsin\\n\\nbugun kitablar hazir\\nyarin gorusuruz";
        normBtn.click();
        while (normBtn.disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const out = ta.value;
        document.getElementById("btn-clear").click();
        return out;
      })()`
    );
    assert.equal(
      popupMultiline,
      "merhaba nasılsın\n\nbugün kitaplar hazır\nyarın görüşürüz",
      "Popup Düzelt must preserve single and double line breaks"
    );

    const spMultiline = await evalInSession(
      cdp,
      spSession,
      `(async () => {
        const ed = document.getElementById("sp-editor");
        const normBtn = document.getElementById("sp-btn-normalize");
        ed.value = "merhaba nasilsin\\n\\nbugun kitablar hazir\\nyarin gorusuruz";
        normBtn.click();
        while (normBtn.disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const out = ed.value;
        document.getElementById("sp-btn-clear").click();
        return out;
      })()`
    );
    assert.equal(
      spMultiline,
      "merhaba nasılsın\n\nbugün kitaplar hazır\nyarın görüşürüz",
      "Side Panel Düzelt must preserve single and double line breaks"
    );

    // Test GET_ACTIVE_SELECTION_TEXT + APPLY_SELECTION_RESULT on <textarea> with blank line & trailing newline
    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const ta = document.createElement("textarea");
        ta.id = "zmbk-multiline-ta";
        ta.style.cssText = "width:400px;height:120px;";
        ta.value = "merhaba nasilsin\\n\\nbugun kitablar hazir\\nyarin gorusuruz";
        document.body.appendChild(ta);
        ta.focus();
        ta.setSelectionRange(0, 39); // includes trailing '\\n' after line 3!
      })()`
    );
    const domSelResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_ACTIVE_SELECTION_TEXT" })`
    );
    assert.equal(
      domSelResp?.text,
      "merhaba nasilsin\n\nbugun kitablar hazir\n",
      "GET_ACTIVE_SELECTION_TEXT must preserve internal blank lines and trailing newline"
    );
    const normSelResp = await evalInSession(
      cdp,
      optSession,
      `chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "NORMALIZE", text: ${JSON.stringify(domSelResp.text)} }
      })`
    );
    await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, {
        type: "APPLY_SELECTION_RESULT",
        original: ${JSON.stringify(domSelResp.text)},
        result: ${JSON.stringify(normSelResp.result)}
      })`
    );
    const taAfterSelNorm = await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const ta = document.getElementById("zmbk-multiline-ta");
        const val = ta?.value ?? "";
        ta?.remove();
        return val;
      })()`
    );
    assert.equal(
      taAfterSelNorm,
      "merhaba nasılsın\n\nbugün kitaplar hazır\nyarin gorusuruz",
      "Right-click selection normalize must preserve blank line and trailing newline before unselected line"
    );

    // Test Hover Card "Tümünü Düzelt" (fix-all) on multi-div contenteditable with empty <div><br></div> blank line
    const ceFixAllResult = await evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const ce = document.createElement("div");
        ce.id = "zmbk-multiline-ce";
        ce.contentEditable = "true";
        ce.style.cssText = "width:420px;min-height:90px;border:1px solid #ccc;padding:8px;";
        const d1 = document.createElement("div");
        d1.textContent = "Merhaba nasilsin";
        const dEmpty = document.createElement("div");
        dEmpty.appendChild(document.createElement("br"));
        const d2 = document.createElement("div");
        d2.textContent = "Bugun kitablar cok guzel.";
        ce.replaceChildren(d1, dEmpty, d2);
        document.body.appendChild(ce);
        ce.focus();
        ce.dispatchEvent(new InputEvent("input", { bubbles: true }));
        const deadline = Date.now() + 5000;
        while (Date.now() < deadline && Number(ce.getAttribute("data-zmbk-issue-count") || 0) < 3) {
          await new Promise((r) => setTimeout(r, 40));
        }
        const r = new Range();
        r.setStart(d1.firstChild, 8);
        r.setEnd(d1.firstChild, 16);
        const rect = r.getBoundingClientRect();
        ce.dispatchEvent(
          new MouseEvent("click", {
            bubbles: true,
            button: 0,
            clientX: rect.left + 4,
            clientY: rect.top + 4,
          })
        );
        const root = document.getElementById("zmbk-assistant-root")?.shadowRoot;
        const fixAllBtn = root?.querySelector('[data-zmbk-action="fix-all"]');
        fixAllBtn?.click();
        const waitFix = Date.now() + 5000;
        while (Date.now() < waitFix && !d2.textContent.includes("kitaplar")) {
          await new Promise((r) => setTimeout(r, 40));
        }
        const result = {
          childCount: ce.children.length,
          line1: ce.children[0]?.textContent,
          emptyHasBr: !!ce.children[1]?.querySelector("br"),
          line3: ce.children[2]?.textContent,
          innerText: ce.innerText,
        };
        ce.remove();
        return result;
      })()`
    );
    assert.equal(ceFixAllResult.childCount, 3, "Fix All must preserve all 3 block <div> elements");
    assert.equal(ceFixAllResult.line1, "Merhaba nasılsın");
    assert.equal(ceFixAllResult.emptyHasBr, true, "Fix All must preserve empty <div><br></div> blank line");
    assert.equal(ceFixAllResult.line3, "Bugün kitaplar çok güzel.");

    // Test Alt+Shift+D shortcut in Popup and GET_DEASCIIFY_COMMAND_TARGET / APPLY_DEASCIIFY_COMMAND_RESULT in-page
    const popupShortcutDeasc = await evalInSession(
      cdp,
      popupSession,
      `(async () => {
        const ta = document.getElementById("scratch-input");
        const deascBtn = document.getElementById("btn-deasciify");
        ta.value = "merhaba nasilsin\\nbugun gorusuruz";
        ta.focus();
        document.dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "D",
            code: "KeyD",
            altKey: true,
            shiftKey: true,
            bubbles: true,
            cancelable: true,
          })
        );
        await new Promise((r) => setTimeout(r, 20));
        while (deascBtn.disabled) {
          await new Promise((r) => setTimeout(r, 20));
        }
        const out = ta.value;
        document.getElementById("btn-clear").click();
        return out;
      })()`
    );
    assert.equal(popupShortcutDeasc, "merhaba nasılsın\nbugün görüşürüz");

    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const ta = document.createElement("textarea");
        ta.id = "zmbk-cmd-ta";
        ta.style.cssText = "width:400px;height:100px;";
        ta.value = "bugun toplanti var\\nyarin gorusuruz";
        document.body.appendChild(ta);
        ta.focus();
        ta.setSelectionRange(5, 5);
      })()`
    );
    const cmdTargetResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_DEASCIIFY_COMMAND_TARGET" })`
    );
    assert.equal(cmdTargetResp?.ok, true);
    assert.equal(cmdTargetResp?.targetKind, "textcontrol-full");
    const cmdDeascResp = await evalInSession(
      cdp,
      optSession,
      `chrome.runtime.sendMessage({
        type: "PROXY_OFFSCREEN",
        payload: { type: "DEASCIIFY", text: ${JSON.stringify(cmdTargetResp.text)}, circumflexMode: "disambiguation" }
      })`
    );
    const cmdApplyResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, {
        type: "APPLY_DEASCIIFY_COMMAND_RESULT",
        targetKind: ${JSON.stringify(cmdTargetResp.targetKind)},
        original: ${JSON.stringify(cmdTargetResp.text)},
        result: ${JSON.stringify(cmdDeascResp.result)}
      })`
    );
    assert.equal(cmdApplyResp?.outcome, "replaced");
    const cmdTaAfter = await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const ta = document.getElementById("zmbk-cmd-ta");
        const res = { value: ta?.value ?? "", caret: ta?.selectionEnd ?? -1 };
        ta?.remove();
        return res;
      })()`
    );
    assert.equal(cmdTaAfter.value, "bugün toplantı var\nyarın görüşürüz");
    assert.equal(cmdTaAfter.caret, 5, "Alt+Shift+D full-field deasciify must preserve caret position");

    // Verify Alt+Shift+D multi-frame safety (unfocused sibling iframe never races/blocks focused frame,
    // focused iframe editor succeeds) AND sensitive/code field guards (revealed password, API token, code editor)
    await evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const bgFrame = document.createElement("iframe");
        bgFrame.id = "zmbk-cmd-bg-iframe";
        bgFrame.src = "about:blank";
        document.body.appendChild(bgFrame);

        const edFrame = document.createElement("iframe");
        edFrame.id = "zmbk-cmd-ed-iframe";
        edFrame.src = "about:blank";
        edFrame.style.cssText = "width:360px;height:90px;";
        document.body.appendChild(edFrame);
        await new Promise((r) => setTimeout(r, 120));

        const edDoc = edFrame.contentDocument;
        edDoc.body.innerHTML = '<textarea id="inner-ta" style="width:320px;height:70px;">acik kaynak guzeldir</textarea>';
        edFrame.focus();
        const innerTa = edDoc.getElementById("inner-ta");
        innerTa.focus();
      })()`
    );
    const iframeCmdTarget = await waitForCondition(async () => {
      return evalInSession(
        cdp,
        optSession,
        `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_DEASCIIFY_COMMAND_TARGET" })`
      );
    }, 5000);
    assert.equal(iframeCmdTarget?.ok, true, "Focused iframe editor must win GET_DEASCIIFY_COMMAND_TARGET without parent/sibling iframe race");
    assert.equal(iframeCmdTarget?.text, "acik kaynak guzeldir");
    await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, {
        type: "APPLY_DEASCIIFY_COMMAND_RESULT",
        targetKind: "textcontrol-full",
        original: "acik kaynak guzeldir",
        result: "açık kaynak güzeldir"
      })`
    );
    const iframeAfterVal = await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const edFrame = document.getElementById("zmbk-cmd-ed-iframe");
        const val = edFrame?.contentDocument?.getElementById("inner-ta")?.value ?? "";
        edFrame?.remove();
        return val;
      })()`
    );
    assert.equal(iframeAfterVal, "açık kaynak güzeldir");

    // Sensitive & code-editor fields must never respond to GET_DEASCIIFY_COMMAND_TARGET (even with background iframe still mounted)
    await evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const pwd = document.createElement("input");
        pwd.dataset.testRef = "revealed-anon";
        pwd.type = "password";
        pwd.value = "gizlisifre123";
        document.body.appendChild(pwd);
        await Promise.resolve(); // allow MutationObserver to record initial type="password"
        pwd.type = "text"; // user clicked 'show password'
        pwd.focus();
        pwd.setSelectionRange(0, 13);
      })()`
    );
    const pwdCmdResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_DEASCIIFY_COMMAND_TARGET" }).catch(() => null)`
    );
    assert.equal(Boolean(pwdCmdResp?.ok), false, "Revealed password field must never be read by Alt+Shift+D");

    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        document.querySelector('[data-test-ref="revealed-anon"]')?.remove();
        const tok = document.createElement("input");
        tok.dataset.testRef = "api-tok";
        tok.type = "text";
        tok.name = "api_token";
        tok.value = "gizlitoken123";
        document.body.appendChild(tok);
        tok.focus();
        tok.setSelectionRange(0, 13);
      })()`
    );
    const tokCmdResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_DEASCIIFY_COMMAND_TARGET" }).catch(() => null)`
    );
    assert.equal(Boolean(tokCmdResp?.ok), false, "Selected API token input must never be read by Alt+Shift+D");

    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        document.querySelector('[data-test-ref="api-tok"]')?.remove();
        const codeWrap = document.createElement("div");
        codeWrap.id = "zmbk-cm-wrap";
        codeWrap.className = "cm-editor";
        const cmCe = document.createElement("div");
        cmCe.className = "cm-content";
        cmCe.contentEditable = "true";
        cmCe.textContent = "const gorusuruz = 1;";
        codeWrap.appendChild(cmCe);
        document.body.appendChild(codeWrap);
        cmCe.focus();
      })()`
    );
    const codeCmdResp = await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "GET_DEASCIIFY_COMMAND_TARGET" }).catch(() => null)`
    );
    assert.equal(Boolean(codeCmdResp?.ok), false, "CodeMirror contenteditable must never be touched by Alt+Shift+D");
    await evalInSession(
      cdp,
      tab1Session,
      `(() => {
        document.getElementById("zmbk-cm-wrap")?.remove();
        document.getElementById("zmbk-cmd-bg-iframe")?.remove();
      })()`
    );

    // Test opt-in Live Auto-Typing ("deasciify" & "deasciify-and-typos") toggled directly from Popup dropdown!
    await evalInSession(
      cdp,
      popupSession,
      `(() => {
        const sel = document.getElementById("popup-auto-typing");
        sel.value = "deasciify";
        sel.dispatchEvent(new Event("change", { bubbles: true }));
      })()`
    );
    await waitForCondition(async () => {
      return evalInSession(
        cdp,
        optSession,
        `document.getElementById("opt-auto-typing")?.value === "deasciify"`
      );
    }, 5000);
    await evalInSession(
      cdp,
      optSession,
      `chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "RECHECK_ALL_EDITORS" })`
    );

    const liveDeascChecks = await evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const waitVal = async (getFn, expected, ms = 1800) => {
          const deadline = Date.now() + ms;
          while (Date.now() < deadline) {
            if (getFn() === expected) return getFn();
            await new Promise((r) => setTimeout(r, 25));
          }
          return getFn();
        };
        const typeAppend = (ta, chunk) => {
          ta.focus();
          ta.value += chunk;
          ta.setSelectionRange(ta.value.length, ta.value.length);
          ta.dispatchEvent(
            new InputEvent("input", {
              bubbles: true,
              inputType: "insertText",
              data: chunk.slice(-1),
            })
          );
        };

        const ta = document.createElement("textarea");
        ta.style.cssText = "width:420px;height:100px;";
        document.body.appendChild(ta);

        // 1. Contextual Deasciify on Space & period, plus slang preservation ("geliyom")
        ta.value = "";
        typeAppend(ta, "elmanin ");
        const afterElmanin = await waitVal(() => ta.value, "elmanın ");
        const caretAfterElmanin = ta.selectionEnd;
        typeAppend(ta, "suyunu ");
        await new Promise((r) => setTimeout(r, 80));
        typeAppend(ta, "sik.");
        const afterSikPeriod = await waitVal(() => ta.value, "elmanın suyunu sık.");

        ta.value = "yarin ";
        ta.setSelectionRange(6, 6);
        ta.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " }));
        await waitVal(() => ta.value, "yarın ");
        typeAppend(ta, "geliyom ");
        await new Promise((r) => setTimeout(r, 120));
        const slangStayedUntouched = ta.value;

        // 2. Bilingual English homograph ("Once ") & English sentence guard
        ta.value = "";
        typeAppend(ta, "Once ");
        await new Promise((r) => setTimeout(r, 120));
        const englishOnceGuard = ta.value;

        ta.value = "";
        typeAppend(ta, "Please check the test ");
        await new Promise((r) => setTimeout(r, 120));
        const englishSentenceGuard = ta.value;

        // 3. Rejection Memory Path 1: immediate Backspace reverts to ASCII keeping boundary space & blacklists word
        ta.value = "";
        typeAppend(ta, "gorusuruz ");
        const autoConvertedGorusuruz = await waitVal(() => ta.value, "görüşürüz ");
        const bsEv = new KeyboardEvent("keydown", {
          key: "Backspace",
          bubbles: true,
          cancelable: true,
        });
        ta.dispatchEvent(bsEv);
        const bsPrevented = bsEv.defaultPrevented;
        const afterBackspace = ta.value;
        const caretAfterBackspace = ta.selectionEnd;
        await new Promise((r) => setTimeout(r, 160));
        const issuesAfterBackspace = Number(ta.getAttribute("data-zmbk-issue-count") || 0);
        typeAppend(ta, "gorusuruz ");
        await new Promise((r) => setTimeout(r, 130));
        const afterSecondGorusuruz = ta.value;

        // 4. Rejection Memory Path 2: Ctrl+Z (historyUndo) blacklists word
        ta.value = "";
        typeAppend(ta, "kutuphane ");
        await waitVal(() => ta.value, "kütüphane ");
        ta.value = "kutuphane ";
        ta.setSelectionRange(10, 10);
        ta.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "historyUndo" }));
        ta.value = "";
        typeAppend(ta, "kutuphane ");
        await new Promise((r) => setTimeout(r, 130));
        const afterUndoRetype = ta.value;

        // 5. Rejection Memory Path 3: manual edit-back blacklists word
        ta.value = "";
        typeAppend(ta, "ogrenci ");
        await waitVal(() => ta.value, "öğrenci ");
        ta.value = "ogrenci";
        ta.setSelectionRange(7, 7);
        ta.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: "i" }));
        typeAppend(ta, " ");
        await new Promise((r) => setTimeout(r, 130));
        const afterManualEditBack = ta.value;

        ta.remove();

        // 6. contenteditable with Blink trailing &nbsp; (\\u00A0) + Backspace revert
        const ce = document.createElement("div");
        ce.contentEditable = "true";
        ce.style.cssText = "width:420px;min-height:80px;border:1px solid #ccc;padding:8px;";
        document.body.appendChild(ce);
        ce.focus();
        ce.textContent = "bugun\\u00A0";
        const sel = window.getSelection();
        const r = document.createRange();
        r.setStart(ce.firstChild, 6);
        r.collapse(true);
        sel.removeAllRanges();
        sel.addRange(r);
        ce.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " }));
        const ceConverted = await waitVal(
          () => (ce.textContent || "").replace(/\\u00A0/g, " "),
          "bugün "
        );
        ce.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Backspace", bubbles: true, cancelable: true })
        );
        const ceAfterBackspace = (ce.textContent || "").replace(/\\u00A0/g, " ");
        ce.remove();

        return {
          afterElmanin,
          caretAfterElmanin,
          afterSikPeriod,
          slangStayedUntouched,
          englishOnceGuard,
          englishSentenceGuard,
          autoConvertedGorusuruz,
          bsPrevented,
          afterBackspace,
          caretAfterBackspace,
          issuesAfterBackspace,
          afterSecondGorusuruz,
          afterUndoRetype,
          afterManualEditBack,
          ceConverted,
          ceAfterBackspace,
        };
      })()`
    );

    assert.equal(liveDeascChecks.afterElmanin, "elmanın ");
    assert.equal(liveDeascChecks.caretAfterElmanin, 8);
    assert.equal(liveDeascChecks.afterSikPeriod, "elmanın suyunu sık.");
    assert.equal(liveDeascChecks.slangStayedUntouched, "yarın geliyom ");
    assert.equal(liveDeascChecks.englishOnceGuard, "Once ");
    assert.equal(liveDeascChecks.englishSentenceGuard, "Please check the test ");
    assert.equal(liveDeascChecks.autoConvertedGorusuruz, "görüşürüz ");
    assert.equal(liveDeascChecks.bsPrevented, true);
    assert.equal(liveDeascChecks.afterBackspace, "gorusuruz ");
    assert.equal(liveDeascChecks.caretAfterBackspace, 10);
    assert.equal(liveDeascChecks.issuesAfterBackspace, 0);
    assert.equal(liveDeascChecks.afterSecondGorusuruz, "gorusuruz gorusuruz ");
    assert.equal(liveDeascChecks.afterUndoRetype, "kutuphane ");
    assert.equal(liveDeascChecks.afterManualEditBack, "ogrenci ");
    assert.equal(liveDeascChecks.ceConverted, "bugün ");
    assert.equal(liveDeascChecks.ceAfterBackspace, "bugun ");

    // Test "deasciify-and-typos" mode: fixes high-confidence OOV/TDK typos, skips contextual clitics
    await evalInSession(
      cdp,
      optSession,
      `(async () => {
        await chrome.runtime.sendMessage({
          type: "UPDATE_SETTINGS",
          settings: { autoTypingMode: "deasciify-and-typos" },
        });
        await chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "RECHECK_ALL_EDITORS" });
      })()`
    );

    const liveTypoChecks = await evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const waitVal = async (getFn, expected, ms = 1800) => {
          const deadline = Date.now() + ms;
          while (Date.now() < deadline) {
            if (getFn() === expected) return getFn();
            await new Promise((r) => setTimeout(r, 25));
          }
          return getFn();
        };
        const typeAppend = (ta, chunk) => {
          ta.focus();
          ta.value += chunk;
          ta.setSelectionRange(ta.value.length, ta.value.length);
          ta.dispatchEvent(
            new InputEvent("input", {
              bubbles: true,
              inputType: "insertText",
              data: chunk.slice(-1),
            })
          );
        };

        const ta = document.createElement("textarea");
        ta.style.cssText = "width:420px;height:100px;";
        document.body.appendChild(ta);

        typeAppend(ta, "konrol ");
        const afterKonrol = await waitVal(() => ta.value, "kontrol ");
        typeAppend(ta, "yalnis ");
        const afterYalnis = await waitVal(() => ta.value, "kontrol yanlış ");
        typeAppend(ta, "bende ");
        await new Promise((r) => setTimeout(r, 130));
        const afterContextualBende = ta.value;

        ta.remove();
        return { afterKonrol, afterYalnis, afterContextualBende };
      })()`
    );
    assert.equal(liveTypoChecks.afterKonrol, "kontrol ");
    assert.equal(liveTypoChecks.afterYalnis, "kontrol yanlış ");
    assert.equal(liveTypoChecks.afterContextualBende, "kontrol yanlış bende ");

    // Restore default autoTypingMode: "off" before multi-tab stress suite
    await evalInSession(
      cdp,
      optSession,
      `(async () => {
        await chrome.runtime.sendMessage({
          type: "UPDATE_SETTINGS",
          settings: { autoTypingMode: "off" },
        });
        await chrome.tabs.sendMessage(${readOnlyToastCheck.tabId}, { type: "RECHECK_ALL_EDITORS" });
      })()`
    );
  }

  // 4. 10 Concurrent Tabs + Singleton Offscreen Worker + BFCache + < 1.5 ms Warm Port IPC RTT
  const extraTabTargets = [];
  for (let t = 0; t < 9; t++) {
    const { targetId } = await cdp.send("Target.createTarget", {
      url: `${fixtureUrl}?tab=${t + 2}`,
    });
    extraTabTargets.push(targetId);
  }

  const multiTabStats = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      popupSession,
      `(async () => {
        const contexts = await chrome.runtime.getContexts({ contextTypes: ["OFFSCREEN_DOCUMENT"] });
        const state = await chrome.runtime.sendMessage({ type: "GET_STATE" });
        if (!state?.stats || state.stats.activePortCount < 10) return null;
        return {
          offscreenCount: contexts.length,
          activePortCount: state.stats.activePortCount,
          wasmMemoryBytes: state.stats.wasmMemoryBytes,
        };
      })()`
    );
  }, 20000);

  assert.equal(multiTabStats.offscreenCount, 1);
  assert.ok(multiTabStats.activePortCount >= 10);

  const { targetInfos: allTargetsNow } = await cdp.send("Target.getTargets");
  const offscreenTarget = allTargetsNow.find((t) => t.url.endsWith("/offscreen.html"));
  if (offscreenTarget) {
    const { sessionId: offSession } = await cdp.send("Target.attachToTarget", {
      targetId: offscreenTarget.targetId,
      flatten: true,
    });
    await cdp.send("Log.enable", {}, offSession);
    await cdp.send("Runtime.enable", {}, offSession);
  }
  const { sessionId: bfTabSession } = await cdp.send("Target.attachToTarget", {
    targetId: extraTabTargets[0],
    flatten: true,
  });
  await cdp.send("Page.navigate", { url: "about:blank" }, bfTabSession);
  await new Promise((r) => setTimeout(r, 250));

  const warmPortRttMs = await evalInSession(
    cdp,
    popupSession,
    `(async () => {
      const port = chrome.runtime.connect({ name: "zmbk-check" });
      const sample = "Türkiye genelinde hava sıcaklıkları mevsim normallerinin üzerinde seyrederken hafta sonu yağış bekleniyor.";
      const sendOnce = (reqId) =>
        new Promise((resolve) => {
          const onMsg = (msg) => {
            if (msg.reqId === reqId) {
              port.onMessage.removeListener(onMsg);
              resolve(msg);
            }
          };
          port.onMessage.addListener(onMsg);
          port.postMessage({
            type: "CHECK_PARAGRAPH",
            reqId,
            paragraphHash: 12345,
            text: sample,
          });
        });
      await sendOnce(1);
      const rounds = 40;
      const t0 = performance.now();
      for (let i = 0; i < rounds; i++) {
        await sendOnce(100 + i);
      }
      const avgMs = (performance.now() - t0) / rounds;
      port.disconnect();
      return avgMs;
    })()`
  );

  assert.ok(
    warmPortRttMs < 1.5,
    `Warm Port IPC RTT (${warmPortRttMs.toFixed(3)} ms) exceeded 1.5 ms gate!`
  );

  return { multiTabStats, warmPortRttMs };
}
