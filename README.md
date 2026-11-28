# zemberek-browser

Turkish spellchecking, diacritic restoration (*deasciifier*), and contextual text correction for modern browsers — powered by [Zemberek-NLP](https://github.com/ahmetaa/zemberek-nlp) in Rust and WebAssembly.

## Overview

| Directory | Component | Highlights |
| :--- | :--- | :--- |
| **[`extension-mv3/`](extension-mv3/)** | **Zemberek Türkçe Asistan** (Chrome MV3, `v0.2.10`) | 100% offline writing assistant for Chrome, Edge, and Brave |
| **[`hunspell-tr/`](hunspell-tr/)** | **Modern Turkish Dictionary** (`tr-TR-5-0.bdic`) | Drop-in Hunspell (`.aff`/`.dic`) and Chromium BDict (`2.57 MB`) |
| **[`crates/`](crates/)** | **Rust + WebAssembly Engine** (`#![no_std]`) | Zero-dependency Turkish NLP engine (`339 KiB` gzipped `.wasm`) |

---

## Components

### 1. Chrome Extension — [`extension-mv3/`](extension-mv3/)
An offline Turkish writing assistant that runs entirely inside the browser with zero network requests:
- **Live Inline Proofreading:** Underlines spelling typos (red), `-de/-da` / `mi` / `ki` spacing errors (blue), and missing Turkish characters or colloquialisms (purple) in `<textarea>`, `<input>`, and rich-text editors while preserving `Ctrl+Z` undo.
- **Side Panel Writing Studio:** Full-page scratchpad for longer drafts, Google Docs, PDFs, one-click normalization/deasciification, and root + suffix morphological analysis.
- **Smart Language Coexistence:** Automatically steps aside on English and other non-Turkish text so the browser's built-in spellchecker works without double underlines.
- **Personal Dictionary:** Syncs custom Turkish words and recognizes them with inflected suffixes and apostrophes.

### 2. Chromium & Hunspell Turkish Dictionary — [`hunspell-tr/`](hunspell-tr/)
A modern Turkish spellcheck dictionary compiled from Zemberek's lexicon, morphotactics, and corpus frequency analysis:
- **Compact & Fast:** `2.57 MB` compiled `.bdic` (**73% smaller** and **32% lower RAM** than Chromium's 2008 `9.64 MB` `tr-TR-4-0.bdic`, `1.9x` faster startup).
- **Modern Coverage:** **99.88% recall** on modern formal Turkish (`farkındalık`, `sürdürülebilirlik`, `çevrimiçi`, apostrophized proper nouns) while catching joined clitic errors (`hemde` → `hem de`, `kitablar` → `kitaplar`).
- **Broad Compatibility:** Produces both Chromium `tr-TR-5-0.bdic` and standard `tr-TR.aff` + `tr-TR.dic` files for Hunspell, LibreOffice, and Firefox.

### 3. Rust + WebAssembly Engine — [`crates/`](crates/)
Nine `#![no_std]` Rust crates sharing zero-copy `.zmbk` binary model packs across all open browser tabs:
- **Core & Morphology (`zemberek-core`, `zemberek-tok`, `zemberek-morph`, `zemberek-pack`):** Turkish phonology, tokenizer, sentence segmenter, and materialized Byte-FST analyzer (`276k tok/s`).
- **Context Models (`zemberek-disambig`, `zemberek-spell`, `zemberek-deasc`, `zemberek-norm`):** Trigram Viterbi disambiguator, stem+ending spellchecker, 2-pass SOV deasciifier, and contextual sentence normalizer.
- **Browser Worker (`zemberek-wasm`):** Streaming `.zmbk` loader and UTF-16 DOM offset ABI (`0.50 ms` per 20-word paragraph, `4.50 MiB` Core Lite Wasm RAM).

---

## Quick Start

### Build & Test the Chrome Extension
```bash
# 1. Download prebuilt .zmbk model packs
./tools/fetch_packs.sh

# 2. Compile the WebAssembly engine & run V8 checks
cargo build --profile wasm-release --target wasm32-unknown-unknown -p zemberek-wasm
node tools/verify_wasm.mjs

# 3. Bundle the MV3 extension into extension-mv3/dist/ and run E2E tests
cd extension-mv3
npm install
npm run typecheck && npm run build && npm test
```
To try it in Chrome, open `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select `extension-mv3/dist`.

### Verify the Hunspell / Chromium Dictionary
```bash
cd hunspell-tr
./verify_all.sh
```

---

## Documentation

- **Chrome Extension:** [Install & Usage Guide (TR)](extension-mv3/KURULUM.md) · [Store Listing](extension-mv3/CHROMEWEBSTORE.md) · [Web Store Submission Guide](extension-mv3/CHROME_WEB_STORE_SUBMISSION_GUIDE.md) · [Performance & Memory Report](extension-mv3/PERFORMANCE_AND_MEMORY_REPORT.md) · [Privacy Policy](PRIVACY.md)
- **Hunspell Dictionary:** [Design & Evaluation](hunspell-tr/IMPLEMENTATION_PLAN.md) · [Memory, RSS & Corpus Report](hunspell-tr/RSS_OPTIMIZATION_REPORT.md)
- **Rust / Wasm Engine:** [Architecture & Parity Plan](IMPLEMENTATION_PLAN.md)

## License

Licensed under the [Apache License 2.0](LICENSE). Upstream Chromium dictionary utilities under [`hunspell-tr/chromium-tools/upstream/`](hunspell-tr/chromium-tools/upstream/) retain their respective Chromium BSD and Hunspell licenses.
