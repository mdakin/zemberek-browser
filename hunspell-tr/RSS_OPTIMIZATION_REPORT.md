# Chromium Turkish Hunspell (`tr-TR-5-0.bdic`) — Memory, RSS & Corpus Scaling Report

**Status:** Applied & Verified in Production `tr-TR-5-0.bdic` (`v2.0.0` — `3,357,563 B` / `3.36 MB` / `3.20 MiB`, 5–6 Morpheme FST Horizon + `32,820` `SfxEntry`s + `+7.96 MiB` `dAnon` Private Heap + `11.91 MiB` Total RSS)  
**Companion Document:** [`IMPLEMENTATION_PLAN.md`](https://github.com/mdakin/zemberek-browser/blob/main/hunspell-tr/IMPLEMENTATION_PLAN.md)

---

## 1. Executive Summary

During development of our modern Zemberek-based Chromium dictionary (`tr-TR-5-0.bdic`), an early 2-fold capped prototype (`2.85 MB`) shrunk `.bdic` disk size by `70.5%` relative to Chrome's 2008 `tr-TR-4-0.bdic` (`9.64 MB`), but showed a **`+21.44 MiB` `Hunspell` initialization heap RSS delta** (`90,088` `SfxEntry` objects).

Profiling Chromium's exact `HUNSPELL_CHROME_CLIENT` C++ binary (`bdict_reader.cc`, `hashmgr.cxx`, `affixmgr.cxx`) with `/proc/self/smaps_rollup` and glibc `mallinfo2()` uncovered an asymmetric memory architecture between zero-heap `mmap` stems and `240 B/rule` heap `SFX` entries. Across two optimization waves—first on the 3-morpheme build (`2.85 MB -> 2.27 MB -> 2.57 MB`) and then after expanding to a **5–6 morpheme FST horizon (`3.13 MB -> 3.36 MB v2.0.0`)**—we **cut `SfxEntry` count by `63.6%` (`90,088 -> 32,820`) while raising recall and suggestion accuracy to all-time highs**:

- **`.bdic` File Size:** `9,644,083 B` (`9.64 MB` Legacy) -> **`3,357,563 B` (`3.36 MB` / `3.20 MiB` Final `v2.0.0`)** — **`-65.2%` smaller** than Legacy `tr-TR-4-0.bdic`.
- **`SfxEntry` Heap Objects (`240 B/rule`):** `90,088` (initial prototype) -> `35,725` (depth-3 `2.57 MB`) -> `41,219` (depth 5–6 baseline) -> **`32,820` (`521.1×` compression of `17,103,577` paradigm–suffix pairs)** — **`2,905` fewer `SfxEntry` objects than even the 3-morpheme `2.57 MB` build!**
- **Per-Renderer Anonymous Heap (`Private_Dirty` / `dAnon`):** `+20.90 MiB` -> `+8.51 MiB` (depth-3) -> **`+7.96 MiB` (`mallinfo2.uordblks = +7.96 MiB`, `+0.00 MiB` post-traffic)** — **`-61.9%` reduction** in Chrome `Memory.Renderer.PrivateMemoryFootprint` (`PMF`).
- **Total Single-Process RSS (`mmap` + Heap, Cold -> Ready):** `17.23 MiB` (Legacy post-arena / `22.5 MiB` historical) -> **`11.91 MiB`** — **`-30.9%` lower total RAM than Legacy `tr-TR-4-0.bdic`**.
- **Initialization & Lookup Speed:** Init time dropped to **`47.0 ms`** (`-58.8%` vs. Legacy `114.2 ms`, `-90.4%` vs. initial `488.2 ms`); `spell()` runs at **`8.9 µs/word`** on Mevzuat legislation and **`27.6 µs/word`** on `>=4`-suffix complex words.
- **Accuracy & Suggestions (`204.8M` Tokens & `100K` Complex Benchmark):** **`99.92%` Formal `STRICT_SPELL_OK` token recall (`97.89%` unique types = `1,358,450 / 1,387,662`)**, **`95.98%` (`95,976 / 100,000`) on `>=4`-suffix complex Turkish words** (up from `61.80%` in Legacy and `79.27%` in depth-3), **`300 / 300` (`100%`)** traps rejected, and **`71.40%` Top-1 / `95.07%` Top-5** on `TRSpell10` (`n = 1,500`, `+7.80 pp` / `+9.87 pp` over Legacy).

---

## 2. Root-Cause Anatomy: Where Every Byte Goes in `HUNSPELL_CHROME_CLIENT`

### 2.1 Asymmetric Cost of `.dic` Stems vs. `.aff` Suffix Rules

Chromium's binary dictionary engine (`third_party/hunspell/google/bdict_reader.cc` + `hashmgr.cxx` + `affixmgr.cxx`) treats stems and affix rules asymmetrically at runtime:

1. **`.dic` Stems (`Dic` Prefix Trie) Cost `0 Bytes` of C++ Heap:**
   - Stems remain inside the read-only `mmap`-backed `.bdic` file (`~10–16 B/stem` on disk, stored in OS `Shared_Clean` page cache and shared across all Chrome renderer processes).
   - `HashMgr` materializes `hentry` structs transiently one lookup at a time; `EmptyHentryCache()` clears `hentry_cache` before every `spell()` and `suggest()` call (`hashmgr.hxx:133–139`), keeping steady-state stem heap growth at `0 B`.
2. **`.aff` Suffix Rules (`SFX`) Inflate `~11.3×` onto Per-Renderer Anonymous Heap:**
   - Every `SFX` rule line in `.bdic` (`~23 B` serialized) is eagerly parsed during `AffixMgr::parse_affix` (`affixmgr.cxx:4736–4748`) via `new SfxEntry(m_mgr)` into a **`224-byte` C++ object (`240 bytes` including glibc's `16-byte` allocator chunk header)** in `Private_Dirty` anonymous RAM.
   - Inside each `224 B` `SfxEntry` on 64-bit Linux (`sizeof(std::string) = 32 B` with 15-byte SSO):
     - `AffEntry` base (`128 B`): `vptr` (`8 B`), `std::string appnd` (`32 B`), `std::string strip` (`32 B`), `union c` condition (`24 B`), `char* morphcode` (`8 B` — always `nullptr` in Chrome), `unsigned short* contclass` (`8 B` — points directly into `HashMgr::aliasf` arena at `0 B` extra heap), and scalars/padding (`16 B`).
     - `SfxEntry` derived (`96 B`): `AffixMgr* pmyMgr` (`8 B`), `std::string rappnd` (`32 B`), suffix-tree pointers `next`, `nexteq`, `nextne`, `flgnxt` (`32 B`), plus unused morph pointers `l_morph`, `r_morph`, `eq_morph` (`24 B`).
     - Suffix strings longer than `15` UTF-8 bytes exceed SSO and allocate **two** extra `48 B` heap buffers (`96 B` total for `appnd` + reversed `rappnd`).

### 2.2 Multi-Process Chrome RAM Accounting (`Shared_Clean` vs. `Private_Dirty`)

In Chromium (`components/spellcheck/renderer/hunspell_engine.cc`), the browser process opens `.bdic` once and passes a read-only `base::File` handle over Mojo to each renderer:
- **`.bdic` `mmap` pages (`Shared_Clean`):** Shared once in physical RAM across all Chrome renderers and evictable without swap (`3.36 MB` vs. Legacy `9.64 MB` = **`-5.95 MiB` shared page-cache savings**).
- **`Hunspell` C++ heap (`Private_Dirty` / `dAnon`):** Allocated separately per active spellcheck renderer, counting directly toward `Memory.Renderer.PrivateMemoryFootprint` (`PMF`). Cutting `SfxEntry` count and factoring `>15 B` non-SSO suffixes into Layer-2 continuations directly reduces per-renderer `PMF`.

---

## 3. Exact `/proc/self/smaps_rollup` & `mallinfo2()` Progression Across All Milestones

| Memory / Dictionary Component | Legacy 2008 `tr-TR-4-0.bdic` (`9.64 MB`) | Initial Prototype (`2.85 MB`) | Depth-3 `1.61B` Scaled (`2.57 MB`) | Depth 5–6 Pre-Pass (`3.13 MB`) | **Final v2.0.0 (`3.36 MB`)** |
| :--- | ---: | ---: | ---: | ---: | ---: |
| **Compiled `.bdic` File Size** | `9,644,083 B` (`9.20 MiB`) | `2,846,530 B` (`2.71 MiB`) | `2,569,930 B` (`2.45 MiB`) | `3,131,842 B` (`2.99 MiB`) | **`3,357,563 B` (`3.20 MiB`)** |
| **Faulted `.bdic` `mmap` (`Shared_Clean`)** | `+9.51 MiB` | `+2.95 MiB` | `+2.77 MiB` | `+3.37 MiB` | **`+3.56 MiB`** |
| **`.dic` Stem Prefix Trie Entries** | `244,473` stems (`2.39 MB`) | `78,568` stems (`0.85 MB`) | `105,590` stems (`1.59 MB`) | `106,304` stems (`1.63 MB`) | **`143,807` stems (`2.33 MB`)** |
| **`SFX` Header Lines (`0 B` Heap)** | `20,000` headers | `762` headers | `1,332` headers | `1,394` headers | **`1,491` headers (`106` L2 + `1,385` L1)** |
| **`SfxEntry` Heap Objects (`240 B/rule`)** | `20,000` (`4.58 MiB`) | `90,088` (`20.62 MiB`) | `35,725` (`8.18 MiB`) | `41,219` (`9.43 MiB`) | **`32,820` (`7.51 MiB`)** |
| **`HashMgr::aliasf` (`AF` Flag Arena)** | `21,826` AFs (`~2.80 MiB`) | `1,229` AFs (`~0.03 MiB`) | `4,275` AFs (`~0.13 MiB`) | `4,295` AFs (`~0.14 MiB`) | **`5,971` AFs (`~0.19 MiB`)** |
| **`mallinfo2().uordblks` Heap Delta** | `+7.18 MiB` | `+20.99 MiB` | `+8.51 MiB` | `+9.80 MiB` | **`+7.96 MiB` (`+0.00 MiB` post-traffic)** |
| **Anonymous Heap (`dAnon` / Per-Renderer PMF)** | `+7.33 MiB` | `+20.90 MiB` | `+8.51 MiB` | `~+9.80 MiB` | **`+7.96 MiB` (`-0.55 MiB` < Depth-3!)** |
| **`bdict_tool` Reported Heap RSS Delta** | `+7.90 MiB` *(+13.3 MiB)* | `+21.44 MiB` | `+9.16 MiB` | `+10.18 MiB` | **`+8.39 MiB` (`+8,596 KiB`)** |
| **Single-Process Total RSS (`mmap` + Heap)** | `17.23 MiB` *(22.5 MiB)* | `24.14 MiB` | `11.64 MiB` | `13.17 MiB` | **`11.91 MiB` (`-30.9%` < Legacy!)** |

---

## 4. Compiler Passes That Cut Depth 5–6 Heap Below Depth 3 (`41,219 -> 32,820` `SfxEntry`s)

When we expanded the Turkish FST BFS horizon from `3` morphemes (`1.65M` pairs) to **`5–6` morphemes (`17.1M` pairs)** via `74` FST-verified Layer-2 blocks, `SfxEntry` count initially rose from `35,725` to `41,219` (`+10,428 KiB` `bdict_tool` heap RSS). Four incremental, accuracy-preserving passes eliminated `-8,399` `SfxEntry`s (`-20.4%`) while *increasing* recall and `TRSpell10` suggestions:

1. **Pass 1 — Apostrophe Layer-2 Factoring & Denominal-Verb Runaway Guard (`-986` `SfxEntry`s, `+64` `STRICT_SPELL_OK` types):**
   - Blocked spurious post-apostrophe denominal verbalizations (`*SGK'lenmektesiniz`, `*CHP'leşeceksiniz`) while adding explicit apostrophe Layer-1 anchors (`'da`, `'daki`, `'ndaki`, `'sındaki`, `'ım`, `'ımız`, `'ınız`, `'sız`, `'cı`) into `AfterKi_tails` and `NomCons_*`.
2. **Pass 2 — Participial `-dıklar/-dıkları` & `-acaklar/-acakları` Layer-2 Factoring (`15.0M -> 17.1M` pairs, `+944` `STRICT_SPELL_OK` types, `+437` `100K` Complex words):**
   - Synthesized `PastPart`/`FutPart` plural anchors in `enumerate_fst_l1_anchors` so `AfterLar_*` and `P3Case_*` absorb `>15 B` non-SSO terminal strings (`-lendiklerini`, `-landıklarını`, `-laştırdıklarını`), eliminating `96 B` non-SSO `std::string` allocations while lifting `100K` `>=4`-suffix recall from `95.54%` to **`95.98%`**.
3. **Pass 3 — Per-Stem Homonym-Safe Uncapped Stage-4B Biclique Sharing + `O(R)` `savings >= 2` Tail Pass (`-3,760` `SfxEntry`s, `0`-word accuracy delta):**
   - Replaced the fixed `max_shared_for_ublock = 56` ceiling with exact per-stem `BDict` homonym budget tracking (`<= 236` normal / `<= 180` `NOSUGGEST` flags, keeping `max homonyms = 27 <= 32`) plus a fast `O(R)` exact-signature cleanup pass for any rule group with `(holders - 1) * rules >= 2` (since `SFX` headers cost `0 B` heap while each body rule costs `240 B`).
4. **Pass 4 — Post-Biclique Universal Dead-Block Elimination & `<= 12`-Base-Stem `.dic` Trie Inlining (`-4,307` `SfxEntry`s, `+0.20 pp` `TRSpell10` Top-5):**
   - Moved Stage 4C after residual emission across **all** `compiled_paradigms` (shared + residual), dropping `0`-stem orphaned blocks and inlining all apostrophe-free blocks serving `<= 12` distinct circumflex-normalized base stems (`303` blocks / `8,027` rules) into the zero-heap `.bdic` trie while preserving `FLAG_NEEDAFFIX` and `FLAG_NOSUGGEST`.
5. **Zero-Heap Circumflex & 2023 TDK Alignment (`+0` `SfxEntry`s):**
   - Counting distinct circumflex-normalized base stems in Stage 4C allowed adding `174` live-TDK + `NOSUGGEST` traditional nispet/classical circumflex stem surfaces (`ciddî`, `adlîdir`, `usûl`, `malûllük`, `ahlâkî`, `lâkin`, `ismî`, `ilahî`, `İslâma`) and 2023 TDK 12th Edition stems (`ünvan`, `çibörek`, `akçaarmut`, `yakantop`, `yörük`) with **literally `+0` additional `SfxEntry` objects (`Affix rules` unchanged at `807,536 B`)**.

---

## 5. Step-by-Step Benchmark & `204.8M`-Token Corpus Verification

| Build / Optimization Pass | `.bdic` Size | `SfxEntry`s | `dAnon` Heap | Total RSS | Init Time | `STRICT_SPELL_OK` (`1.39M` types / `198.8M` tok) | `100K` `>=4`-Suffix | `TRSpell10` Top-1 / Top-5 |
| :--- | ---: | ---: | ---: | ---: | ---: | :---: | :---: | :---: |
| **Legacy `tr-TR-4-0.bdic` (2008)** | `9.64 MB` | `20,000` | `+7.33 MiB` | `17.23 MiB` | `114.2 ms` | `66.03%` types / `96.97%` tok | `61.80%` | `63.60%` / `85.20%` |
| **Low-RSS `38.5M` (`2.27 MB`, Depth 3)** | `2.27 MB` | `35,602` | `+8.37 MiB` | `11.05 MiB` | `59.1 ms` | `91.75%` types / `99.80%` Formal | — | `69.73%` / `91.73%` |
| **Scaled `1.61B` (`2.57 MB`, Depth 3)** | `2.57 MB` | `35,725` | `+8.51 MiB` | `11.64 MiB` | `60.9 ms` | `93.84%` types / `99.88%` Formal | `79.27%` | `71.00%` / `93.60%` |
| **Depth 5–6 Baseline (`3.13 MB`)** | `3.13 MB` | `41,219` | `~+9.80 MiB` | `13.17 MiB` | `66.8 ms` | `97.80%` types / `99.91%` Formal | `95.54%` | `71.33%` / `94.93%` |
| **After Memory Passes 1–4 (`3.33 MB`)** | `3.33 MB` | **`32,820`** | **`+7.96 MiB`** | `11.88 MiB` | `45.0 ms` | `97.87%` types / `99.91%` Formal | **`95.98%`** | `71.47%` / `95.13%` |
| **Final v2.0.0 w/ Circumflex & 2023 TDK (`3.36 MB`)** | **`3.36 MB`** | **`32,820`** | **`+7.96 MiB`** | **`11.91 MiB`** | **`47.0 ms`** | **`97.89%` (`1,358,450`) / `99.92%` Formal** | **`95.98%` (`95,976`)** | **`71.40%` / `95.07%`** |
