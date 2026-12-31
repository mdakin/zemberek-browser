# Chrome Web Store Listing — Zemberek Türkçe Yazım ve Düzeltme Asistanı

> Last Updated: 2026-12-31

## Store Listing

**Extension Name** [REQUIRED]
Zemberek Türkçe Asistan

**Short Description** [REQUIRED]
Türkçe yazım denetimi, ek ayırma/birleştirme, Türkçe karakter tamamlama (deasciifier) ve metin düzeltme asistanı.

**Detailed Description** [REQUIRED]
Zemberek Türkçe Yazım ve Düzeltme Asistanı, web sayfalarındaki metin alanlarında Türkçe yazım hatalarını, ayrı veya bitişik yazılması gereken ekleri (-de/-da, mi, ki) ve eksik Türkçe karakterleri anında tespit edip düzeltmenizi sağlar.

Temel Özellikler:
Bağlama duyarlı Türkçe yazım denetimi ve tek tıkla düzeltme önerileri
Ayrı veya bitişik yazılan -de/-da, soru eki mi ve bağlaç hatalarını mavi dalgalı çizgiyle gösterme
ASCII klavyeyle yazılmış Türkçe metinlerde ç, ğ, ı, İ, ö, ş, ü karakterlerini cümle bağlamına göre doğru tamamlama (Deasciify) ve isteğe bağlı yazarken otomatik düzeltme + Alt+Shift+D kısayolu
Yabancı dil (İngilizce, Almanca vb.) algılama koruması: Türkçe olmayan cümlelerde gereksiz düzeltme önermez ve tarayıcının kendi yazım denetimine bırakır
Tarayıcının çakışan alt çizgilerini otomatik gizleyerek temiz ve tek katmanlı görünüm sunma
Özel isim kesme işareti ve büyük/küçük harf uyumu denetimi
Google Docs ve PDF metinleri için her yerden erişilebilen Yan Panel Yazım Stüdyosu ve biçimbilimsel çözümleyici
Site bazında tek tıkla duraklatma, alan kapsamı seçimi ve şifre/kod/özel alanları otomatik dışlama koruması
Kişisel özel sözlük desteği (eklediğiniz kelimeler yalnızca kendi cihazınızda yerel olarak saklanır ve tüm Türkçe çekim ekleriyle birlikte tanınır)

Nasıl Kullanılır:
Herhangi bir web sitesinde yazı yazarken renkli dalgalı çizgilerin üzerine gelerek önerilen düzeltmeyi tek tıkla uygulayın ve istediğiniz an Ctrl+Z ile geri alın. Seçili metinleri sağ tıklama menüsünden anında düzeltebilir, Türkçe karakterlerini tamamlayabilir veya "Yan Panelde İncele" ile doğrudan Yan Panel Yazım Stüdyosu'na aktararak kök ve ek çözümlemesini görebilirsiniz.

Gizlilik Güvencesi:
Yazdığınız hiçbir metin sunuculara gönderilmez; tüm dil çözümleme ve düzeltme işlemleri tamamen kendi bilgisayarınızda çevrimdışı olarak çalışır.

**Category** [REQUIRED]
Productivity

**Single Purpose** [REQUIRED]
Checks and corrects Turkish spelling, clitic spacing, and missing Turkish diacritics directly inside web text editors and a side-panel scratchpad.

**Primary Language** [REQUIRED]
Turkish (with localized English `_locales/en/` store listing and `Auto / Türkçe / English` UI selector)

### English Store Listing (`_locales/en/`)

**Extension Name (EN)**
Zemberek Turkish Writing Assistant

**Short Description (EN)**
Offline Turkish spellchecker, clitic spacing fixer, deasciifier, and morphological writing assistant.

**Detailed Description (EN)**
Zemberek Turkish Writing Assistant checks and corrects Turkish spelling errors, clitic spacing (-de/-da, mi, ki), and missing Turkish diacritics directly inside web text fields — running 100% offline on your computer.

Key Features:
Context-aware Turkish spellchecking with one-click replacement suggestions
Blue wavy underlines for separate or joined clitics and particles (-de/-da, question particle mi, conjunction ki)
Context-sensitive Turkish character restoration (Deasciifier) for ASCII-typed Turkish text (ç, ğ, ı, İ, ö, ş, ü), toggleable quick-insert character bar, optional auto-correct while typing, and Alt+Shift+D shortcut
Automatic foreign-language protection: stays silent on English and other non-Turkish text so the browser's built-in spellchecker works without overlapping underlines
Proper-noun apostrophe and Turkish casing checks (İ/i, I/ı)
Side Panel Writing Studio and morphological root + suffix analyzer for longer drafts, Google Docs, and PDFs (plus right-click "Inspect in Side Panel")
Bilingual Turkish & English interface (Auto / Türkçe / English in Settings)
Personal custom dictionary stored strictly on-device (custom words are recognized with all Turkish inflections)

Privacy Guarantee:
Nothing you type or select ever leaves your browser. All linguistic analysis runs 100% offline via WebAssembly, and preferences/custom words are stored strictly on-device via chrome.storage.local.

## Graphics & Assets

| Asset | Dimensions | Status | Filename |
|-------|-----------|--------|----------|
| Store Icon [REQUIRED] | 128×128 PNG | ✅ Ready | `extension-mv3/dist/icons/icon-128.png` |
| Screenshot 1 (TR) [REQUIRED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-1-spellcheck-tr.png` |
| Screenshot 2 (TR) [RECOMMENDED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-2-popup-tr.png` |
| Screenshot 3 (TR) [RECOMMENDED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-3-sidepanel-tr.png` |
| Screenshot 1 (EN) [RECOMMENDED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-1-spellcheck-en.png` |
| Screenshot 2 (EN) [RECOMMENDED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-2-popup-en.png` |
| Screenshot 3 (EN) [RECOMMENDED] | 1280×800 | ✅ Ready | `assets/cws/cws-screenshot-3-sidepanel-en.png` |
| Small Promo Tile [RECOMMENDED] | 440×280 | ✅ Ready | `assets/cws/cws-promo-small-440x280.png` |

## Permissions Justification

| Permission | Type | Justification |
|------------|------|---------------|
| `offscreen` | permissions | Hosts a single shared background language-checking worker across open tabs so Turkish dictionary models are loaded only once without slowing down web pages. |
| `storage` | permissions | Saves the user's custom Turkish dictionary words, extension preferences, per-site toggles, and scratchpad draft strictly on-device via `chrome.storage.local` with zero off-device transmission. |
| `contextMenus` | permissions | Adds right-click menu actions allowing users to normalize, restore Turkish characters, or inspect selected text in the Zemberek Side Panel on any page. |
| `activeTab` | permissions | Applies user-triggered right-click normalization/deasciification results to the active tab and refreshes editor underlines when settings change. |
| `sidePanel` | permissions | Provides the persistent Zemberek Writing Studio side panel for checking and normalizing longer texts or clipboard content alongside Google Docs and PDFs. |
| `http://*/*`, `https://*/*` | host_permissions | Injects non-destructive wavy spelling/grammar underlines and hover suggestion cards into editable prose fields (including iframe rich-text editors) across websites where the user writes Turkish text, while automatically skipping password, login, OTP, payment, and code fields. |

## Privacy & Data Use

### Data Collection

**Does the extension collect user data?** No (100% of text checking, user preferences, paused domains, scratchpad drafts, and custom dictionary words remain strictly on-device via `chrome.storage.local`; zero bytes are ever transmitted off-device).

### Data Use Certification
- [x] Data is NOT sold to third parties
- [x] Data is NOT used for purposes unrelated to the extension's core functionality
- [x] Data is NOT used for creditworthiness or lending purposes

## Version History

| Version | Date | Changes | Status |
|---------|------|---------|--------|
| 0.2.18 | 2026-12-31 | Added opt-in Auto-Correct While Typing (`Off` / `Deasciify` / `Deasciify + High-Confidence Typos`) with Backspace/Ctrl+Z/manual-revert memory, global `Alt+Shift+D` deasciify shortcut, Popup & Side Panel Undo button, line-preserving `contenteditable` Fix All and context-menu selection handling, and upgraded `zemberek-rs v0.2.1` engine (`CompactMphf`, upstream 0.21–0.22 morphology parity, and precision/recall fixes). | Draft |
| 0.2.17 | 2026-12-04 | Added localized Shadow-DOM confirmation toast for right-click `Düzelt` / `Deasciify` on read-only page selections (`Result copied to clipboard` / `No changes needed`), localized Wasm worker size-limit errors, and standardized async/await helpers across MV3 modules. | Draft |
| 0.2.16 | 2026-12-04 | Added full Turkish + English (`tr` / `en`) localization: Chrome `_locales/` (`__MSG_extName__`, `__MSG_extDescription__`) for dual-language CWS Store Listings and live in-app `Auto (Browser Language) / Türkçe / English` selector in Settings covering Popup, Side Panel, Options, suggestion popover card, and right-click context menus. | Draft |
| 0.2.15 | 2026-12-04 | Migrated all settings and personal dictionary storage from `chrome.storage.sync` to strictly on-device `chrome.storage.local` (`0` bytes off-device transmission, zero sync quota throttling) and aligned `PRIVACY.md` and CWS disclosures. | Draft |
| 0.2.14 | 2026-12-04 | Added toggleable Turkish special-character quick-insert bar (`ç ğ ı ö ş ü` / `Ç Ğ İ Ö Ş Ü`, no circumflexes, `Ctrl+Z` undo preserved, synced across Popup and Side Panel via `çğ` button) and simplified the `440×280` Small Promo Tile. | Draft |
| 0.2.13 | 2026-12-04 | Streamlined extension bundle exclusively around the full `Studio` model (removing redundant `zemberek_lite.zmbk` and the `Motor Modu` dropdown, cutting ZIP size by ~2 MB) and added right-click `"Yan Panelde İncele"` to open the Side Panel, load the selected text, and automatically run proofreading + morphological analysis. | Draft |
| 0.2.12 | 2026-12-03 | Added 2023–2026 TDK orthography & ghost-stem hygiene (`orthography.rs`), sensitive/code/JSON field eligibility hardening + `fieldScope` selector, per-site toggle (`Bu sitede aktif`) & disabled-domains list, iframe rich-text editor support (`all_frames` / `match_about_blank`), top-layer suggestion popover with `Yoksay` / `Sözlüğe Ekle` / `Tümünü Düzelt` + `850 ms` hover-bridge auto-hide, and subtle `1px` unbroken (`skip-ink: none`) wavy underlines across `<textarea>`, `<input>`, and `contenteditable`. | Draft |
| 0.2.11 | 2026-11-28 | Added end-to-end input, worker, DOM, and storage guardrails: `96`-char per-token bounds for pathological blobs, chunked `100,000`-char Side Panel normalization/deasciification, chunked + selection-aware `10,000`-char (`1,500`-token paginated) Side Panel `Çözümle`, `40,000`/`25,000`-char live editor bounds with native `spellcheck` handover, `50,000`-char context-menu guard, debounced draft persistence without Wasm cache invalidation, and single-word custom dictionary validation. | Draft |
| 0.2.10 | 2026-11-28 | Profiled and optimized the Rust/WebAssembly engine end-to-end (`1.6x–2.1x` faster paragraph proofreading & normalization, `0.50 ms` uncached 20-word check, `-51%` heap allocations, `-0.50 MiB` lower Studio Wasm linear memory, `4.50 MiB` Core Lite Wasm memory) and tightened extension CSP to `object-src 'none'`. | Draft |
| 0.2.9 | 2026-11-28 | Synced `RootAttribute::Vulgar` guards across spellchecker, lattice deasciifier, and normalizer so vulgar words are never suggested or synthesized from ASCII input (e.g. `sikildi -> sıkıldı`), and preserved explicit Turkish diacritics during Side Panel morphological disambiguation (`zmbk_analyze_disambiguate`). | Draft |
| 0.2.8 | 2026-11-28 | Simplified Popup by moving Custom Dictionary (`Özel Sözlük`) to Extension Settings, split Side Panel `Denetle`/`Çözümle` into a dedicated `Gelişmiş` row so Copy/Clear never wrap, removed duplicate Side Panel subheader, and shortened extension header name to `Zemberek Türkçe Asistan`. | Draft |
| 0.2.7 | 2026-11-28 | Redesigned Popup, Side Panel, Options, and in-page suggestion card/snackbar with native Google Material Design 3 styling (light/dark tokens, outlined pill buttons without default green fill, Material 3 switches) and accessible contrast. | Draft |
| 0.2.6 | 2026-11-27 | Hardened 3-layer on-device language gate for mixed Turkish/foreign paragraphs, ASCII Turkish homograph protection, and single-word typo detection. | Draft |
| 0.2.5 | 2026-11-27 | Upgraded Studio & Core Lite `.zmbk` models to 3.0M curated (`75/25` formal/conversational) `CleanWordLm` + `0.20.1` lexicon + `85K` `No-SmoothLm` Perceptron (`+0.66..+1.00 pp` `W-ERR` across unseen benchmarks, `0` corpus typo noise on `konrol`). | Draft |
| 0.2.4 | 2026-11-27 | Added residual spellcheck fallback in Studio mode so unattested-bigram edit-distance-1 typos (e.g. `konrol -> kontrol`, `kitablar -> kitaplar`) are caught in both in-page checking and `Düzelt` normalization, with lowercase casing tie-breaking. | Draft |
| 0.2.2 | 2026-11-27 | Updated extension toolbar, store, and UI branding to the official Zemberek spiral mainspring SVG/PNG icon set (16/32/48/128px). | Draft |
| 0.2.1 | 2026-11-27 | Fixed BFCache port disconnect runtime.lastError in offscreen worker, eliminated extra scrollbar on 100vh pages and Side Panel, and enforced strict `connect-src 'self'` local-only CSP. | Draft |
| 0.2.0 | 2026-11-27 | Streamlined Popup & Side Panel UI with icon actions, moved engine/circumflex controls to Extension Options, fixed Side Panel morphological analysis wrapping, suppressed overlapping native Chrome spellcheck squiggles on Turkish fields, and added automatic non-Turkish text gating. | Draft |
| 0.1.0 | 2026-11-27 | Initial Manifest V3 release with on-device Rust/Wasm Turkish morphology, spellchecker, lattice deasciifier, contextual normalizer, non-destructive CSS Custom Highlights, textarea mirror overlay, and Side Panel Writing Studio. | Draft |
