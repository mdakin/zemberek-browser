import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { distDir, extRoot } from "./cdp-harness.mjs";

export function verifyStaticMv3Compliance() {
  const manifest = JSON.parse(fs.readFileSync(path.join(distDir, "manifest.json"), "utf8"));
  assert.equal(manifest.manifest_version, 3, "Must be Manifest V3");
  assert.ok(
    Number(manifest.minimum_chrome_version) >= 116,
    "minimum_chrome_version must be >= 116"
  );
  assert.equal(manifest.default_locale, "tr", "default_locale must be 'tr'");
  assert.equal(manifest.name, "__MSG_extName__", "manifest.name must use __MSG_extName__");
  assert.equal(
    manifest.description,
    "__MSG_extDescription__",
    "manifest.description must use __MSG_extDescription__"
  );

  for (const locale of ["tr", "en"]) {
    const localePath = path.join(distDir, "_locales", locale, "messages.json");
    assert.ok(fs.existsSync(localePath), `Missing _locales/${locale}/messages.json in dist/`);
    const msgs = JSON.parse(fs.readFileSync(localePath, "utf8"));
    assert.ok(msgs.extName?.message?.length > 0, `${locale} extName must be non-empty`);
    assert.ok(msgs.extShortName?.message?.length > 0, `${locale} extShortName must be non-empty`);
    assert.ok(
      msgs.extDescription?.message?.length > 0 && msgs.extDescription.message.length <= 132,
      `${locale} extDescription must be 1..132 chars`
    );
    assert.ok(
      msgs.cmdDeasciifyDesc?.message?.length > 0,
      `${locale} cmdDeasciifyDesc must be non-empty`
    );
  }

  assert.equal(
    manifest.commands?.["deasciify-active"]?.suggested_key?.default,
    "Alt+Shift+D",
    "manifest.commands['deasciify-active'] must suggest Alt+Shift+D"
  );
  assert.equal(
    manifest.commands?.["deasciify-active"]?.description,
    "__MSG_cmdDeasciifyDesc__",
    "manifest.commands['deasciify-active'] must localize description"
  );

  for (const size of [16, 32, 48, 128]) {
    const iconRel = manifest.icons[String(size)];
    const iconBytes = fs.readFileSync(path.join(distDir, iconRel));
    assert.equal(iconBytes.subarray(1, 4).toString("ascii"), "PNG");
    const width = iconBytes.readUInt32BE(16);
    const height = iconBytes.readUInt32BE(20);
    assert.equal(width, size, `icon-${size}.png width mismatch`);
    assert.equal(height, size, `icon-${size}.png height mismatch`);
  }

  assert.ok(
    fs.existsSync(path.join(distDir, "ui-common.css")),
    "Shared ui-common.css must be copied into dist/"
  );
  assert.ok(
    fs.existsSync(path.join(distDir, "zemberek_studio.zmbk")),
    "Studio pack must be present in dist/"
  );
  assert.ok(
    !fs.existsSync(path.join(distDir, "zemberek_lite.zmbk")),
    "Redundant zemberek_lite.zmbk must not be bundled in dist/"
  );
  const swJs = fs.readFileSync(path.join(distDir, "service-worker.js"), "utf8");
  assert.ok(
    swJs.includes("zmbk-inspect-sidepanel") &&
      /Yan Panelde (?:İ|\\u0130)ncele/.test(swJs) &&
      swJs.includes("Inspect in Side Panel"),
    "service-worker.js must register bilingual TR/EN 'Yan Panelde İncele' / 'Inspect in Side Panel' context menu items"
  );

  for (const htmlName of ["offscreen.html", "popup.html", "sidepanel.html", "options.html"]) {
    const html = fs.readFileSync(path.join(distDir, htmlName), "utf8");
    assert.ok(
      !/<script(?![^>]*\bsrc=)[^>]*>/i.test(html),
      `${htmlName} contains forbidden inline <script>`
    );
    assert.ok(!/\son[a-z]+\s*=/i.test(html), `${htmlName} contains forbidden inline event handler`);
    assert.ok(
      html.includes('name="color-scheme"'),
      `${htmlName} must declare <meta name="color-scheme">`
    );
  }

  for (const jsName of [
    "service-worker.js",
    "offscreen.js",
    "wasm-worker.js",
    "content-script.js",
    "popup.js",
    "sidepanel.js",
    "options.js",
  ]) {
    const code = fs.readFileSync(path.join(distDir, jsName), "utf8");
    assert.ok(!/\beval\s*\(/.test(code), `${jsName} must not call eval()`);
    assert.ok(!/\bnew\s+Function\s*\(/.test(code), `${jsName} must not call new Function()`);
    assert.ok(
      !/chrome\.storage\.sync\b/.test(code),
      `${jsName} must use strictly local storage and never touch chrome.storage.sync`
    );
  }

  const offscreenJs = fs.readFileSync(path.join(distDir, "offscreen.js"), "utf8");
  assert.ok(
    !/chrome\.(storage|tabs|action|downloads)\b/.test(offscreenJs),
    "offscreen.js must not touch restricted chrome.storage/tabs/action APIs"
  );
}

export async function verifyChunkedStorageLogic() {
  const localStore = {};
  const forbidSync = () => {
    throw new Error("chrome.storage.sync must never be invoked in full-local mode");
  };
  globalThis.chrome = {
    storage: {
      sync: {
        get: forbidSync,
        set: forbidSync,
        remove: forbidSync,
      },
      local: {
        async get(keys) {
          if (typeof keys === "string") return { [keys]: localStore[keys] };
          if (Array.isArray(keys)) {
            const out = {};
            for (const k of keys) if (k in localStore) out[k] = localStore[k];
            return out;
          }
          return { ...localStore };
        },
        async set(items) {
          Object.assign(localStore, structuredClone(items));
        },
        async remove(keys) {
          const list = Array.isArray(keys) ? keys : [keys];
          for (const k of list) delete localStore[k];
        },
      },
    },
  };

  const esbuild = (await import("esbuild")).default;
  const built = await esbuild.build({
    entryPoints: [path.join(extRoot, "src/shared/storage.ts")],
    bundle: true,
    write: false,
    format: "esm",
  });
  const modUrl = `data:text/javascript;base64,${Buffer.from(built.outputFiles[0].text).toString(
    "base64"
  )}`;
  const storageMod = await import(modUrl);

  const bigWordList = Array.from({ length: 5500 }, (_, i) => `özelkelime_${i}_ğüşiöç`);
  await storageMod.saveUserDictionary([
    ...bigWordList,
    "birden fazla kelimeli geçersiz giriş",
    "u".repeat(120),
    "123456",
  ]);
  assert.ok(
    Array.isArray(localStore.zmbk_user_words) && localStore.zmbk_user_words.length === 5500,
    "Expected all 5,500 valid words stored directly in chrome.storage.local"
  );
  const loadedBack = await storageMod.loadUserDictionary();
  assert.equal(
    loadedBack.length,
    5500,
    "Invalid multi-word / >64-char / digit-only entries must be filtered out"
  );
  assert.equal(loadedBack[0], bigWordList[0]);
  assert.equal(loadedBack[5499], bigWordList[5499]);

  assert.equal(storageMod.normalizeDomainEntry("https://Mail.Google.com/mail/u/0/"), "mail.google.com");
  assert.equal(storageMod.normalizeDomainEntry("  github.com:443/mdakin "), "github.com");
  assert.equal(storageMod.normalizeDomainEntry("invalid domain with spaces"), null);
  assert.equal(storageMod.isDomainInDisabledList("sub.github.com", ["github.com"]), true);
  assert.equal(storageMod.isDomainInDisabledList("mygithub.com", ["github.com"]), false);

  const manyDomains = Array.from(
    { length: 220 },
    (_, i) => `https://site-${i}.ornek-alan-adi.com.tr/path`
  );
  const savedSettings = await storageMod.saveSettings({
    fieldScope: "all-inputs",
    autoTypingMode: "deasciify",
    disabledDomains: manyDomains,
    showCharBar: true,
    uiLanguage: "en",
  });
  assert.equal(
    savedSettings.disabledDomains.length,
    150,
    "disabledDomains must cap at 150 entries"
  );
  assert.equal(savedSettings.fieldScope, "all-inputs");
  assert.equal(savedSettings.autoTypingMode, "deasciify");
  assert.equal(savedSettings.showCharBar, true);
  assert.equal(savedSettings.uiLanguage, "en");

  const sanitizedOnChange = storageMod.parseSettings({
    fieldScope: "invalid-scope",
    autoTypingMode: "invalid-mode",
    disabledDomains: ["HTTPS://Example.COM/foo", "bad host name"],
    uiLanguage: "fr",
  });
  assert.equal(sanitizedOnChange.fieldScope, "prose");
  assert.equal(sanitizedOnChange.autoTypingMode, "off");
  assert.deepEqual(sanitizedOnChange.disabledDomains, ["example.com"]);
  assert.equal(sanitizedOnChange.uiLanguage, "auto");

  delete globalThis.chrome;
}
