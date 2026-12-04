# Zemberek Türkçe Asistan (Rust + WebAssembly MV3 `v0.2.10`) — End-to-End Performance & Memory Optimization Report

**Date:** 2026-11-28  
**Repository:** `https://github.com/mdakin/zemberek-browser` (PR #6 → `main`; Rust/Wasm engine extracted to `https://github.com/mdakin/zemberek-rs`)  
**Target Artifact:** `zemberek-chrome-extension-v0.2.10.zip` (`zemberek_wasm.wasm` + Studio/Core Lite `.zmbk` packs)

---

## 1. Executive Summary

We profiled the `#![no_std]` Rust + WebAssembly Turkish NLP engine across all end-to-end workloads (strict/informal morphological analysis, trigram Viterbi disambiguation, 2-pass SOV lattice deasciification, `SpanLatticePerceptronNormalizer` Studio paragraph proofreading, and V8 WebAssembly execution) using a custom allocation-counting + stage-timing harness and V8 `--cpu-prof`, then implemented **six targeted optimizations** while maintaining **100.0% output parity** against Java `zemberek-nlp` across all 9 workspace crates:

- **End-to-End Studio Proofreading (`check_paragraph` + uncovered spell):** **`2.09x–2.15x` faster** natively (`416.70 ms` → **`199.33 ms`** on `500` formal paragraphs; `230.53 ms` → **`107.18 ms`** on `500` noisy forum paragraphs) and **`1.54x–1.76x` faster** in V8 WebAssembly (`0.498 ms` uncached 20-word paragraph check), cutting temporary heap allocations by **`-50.5%` to `-51.2%`**.
- **Morphological Analysis + Trigram Viterbi Disambiguation:** **`1.50x` faster** (`439.41 ms` → **`292.30 ms`** across `2,000` formal paragraphs / `33,128` tokens = **`113,300 tok/s`**, `-52.8%` allocations; Viterbi decoder allocations reduced **`-71.2%`**).
- **2-Pass SOV `LatticeDeasciifier`:** **`1.23x` faster** (`147.61 ms` → **`120.46 ms`** across `500` pure-ASCII paragraphs, `-19.3%` allocations).
- **Lower Memory Footprint (Zero Memory Bloat):**
  - **Native Warm Engine + Cache Heap (excl. zero-copy `.zmbk`):** `20.83 MiB` → **`17.88 MiB` (`-2.95 MiB` / `-14.2%`)**; process `VmRSS` dropped **`-2.55 MiB`** (`65.78 MiB` → `63.23 MiB`).
  - **Wasm Linear Memory — Studio Warm:** `46.94 MiB` → **`46.44 MiB` (`-0.50 MiB` / `-8` Wasm pages)** with **`0 B` growth** across `100,000` sentences.
  - **Wasm Linear Memory — Core Lite:** **`4.50 MiB`** (within the strict `<= 4.50 MiB` budget).
  - **Compiled `.wasm` Binary (`wasm-release`):** `904.1 KiB` raw / **`338.9 KiB` gzipped** (within the `<= 350 KiB` `.crx` budget).

---

## 2. Six Verified Optimization Steps

1. **`zemberek-core` & `zemberek-morph` — Zero-Alloc Stem/Lemma Slices & Reusable `MorphScratch`:**
   - Added pure-ASCII fast path (`!s.contains('I')`) in `to_lower_tr` + buffer-reusing `to_lower_tr_into`.
   - Added zero-allocation `PackedDictItem::stem_slice(&str)` and `write_lemma(&mut String)` on `LexiconView`, eliminating `2–3` heap `String` allocations per candidate stem during `RuleBasedAnalyzer` FST walks and deduplication.
   - Replaced per-path `Vec<MorphemeSurf>` with inline `SmallVec<[MorphemeSurf; 8]>` and added reusable `MorphScratch` (`analyze_with_scratch`) across `TurkishMorphology` and `RuleBasedAnalyzer`.
2. **`zemberek-disambig` — Stack-Allocated Viterbi DP & Zero-Alloc `IgSlice` Parsing:**
   - Replaced per-token `Vec<String>` inflectional-group (`IG`) materialization with stack-resident `SmallVec<[IgSlice; 4]>` byte-range slices over a single reusable `format_buf` inside `DisambigScratch`.
   - Replaced per-sentence `Vec<Vec<f32>>` / `Vec<Vec<u16>>` Viterbi trellis tables and token vectors with flat reusable buffers + `SmallVec<[TokenInfo; 32]>`, cutting disambiguator allocations by **`71.2%`**.
3. **`zemberek-norm` — Reusable `NormScratch` Across Token, Rewrite, Lattice & Decoder Stages:**
   - Replaced dozens of per-sentence/per-token `BTreeSet`s and `Vec`s with fast FNV `NormSet` / `NormMap` hash containers and thread-local `NormScratch` reused across `SingleTokenRewriteGenerator`, `SplitMergeSpanGenerator`, and `SpanLatticePerceptronNormalizer`.
   - Added direct `MorphologySupport::has_strict_valid_word(&str) -> bool` checks so valid words skip building and formatting full `SingleAnalysis` vectors.
4. **`zemberek-norm` — Zero-Copy `SuffixChainFilter` & `clean_lm` Stem Gate Before `WordGenerator::generate`:**
   - Profiling revealed `compute_realize_valid_word_or_null` consumed ~`34%` of Studio runtime because ASCII-tolerant informal stem matching produced combinatorial interpretations all fed into `WordGenerator::generate`.
   - Added `SuffixChainFilter` (matching inflectional morpheme IDs directly on `SingleAnalysis.morphemes` with zero string formatting) and a `clean_lm` stem frequency gate (`stem_len < 3 && lm < 100` or `stem_len == 3 && lm < 15`) before invoking `WordGenerator::generate`, plus a `has_ascii_stem_longer_than(5)` guard skipping futile 2-token deasciify merges on short function words (`ve`, `bir`, `bu`, `için`).
5. **`zemberek-deasc` — Slice-Borrowed Lattice Scoring & Binary-Searched Priors:**
   - Changed `SentenceLatticeScorer::score_candidate_in_sequence` to accept `&[&[Candidate]]` instead of `&[Vec<Candidate>]`, eliminating a full sentence-lattice `Vec<Vec<Candidate>>` clone on every call.
   - Sorted `foreign_keep_words` and `proper_noun_keep_lower` at model load time for `O(log N)` `binary_search_by` (`&str` lookups with zero temporary `String` allocations).
6. **`zemberek-spell` & `zemberek-wasm` — Bounded 2-Way Associative Caches & Direct `check()` Fast Path:**
   - Upgraded `zemberek-wasm`'s `WordCache` (`4,096` slots), `NormWordCache` (`2,048` slots), and `DeascWordCache` (`2,048` slots) from 1-way direct-mapped to **2-way set-associative** caches (`2,048` / `1,024` sets) to eliminate hash-collision thrashing on recurring Turkish words while staying strictly bounded.
   - Switched `append_uncovered_spell_issues` to call `spell.check(clean)` directly instead of running `morph_strict` + `spell.check` redundantly on already-valid tokens.

---

## 3. End-to-End Native Rust Benchmarks (`--release`, Single-Threaded)

Measured on `x86_64-unknown-linux-gnu` (`--release`, `CountingAlloc` tracking exact `alloc`/`dealloc` counts and live heap bytes):

| Workload | Corpus Size | Baseline Latency | Optimized Latency | Speedup | Allocs / Unit (Before → After) |
| :--- | :--- | ---: | ---: | ---: | ---: |
| **`Morph Strict` (`analyze_sentence`)** | `2,000` formal paras (`33,128` tok) | `181.71 ms` (`5.49 us/tok`) | **`120.03 ms` (`3.62 us/tok`, `276k tok/s`)** | **`1.51x`** | `17.3` → **`8.2 / tok` (`-52.4%`)** |
| **`Viterbi Disambig` (`disambiguate`)** | `2,000` formal paras (`2,999` sent) | `203.96 ms` (`68.0 us/sent`) | **`134.13 ms` (`44.7 us/sent`)** | **`1.52x`** | `9.2` → **`2.6 / tok` (`-71.2%`)** |
| **End-to-End `Morph + Disambig`** | `2,000` formal paras (`33,128` tok) | `439.41 ms` (`75.4k tok/s`) | **`292.30 ms` (`113.3k tok/s`)** | **`1.50x`** | `30.2` → **`14.3 / tok` (`-52.8%`)** |
| **Studio `check_paragraph` + Spell (Formal)** | `500` warm formal paras (`8,386` tok) | `416.70 ms` (`49.7 us/tok`) | **`199.33 ms` (`23.8 us/tok`)** | **`2.09x`** | `345.8` → **`171.2 / tok` (`-50.5%`)** |
| **Studio `check_paragraph` + Spell (Noisy)** | `500` warm noisy paras (`5,500` tok) | `230.53 ms` (`41.9 us/tok`) | **`107.18 ms` (`19.5 us/tok`)** | **`2.15x`** | `274.0` → **`133.7 / tok` (`-51.2%`)** |
| **`LatticeDeasciifier::deasciify` (Warm)** | `500` pure-ASCII paras (`8,386` tok) | `147.61 ms` (`295.2 us/para`) | **`120.46 ms` (`240.9 us/para`)** | **`1.23x`** | `1,156.0` → **`932.8 / para` (`-19.3%`)** |

---

## 4. End-to-End V8 WebAssembly Benchmarks (`wasm32-unknown-unknown`)

Measured on `zemberek_wasm.wasm` (`wasm-release`: `-Oz`, `lto = true`, `codegen-units = 1`, `+simd128`) running inside Node.js V8 + Headless Chromium:

| WebAssembly Workload | Input Corpus | Baseline | Optimized (`v0.2.10`) | Speedup |
| :--- | :--- | ---: | ---: | ---: |
| **`zmbk_check_paragraph` (Studio Formal)** | `1,500` formal lines | `2,011.5 us/line` | **`1,143.4–1,202.8 us/line`** | **`1.67x–1.76x`** |
| **`zmbk_check_paragraph` (Studio Noisy)** | `800` noisy forum lines | `1,050.8 us/line` | **`617.6–683.9 us/line`** | **`1.54x–1.70x`** |
| **`zmbk_normalize` (Studio Noisy)** | `800` noisy forum lines | `971.3 us/line` | **`606.7–647.4 us/line`** | **`1.50x–1.60x`** |
| **`zmbk_analyze_disambiguate` (Side Panel)** | `1,500` formal lines | `285.0 us/line` | **`213.2–219.5 us/line`** | **`1.30x–1.34x`** |
| **Uncached 20-Word Paragraph Check (`verify_wasm.mjs`)** | Mixed typos + clitics + emoji | `0.807 ms` | **`0.498 ms`** | **`1.62x`** |
| **100,000-Sentence Leak Stress (`verify_wasm.mjs`)** | `100,000` sentences | `0 B` growth | **`3.83 s` total, `0 B` growth** | Leak-free |

---

## 5. Memory & Binary Footprint Impact

| Memory / Bundle Metric | Baseline (`v0.2.9`) | Optimized (`v0.2.10`) | Delta |
| :--- | ---: | ---: | ---: |
| **Native Cold Engine Structs Heap (excl. `.zmbk`)** | `13.44 MiB` | **`11.40 MiB`** | **`-2.04 MiB` (`-15.2%`)** |
| **Native Warm Caches + Scratch Delta** | `+7.39 MiB` | **`+6.47 MiB`** | **`-0.92 MiB` (`-12.4%`)** |
| **Native Total Warm Engine Heap (excl. `.zmbk`)** | `20.83 MiB` | **`17.88 MiB`** | **`-2.95 MiB` (`-14.2%`)** |
| **Native Process `VmRSS` (incl. `22.8 MiB` `.zmbk`)** | `65.78 MiB` | **`63.23 MiB`** | **`-2.55 MiB`** |
| **Wasm Linear Memory — Studio Warm (`wasm_prof.mjs`)** | `46.94 MiB` | **`46.44 MiB`** | **`-0.50 MiB` (`-8` pages)** |
| **Wasm Linear Memory — Core Lite (`verify_wasm.mjs`)** | `4.50 MiB` | **`4.50 MiB`** | **`0.00 MiB` (meets `<= 4.50 MiB` gate)** |
| **`.wasm` Binary Size (`zemberek_wasm.wasm`)** | `891.1 KiB` (`333.0 KiB` gzip) | **`904.1 KiB` (`338.9 KiB` gzip)** | **`+5.9 KiB` gzip (meets `<= 350 KiB` gate)** |

---

## 6. Verification & Parity Summary

- **Rust Workspace Parity Suites (`cargo test --workspace --release`):** `100.0%` pass across all 9 crates (`zemberek-core`, `zemberek-tok`, `zemberek-pack`, `zemberek-morph`, `zemberek-disambig`, `zemberek-spell`, `zemberek-deasc`, `zemberek-norm`, `zemberek-wasm`), confirming zero regressions across `492,039` morphological token analyses, `87,891` disambiguator tokens, `60,524` spellchecker suggestions, `3,880` deasciifier mode checks, and `13,183` `SpanLattice` normalization arcs.
- **Static Analysis (`cargo clippy --workspace --all-targets -- -D warnings`):** `0` warnings.
- **Chrome MV3 End-to-End (`extension-mv3`: `npm run typecheck && npm run build && npm test`):** `PASSED` across `<textarea>`, `<input>`, `contenteditable`, ProseMirror, and Lexical fixtures (`Ctrl+Z` undo preserved, `1` shared singleton worker across `10` concurrent tabs, `0.545 ms` warm Port IPC RTT, `0` runtime or `object-src 'none'` CSP errors).
