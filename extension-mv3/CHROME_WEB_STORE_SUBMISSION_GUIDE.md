# Submitting `Zemberek Türkçe Asistan` (Rust/Wasm MV3) to the Chrome Web Store with Minimum Friction

**Target Extension:** `Zemberek Türkçe Asistan` (`v0.2.18`, Manifest V3, `TR` + `EN` localized)  
**Extension Directory:** `extension-mv3/`  
**Build Output Directory (ZIP source):** `extension-mv3/dist/`

---

## 1. Quick Reference: Local Files & Official Submission Links

### Local Files in Repository
| Purpose | File Location |
| :--- | :--- |
| Manifest V3 configuration | `extension-mv3/manifest.json` |
| Store listing copy & permission justifications | `extension-mv3/CHROMEWEBSTORE.md` |
| Bilingual Privacy Policy (EN + TR) | `PRIVACY.md` |
| Local storage usage (`chrome.storage.local` only) | `extension-mv3/src/shared/storage.ts` |
| Production build script | `extension-mv3/scripts/build.mjs` |
| End-to-end MV3 verification suite | `extension-mv3/tests/verify_mv3.mjs` |
| 128×128 Store icon (ready) | `extension-mv3/dist/icons/icon-128.png` |

### Official Chrome Web Store URLs
| Portal / Policy | URL |
| :--- | :--- |
| **Developer Dashboard (Upload & Submit)** | https://chrome.google.com/webstore/devconsole |
| **Developer Account Registration Docs** | https://developer.chrome.com/docs/webstore/register |
| **Publish in the Chrome Web Store Guide** | https://developer.chrome.com/docs/webstore/publish |
| **Supplying Images & Screenshot Specs** | https://developer.chrome.com/docs/webstore/images |
| **Developer Program Policies** | https://developer.chrome.com/docs/webstore/program-policies |
| **User Data FAQ & Privacy Disclosures** | https://developer.chrome.com/docs/webstore/user_data |
| **Troubleshooting Violations & Appeals Form** | https://support.google.com/chrome_webstore/contact/one_stop_support |
| **Google Account 2-Step Verification (Mandatory)** | https://myaccount.google.com/signinoptions/two-step-verification |

---

## 2. Why Rust/Wasm Writing Extensions Trigger Friction — and How We Pre-Empt Every Flag

Before touching the dashboard, understand the **four specific triggers** in `Zemberek Türkçe Asistan` that cause automated flags or human-reviewer pushback on the Chrome Web Store, and how this guide neutralizes all four:

1. **Broad Host Permissions (`http://*/*`, `https://*/*`):**
   - Requesting all-site `host_permissions` automatically routes your first submission to **in-depth manual human review** (`3–7` business days instead of `<24` hours).
   - **How to pass on the first try:** Inline writing assistants (like LanguageTool and Grammarly) *legitimately* require all-site content scripts because users write Turkish in arbitrary forms, CMS editors, webmail, and forums. Your permission justification and **Reviewer Notes** must explicitly state that DOM inspection is restricted to editable fields (`<textarea>`, `<input>`, `contenteditable`) and `https://docs.google.com/*` is excluded in favor of the Side Panel.
   - *(Optional alternative only if you do NOT want automatic inline underlines: dropping `host_permissions` + `content_scripts` and injecting only on click via `activeTab` skips broad-host review, **but breaks automatic inline red/blue squiggles while browsing**. Keep `host_permissions` and justify it clearly as shown in Step 6.)*
2. **`'wasm-unsafe-eval'` CSP + Bundled `.wasm` (`1,007 KiB` / `379 KiB` gzipped) + Binary `.zmbk` Model (`22.8 MiB`):**
   - CWS strictly forbids **remotely hosted code** and **obfuscated code**. Sometimes junior reviewers see `'wasm-unsafe-eval'` or a `.zmbk` binary model file and mistake them for obfuscated logic or remote payloads.
   - **How to pass on the first try:**
     - In the dashboard's *"Are you using remote code?"* question, select **"No"** (`'wasm-unsafe-eval'` only allows instantiating the locally packaged `zemberek_wasm.wasm`; `connect-src 'self'` blocks every external network request).
     - Paste the ready-made **Reviewer Notes** block (Step 7) linking the public Rust workspace (`https://github.com/mdakin/zemberek-browser`) and explaining that `zemberek_studio.zmbk` (`22.8 MiB`) is a static read-only Turkish lexicon/language-model lookup table, not executable code.
3. **100% On-Device `chrome.storage.local` Consistency Across Code, Form, and `PRIVACY.md`:**
   - `src/shared/storage.ts` stores all user settings (`zmbk_settings`), custom dictionary words (`zmbk_user_words`), and scratchpad drafts (`zmbk_scratch_draft`) strictly on-device via `chrome.storage.local` (`chrome.storage.sync` is never called).
   - Because zero bytes ever leave the device (not even to Chrome Sync), leaving all CWS data-collection checkboxes unchecked matches `PRIVACY.md` and the codebase 100% unambiguously.
4. **CSP & Contact Alignment Already Applied (`v0.2.10`):**
   - `extension-mv3/manifest.json` (`object-src 'none';`) and `PRIVACY.md` (bilingual CSP disclosure + `Contact & Support` link) are already 100% aligned in `v0.2.10`.

---

## 3. Step-by-Step Submission Procedure

### Step 0: Optional Publisher Email Check on `PRIVACY.md`

1. **Verify CSP alignment (`Done in v0.2.10`):**
   - Both `extension-mv3/manifest.json` and `PRIVACY.md` enforce `script-src 'self' 'wasm-unsafe-eval'; object-src 'none'; connect-src 'self'`.
2. **Optional publisher email addition in `PRIVACY.md`:**
   - `PRIVACY.md` already includes the public support tracker (`https://github.com/mdakin/zemberek-browser/issues`) in both English and Turkish; if you also want your verified CWS publisher email displayed directly in `PRIVACY.md`, add it next to that link before pushing.

---

### Step 1: Publish a Live HTTPS Privacy Policy URL

Because `manifest.json` declares `host_permissions` (`http://*/*`, `https://*/*`) and `storage`, the Developer Dashboard **will not let you click Submit** without a live, publicly reachable HTTPS Privacy Policy URL that returns `HTTP 200` without login.

**Fastest zero-maintenance option (GitHub Pages):**
1. Push `PRIVACY.md` to `https://github.com/mdakin/zemberek-browser` (`main` branch).
2. Open `https://github.com/mdakin/zemberek-browser/settings/pages`.
3. Under **Build and deployment**, set **Source** = `Deploy from a branch`, **Branch** = `main` / `/ (root)`, and click **Save**.
4. After ~60 seconds, GitHub serves your rendered HTML privacy policy at:
   ```text
   https://mdakin.github.io/zemberek-browser/PRIVACY.html
   ```
   *(Verify in an Incognito window that the URL loads cleanly as rendered HTML — avoid `raw.githubusercontent.com` URLs, which serve `text/plain` and occasionally get flagged by automated link checkers.)*

---

### Step 2: Mandatory Store Graphics (Ready in `assets/cws/`)

All required and recommended CWS graphics are converted to **24-bit RGB PNG (no alpha channel)** and ready to upload:
- **Store Icon (`128×128` PNG):** ✅ `extension-mv3/dist/icons/icon-128.png`
- **Screenshots (`1280×800` 24-bit RGB PNG — Turkish & English sets):**
  - ✅ Turkish Store Listing (`-tr`): `assets/cws/cws-screenshot-1-spellcheck-tr.png`, `cws-screenshot-2-popup-tr.png`, `cws-screenshot-3-sidepanel-tr.png`
  - ✅ English Store Listing (`-en`): `assets/cws/cws-screenshot-1-spellcheck-en.png`, `cws-screenshot-2-popup-en.png`, `cws-screenshot-3-sidepanel-en.png`
- **Small Promo Tile (`440×280` 24-bit RGB PNG):** ✅ `assets/cws/cws-promo-small-440x280.png`

**Strict CWS Image Rules (Violating These Blocks Upload):**
- Exact pixel dimensions: **`1280×800`** (preferred) or `640×400` for screenshots; **`440×280`** for Small Promo Tile.
- Format: **24-bit PNG or JPEG with NO alpha channel (no transparency)**. macOS/Linux window screenshots often save as 32-bit RGBA PNG, which the CWS uploader rejects!

**Recommended 3 Screenshots to Capture (`1280×800`):**
1. **Screenshot 1 (Inline Proofreading in Action):** A clean Turkish `<textarea>` or blog editor showing a red spelling underline (`kitablar` → hover card proposing `kitaplar`), a blue `-de/-da` clitic underline, and the toolbar icon.
2. **Screenshot 2 (Material 3 Popup & Quick Deasciify):** Clicking the Zemberek toolbar icon showing the clean Material Design 3 popup with quick toggle & scratchpad.
3. **Screenshot 3 (Side Panel Writing Studio & Morphological Analyzer):** Chrome Side Panel open alongside a document showing `Düzelt` (contextual normalization/deasciification) and `Çözümle` (Turkish root + suffix breakdown).

**One-liner to convert any screenshot to CWS-compliant `1280×800` 24-bit RGB PNG (strips alpha channel):**
```bash
# Run for each screenshot (requires ImageMagick `convert` or `magick`)
convert raw-shot-1.png -background white -alpha remove -alpha off -resize 1280x800! cws-screenshot-1.png
file cws-screenshot-1.png
# Verify output says: "PNG image data, 1280 x 800, 8-bit/color RGB, non-interlaced" (NOT RGBA)
```

---

### Step 3: Build, Verify & Create a Clean Root-Level ZIP Package

**Critical CWS Packaging Rule:** `manifest.json` **must sit at the top-level root of the ZIP archive** (NOT nested inside `dist/manifest.json` or `extension-mv3/manifest.json`), and the ZIP must **exclude** `node_modules/`, `src/`, `*.map`, `package.json`, `CHROMEWEBSTORE.md`, and `.DS_Store`.

Run these exact commands from the repository root (`extension-mv3/`):

```bash
cd extension-mv3

# 1. Typecheck, build production bundle into dist/, and run MV3 verification tests
npm run typecheck && npm run build && npm test

# 2. Package ONLY the contents of dist/ so manifest.json is at the ZIP root
VERSION=$(node -p "require('./dist/manifest.json').version")
OUT_ZIP="$(pwd)/../zemberek-cws-v${VERSION}.zip"
rm -f "$OUT_ZIP"
(cd dist && zip -r -9 "$OUT_ZIP" . -x "*.map" -x "*.DS_Store")

# 3. Sanity-check the archive contents and size (~12–15 MB compressed, well under CWS 2 GB limit)
unzip -l "$OUT_ZIP"
ls -lh "$OUT_ZIP"
```

Confirm `unzip -l` shows `manifest.json`, `service-worker.js`, `content-script.js`, `offscreen.html`, `zemberek_wasm.wasm`, `zemberek_studio.zmbk`, and `icons/icon-128.png` directly at the root with no extra dev files.

---

### Step 4: Register & Configure Your Chrome Web Store Developer Account

1. **Enable Google 2-Step Verification (Mandatory):**
   - CWS requires 2SV on your publishing Google Account before you can publish or update any extension: https://myaccount.google.com/signinoptions/two-step-verification
2. **Register at the Developer Console (`$5` USD one-time fee):**
   - Open https://chrome.google.com/webstore/devconsole, accept the Developer Agreement, and pay the one-time `$5` registration fee.
3. **Complete the `Account` Tab (Required Before First Publish):**
   - **Publisher Name:** Your name or organization name (displayed publicly under the extension title).
   - **Contact Email:** Enter an email you actively monitor and **click Verify Email** — Google will block submission until the verification link is clicked, and sends policy/review notices here.
   - **Trader / Non-Trader Status (EU Digital Services Act requirement):**
     - If you are publishing this open-source free extension as an individual hobby/open-source project without commercial monetization, select **"This account is a non-trader"** (this avoids having to publish a physical street address and phone number on the public store page; CWS simply displays *"This developer has not identified itself as a trader"*).
     - Click **Save Changes**.

---

### Step 5: Upload the ZIP & Fill Out the `Store Listing` Tab

1. In https://chrome.google.com/webstore/devconsole, click **+ New Item** (top right) — or open your existing item → **Package** → **Upload new package** for updates — and upload `zemberek-cws-v0.2.18.zip`.
2. Because `manifest.json` includes `_locales/tr/messages.json` (`default_locale: "tr"`) and `_locales/en/messages.json`, `Title` and `Summary` auto-populate for **both** `Turkish` and `English` in the Store Listing language switcher (and the extension UI automatically renders in English on the CWS reviewer's `en-US` browser, with a live `Auto / Türkçe / English` selector in Settings).
3. Fill the **Store Listing** fields (plain text only — CWS strips Markdown):
   - **Detailed Description** *(copy-paste directly — stripped of implementation jargon per CWS best practices, includes user support contact)*:
     ```text
     Zemberek Türkçe Yazım ve Düzeltme Asistanı, web sayfalarındaki metin alanlarında Türkçe yazım hatalarını, ayrı veya bitişik yazılması gereken ekleri (-de/-da, mi, ki) ve eksik Türkçe karakterleri anında tespit edip düzeltmenizi sağlar.

     TEMEL ÖZELLİKLER
     • Bağlama duyarlı Türkçe yazım denetimi ve tek tıkla düzeltme önerileri
     • Ayrı veya bitişik yazılan -de/-da, soru eki mi ve bağlaç hatalarını mavi dalgalı çizgiyle gösterme
     • ASCII klavyeyle yazılmış Türkçe metinlerde ç, ğ, ı, İ, ö, ş, ü karakterlerini cümle bağlamına göre doğru tamamlama (Deasciifier), isteğe bağlı yazarken otomatik düzeltme ve Alt+Shift+D kısayolu
     • Yabancı dil (İngilizce, Almanca vb.) algılama koruması: Türkçe olmayan cümlelerde gereksiz düzeltme önermez ve tarayıcının kendi yazım denetimine bırakır
     • Tarayıcının çakışan alt çizgilerini otomatik gizleyerek temiz ve tek katmanlı görünüm sunma
     • Özel isim kesme işareti ve büyük/küçük harf uyumu denetimi
     • Google Docs ve PDF metinleri için her yerden erişilebilen Yan Panel Yazım Stüdyosu ve biçimbilimsel çözümleyici
     • Kişisel özel sözlük desteği (eklediğiniz kelimeler yalnızca kendi bilgisayarınızda yerel olarak saklanır ve tüm Türkçe çekim ekleriyle birlikte tanınır)

     NASIL KULLANILIR
     1. Herhangi bir web sitesinde yazı yazarken renkli dalgalı çizgilerin üzerine gelin ve önerilen düzeltmeyi tek tıkla uygulayın (istediğiniz an Ctrl+Z ile geri alabilirsiniz).
     2. Seçili metinleri sağ tıklama menüsündeki Zemberek seçenekleriyle anında düzeltin, Türkçe karakterlerini tamamlayın veya "Yan Panelde İncele" ile doğrudan Yan Panel Stüdyosu'na gönderip ayrıntılı inceleyin.
     3. Uzun metinler, Google Docs veya biçimbilimsel çözümleme için araç çubuğundaki Zemberek simgesinden Yan Panel Stüdyosu'nu açın.

     GİZLİLİK GÜVENCESİ
     Yazdığınız hiçbir metin sunuculara gönderilmez; tüm dil çözümleme ve düzeltme işlemleri %100 kendi bilgisayarınızda çevrimdışı olarak çalışır.

     DESTEK VE AÇIK KAYNAK
     Hata bildirimi ve önerileriniz için: https://github.com/mdakin/zemberek-browser/issues
     ```
   - **Category:** `Productivity` (or `Tools` / `Workflow & Planning` depending on current dashboard taxonomy)
   - **Language:** Default `Turkish` (`Türkçe`) — plus you can optionally switch the Store Listing language dropdown at the top of the page to `English` and paste the English Detailed Description from `extension-mv3/CHROMEWEBSTORE.md` so English searches (`"Turkish spellchecker"`, `"Turkish grammar"`) match too!
   - **Store Icon:** Upload `extension-mv3/dist/icons/icon-128.png`
   - **Screenshots:** Upload the `-tr.png` set (`cws-screenshot-1-spellcheck-tr.png`, `cws-screenshot-2-popup-tr.png`, `cws-screenshot-3-sidepanel-tr.png`) on the default Turkish listing, and the `-en.png` set on the English listing (`1280×800` 24-bit RGB)
   - **Small Promo Tile:** Upload `assets/cws/cws-promo-small-440x280.png` (`440×280` 24-bit RGB)
   - **Homepage URL / Support URL:** `https://github.com/mdakin/zemberek-browser` and `https://github.com/mdakin/zemberek-browser/issues`
4. Click **Save Draft**.

---

### Step 6: Fill Out the `Privacy Practices` Tab (Exact Copy-Paste Answers)

This tab is the **#1 place extensions get rejected**. Copy-paste the exact English justifications below (CWS human reviewers work primarily in English, even when the Store Listing is in Turkish!):

#### 6.1 Single Purpose Description
```text
Checks and corrects Turkish spelling, clitic spacing (-de/-da, mi, ki), and missing Turkish diacritics directly inside web text fields and a side-panel writing studio, running 100% offline on the user's device.
```

#### 6.2 Permission Justifications (Dashboard Prompts One Textbox Per Permission)

- **`offscreen` justification:**
  ```text
  Hosts a single shared background WebAssembly worker across open browser tabs so the offline Turkish morphological lexicon and language models are initialized once in memory instead of duplicating heavy dictionaries inside every tab.
  ```
- **`storage` justification:**
  ```text
  Stores the user's extension preferences (field scope, paused site domains, circumflex rules), personal custom Turkish dictionary words, and side-panel scratchpad draft strictly on the user's local device via chrome.storage.local (zero off-device transmission or cloud sync).
  ```
- **`contextMenus` justification:**
  ```text
  Adds right-click context menu commands allowing users to normalize selected text, restore missing Turkish characters, or open and inspect selected text directly in the Zemberek Side Panel.
  ```
- **`activeTab` justification:**
  ```text
  Applies user-initiated context-menu text corrections to the active tab and refreshes editor highlights immediately when the user toggles extension settings.
  ```
- **`sidePanel` justification:**
  ```text
  Provides the Zemberek Writing Studio side panel so users can proofread, normalize, deasciify, and morphologically analyze text alongside canvas-rendered editors (such as Google Docs) and PDFs where inline DOM highlights cannot be rendered.
  ```
- **`Host permission` (`http://*/*`, `https://*/*`) justification:**
  ```text
  Required for inline Turkish spellchecking and proofreading across websites where users write Turkish text (webmail, forums, CMS editors, iframe rich-text editors, social platforms). Content scripts run at document_idle, inspect only eligible prose fields (<textarea>, subject/title <input>, and contenteditable elements while excluding password, login, OTP, payment, search, and code fields), render non-destructive wavy underlines/hover suggestion cards locally, and never transmit any page or user text over the network.
  ```

#### 6.3 Remote Code Question
- **Question:** *"Are you using remote code?"*
- **Select:** **`No, I am not using Remote code`**
  - **Why "No":** Every byte of JavaScript (`service-worker.js`, `content-script.js`, `offscreen.js`, `wasm-worker.js`), WebAssembly (`zemberek_wasm.wasm`), and linguistic data (`zemberek_studio.zmbk`) is bundled inside the uploaded ZIP, and `connect-src 'self'` prevents external fetches. Selecting *"Yes"* on Manifest V3 without a special policy exemption causes automatic rejection.

#### 6.4 Data Usage & Mandatory Certifications
- **What user data do you plan to collect from users now or in the future?**
  - Leave **all** data-collection category checkboxes **UNCHECKED** (the extension collects zero user data, zero telemetry, zero analytics, and transmits zero text to any developer or third-party server).
- **Check ALL THREE mandatory certification boxes at the bottom:**
  - `[x]` *I do not sell or transfer user data to third parties, outside of the approved use cases*
  - `[x]` *I do not use or transfer user data for purposes that are unrelated to my item's single purpose*
  - `[x]` *I do not use or transfer user data to determine creditworthiness or for lending purposes*
- **Privacy Policy URL:** Paste your live HTTPS URL from Step 1 (e.g., `https://mdakin.github.io/zemberek-browser/PRIVACY.html`).
- Click **Save Draft**.

---

### Step 7: Add Reviewer Instructions to Eliminate Wasm / `.zmbk` Questions

In the **Privacy Practices** (or submission confirmation) **Additional Notes / Test Instructions for Reviewer** box, paste this concise guide for the human reviewer:

```text
100% OFFLINE OPEN-SOURCE EXTENSION — NOTES FOR REVIEWER

1. Source Code & Binary Assets:
   - Full public source repositories: https://github.com/mdakin/zemberek-browser (extension) and https://github.com/mdakin/zemberek-rs (Rust/Wasm engine)
   - `zemberek_wasm.wasm` (1,007 KiB raw / 379 KiB gzipped) is compiled deterministically from the zero-dependency `mdakin/zemberek-rs` workspace (`crates/zemberek-*`) using `cargo build --profile wasm-release --target wasm32-unknown-unknown -p zemberek-wasm`. `'wasm-unsafe-eval'` in `content_security_policy` is used solely to instantiate this bundled local WebAssembly module (required by Chrome MV3 for local Wasm).
   - `zemberek_studio.zmbk` (22.8 MiB) is a static, read-only binary Turkish morphological lexicon and trigram language-model lookup table (NOT executable code).
   - `connect-src 'self'; object-src 'none'` strictly blocks all outbound network requests and plugin embeds; zero user data leaves the browser.

2. Quick 30-Second Functional Verification:
   - Open any webpage with a <textarea> or contenteditable editor.
   - Type the misspelled/ASCII Turkish sentence: `kitablar masada kaldi`
   - Expected: Red/purple wavy underlines appear automatically. Hover over `kitablar` -> click `kitaplar`; hover over `kaldi` -> click `kaldı`.
   - Click the Zemberek toolbar icon -> click "Yan Panel" (Side Panel), enter `bugun hava cok guzel`, and click "Düzelt" -> transforms into `Bugün hava çok güzel`.
```

---

### Step 8: Configure `Distribution` & Submit for Review

1. Open the **Distribution** tab:
   - **Visibility:** Select **Public** (or **Unlisted** first if you want a live CWS test link to share with testers before flipping to Public).
   - **Regions:** Select **All regions** (Turkish speakers live worldwide, not only in Türkiye).
2. *(Optional)* Toggle **"Publish Manually after it passes review"** (Deferred Publishing) if you want to announce the release at a chosen time within 30 days of approval; otherwise leave automatic publishing enabled.
3. Click **Submit for Review** (top right).

---

## 4. What to Expect After Clicking Submit & Future Updates

- **Initial Review Timeline:** Because `http://*/*` + `https://*/*` `host_permissions` require manual review, expect **`3–7` business days** for `v0.2.17` (status in dashboard changes from `Pending review` → `Published`).
- **Subsequent Updates (`v0.2.18+`):** Once `host_permissions` have been approved on your initial release, routine bug-fix and model updates that do **not** add new permissions in `manifest.json` typically pass review in **under 24 hours**.
- **Checklist for Every Future Update:**
  1. Bump `"version"` in `extension-mv3/manifest.json` (CWS rejects any ZIP whose version is `<=` the previously uploaded version, even if the previous upload was cancelled).
  2. Add a row to the `Version History` table in `extension-mv3/CHROMEWEBSTORE.md`.
  3. Re-run `npm run typecheck && npm run build && npm test` and re-zip from inside `dist/`.
  4. If you receive a Rejection Email ("Blue/Yellow Argon", "Purple Potassium", etc.): **never upload a duplicate new item** — read the exact policy code in the email, adjust the field/code on the *same* item ID, and resubmit, or appeal with source links via https://support.google.com/chrome_webstore/contact/one_stop_support.
