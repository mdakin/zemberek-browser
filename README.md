# zemberek-browser

Browser extensions, zero-copy Rust + WebAssembly Turkish NLP engine, and modern Chromium/Hunspell Turkish dictionaries powered by [Zemberek-NLP](https://github.com/ahmetaa/zemberek-nlp).

## Repository Contents

- **[`extension-mv3/`](extension-mv3/) — Zemberek Turkish Writing Assistant (Manifest V3, `v0.2.10`):**
  - 100% offline, zero-network Turkish spellchecker, clitic (`-de/-da`, `mi`, `ki`) split/merge detector, contextual normalizer, deasciifier, and morphological studio for Chrome, Edge, Brave, and Chromium browsers.
  - Non-destructive `CSS.highlights` + Shadow-DOM `<textarea>` mirror overlays, automatic native browser spellcheck coexistence, 3-layer per-sentence non-Turkish language gating, `RootAttribute::Vulgar` suggestion/deasciify/normalize guards, diacritic-preserving sentence disambiguation, and inflected custom user dictionary (`DynamicStemTrie`).
  - Guides & reports: [`extension-mv3/KURULUM.md`](extension-mv3/KURULUM.md) | [`extension-mv3/CHROMEWEBSTORE.md`](extension-mv3/CHROMEWEBSTORE.md) | [`extension-mv3/CHROME_WEB_STORE_SUBMISSION_GUIDE.md`](extension-mv3/CHROME_WEB_STORE_SUBMISSION_GUIDE.md) | [`extension-mv3/PERFORMANCE_AND_MEMORY_REPORT.md`](extension-mv3/PERFORMANCE_AND_MEMORY_REPORT.md) | [`PRIVACY.md`](PRIVACY.md)
- **[`hunspell-tr/`](hunspell-tr/) — Modern Chromium & Hunspell Turkish Dictionary (`tr-TR-5-0.bdic`):**
  - Compiles Zemberek's 2026 lexicon, morphotactics, `RootAttribute::Vulgar` `NOSUGGEST` guards, and `1.61B`-word leak-free corpus mining into standard Hunspell (`tr-TR.aff`, `tr-TR.dic`) and Chromium BDict (`tr-TR-5-0.bdic`, `2.57 MB` — `73.4%` smaller & `32.3%` lower total RSS than Legacy `tr-TR-4-0.bdic`, `61 ms` init, `+8.5 MiB` `dAnon` heap, `99.88%` Formal recall), verified bit-exact with Chromium `convert_dict` and live headless Chrome.
  - Design, benchmarks, RSS & upstreaming guides: [`hunspell-tr/IMPLEMENTATION_PLAN.md`](hunspell-tr/IMPLEMENTATION_PLAN.md) | [`hunspell-tr/RSS_OPTIMIZATION_REPORT.md`](hunspell-tr/RSS_OPTIMIZATION_REPORT.md) | [`hunspell-tr/CHROMIUM_SUBMISSION_GUIDE.md`](hunspell-tr/CHROMIUM_SUBMISSION_GUIDE.md)
- **[`crates/`](crates/) — Zero-Dependency `#![no_std]` Rust + WebAssembly Engine:**
  - `zemberek-pack`: 64-byte-aligned zero-copy `.zmbk` container, `MultiLevelMphf`, `CleanWordLm`, `StemTrie`, `EndingTrie`, and front-coded CSR tables.
  - `zemberek-core` & `zemberek-tok`: Turkish phonology, numerals, pronunciation guesser, and DFA tokenizer / sentence extractor with dual UTF-8 + UTF-16 spans.
  - `zemberek-morph`: `4,794`-state materialized Byte-FST, `DynamicStemTrie`, `UnidentifiedTokenAnalyzer`, and `WordGenerator` (`276k tok/s` strict analysis).
  - `zemberek-disambig`: Quantized `FastPerceptronAmbiguityResolver` (Trigram Viterbi with stack DP + `16K`/`64K` L1 caches, `113.3k tok/s` end-to-end Morph+Disambig).
  - `zemberek-spell`: Error-tolerant CSR stem+ending spellchecker ranked by `CleanWordLm`.
  - `zemberek-deasc`: 2-pass SOV `LatticeDeasciifier` + `CircumflexMode`.
  - `zemberek-norm`: `SpanLatticePerceptronNormalizer` with reusable `NormScratch` + `SuffixChainFilter` emitting categorized `SpanIssue` diagnostics (`2.1x` faster Studio checking, `-51%` heap allocations).
  - `zemberek-wasm`: Streaming `.zmbk` loader, bounded 2-way caches, and binary UTF-16 IPC ABI (`339 KiB` gzipped Wasm, `4.50 MiB` Core Lite / `46.44 MiB` Studio Wasm RAM, `0.50 ms` uncached 20-word paragraph check, `0 B` growth over `100,000` sentences).
  - Architecture & parity gates: [`IMPLEMENTATION_PLAN.md`](IMPLEMENTATION_PLAN.md) | [`extension-mv3/PERFORMANCE_AND_MEMORY_REPORT.md`](extension-mv3/PERFORMANCE_AND_MEMORY_REPORT.md)

## Quick Start

```bash
# 1. Download prebuilt .zmbk model packs from GitHub Releases (or export from ../zemberek-nlp)
./tools/fetch_packs.sh
# (Or if developing alongside a local ../zemberek-nlp checkout: ./tools/export_zmbk.sh ../zemberek-nlp)

# 2. Build compact Wasm module & run V8 verification
cargo build --profile wasm-release --target wasm32-unknown-unknown -p zemberek-wasm
node tools/verify_wasm.mjs

# 3. Build & test the Chrome MV3 extension (outputs unpacked extension to extension-mv3/dist/)
cd extension-mv3
npm install
npm run typecheck && npm run build && npm test
```

## License

Apache License 2.0 (see [`LICENSE`](LICENSE)). Chromium dictionary conversion tools under [`hunspell-tr/chromium-tools/upstream/`](hunspell-tr/chromium-tools/upstream/) retain their upstream Chromium BSD / Hunspell licenses (`hunspell-tr/dict/LICENSE`).
