import { spawn } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const extRoot = path.resolve(__dirname, "..");
export const distDir = path.join(extRoot, "dist");

export class PipeCdpClient {
  constructor(writeStream, readStream) {
    this.writeStream = writeStream;
    this.readStream = readStream;
    this.buffer = "";
    this.nextId = 1;
    this.pending = new Map();
    this.eventListeners = [];

    readStream.on("data", (chunk) => {
      this.buffer += chunk.toString("utf8");
      const parts = this.buffer.split("\0");
      this.buffer = parts.pop() ?? "";
      for (const raw of parts) {
        if (!raw) continue;
        const msg = JSON.parse(raw);
        if (msg.id && this.pending.has(msg.id)) {
          const p = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
          else p.resolve(msg.result);
        } else {
          for (const fn of this.eventListeners) fn(msg);
        }
      }
    });
  }

  send(method, params = {}, sessionId = undefined) {
    const id = this.nextId++;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.writeStream.write(JSON.stringify(payload) + "\0");
    });
  }

  onEvent(fn) {
    this.eventListeners.push(fn);
  }

  close() {
    try {
      this.writeStream.end();
    } catch {
      // Ignore pipe close
    }
  }
}

export const TEST_FIXTURE_HTML = `<!DOCTYPE html>
<html lang="tr">
<head>
  <meta charset="utf-8" />
  <title>Zemberek MV3 Editor Surfaces Fixture</title>
  <style>
    body { font-family: system-ui, sans-serif; padding: 24px; display: grid; gap: 18px; }
    textarea, input, .editor {
      width: 640px; padding: 10px; font-size: 16px; line-height: 1.5;
      border: 1px solid #ccc; border-radius: 6px;
    }
    .editor { min-height: 54px; }
  </style>
</head>
<body>
  <textarea id="ta-editor">Bugun kitablar cok guzel.</textarea>
  <input id="in-editor" name="subjectbox" placeholder="Konu" type="text" value="Yarin kutuphaneye gidicem." />
  <div id="ce-plain" class="editor" contenteditable="true">Merhaba 😀 bugun gelecekmisiniz?</div>
  <div id="ce-prosemirror" class="editor ProseMirror" contenteditable="true"><p>Sabah <strong>kutuphaneye</strong> ve okula gidicem.</p></div>
  <div id="ce-lexical" class="editor lexical-editor" contenteditable="true" data-lexical-editor="true"><span>Yarin bende toplantiya katilicam.</span></div>
  <textarea id="ta-english">Please check the project settings and review the pull request before tomorrow.</textarea>
  <div id="ce-mixed" class="editor" contenteditable="true">Bugun kitablar cok guzel. Please review the pull request tomorrow morning.</div>

  <!-- Hardening Fixture Surfaces: Sensitive Inputs, Scope Gates, Tiny/Opt-Out Fields, & Code Surfaces -->
  <input id="in-generic" name="department_note" type="text" value="Bugun toplanti olucak." />
  <input id="in-search" type="search" value="Yarin kutuphaneye gidicem." />
  <input id="in-email" type="email" value="bugun@kutuphane.org" />
  <input id="in-otp" type="text" autocomplete="one-time-code" value="bugun kitablar" />
  <input id="in-login" type="text" name="user_login" value="bugun kitablar" />
  <input id="in-pass-eye" type="password" value="Bugun kitablar cok guzel." />
  <textarea id="ta-tiny" style="width: 80px; height: 32px;">Bugun kitablar cok guzel.</textarea>
  <textarea id="ta-optout-zmbk" data-zmbk-ignore="true">Bugun kitablar cok guzel.</textarea>
  <textarea id="ta-optout-gramm" data-gramm="false">Bugun kitablar cok guzel.</textarea>
  <div class="cm-editor"><div id="ce-codemirror" class="editor cm-content" contenteditable="true">Bugun kitablar cok guzel.</div></div>
  <textarea id="ta-mono-code" style="font-family: 'JetBrains Mono', monospace;">Bugun kitablar cok guzel.</textarea>
  <textarea id="ta-markdown-comment" name="comment[body]" style="font-family: 'JetBrains Mono', monospace;">Bugun \`kitablar\` ve\n\`\`\`js\nconst yarin = gidicem;\n\`\`\`\ncok guzel.</textarea>
  <div id="ce-with-code" class="editor" contenteditable="true"><p>Bugun <code>const kitablar = yarin;</code> gidicem.</p></div>
  <textarea id="ta-pasted-payload">{"bugun": "kitablar", "yarin": "gidicem", "items": [1, 2, 3]}</textarea>

  <!-- Real-world Gmail Compose (fixed z-index:99999 modal), Compact Webmail Subject, & Emotion/MUI Textarea Regressions -->
  <div id="gmail-compose-modal" style="position: fixed; right: 20px; bottom: 20px; width: 420px; z-index: 99999; background: #fff; border: 1px solid #ccc; padding: 12px;">
    <div id="ce-gmail-compose" class="editor Am Al editable LW-avf" role="textbox" aria-label="Message Body" aria-multiline="true" aria-autocomplete="both" spellcheck="false" contenteditable="true" style="width: 380px;"><div spellcheck="true">Merhaba</div><div>Bugun kitablar cok guzel.</div><div class="gmail_signature">Best regards, Team</div></div>
  </div>
  <input id="in-gmail-subject-compact" name="mail_subject" placeholder="E-posta konusu" autocorrect="off" spellcheck="false" type="text" style="height: 20px; padding: 0; border: 0; font-size: 14px;" value="Bugun toplanti olucak." />
  <textarea id="ta-emotion-styled" class="css-1a2b3c4 MuiInputBase-input">Bugun hava cok guzel.</textarea>

  <script>
    const lex = document.getElementById("ce-lexical");
    const lexHistory = [];
    window.__lexUndo = () => {
      if (lexHistory.length > 0) {
        lex.firstElementChild.textContent = lexHistory.pop();
        lex.dispatchEvent(new InputEvent("input", { bubbles: true }));
      }
    };
    lex.addEventListener("beforeinput", (ev) => {
      if (ev.inputType === "insertReplacementText" && typeof ev.data === "string") {
        const sel = window.getSelection();
        if (sel && sel.rangeCount > 0) {
          ev.preventDefault();
          const r = sel.getRangeAt(0);
          const spanNode = lex.firstElementChild;
          const prev = spanNode.textContent;
          lexHistory.push(prev);
          spanNode.textContent =
            prev.slice(0, r.startOffset) + ev.data + prev.slice(r.endOffset);
          lex.dispatchEvent(new InputEvent("input", { bubbles: true }));
        }
      }
    });
  </script>
</body>
</html>`;

export async function startFixtureServer() {
  const server = http.createServer((_req, res) => {
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    res.end(TEST_FIXTURE_HTML);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const addr = server.address();
  return { server, url: `http://127.0.0.1:${addr.port}/fixture` };
}

export async function launchChromeWithExtension(userDataDir) {
  const chromeBin = "/usr/bin/google-chrome";
  const args = [
    "--headless=new",
    "--no-sandbox",
    "--disable-gpu",
    "--disable-dev-shm-usage",
    "--no-first-run",
    "--no-default-browser-check",
    "--enable-unsafe-extension-debugging",
    "--remote-debugging-pipe",
    `--user-data-dir=${userDataDir}`,
    "about:blank",
  ];

  const proc = spawn(chromeBin, args, {
    stdio: ["ignore", "pipe", "pipe", "pipe", "pipe"],
  });
  const cdp = new PipeCdpClient(proc.stdio[3], proc.stdio[4]);
  const { id: extId } = await cdp.send("Extensions.loadUnpacked", {
    path: distDir,
  });
  return { proc, cdp, extId };
}

export async function evalInSession(cdp, sessionId, expression) {
  const res = await cdp.send(
    "Runtime.evaluate",
    {
      expression,
      awaitPromise: true,
      returnByValue: true,
    },
    sessionId
  );
  if (res.exceptionDetails) {
    throw new Error(
      `Runtime.evaluate exception: ${JSON.stringify(res.exceptionDetails.exception || res.exceptionDetails)}`
    );
  }
  return res.result.value;
}

export async function waitForCondition(fn, timeoutMs = 15000, pollMs = 80) {
  const deadline = Date.now() + timeoutMs;
  let lastErr = null;
  while (Date.now() < deadline) {
    try {
      const val = await fn();
      if (val) return val;
    } catch (err) {
      lastErr = err;
    }
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw lastErr || new Error("Timed out waiting for condition");
}
