# Chromium Turkish Hunspell (`tr-TR-5-0.bdic`) — Memory, RSS & Corpus Scaling Report

**Status:** Applied & Verified in Production `tr-TR-5-0.bdic` (`2,569,930 B` / `2.57 MB` / `2.45 MiB` — `1.61B`-Word Leak-Free Corpus-Scaled Low-RSS Build + `RootAttribute::Vulgar` `NOSUGGEST` Guard)  
**Companion Document:** [`IMPLEMENTATION_PLAN.md`](https://github.com/mdakin/zemberek-browser/blob/main/hunspell-tr/IMPLEMENTATION_PLAN.md)

---

## 1. Executive Summary

During initial benchmarking of our modern Zemberek-based Chromium dictionary (`tr-TR-5-0.bdic`), the early 2-fold capped build (`2.85 MB`) shrunk `.bdic` disk size by `70.5%` relative to Chrome's 2008 `tr-TR-4-0.bdic` (`9.64 MB`), but showed a **`+21.44 MiB` `Hunspell` initialization heap RSS delta** (vs. Legacy's `+7.74 MiB` post-arena / `+13.3 MiB` historical delta).

Profiling Chromium's exact `HUNSPELL_CHROME_CLIENT` C++ binary (`bdict_reader.cc`, `hashmgr.cxx`, `affixmgr.cxx`) with `/proc/self/smaps_rollup` and glibc `mallinfo2()` uncovered an asymmetric memory architecture and two avoidable compiler bottlenecks that let us **eliminate the RSS regression completely with `0.00%` loss in precision or recall**:

- **`.bdic` File Size:** `2,846,530 B` (`2.85 MB`) -> **`2,274,906 B` (`2.27 MB` / `2.17 MiB`)** — **`-20.1%` smaller** than the initial 2026 build and **`76.4%` smaller (`4.24x` reduction)** than Legacy `tr-TR-4-0.bdic` (`9.64 MB`).
- **`Hunspell` Heap RSS Delta (`bdict_tool`):** `+21.44 MiB` (`+21,952 KiB`) -> **`+8.84 MiB` (`+9,052 KiB`)** — **`-58.8%` (`-12.60 MiB`) heap reduction**.
- **Per-Renderer Anonymous Heap (`Private_Dirty` / `dAnon`):** `+20.90 MiB` -> **`+8.37 MiB`** — **`-60.0%` reduction** in Chrome `Memory.Renderer.PrivateMemoryFootprint` (`PMF`).
- **Total Single-Process RSS (`mmap` + Heap, Cold -> Ready):** `24.14 MiB` -> **`11.05 MiB`** — **`-54.2%` lower** than the `2.85 MB` build and **`34.8%` lower than Legacy `tr-TR-4-0.bdic` (`16.96 MiB` post-arena / `22.5 MiB` historical)**.
- **Initialization & Lookup Speed:** Init time dropped **`8.3x`** (`488.2 ms` -> **`59.1 ms`**); `spell()` evaluation across `2,172,106` unique words sped up **`4.45x`** (`34.54 s` -> **`7.76 s`**).
- **Accuracy & Suggestions (`204.8M` Tokens / `2.17M` Unique Words):** **`0.00%` recall or precision loss** across every Zemberek Java `0.20.1` bucket (`99.80%` Formal `STRICT_SPELL_OK`, `300 / 300` morphophonemic traps rejected, `0` typo leaks on `565,283` unsolved types), while **`TRSpell10` (`n = 1,500`) improved by `+3.66 pp` Top-1 (`66.07%` -> `69.73%`) and `+4.33 pp` Top-5 (`87.40%` -> `91.73%`)**.

---

## 2. Root-Cause Anatomy: Where Every Byte Goes in `HUNSPELL_CHROME_CLIENT`

### 2.1 Asymmetric Cost of `.dic` Stems vs. `.aff` Suffix Rules

Chromium's binary dictionary engine (`third_party/hunspell/google/bdict_reader.cc` + `hashmgr.cxx` + `affixmgr.cxx`) treats stems and affix rules completely differently at runtime:

1. **`.dic` Stems (`Dic` Prefix Trie) Cost `0 Bytes` of C++ Heap:**
   - Stems remain inside the read-only `mmap`-backed `.bdic` file (`~10–15 B/stem` on disk, stored in OS `Shared_Clean` page cache and shared across all Chrome renderer processes).
   - `HashMgr` materializes `hentry` structs transiently one lookup at a time; `EmptyHentryCache()` clears `hentry_cache` before every `spell()` and `suggest()` call (`hashmgr.hxx:133–139`), keeping steady-state stem heap growth at `0 B`.
2. **`.aff` Suffix Rules (`SFX`) Inflate `~11.3x` onto Per-Renderer Anonymous Heap:**
   - Every `SFX` rule line in `.bdic` (`~21 B` serialized) is eagerly parsed during `AffixMgr::parse_affix` (`affixmgr.cxx:4736–4748`) via `new SfxEntry(m_mgr)` into a **`224-byte` C++ object (`240 bytes` including glibc's `16-byte` allocator chunk header)** in `Private_Dirty` anonymous RAM.
   - Inside each `224 B` `SfxEntry` on 64-bit Linux (`sizeof(std::string) = 32 B` with 15-byte SSO):
     - `AffEntry` base (`128 B`): `vptr` (`8 B`), `std::string appnd` (`32 B`), `std::string strip` (`32 B` — empty across `0`-strip agglutinative rules), `union c` condition (`24 B` — unused when condition is `.`), `char* morphcode` (`8 B` — always `nullptr` in Chrome), `unsigned short* contclass` (`8 B` — points directly into `HashMgr::aliasf` arena at `0 B` extra heap), and scalars/padding (`16 B`).
     - `SfxEntry` derived (`96 B`): `AffixMgr* pmyMgr` (`8 B`), `std::string rappnd` (`32 B`), suffix-tree pointers `next`, `nexteq`, `nextne`, `flgnxt` (`32 B`), plus unused morph pointers `l_morph`, `r_morph`, `eq_morph` (`24 B`).
     - Suffix strings longer than `15` UTF-8 bytes exceed SSO and allocate **two** extra `48 B` heap buffers (`96 B` total for `appnd` + reversed `rappnd`).

### 2.2 Why `bdict_tool` Masked `-6.50 MiB` of `mmap` Savings (and How Chrome Multi-Process RAM Works)

In `hunspell-tr/chromium-tools/bdict_tool.cc`, `InspectBDict()` + `BDict::Verify()` execute **before** `rss_before` is sampled:

```text
mmap(.bdic) -> InspectBDict() + MD5 Verify -> [rss_before] -> new Hunspell(bytes) -> [rss_after]
  +0.19 MiB      Faults 100% of .bdic pages      Omits mmap     Allocates Private      Measures ONLY
                 Legacy: +9.45 MiB Shared         savings!       AffixMgr C++ Heap      C++ Heap!
                 Final:  +2.42 MiB Shared                        Final: +8.37 MiB
```

In Chromium (`components/spellcheck/renderer/hunspell_engine.cc`), the browser process opens the `.bdic` file once and passes a read-only `base::File` handle over Mojo to each renderer:
- **`.bdic` `mmap` pages (`Shared_Clean`):** Shared once in physical RAM across all Chrome renderers and evictable without swap (`-7.03 MiB` saved by the `2.27 MB` `tr-TR-5-0.bdic` vs. Legacy `9.64 MB`).
- **`Hunspell` C++ heap (`Private_Dirty` / `Anonymous`):** Allocated separately in each active spellcheck renderer, counting directly toward `Memory.Renderer.PrivateMemoryFootprint` (`PMF`). Cutting `SfxEntry` count directly reduces per-renderer `PMF`.

### 2.3 Exact `/proc/self/smaps_rollup` & `mallinfo2()` Breakdown Across All Three Builds

| Memory / Dictionary Component | Unit Cost | Legacy 2008 `tr-TR-4-0.bdic` (`9.64 MB`) | Initial 2-Fold Capped `tr-TR-5-0.bdic` (`2.85 MB`) | **Final Production `tr-TR-5-0.bdic` (`2.27 MB`)** |
| :--- | :--- | ---: | ---: | ---: |
| **Compiled `.bdic` File Size** | Disk / CDN | `9,644,083 B` (`9.20 MiB`) | `2,846,530 B` (`2.71 MiB`) | **`2,274,906 B` (`2.17 MiB`)** |
| **Faulted `.bdic` `mmap` (`Shared_Clean`)** | Shared across renderers | `+9.45 MiB` | `+2.95 MiB` | **`+2.42 MiB`** |
| **`.dic` Stem Prefix Trie Entries** | `0 B` C++ heap (`mmap`) | `244,473` stems (`2.39 MB`) | `78,568` stems (`0.85 MB`) | **`88,257` stems (`1.35 MB`)** |
| **`SFX` Header Lines (`SFX X Y N`)** | `0 B` C++ heap | `20,000` headers | `762` headers | **`1,275` headers (`76` L2 + `1,199` L1)** |
| **`SfxEntry` Rule Objects + Allocator Hdr** | `224 B + 16 B = 240 B` | `20,000` rules = `4.58 MiB` | `90,088` rules = `20.62 MiB` | **`35,602` rules = `8.15 MiB`** |
| **Non-SSO Suffix Buffers (`> 15` UTF-8 B)** | `2 x 48 B = 96 B` | `~0.05 MiB` | `2,618` rules = `0.24 MiB` | **`~0.11 MiB`** |
| **`HashMgr::aliasf` (`AF` Flag Arena)** | `2 B/flag` bump arena | `21,826` AFs = `~2.80 MiB` *(pre-arena: `+13.3 MiB`)* | `1,229` AFs = `~0.03 MiB` | **`3,069` AFs = `~0.09 MiB`** |
| **`AffixMgr` Fixed Tables & `REP`** | Fixed per instance | `~0.08 MiB` | `~0.10 MiB` | **`~0.10 MiB`** |
| **`mallinfo2().uordblks` Heap Delta** | Live allocated C++ heap | `+7.43 MiB` | `+20.99 MiB` | **`+8.47 MiB`** *(flat `+0.01 MiB` after 50k `spell()`)* |
| **Anonymous Heap (`dAnon` / Per-Renderer PMF)** | `smaps_rollup` `Private_Dirty` | `+7.26 MiB` | `+20.90 MiB` | **`+8.37 MiB` (`-60.0%` vs. `2.85 MB`)** |
| **`bdict_tool` Reported Heap RSS Delta** | `rss_after - rss_before` | `+7.74 MiB` *(`+13.3 MiB` legacy)* | `+21.44 MiB` (`+21,952 KiB`) | **`+8.84 MiB` (`+9,052 KiB`, `-58.8%`)** |
| **Single-Process Total RSS (`mmap` + Heap)** | Cold process -> Ready | `16.96 MiB` *(`22.5 MiB` legacy)* | `24.14 MiB` | **`11.05 MiB` (`-34.8%` < Legacy!)** |

### 2.4 Why the Initial `2.85 MB` Build Allocated `90,088` `SfxEntry` Objects

1. **Legacy's `40,000` `SFX` Lines Were Half Headers:** Binary inspection of `tr-TR-4-0.bdic` showed its `40,000` `SFX` lines were `20,000` 1-rule headers (`0 B` heap) plus only `20,000` `SfxEntry` objects (`4.58 MiB`), whereas the `2.85 MB` `tr-TR-5-0.bdic` had `762` headers and `90,088` `SfxEntry` objects (`4.50x` more C++ objects).
2. **`70.9%` Exact Rule Duplication (`63,872` Duplicate `SFX` Rules):** Across all `90,088` rules in the `2.85 MB` build, only **`26,216` distinct `(strip, appnd, cont, cond)` rules** existed (`3.44x` average duplication). Stage 4B in [`hunspell-tr/generator/src/main.rs`](https://github.com/mdakin/zemberek-browser/blob/main/hunspell-tr/generator/src/main.rs) had capped shared blocks per paradigm at `max_shared_for_ublock = 7` and truncated pairwise intersections to `140` blocks, even though `write_dic_file` already splits `> 8` flags into `8`-flag homonym entries (`ScopedHashEntryFactory::kMaxAffixLen = 8`, up to `BDict::MAX_AFFIXES_PER_WORD = 32` chunks = `256` flags/stem).
3. **`30.0%` Low-Fanout Residual Blocks (`27,057` Rules Serving `<= 5` Stems):** `98` `SFX` blocks (`11,450` rules = `2.62 MiB` heap) were used by **only `1` irregular/closed-class stem** (`bul`, `al`, `ol`, `akşamüzeri`, `biz`), and `229` blocks (`27,057` rules = `6.19 MiB` heap) served `<= 5` stems. Because `1` `SfxEntry` costs `240 B` of private heap while `1` `.bdic` stem-trie entry costs `~6 B` of shared `mmap` and `0 B` of heap, any block serving `<= 5` stems is `8x–40x` cheaper in RAM when inlined into `.dic`.

---

## 3. Compiler Optimizations Applied & Alternative Trade-Off Tiers

### 3.1 Three Lossless Compiler Passes Applied in `hunspell-tr/generator/src/main.rs`

1. **Stage 4.0 — Layer-2 Sub-Block Deduplication:** Deduplicated identical outer suffix subsets (`-lar/-ları/-ların/...` plural/case tails shared across `NomCons_*` and `NomAfterVow_*`) into `76` compact Layer-2 blocks while preserving strict 2-fold `Stem + SFX_1 + SFX_2` depth.
2. **Stage 4B — Uncapped (`<= 56` Flags) Multi-Round Greedy Biclique Extraction:** Lifted `max_shared_for_ublock` from `7` to `56` (`<= 7` homonym rows x `8` flags, keeping `max homonyms = 16 <= 32`) and replaced the top-140 pairwise cutoff with an inverted-index candidate intersection over all active paradigms. Eliminated **`~49,500` duplicate `SFX` rules (`-11.3 MiB` heap)** while simultaneously shrinking `.bdic`.
3. **Stage 4C — Low-Fanout (`<= 5` Stems) Lowercase Residual `.dic` Trie Inlining:** Post-biclique residual `SFX` blocks referenced by `<= 5` lowercase non-proper stems (`164` blocks / `4,933` `SFX` rules) are expanded directly into `.dic` (`stem + appnd` for terminal rules and `stem + appnd/L2_cont` for Layer-1 rules) and removed from `.aff`.

**Bonus Speed & Suggestion Side-Effect:** Shrinking `SfxEntry` count by `60.5%` shortened `AffixMgr`'s reverse-suffix chains (`sStart[256]`), accelerating `spell()` by **`4.45x`**, while inlining irregular closed-class paradigms (`al`, `bul`, `ol`, `kal`, `de`, `biz`, `hangi`) into the `.bdic` stem trie exposed their inflected stems directly to `SuggestMgr`'s root/ngram scanner (`MAX_ROOTS = 100`), boosting `TRSpell10` Top-1 by **`+3.66 pp`** and Top-5 by **`+4.33 pp`**.

### 3.2 Empirically Benchmarked Pareto Frontier (Including Optional Lower-Memory Fallbacks)

All variants below were compiled into real `.bdic` binaries via Chromium's `convert_dict` and measured with `bdict_tool` + `/proc/self/smaps_rollup`:

| Variant / Strategy | `.bdic` Size | `SfxEntry` Rules | Init Time | `bdict_tool` RSS Delta | Anon Heap (`dAnon`) | Total RSS (`mmap`+Heap) | Modern `25k` / Mevzuat `30k` | Traps (`300`) / Neol. (`221`) | `TRSpell10` (`1,500`) Top-1 / Top-5 |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :---: | :---: | :---: |
| **Legacy 2008 (`tr-TR-4-0.bdic`)** | `9.64 MB` | `20,000` | `118.1 ms` *(298 ms)* | `+7.74 MiB` *(+13.3 MiB)* | `+7.26 MiB` | `16.96 MiB` *(22.5 MiB)* | `94.24%` / `97.19%` | `97.33%` / `57.47%` | `63.60%` / `85.20%` |
| **Previous 2026 (`2.85 MB` Capped)** | `2.85 MB` | `90,088` | `488.2 ms` | `+21.44 MiB` | `+20.90 MiB` | `24.14 MiB` | `99.80%` / `99.82%` | `100%` / `100%` | `66.07%` / `87.40%` |
| **`T1B` — Lossless (`cap=24` + `inline<=5`)** | `2.48 MB` | `50,525` | `132.3 ms` | `+12.29 MiB` | `+11.82 MiB` | `14.72 MiB` | `99.80%` / `99.82%` | `100%` / `100%` | `69.13%` / `91.20%` |
| **Production `tr-TR-5-0.bdic` (`T1C`, Lossless)** | **`2.27 MB`** | **`35,602`** | **`59.1 ms`** | **`+8.84 MiB`** | **`+8.37 MiB`** | **`11.05 MiB`** | **`99.80%` / `99.82%`** | **`100%` / `100%`** | **`69.73%` / `91.73%`** |
| **`T1D` — Lossless (`uncapped` + `inline<=10`)** | `2.48 MB` | `32,010` | `64.6 ms` | `+8.12 MiB` | `+7.55 MiB` | `10.43 MiB` | `99.80%` / `99.82%` | `100%` / `100%` | `69.67%` / `91.67%` |
| **`T2A` — Minor Compromise (`prune >12B / <=3 stems`)** | `2.15 MB` | `31,925` | `58.9 ms` | `+8.02 MiB` | `+7.46 MiB` | `10.04 MiB` | `99.64%` / `99.65%` *(`-0.16 pp`)* | `100%` / `100%` | `69.20%` / `91.00%` |
| **`T2B` — Aggressive Compromise (`shared + L2 only`)** | `1.74 MB` | `17,141` | `25.0 ms` | `+4.63 MiB` | `+4.07 MiB` | `6.23 MiB` | `95.39%` / `97.34%` | `100%` / `100%` | `66.00%` / `86.67%` |

**Optional Contingency if Chromium Reviewers Request `< 6 MiB` Anonymous Heap:** Raising `min_stems` from `1` -> `3` in `mine_empirical_suffixes` combined with `T2A` yields `~22,000–25,000` `SfxEntry` rules (`~5.5–6.0 MiB` `dAnon`, `< Legacy's 7.26 MiB`) at `~99.65%` formal recall (`21x` fewer false underlines than Legacy). Separately, an upstream Chromium C++ patch wrapping unused morph fields (`morphcode`, `l_morph`, `r_morph`, `eq_morph`) in `#ifndef HUNSPELL_CHROME_CLIENT` and using a contiguous `std::deque<SfxEntry>` arena in `AffixMgr` shrinks `sizeof(SfxEntry)` from `240 B` -> `144 B` (`-40%` `AffixMgr` heap across all agglutinative languages in Chrome).

---

## 4. `204.8M`-Token (`2,172,106` Unique Words) Zemberek Java `0.20.1` Parity Verification

To verify that the `-58.8%` heap RSS optimization introduced zero hidden regressions on long-tail Turkish morphology, we re-ran the full `204,770,819`-token (`2,172,106` unique surface types) held-out cross-evaluation (`wmt_news_2025.txt` + `mevzuat_2025_clean.txt` Formal; `kizlarsoruyor` + `hukuki-net` Noisy Forum) against Zemberek Java `0.20.1`:

| Metric / Zemberek Java `0.20.1` Bucket | Previous `tr-TR-5-0.bdic` (`2.85 MB`) | **Production `tr-TR-5-0.bdic` (`2.27 MB`)** | Legacy 2008 `tr-TR-4-0.bdic` (`9.64 MB`) | Net Delta (`2.27 MB` vs. `2.85 MB`) |
| :--- | ---: | ---: | ---: | :--- |
| **Compiled `.bdic` Size** | `2,846,530 B` | **`2,274,906 B`** | `9,644,083 B` | **`-571,624 B` (`-20.1%`)** |
| **`Hunspell` Heap RSS / Total RSS** | `+21.44 MiB` / `24.14 MiB` | **`+8.84 MiB` / `11.05 MiB`** | `+7.74 MiB` / `16.96 MiB` | **`-12.60 MiB` heap / `-13.09 MiB` total** |
| **`2.17M`-Word Eval Wall Time** | `34.54 s` | **`7.76 s`** | `0.92 s` | **`4.45x` faster `spell()` throughput** |
| **List 1: All Zemberek-Solved (`1,606,823` types)** | `81.87%` types / `99.24%` Formal tok | **`81.87%` types / `99.24%` Formal tok** | `57.42%` types / `93.95%` Formal tok | **`0.00%` loss** *(3 vulgar types gated in v0.2.9)* |
| **↳ 1A. `STRICT_SPELL_OK` (`1,387,662` types)** | `91.75%` types / `99.80%` Formal tok | **`91.75%` types / `99.80%` Formal tok** | `66.03%` types / `95.39%` Formal tok | **`0.00%` loss (`1,273,207` accepted types)** |
| **↳ 1B. `CASE_OR_APOS_ONLY` (`104,969` types)** | `15,682` (`14.94%`) / `36.86%` tok | **`15,682` (`14.94%`) / `36.86%` tok** | `5,206` (`4.96%`) / `11.18%` tok | **Exact `0`-word difference** |
| **↳ 1C. `EXT_OR_INFORMAL` (`22,126` types)** | `15,819` (`71.50%`) / `93.46%` Formal | **`15,819` (`71.50%`) / `93.46%` Formal** | `764` (`3.45%`) / `3.21%` Formal | **Exact `0`-word difference** |
| **↳ 1D. `DYNAMIC_RUNTIME` (`92,066` types)** | `10,794` (`11.72%`) / `61.33%` Formal | **`10,794` (`11.72%`) / `61.33%` Formal** | `329` (`0.36%`) / `1.08%` Formal | **Exact `0`-word difference** |
| **List 2: All Zemberek-Unsolved (`565,283` types)** | `241` (`0.04%` / `99.96%` rej) | **`241` (`0.04%` / `99.96%` rej)** | `2,971` (`0.53%`, joined `-da/-de` bug) | **Exact `0`-word difference (`0` leaks)** |
| **Held-Out `Mevzuat` (`30k`) / `Modern` (`25k`) / `Traps` (`300`)** | `29,947` / `24,950` / `300` | **`29,947` / `24,950` / `300`** | `29,156` / `23,560` / `292` | **Exact `0`-word difference** |
| **Modern Typos (`135`) / `TRSpell10` (`1,500`)** | `98.52%` / `66.07%` Top-1 | **`98.52%` / `69.73%` Top-1** | `46.67%` / `63.60%` Top-1 | **`+3.66 pp` Top-1 & `+4.33 pp` Top-5 on `TRSpell10`** |

---

## 5. Applied `1.61B`-Word Leak-Free Corpus Scaling & Verification

After reorganizing `~/data/turkish` (`68.0 GiB` -> **`40.99 GiB`**, isolating all 2025/benchmark files into read-only `eval_vault/`), we built `hunspell-tr/generator/src/bin/mine_corpus.rs` to mine **`1,608,611,686` (`1.61B`) strictly train-only formal tokens** (`corpora/formal_modern_2020_2024` + `corpora/formal_archive_pre2020`) plus `zemberek_studio.zmbk` (`SECT_NORM_KNOWLEDGE` `parallel1ToN` + suffix rules) across all four scaling levers, and synced `v0.2.9` `RootAttribute::Vulgar` (`53` bare + consonant-softened bound stems) to Hunspell `NOSUGGEST` (`65002`) at `0 B` extra heap:

| Metric / `204.8M`-Token Bucket | Legacy `tr-TR-4-0.bdic` (`9.64 MB`) | Low-RSS `38.5M` (`2.27 MB`) | **Final `1.61B`-Scaled (`2.57 MB`)** | Net Gain (`2.57 MB` vs. `2.27 MB` / Legacy) |
| :--- | ---: | ---: | ---: | :--- |
| **Compiled `.bdic` Size** | `9,644,083 B` (`9.64 MB`) | `2,274,906 B` (`2.27 MB`) | **`2,569,930 B` (`2.57 MB` / `2.45 MiB`)** | **`+295 KB` (`73.4%` smaller than Legacy)** |
| **`SfxEntry` Rules / Stems** | `20,000` / `244,473` | `35,602` / `88,257` | **`35,725` (`46.3x`) / `105,590` stems** | **`+17,333` stems for only `+123` `SfxEntry`s!** |
| **`dAnon` Heap / Total RSS** | `+7.33 MiB` / `17.20 MiB` | `+8.37 MiB` / `11.05 MiB` | **`+8.51 MiB` / `11.64 MiB` (`60.9 ms` init)** | **`+0.14 MiB` heap (`32.3%` < Legacy total RSS)** |
| **1A. `STRICT_SPELL_OK` Formal** | `95.39%` tok (`66.03%` types) | `99.80%` tok (`91.75%` types) | **`99.88%` tok (`93.84%` / `1,302,149` types)** | **`+28,942` valid types (`40%` fewer Formal FPs!)** |
| **1D. `DYNAMIC_RUNTIME` Formal** | `1.08%` tok (`329` types) | `61.33%` tok (`10,794` types) | **`74.68%` tok (`23,227` types = `25.23%`)** | **`+13.35 pp` Formal recall (`2.15x` types!)** |
| **Held-Out `Mevzuat` (`30k`) / `Modern` (`25k`)** | `97.19%` / `94.24%` | `99.82%` / `99.80%` | **`99.85%` (`29,955`) / `99.81%` (`24,953`)** | **`0` trap leaks (`300 / 300`), `135 / 135` typos det** |
| **`TRSpell10` (`n = 1,500`) Top-1 / Top-5** | `63.60%` / `85.20%` | `69.73%` / `91.73%` *(97.67% det)* | **`71.00%` Top-1 / `93.60%` Top-5 (`97.93%` det)** | **`+1.27 pp` Top-1 & `+1.87 pp` Top-5 (`+8.40 pp` vs. Leg)** |
