import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  launchChromeWithExtension,
  startFixtureServer,
  waitForCondition,
} from "./cdp-harness.mjs";
import { verifyInPageEditorsAndHardening } from "./inpage-editors-e2e.mjs";
import { verifyChunkedStorageLogic, verifyStaticMv3Compliance } from "./static-and-storage.mjs";
import { verifyExtensionSurfacesAndMultiTab } from "./ui-and-multitab-e2e.mjs";

async function runRealChromiumE2E() {
  const { server, url: fixtureUrl } = await startFixtureServer();
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "zmbk-mv3-e2e-"));
  let chromeProc = null;
  let cdp = null;

  try {
    const launched = await launchChromeWithExtension(userDataDir);
    chromeProc = launched.proc;
    cdp = launched.cdp;
    const extId = launched.extId;

    const consoleErrors = [];
    cdp.onEvent((ev) => {
      if (ev.method === "Runtime.exceptionThrown") {
        consoleErrors.push(JSON.stringify(ev.params.exceptionDetails));
      }
      if (
        ev.method === "Log.entryAdded" &&
        String(ev.params?.entry?.text || "").includes("Unchecked runtime.lastError")
      ) {
        consoleErrors.push(`lastError: ${ev.params.entry.text}`);
      }
    });

    const swTarget = await waitForCondition(async () => {
      const { targetInfos } = await cdp.send("Target.getTargets");
      return targetInfos.find(
        (t) =>
          t.type === "service_worker" &&
          t.url === `chrome-extension://${extId}/service-worker.js`
      );
    }, 15000);

    const { sessionId: swSession } = await cdp.send("Target.attachToTarget", {
      targetId: swTarget.targetId,
      flatten: true,
    });
    await cdp.send("Runtime.enable", {}, swSession);

    const { targetId: tab1Target } = await cdp.send("Target.createTarget", {
      url: fixtureUrl,
    });
    const { sessionId: tab1Session } = await cdp.send("Target.attachToTarget", {
      targetId: tab1Target,
      flatten: true,
    });
    await cdp.send("Runtime.enable", {}, tab1Session);
    await cdp.send("Page.enable", {}, tab1Session);
    await cdp.send("Page.bringToFront", {}, tab1Session);

    const initialCounts = await verifyInPageEditorsAndHardening(cdp, tab1Session);
    const { multiTabStats, warmPortRttMs } = await verifyExtensionSurfacesAndMultiTab(
      cdp,
      extId,
      tab1Session,
      fixtureUrl
    );

    assert.equal(
      consoleErrors.length,
      0,
      `Expected 0 runtime/CSP errors across extension contexts, got: ${consoleErrors.join("; ")}`
    );

    return {
      initialCounts,
      offscreenCount: multiTabStats.offscreenCount,
      activePortCount: multiTabStats.activePortCount,
      studioWasmMemoryMiB: Number(
        (multiTabStats.wasmMemoryBytes / (1024 * 1024)).toFixed(2)
      ),
      warmPortIpcRttMs: Number(warmPortRttMs.toFixed(3)),
      runtimeOrCspErrors: consoleErrors.length,
    };
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) {
      chromeProc.kill("SIGKILL");
      await new Promise((r) => chromeProc.once("exit", r));
      await new Promise((r) => setTimeout(r, 150));
    }
    server.close();
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    } catch {
      // Ignore delayed OS lock cleanup in /tmp
    }
  }
}

verifyStaticMv3Compliance();
await verifyChunkedStorageLogic();
const e2eMetrics = await runRealChromiumE2E();

console.log(
  JSON.stringify(
    {
      staticMv3Audit: "PASSED (MV3, PNG 16/48/128, strict CSP, 100% local storage, Offscreen API boundary)",
      localStorageTest: "PASSED (5,500 words + settings strictly in chrome.storage.local, zero sync)",
      chromiumHeadlessE2E: e2eMetrics,
    },
    null,
    2
  )
);
