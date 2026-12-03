import assert from "node:assert/strict";
import { evalInSession, waitForCondition } from "./cdp-harness.mjs";

export async function verifyInPageEditorsAndHardening(cdp, tab1Session) {
  const initialCounts = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const ids = ["ta-editor", "in-editor", "ce-plain", "ce-prosemirror", "ce-lexical"];
        const map = {};
        for (const id of ids) {
          const el = document.getElementById(id);
          map[id] = Number(el?.getAttribute("data-zmbk-issue-count") || -1);
        }
        if (!ids.every((id) => map[id] > 0)) {
          throw new Error("initialCounts pending: " + JSON.stringify(map));
        }
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        return map;
      })()`
    );
  }, 20000);

  const highlightState = await evalInSession(
    cdp,
    tab1Session,
    `(() => ({
      hasSpelling: CSS.highlights.has("zmbk-spelling"),
      hasClitic: CSS.highlights.has("zmbk-clitic"),
      hasDeasc: CSS.highlights.has("zmbk-deasc"),
      cePlainChildElements: document.getElementById("ce-plain").children.length,
      pmStrongIntact: !!document.querySelector("#ce-prosemirror strong"),
      hasNativeOpaqueRange: typeof HTMLTextAreaElement.prototype.createValueRange === "function",
      mirrorCount: document.querySelectorAll("[data-zmbk-mirror]").length,
      ceSkipInk: getComputedStyle(document.getElementById("ce-plain")).textDecorationSkipInk,
      mirrorMarkStyle: (() => {
        const m = [...document.querySelectorAll("[data-zmbk-mirror]")]
          .map((h) => h.shadowRoot?.querySelector(".zmbk-mark"))
          .find(Boolean);
        if (!m) return null;
        const cs = getComputedStyle(m);
        return {
          skipInk: cs.textDecorationSkipInk,
          thickness: cs.textDecorationThickness,
        };
      })(),
    }))()`
  );
  assert.equal(highlightState.hasSpelling, true, "CSS.highlights must contain zmbk-spelling");
  assert.equal(highlightState.hasClitic, true, "CSS.highlights must contain zmbk-clitic");
  assert.equal(highlightState.hasDeasc, true, "CSS.highlights must contain zmbk-deasc");
  assert.equal(
    highlightState.cePlainChildElements,
    0,
    "CSS.highlights must not inject any child elements into contenteditable"
  );
  assert.equal(highlightState.pmStrongIntact, true, "ProseMirror <strong> node must stay intact");
  assert.ok(
    highlightState.mirrorCount >= 2,
    "Option A must mount Shadow-DOM mirrors for standard <textarea> and <input>"
  );
  assert.equal(highlightState.ceSkipInk, "none", "contenteditable must set text-decoration-skip-ink: none");
  assert.equal(highlightState.mirrorMarkStyle?.skipInk, "none", "mirror .zmbk-mark must set skip-ink: none");
  assert.equal(highlightState.mirrorMarkStyle?.thickness, "1px", "mirror .zmbk-mark must use 1px thickness");

  // Click suggestion card + 1-click replacement + Ctrl+Z undo on <textarea>
  await evalInSession(
    cdp,
    tab1Session,
    `(() => {
      const ta = document.getElementById("ta-editor");
      ta.focus();
      ta.setSelectionRange(2, 2);
      const taBox = ta.getBoundingClientRect();
      const mirrors = [...document.querySelectorAll("[data-zmbk-mirror]")];
      const taMirror = mirrors.find((h) => Math.abs(h.getBoundingClientRect().top - taBox.top) < 2);
      const mark = taMirror?.shadowRoot?.querySelector(".zmbk-mark") ?? null;
      let r = mark ? mark.getBoundingClientRect() : null;
      if (!r && typeof ta.createValueRange === "function") {
        const or = ta.createValueRange(0, 5);
        const rects = or.getClientRects?.();
        if (rects && rects.length > 0) r = rects[0];
      }
      if (!r) r = ta.getBoundingClientRect();
      ta.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          clientX: r.left + 6,
          clientY: r.top + 6,
        })
      );
    })()`
  );

  const taReplaced = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const root = document.getElementById("zmbk-assistant-root")?.shadowRoot;
        const card = root?.querySelector(".zmbk-card");
        if (!card || card.hidden) return null;
        const badge = card.querySelector(".zmbk-morph-badge")?.textContent || "";
        if (!badge.includes("(")) return null;
        const btn = card.querySelector(".zmbk-sug-btn");
        if (!btn) return null;
        btn.click();
        return document.getElementById("ta-editor").value;
      })()`
    );
  }, 8000);
  assert.ok(
    taReplaced.startsWith("Bugün"),
    `Expected <textarea> replacement to start with 'Bugün', got: ${taReplaced}`
  );

  const taAfterUndo = await evalInSession(
    cdp,
    tab1Session,
    `(() => {
      const ta = document.getElementById("ta-editor");
      ta.focus();
      document.execCommand("undo");
      return ta.value;
    })()`
  );
  assert.equal(
    taAfterUndo,
    "Bugun kitablar cok guzel.",
    "<textarea> undo must restore exact original value"
  );

  // <input>, plain contenteditable, ProseMirror, & Lexical replacements + undo integrity
  const pmAndLex = await evalInSession(
    cdp,
    tab1Session,
    `(() => {
      const root = document.getElementById("zmbk-assistant-root").shadowRoot;

      const inp = document.getElementById("in-editor");
      inp.focus();
      inp.setSelectionRange(2, 2);
      const inpRect = inp.getBoundingClientRect();
      inp.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          clientX: inpRect.left + 14,
          clientY: inpRect.top + 14,
        })
      );
      root.querySelector(".zmbk-sug-btn").click();
      const inpAfterReplace = inp.value;
      inp.focus();
      document.execCommand("undo");
      const inpAfterUndo = inp.value;

      const cePlain = document.getElementById("ce-plain");
      const ceNode = cePlain.firstChild;
      const ceRange = new Range();
      ceRange.setStart(ceNode, 18);
      ceRange.setEnd(ceNode, 32);
      const ceRect = ceRange.getBoundingClientRect();
      cePlain.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          clientX: ceRect.left + 6,
          clientY: ceRect.top + 6,
        })
      );
      root.querySelector(".zmbk-sug-btn").click();
      const cePlainAfterReplace = cePlain.textContent;
      cePlain.focus();
      document.execCommand("undo");
      const cePlainAfterUndo = cePlain.textContent;

      const pm = document.getElementById("ce-prosemirror");
      const strongRect = pm.querySelector("strong").getBoundingClientRect();
      pm.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          clientX: strongRect.left + 6,
          clientY: strongRect.top + 6,
        })
      );
      root.querySelector(".zmbk-sug-btn").click();
      const pmAfterReplace = pm.textContent;
      const pmStrongStillThere = !!pm.querySelector("strong");
      pm.focus();
      document.execCommand("undo");
      const pmAfterUndo = pm.textContent;

      const lex = document.getElementById("ce-lexical");
      const textNode = lex.firstElementChild.firstChild;
      const r = new Range();
      r.setStart(textNode, 6);
      r.setEnd(textNode, 11);
      const br = r.getBoundingClientRect();
      lex.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          clientX: br.left + 4,
          clientY: br.top + 4,
        })
      );
      root.querySelector(".zmbk-sug-btn").click();
      const lexAfterReplace = lex.textContent;
      window.__lexUndo();
      const lexAfterUndo = lex.textContent;

      return {
        inpAfterReplace,
        inpAfterUndo,
        cePlainAfterReplace,
        cePlainAfterUndo,
        pmAfterReplace,
        pmStrongStillThere,
        pmAfterUndo,
        lexAfterReplace,
        lexAfterUndo,
      };
    })()`
  );
  assert.ok(pmAndLex.inpAfterReplace.startsWith("Yarın"));
  assert.equal(pmAndLex.inpAfterUndo, "Yarin kutuphaneye gidicem.");
  assert.ok(pmAndLex.cePlainAfterReplace.includes("gelecek misiniz"));
  assert.equal(pmAndLex.cePlainAfterUndo, "Merhaba 😀 bugun gelecekmisiniz?");
  assert.ok(pmAndLex.pmAfterReplace.includes("kütüphaneye"));
  assert.equal(pmAndLex.pmStrongStillThere, true);
  assert.equal(pmAndLex.pmAfterUndo, "Sabah kutuphaneye ve okula gidicem.");
  assert.ok(pmAndLex.lexAfterReplace.includes("ben de"));
  assert.equal(pmAndLex.lexAfterUndo, "Yarin bende toplantiya katilicam.");

  // Turkish vs English native spellcheck suppression/restoration
  const squiggleAndLangState = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(() => {
        const taTr = document.getElementById("ta-editor");
        const taEn = document.getElementById("ta-english");
        const ceMix = document.getElementById("ce-mixed");
        const enDone = taEn?.getAttribute("data-zmbk-non-tr") === "1";
        const mixCount = Number(ceMix?.getAttribute("data-zmbk-issue-count") || -1);
        if (!enDone || mixCount < 0) return null;
        return {
          trSuppressAttr: taTr.getAttribute("data-zmbk-suppress-native"),
          trSpellcheckProp: taTr.spellcheck,
          enIssueCount: Number(taEn.getAttribute("data-zmbk-issue-count") || 0),
          enSuppressAttr: taEn.getAttribute("data-zmbk-suppress-native"),
          enSpellcheckProp: taEn.spellcheck,
          mixIssueCount: mixCount,
        };
      })()`
    );
  }, 10000);

  assert.equal(squiggleAndLangState.trSuppressAttr, "1");
  assert.equal(squiggleAndLangState.trSpellcheckProp, false);
  assert.equal(squiggleAndLangState.enIssueCount, 0);
  assert.equal(squiggleAndLangState.enSuppressAttr, null);
  assert.equal(squiggleAndLangState.enSpellcheckProp, true);
  assert.equal(squiggleAndLangState.mixIssueCount, initialCounts["ta-editor"]);

  // All 4 UX, eligibility, takeover, code-exclusion, & typing-cadence hardening pillars
  const hardeningChecks = await waitForCondition(async () => {
    return evalInSession(
      cdp,
      tab1Session,
      `(async () => {
        const md = document.getElementById("ta-markdown-comment");
        const ceCode = document.getElementById("ce-with-code");
        const taJson = document.getElementById("ta-pasted-payload");
        const gmailCe = document.getElementById("ce-gmail-compose");
        const gmailSubj = document.getElementById("in-gmail-subject-compact");
        const emotionTa = document.getElementById("ta-emotion-styled");
        const pendingMap = {
          md: md?.getAttribute("data-zmbk-issue-count"),
          ceCode: ceCode?.getAttribute("data-zmbk-issue-count"),
          taJson: taJson?.getAttribute("data-zmbk-issue-count"),
          gmailCe: gmailCe?.getAttribute("data-zmbk-issue-count"),
          gmailSubj: gmailSubj?.getAttribute("data-zmbk-issue-count"),
          emotionTa: emotionTa?.getAttribute("data-zmbk-issue-count"),
        };
        if (Object.values(pendingMap).some((v) => v === null || v === undefined)) {
          throw new Error("hardening pending: " + JSON.stringify(pendingMap));
        }

        const passEye = document.getElementById("in-pass-eye");
        passEye.type = "text";
        passEye.focus();
        passEye.dispatchEvent(new InputEvent("input", { bubbles: true }));

        const taTr = document.getElementById("ta-editor");
        taTr.setAttribute("spellcheck", "true");
        const cePlain = document.getElementById("ce-plain");
        let childSpan = document.getElementById("zmbk-test-desc-spell");
        if (!childSpan) {
          childSpan = document.createElement("span");
          childSpan.id = "zmbk-test-desc-spell";
          childSpan.setAttribute("spellcheck", "true");
          cePlain.appendChild(childSpan);
        }

        await new Promise((r) => setTimeout(r, 80));

        const spellGuardHeld =
          taTr.getAttribute("spellcheck") === "false" &&
          taTr.spellcheck === false &&
          childSpan.getAttribute("spellcheck") === "false" &&
          childSpan.getAttribute("data-zmbk-suppress-native") === "1";
        childSpan.remove();

        taTr.focus();
        taTr.setSelectionRange(2, 2);
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const taTrBox = taTr.getBoundingClientRect();
        const mirrors = [...document.querySelectorAll("[data-zmbk-mirror]")];
        const taTrMirror = mirrors.find((h) => Math.abs(h.getBoundingClientRect().top - taTrBox.top) < 2);
        const mark = taTrMirror?.shadowRoot?.querySelector(".zmbk-mark") ?? null;
        const r = mark ? mark.getBoundingClientRect() : taTrBox;
        const root = document.getElementById("zmbk-assistant-root")?.shadowRoot;

        taTr.dispatchEvent(
          new MouseEvent("mousemove", {
            bubbles: true,
            clientX: r.left + 5,
            clientY: r.top + 5,
          })
        );
        await new Promise((res) => setTimeout(res, 35));
        const openAt35ms = !!(root?.querySelector(".zmbk-card") && !root.querySelector(".zmbk-card").hidden);
        await new Promise((res) => setTimeout(res, 190));
        const openAt225ms = !!(root?.querySelector(".zmbk-card") && !root.querySelector(".zmbk-card").hidden);

        // Hover-bridge auto-hide: entering .zmbk-card keeps it open > 950ms; leaving hides it after ~850ms
        const cardEl = root?.querySelector(".zmbk-card");
        cardEl?.dispatchEvent(new MouseEvent("mouseenter"));
        taTr.dispatchEvent(new MouseEvent("mouseleave"));
        await new Promise((res) => setTimeout(res, 950));
        const stayedOpenWhileHoveringCard = !!(cardEl && !cardEl.hidden);
        cardEl?.dispatchEvent(new MouseEvent("mouseleave"));
        await new Promise((res) => setTimeout(res, 300));
        const stillOpenDuringGrace = !!(cardEl && !cardEl.hidden);
        await new Promise((res) => setTimeout(res, 650));
        const autoHiddenAfterUnhover = !cardEl || cardEl.hidden;

        // Re-open via hover before right-click check
        taTr.dispatchEvent(
          new MouseEvent("mousemove", {
            bubbles: true,
            clientX: r.left + 5,
            clientY: r.top + 5,
          })
        );
        await new Promise((res) => setTimeout(res, 210));

        // Right-clicking on an underlined word MUST hide Zemberek's popup and NEVER prevent native context menu
        const rightClickEv = new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          clientX: r.left + 5,
          clientY: r.top + 5,
        });
        taTr.dispatchEvent(rightClickEv);
        const cardHiddenAfterRightClick = !root?.querySelector(".zmbk-card") || root.querySelector(".zmbk-card").hidden;

        // Left-clicking opens Zemberek's card, and Escape dismisses it
        taTr.dispatchEvent(
          new MouseEvent("click", {
            bubbles: true,
            button: 0,
            clientX: r.left + 5,
            clientY: r.top + 5,
          })
        );
        const cardAfterLeftClick = !!(root?.querySelector(".zmbk-card") && !root.querySelector(".zmbk-card").hidden);
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        const cardHiddenAfterEsc = !root?.querySelector(".zmbk-card") || root.querySelector(".zmbk-card").hidden;
        const tempTa = document.createElement("textarea");
        tempTa.value = "Yarin kutuphaneye gidicem.";
        document.body.appendChild(tempTa);
        tempTa.dispatchEvent(new InputEvent("input", { bubbles: true }));
        const waitUntil = Date.now() + 4000;
        while (Date.now() < waitUntil && Number(tempTa.getAttribute("data-zmbk-issue-count") || 0) < 3) {
          await new Promise((res) => setTimeout(res, 50));
        }
        const beforeIgnoreCount = Number(tempTa.getAttribute("data-zmbk-issue-count") || 0);
        tempTa.focus();
        tempTa.setSelectionRange(2, 2);
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const tempTaBox = tempTa.getBoundingClientRect();
        const tempMirror = [...document.querySelectorAll("[data-zmbk-mirror]")].find(
          (h) => Math.abs(h.getBoundingClientRect().top - tempTaBox.top) < 2
        );
        const tempMirrorMark = tempMirror?.shadowRoot?.querySelector(".zmbk-mark") ?? null;
        const trRect = tempMirrorMark ? tempMirrorMark.getBoundingClientRect() : tempTaBox;
        tempTa.dispatchEvent(
          new MouseEvent("click", {
            bubbles: true,
            clientX: trRect.left + 4,
            clientY: trRect.top + 4,
          })
        );
        const ignoreBtn = root?.querySelector('[data-zmbk-action="ignore"]');
        const hadIgnoreBtn = !!ignoreBtn;
        if (ignoreBtn) ignoreBtn.click();
        const afterIgnoreCount = Number(tempTa.getAttribute("data-zmbk-issue-count") || 0);
        tempTa.remove();

        const countPaintedRanges = () => {
          let total = 0;
          for (const key of ["zmbk-spelling", "zmbk-clitic", "zmbk-deasc"]) {
            total += CSS.highlights.get(key)?.size ?? 0;
          }
          for (const h of document.querySelectorAll("[data-zmbk-mirror]")) {
            if (getComputedStyle(h).display !== "none") {
              total += h.shadowRoot?.querySelectorAll(".zmbk-mark").length ?? 0;
            }
          }
          return total;
        };

        const graceTa = document.createElement("textarea");
        document.body.appendChild(graceTa);
        graceTa.focus();
        graceTa.value = "kutuphanede gorusuruz.";
        graceTa.setSelectionRange(11, 11);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: "e" })
        );

        await new Promise((res) => setTimeout(res, 250));
        const notCheckedAt250ms = graceTa.getAttribute("data-zmbk-issue-count") !== "2";

        const graceWait = Date.now() + 2000;
        while (Date.now() < graceWait && graceTa.getAttribute("data-zmbk-issue-count") !== "2") {
          await new Promise((res) => setTimeout(res, 30));
        }
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const paintedDuringActiveWord = countPaintedRanges();
        const suppressedActiveWord = Number(graceTa.getAttribute("data-zmbk-issue-count")) === 2;

        graceTa.blur();
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const paintedAfterBlur = countPaintedRanges();
        const revealedAfterBlur = paintedAfterBlur === paintedDuringActiveWord + 1;

        graceTa.focus();
        graceTa.value = "kutuphanedey gorusuruz.";
        graceTa.setSelectionRange(12, 12);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: "y" })
        );
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const paintedAfterTypingOnUnderlined = countPaintedRanges();
        const staleClearedOnNextFrame = paintedAfterTypingOnUnderlined === paintedDuringActiveWord;

        graceTa.value = "kitablar ";
        graceTa.setSelectionRange(9, 9);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " })
        );
        await new Promise((res) => setTimeout(res, 150));
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
        const spaceCommittedFast = graceTa.getAttribute("data-zmbk-issue-count") === "1";

        // Regression: typing 1st error then 2nd error in ASCII Turkish must keep BOTH underlined!
        graceTa.value = "merhaba herkez ";
        graceTa.setSelectionRange(15, 15);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " })
        );
        await new Promise((res) => setTimeout(res, 150));
        const firstErrCount = Number(graceTa.getAttribute("data-zmbk-issue-count") || 0);

        graceTa.value = "merhaba herkez yalnis ";
        graceTa.setSelectionRange(22, 22);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " })
        );
        await new Promise((res) => setTimeout(res, 150));
        const secondErrCount = Number(graceTa.getAttribute("data-zmbk-issue-count") || 0);

        graceTa.value = "bu yalnis kelme ";
        graceTa.setSelectionRange(16, 16);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " })
        );
        await new Promise((res) => setTimeout(res, 150));
        const multiTypoNoAnchorCount = Number(graceTa.getAttribute("data-zmbk-issue-count") || 0);

        graceTa.value = "click save button ";
        graceTa.setSelectionRange(18, 18);
        graceTa.dispatchEvent(
          new InputEvent("input", { bubbles: true, inputType: "insertText", data: " " })
        );
        await new Promise((res) => setTimeout(res, 150));
        const shortEnglishCount = Number(graceTa.getAttribute("data-zmbk-issue-count") || 0);
        graceTa.remove();

        // Simulate Gmail Closure spellcheck / Smart Compose mutating line 2 in-place (wrapping words
        // in <span> and injecting an aria-hidden ghost prediction without changing user plain text)
        const gmailLine2Div = gmailCe.children[1];
        const spanBugun = document.createElement("span");
        spanBugun.className = "Lm";
        spanBugun.textContent = "Bugun";
        const spanKitablar = document.createElement("span");
        spanKitablar.className = "Lm";
        spanKitablar.textContent = "kitablar";
        const ghostSpan = document.createElement("span");
        ghostSpan.setAttribute("aria-hidden", "true");
        ghostSpan.textContent = " umarim iyisinizdir";
        gmailLine2Div.replaceChildren(
          spanBugun,
          document.createTextNode(" "),
          spanKitablar,
          document.createTextNode(" cok guzel."),
          ghostSpan
        );
        await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));

        const spellingHighlight = CSS.highlights.get("zmbk-spelling");
        const gmailRangeSurvivedSpanWrap = Boolean(
          spellingHighlight &&
            [...spellingHighlight].some(
              (r) =>
                r instanceof Range &&
                !r.collapsed &&
                r.startContainer.isConnected &&
                r.startContainer === spanKitablar.firstChild &&
                r.toString() === "kitablar"
            )
        );

        const gmailWordRect = spanBugun.getBoundingClientRect();

        // Hover over underlined word inside z-index:99999 floating Gmail Compose modal
        gmailCe.dispatchEvent(
          new MouseEvent("mousemove", {
            bubbles: true,
            clientX: gmailWordRect.left + 6,
            clientY: gmailWordRect.top + 6,
          })
        );
        await new Promise((res) => setTimeout(res, 225));
        const gmailHoverCard = root?.querySelector(".zmbk-card");
        const gmailHoverRect =
          gmailHoverCard && !gmailHoverCard.hidden ? gmailHoverCard.getBoundingClientRect() : null;
        const gmailHoverCardAboveModal = Boolean(
          gmailHoverRect &&
            gmailHoverRect.width > 0 &&
            document.elementFromPoint(
              gmailHoverRect.left + gmailHoverRect.width / 2,
              gmailHoverRect.top + gmailHoverRect.height / 2
            )?.id === "zmbk-assistant-root"
        );
        // Right-clicking while Zemberek's hover card is open MUST hide Zemberek's card and let native menu open
        const gmailCtxEv = new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          clientX: gmailWordRect.left + 6,
          clientY: gmailWordRect.top + 6,
        });
        gmailCe.dispatchEvent(gmailCtxEv);
        const gmailRightClickPrevented = gmailCtxEv.defaultPrevented;
        const gmailCardHiddenAfterRightClick =
          !root?.querySelector(".zmbk-card") || root.querySelector(".zmbk-card").hidden;

        // Left-click underlined word inside z-index:99999 modal -> opens card above modal + replaces word
        gmailCe.dispatchEvent(
          new MouseEvent("click", {
            bubbles: true,
            button: 0,
            clientX: gmailWordRect.left + 6,
            clientY: gmailWordRect.top + 6,
          })
        );
        const gmailCard = root?.querySelector(".zmbk-card");
        const gmailCardRect = gmailCard ? gmailCard.getBoundingClientRect() : null;
        const gmailCardCenterHit =
          gmailCardRect && gmailCardRect.width > 0 && gmailCardRect.height > 0
            ? document.elementFromPoint(
                gmailCardRect.left + gmailCardRect.width / 2,
                gmailCardRect.top + gmailCardRect.height / 2
              )
            : null;
        const gmailCardAboveModal =
          gmailCardCenterHit?.id === "zmbk-assistant-root";
        const gmailCardInViewport = Boolean(
          gmailCardRect &&
            gmailCardRect.left >= 0 &&
            gmailCardRect.top >= 0 &&
            gmailCardRect.right <= window.innerWidth + 1 &&
            gmailCardRect.bottom <= window.innerHeight + 1
        );
        const gmailFirstSug = gmailCard?.querySelector(".zmbk-sug-btn");
        if (gmailFirstSug) gmailFirstSug.click();
        ghostSpan.remove();
        const gmailAfterFixLine2 = gmailCe.children[1]?.textContent ?? "";
        const gmailSignatureIntact = gmailCe.querySelector(".gmail_signature")?.textContent === "Best regards, Team";

        return {
          blockedIdsNullInProse: [
            "in-generic",
            "in-search",
            "in-email",
            "in-otp",
            "in-login",
            "in-pass-eye",
            "ta-tiny",
            "ta-optout-zmbk",
            "ta-optout-gramm",
            "ce-codemirror",
            "ta-mono-code",
          ].every((id) => document.getElementById(id)?.getAttribute("data-zmbk-issue-count") === null),
          subjectBoxChecked: Number(document.getElementById("in-editor")?.getAttribute("data-zmbk-issue-count") || 0) > 0,
          gmailComposeIssues: Number(gmailCe.getAttribute("data-zmbk-issue-count") || 0),
          gmailRangeSurvivedSpanWrap,
          gmailHoverCardAboveModal,
          gmailRightClickPrevented,
          gmailCardHiddenAfterRightClick,
          gmailCardAboveModal,
          gmailCardInViewport,
          gmailAfterFixLine2,
          gmailSignatureIntact,
          gmailCompactSubjectIssues: Number(gmailSubj.getAttribute("data-zmbk-issue-count") || 0),
          emotionCssTextareaIssues: Number(emotionTa.getAttribute("data-zmbk-issue-count") || 0),
          mdProseOnlyIssues: Number(md.getAttribute("data-zmbk-issue-count") || 0),
          ceWithCodeIssues: Number(ceCode.getAttribute("data-zmbk-issue-count") || 0),
          jsonIssues: Number(taJson.getAttribute("data-zmbk-issue-count") || 0),
          spellGuardHeld,
          rightClickPrevented: rightClickEv.defaultPrevented,
          cardHiddenAfterRightClick,
          cardAfterLeftClick,
          cardHiddenAfterEsc,
          openAt35ms,
          openAt225ms,
          stayedOpenWhileHoveringCard,
          stillOpenDuringGrace,
          autoHiddenAfterUnhover,
          hadIgnoreBtn,
          beforeIgnoreCount,
          afterIgnoreCount,
          notCheckedAt250ms,
          suppressedActiveWord,
          revealedAfterBlur,
          staleClearedOnNextFrame,
          spaceCommittedFast,
          firstErrCount,
          secondErrCount,
          multiTypoNoAnchorCount,
          shortEnglishCount,
        };
      })()`
    );
  }, 15000);

  assert.equal(hardeningChecks.blockedIdsNullInProse, true);
  assert.equal(hardeningChecks.subjectBoxChecked, true);
  assert.equal(hardeningChecks.gmailComposeIssues, 4);
  assert.equal(hardeningChecks.gmailRangeSurvivedSpanWrap, true);
  assert.equal(hardeningChecks.gmailHoverCardAboveModal, true);
  assert.equal(hardeningChecks.gmailRightClickPrevented, false);
  assert.equal(hardeningChecks.gmailCardHiddenAfterRightClick, true);
  assert.equal(hardeningChecks.gmailCardAboveModal, true);
  assert.equal(hardeningChecks.gmailCardInViewport, true);
  assert.match(hardeningChecks.gmailAfterFixLine2, /^[Bb]ugün kitablar cok guzel\.$/);
  assert.equal(hardeningChecks.gmailSignatureIntact, true);
  assert.equal(hardeningChecks.gmailCompactSubjectIssues, 3);
  assert.equal(hardeningChecks.emotionCssTextareaIssues, 3);
  assert.equal(hardeningChecks.mdProseOnlyIssues, 3);
  assert.equal(hardeningChecks.ceWithCodeIssues, 2);
  assert.equal(hardeningChecks.jsonIssues, 0);
  assert.equal(hardeningChecks.spellGuardHeld, true);
  assert.equal(hardeningChecks.rightClickPrevented, false);
  assert.equal(hardeningChecks.cardHiddenAfterRightClick, true);
  assert.equal(hardeningChecks.cardAfterLeftClick, true);
  assert.equal(hardeningChecks.cardHiddenAfterEsc, true);
  assert.equal(hardeningChecks.openAt35ms, false);
  assert.equal(hardeningChecks.openAt225ms, true);
  assert.equal(hardeningChecks.stayedOpenWhileHoveringCard, true);
  assert.equal(hardeningChecks.stillOpenDuringGrace, true);
  assert.equal(hardeningChecks.autoHiddenAfterUnhover, true);
  assert.equal(hardeningChecks.hadIgnoreBtn, true);
  assert.equal(hardeningChecks.afterIgnoreCount, hardeningChecks.beforeIgnoreCount - 1);
  assert.equal(hardeningChecks.notCheckedAt250ms, true);
  assert.equal(hardeningChecks.suppressedActiveWord, true);
  assert.equal(hardeningChecks.revealedAfterBlur, true);
  assert.equal(hardeningChecks.staleClearedOnNextFrame, true);
  assert.equal(hardeningChecks.spaceCommittedFast, true);
  assert.equal(hardeningChecks.firstErrCount, 1);
  assert.equal(hardeningChecks.secondErrCount, 2);
  assert.equal(hardeningChecks.multiTypoNoAnchorCount, 2);
  assert.equal(hardeningChecks.shortEnglishCount, 0);

  // 12k vs 60k oversize <textarea> check
  const inPageOversize = await evalInSession(
    cdp,
    tab1Session,
    `(async () => {
      const medTa = document.createElement("textarea");
      medTa.value = "Bugun kitablar cok guzel. ".repeat(460);
      document.body.appendChild(medTa);
      medTa.dispatchEvent(new InputEvent("input", { bubbles: true }));

      const bigTa = document.createElement("textarea");
      bigTa.value = "Bugun kitablar cok guzel. ".repeat(2400);
      document.body.appendChild(bigTa);
      bigTa.dispatchEvent(new InputEvent("input", { bubbles: true }));

      const deadline = Date.now() + 8000;
      while (Date.now() < deadline) {
        if (
          Number(medTa.getAttribute("data-zmbk-issue-count") || 0) > 0 &&
          bigTa.getAttribute("data-zmbk-oversized") === "1"
        ) {
          break;
        }
        await new Promise((r) => setTimeout(r, 60));
      }

      const res = {
        medIssueCount: Number(medTa.getAttribute("data-zmbk-issue-count") || 0),
        medOversized: medTa.getAttribute("data-zmbk-oversized"),
        oversizedAttr: bigTa.getAttribute("data-zmbk-oversized"),
        issueCount: Number(bigTa.getAttribute("data-zmbk-issue-count") || 0),
        suppressAttr: bigTa.getAttribute("data-zmbk-suppress-native"),
        spellcheckProp: bigTa.spellcheck,
      };
      medTa.remove();
      bigTa.remove();
      return res;
    })()`
  );
  assert.ok(inPageOversize.medIssueCount > 0);
  assert.equal(inPageOversize.medOversized, null);
  assert.equal(inPageOversize.oversizedAttr, "1");
  assert.equal(inPageOversize.issueCount, 0);
  assert.equal(inPageOversize.suppressAttr, null);
  assert.equal(inPageOversize.spellcheckProp, true);

  return initialCounts;
}
