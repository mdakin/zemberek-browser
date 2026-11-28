# Modern Turkish Spellchecker for Chrome (`tr-TR-5-0.bdic`) — Implementation & Evaluation Report

**Status:** Completed & Verified End-to-End (`2.57 MB` / `2.45 MiB` `1.61B`-Word Leak-Free Corpus-Scaled Low-RSS Build + `RootAttribute::Vulgar` `NOSUGGEST` Guard + `204.8M`-Token Zemberek Java `0.20.1` Cross-Evaluation + Live Chrome 158 Verification)  
**License:** Apache License 2.0 (Zemberek-NLP `RootLexicon` & Morphophonemic Paradigm Compiler)

---

## 1. Executive Summary

Google Chrome currently ships an 18-year-old flat Turkish binary dictionary (`tr-TR-4-0.bdic`, `9,644,083 B` / `9.64 MB`, generated in 2008 from `tr-spell` v0.1). Due to `21,826` unclustered `AF` flag groups (`6.49 MB` alone), `40,000` flat `SFX` lines, a frozen 2007 vocabulary, missing circumflex/proper-noun apostrophe paradigms, and joined `-da/-de/-ki` clitic bugs (`hemde`, `yinede`, `vede`), it falsely underlines modern Turkish text at high rates while letting real orthography errors slip through.

We built a deterministic Rust paradigm compiler (`hunspell-tr/generator`) atop Zemberek-NLP's `68,439`-entry lexicon, morphotactic FST, and leak-free `1.61B`-word formal corpus mining (`mine_corpus.rs`), verified with Chromium's exact C++ `convert_dict` and `BDict` engine (`bdict_reader.cc` + patched `third_party/hunspell`):

- **Size & Memory:** **`2,569,930 B` (`2.57 MB` / `2.45 MiB`)** — **`73.4%` smaller (`3.75x` reduction)** than `tr-TR-4-0.bdic` (`9.64 MB`), **`60.9 ms` init (`4.9x` faster)**, **`+8.87 MiB` `Hunspell` heap RSS delta (`+8.51 MiB` `dAnon` PMF; `11.64 MiB` total `mmap` + heap RSS vs. Legacy's `17.20 MiB` — `32.3%` lower total RAM!)**.
- **Coverage:** **`1,653,831` paradigm–suffix pairs** compressed **`46.3x`** into `37,057` `SFX` lines (`35,725` `SfxEntry` objects across `84` deduplicated Layer-2 + `1,248` biclique-shared Layer-1 blocks, plus `159` low-fanout residual blocks inlined into the zero-heap `.bdic` stem trie across `105,590` stems and `4,275` `AF` groups; `alen <= 8`, `max homonyms = 18 <= 32`, zero `bdict_writer.cc` truncation).
- **204.8M-Token Zemberek Java `0.20.1` Strict Recall (`STRICT_SPELL_OK`):** **`99.88%` on 2025 Formal Turkish (`38.4x` fewer false red underlines than Legacy `95.39%`)**, **`99.83%` overall tokens**, **`93.84%` unique valid types (`1,302,149` vs. Legacy `916,303` = `+385,846` more valid word forms)**, and **`74.68%` Formal `DYNAMIC_RUNTIME` recall**.
- **Precision, Suggestions & Vulgarity Safety:** **`100.00%` (`300 / 300`)** morphophonemic & TDK trap rejection (`0` typo leaks across `565,283` Zemberek-unsolved corpus types), **`100.00%` detection (`135 / 135`) & `98.52%` Top-1 / `100.00%` Top-5** on modern Turkish typos (`8.7 ms/word`), **`71.00%` Top-1 / `93.60%` Top-5** on `TRSpell10` (`n = 1,500`, `+7.40 pp` / `+8.40 pp` over Legacy), and **`NOSUGGEST` vulgarity/profanity gating** (`53` bare + consonant-softened bound stems from `RootAttribute::Vulgar` pass `spell()` when intentionally typed, while never appearing in `suggest()`).

---

## 2. Architecture & Chromium `BDict` Engineering Constraints

1. **Exact `convert_dict` / `BDict` Compliance:**
   - **UTF-8 + `FLAG num` + `AF <= 65,535`:** Uses numeric affix IDs consolidated into `3,069` unique `AF` groups (`95.5 KB` vs. Legacy's `6.49 MB`).
   - **Zero `kMaxAffixesPerWord` Truncation (`bdict_writer.cc:140`):** Chromium silently truncates stems exceeding `32` `AF` IDs (`MAX_AFFIXES_PER_WORD = 32`) and `ScopedHashEntryFactory` caps per-homonym flags at `kMaxAffixLen = 8`. Every `.dic` row uses `alen <= 8`, and every stem uses at most `16` homonym chunks (`<= 32` enforced by compile-time assertion).
   - **Two-Fold `SFX` Biclique Factorization + Low-Fanout Trie Inlining:** Hunspell allows at most two sequential suffix applications (`Stem + SFX_1 + SFX_2`), while `HUNSPELL_CHROME_CLIENT` allocates `240 B` of private C++ heap per `SFX` rule vs. `0 B` of heap for `.bdic` `mmap` stem-trie entries. Common outer tails (`76` deduplicated Layer-2 blocks) and multi-round greedy biclique shared Layer-1 blocks eliminate duplicate `SFX` rules, while residual blocks serving `<= 5` lowercase stems (`164` blocks / `4,933` rules) are inlined directly into the zero-heap `.bdic` prefix trie.
   - **Unanchored `REP` + Turkish `MAP` / `TRY`:** Chromium's `bdict_reader.cc` strips `^`/`$` anchors subtly unless properly ordered; `tr-TR.aff` uses clean Turkish confusion `REP` pairs (`yalnış -> yanlış`, `herkez -> herkes`, `birşey -> bir şey`, `-ıcak -> -acak`), Turkish diacritic `MAP` classes (`cç`, `gğ`, `ıiİI`, `oö`, `sş`, `uü`, `aâ`, `uû`), and full `TRY` ordering including `g`/`j`/`w`/`x`/`q`.
2. **Morphophonemic & Orthographic Fidelity:**
   - **Bound Stem Allomorphs (`NEEDAFFIX`):** Models consonant softening (`kitap -> kitab+NEEDAFFIX`, `metot -> metod+NEEDAFFIX`, `standart -> standard+NEEDAFFIX`), vowel drop (`ağız -> ağz+NEEDAFFIX`, `burun -> burn+NEEDAFFIX`, while preserving legal/idiomatic `buruna`), aorist/progressive vowel narrowing (`başla -> başlı+NEEDAFFIX`), and `su -> suy+NEEDAFFIX`.
   - **Circumflex & Legal/Classical Forms:** Preserves `resmî`, `adlî`, `ilmî`, `hâlâ`, `kâr`, `re'sen`, `ti'ye`, `elebaşılık`, and circumflex-triggered front vowel harmony (`saat -> saatler`, `alkol -> alkolü`, `kalp -> kalbi`).
   - **ALL-CAPS Turkish Dotted `İ` Workaround & `RootAttribute::Vulgar` `NOSUGGEST` Guard:** Emits `NOSUGGEST` (`65002`) on ALL-CAPS stems starting with `İ` (`İSTANBUL`, `İZMİR`, `İBB`) to bypass Hunspell's locale-agnostic `mkallcap` (`İ -> I` bug in Chromium), and marks all `53` `RootAttribute::Vulgar` / explicit profanity bare and consonant-softened bound stems (`NEEDAFFIX + NOSUGGEST`) so intentionally written vulgar words are not red-underlined while near-miss typos (`tasak -> atsak, takas, yasak`, `gotun -> botun, otun, notun`) never suggest profanity.
3. **Chromium Proper-Noun Policy & Three-Tier Coverage:**
   - Auditing `spellcheck_worditerator.cc:188`, `spellcheck_language.cc:88–112`, `spellcheck.cc:352–356`, and `hunspell.cxx:617–780` confirmed Chrome grants **zero special leniency** to `INITCAP`, `CamelCase`, `ALLCAPS`, or alphanumeric tokens (`5G`, `G20`, `B12`); only pure numbers (`2026`, `3.14`) are skipped. Even bilingual `[tr-TR, en-US]` profiles fail on Turkish apostrophe inflections (`Washington'da`, `WhatsApp'tan`, `5G'ye`) unless `tr-TR` models them.
   - **Tier 1 (Turkish Gazetteer & Public Acronyms):** All `27,813` `locations-tr.dict` and `4,391` `person-names.dict` entries in both circumflex (`Şehitkâmil`, `Kâğıthane`, `Hakkâri`) and modern plain orthography (`Şehitkamil`, `Kağıthane`, `Hakkari`), plus public acronyms (`TSİ`, `DMM`, `MESEM`, `JASAT`, `HAVELSAN`, `BAYKAR`, `TÜSEB`, `MAPEG`, `TİHEK`) and titles (`Dr`, `Prof`, `Doç`, `Av`, `Uzm`, `Öğr`).
   - **Tier 2 (`q/w/x` Unlocked Strictly on `ProperNoun`/`Abbreviation` Minus English Stopwords):** Covers `Washington'da`, `Windows'ta`, `Linux'ta`, `Netflix'in`, `WhatsApp'ta`, `YouTube'da`, `DeepSeek`, `X'te` while keeping `q/w/x` blocked on lowercase common stems and filtering capitalized English stopwords (`The`, `New`, `World`, `News`, `Show`, `My`, `All`, `One`, `Off`).
   - **Tier 3 (Alphanumeric Codes & Numerals):** Covers `0..=2100` (`2026'da`, `100'üncü`) plus standard alphanumeric codes (`5G`, `4G`, `3G`, `G20`, `G7`, `B12`, `F1`, `U19`, `U21`, `CO2`, `A4`, `D100`, `TV8`, `3D`, `4K`, `MP3`, `MP4`) with Turkish phonetic apostrophe suffixes (`5G'ye`, `G20'de`).

---

## 3. Benchmark Suite (`tr-TR-4-0.bdic` vs. `tr-TR-5-0.bdic`)

| Metric | Legacy 2008 `tr-TR-4-0.bdic` | Low-RSS (`38.5M` Corpus, `2.27 MB`) | **Final `1.61B`-Word Scaled (`2.57 MB`)** | Improvement (Final vs. Legacy) |
| :--- | ---: | ---: | ---: | :--- |
| **Compiled `.bdic` Size** | `9,644,083 B` (`9.64 MB` / `9.20 MiB`) | `2,274,906 B` (`2.27 MB`) | **`2,569,930 B` (`2.57 MB` / `2.45 MiB`)** | **73.4% smaller (`3.75x` reduction)** |
| **`AF` Flag-Group Section** | `6,487,281 B` (`21,826` groups) | `95,478 B` (`3,069` groups) | **`136,504 B` (`4,275` groups, `homonyms <= 18`)** | **97.90% smaller (`0` truncation)** |
| **Affix Rules (`SFX`) Section** | `769,555 B` (`40,000` lines / `20k` rules) | `824,235 B` (`35,602` rules = `42.1x`) | **`828,546 B` (`37,057` lines / `35,725` rules = `46.3x`)** | **Covers `1,653,831` paradigm-suffix pairs** |
| **Stem Prefix Trie (`.dic`)** | `2,387,092 B` (`244,473` stems) | `1,350,122 B` (`88,257` stems) | **`1,594,620 B` (`105,590` stems w/ `1.61B` proper/OOV)** | **33.2% smaller zero-heap `mmap` trie** |
| **`Hunspell` Init / RSS Delta** | `298 ms` / `+13.3 MiB` *(`17.20 MiB` tot)* | `59.1 ms` / `+8.84 MiB` (`11.05 MiB` tot) | **`60.9 ms` / `+8.87 MiB` (`11.64 MiB` total RSS)** | **`4.9x` faster init & `32.3%` lower total RSS** |
| **Mevzuat 2025 Legislation (`30,000` tokens)** | `97.19%` (`2.81%` FP) | `99.82%` (`29,947 / 30,000`) | **`99.85%` (`29,955 / 30,000`, `0.15%` FP)** | **`18.7x` fewer false red underlines (`10.5 us/w`)** |
| **2025–2026 Held-Out Types (`25,000` types)** | `94.24%` (`5.76%` FP) | `99.80%` (`24,950 / 25,000`) | **`99.81%` (`24,953 / 25,000`, `0.19%` FP)** | **`30.6x` fewer false red underlines (`13.2 us/w`)** |
| **2010–2026 Modern & Proper (`221` items)** | `57.47%` (`42.53%` FP) | `100.00%` (`221 / 221`) | **`100.00%` (`221 / 221`, `0.00%` FP)** | **`+42.53 pp` (`221 / 221` accepted)** |
| **Morphophonemic & TDK Traps (`300` traps)** | `97.33%` (`292 / 300`) | `100.00%` (`300 / 300`) | **`100.00%` (`300 / 300` rejected)** | **`100%` true-negative rejection (`0` leaks)** |
| **Real-World Modern Typos (`n = 135`)** | `46.67%` Top-1 / `72.59%` Top-5 | `98.52%` / `100.00%` *(134/135 det)* | **`98.52%` Top-1 / `100.00%` Top-5 (`135 / 135` det)** | **`100%` detected & `2.11x` Top-1 (`8.7 ms/w`)** |
| **TRSpell10 Noisy Web Benchmark (`n = 1,500`)** | `63.60%` Top-1 / `85.20%` Top-5 | `69.73%` / `91.73%` *(97.67% det)* | **`71.00%` Top-1 / `93.60%` Top-5 (`97.93%` det)** | **`+7.40 pp` Top-1 & `+8.40 pp` Top-5** |

---

## 4. Large-Scale `204.8M`-Token Zemberek Java `0.20.1` Cross-Evaluation

We ran `ZemberekJavaCorpusEval` (Zemberek Java `0.20.1` `TurkishMorphology` + strict `TurkishSpellChecker`) across **1.63 GB (`204,770,819` running tokens | `2,172,106` unique surface words)** of **100% raw, unfiltered, held-out corpora** locked in `~/data/turkish/eval_vault/`:
- **Formal (`101,202,960` tokens):** `eval_vault/formal_2025/wmt_news_2025.txt` (`816 MB`) + `mevzuat_2025_clean.txt` (`32 MB`)
- **Noisy Forum (`103,567,859` tokens):** `eval_vault/noisy_forum_eval/www.kizlarsoruyor.com.txt` (`620 MB`) + `hukuki-net.txt` (`158 MB`)

Every unique word was partitioned into **List 1 (Zemberek-Solved: `1,606,823` types | `202,277,019` tokens)** and **List 2 (Zemberek-Unsolved: `565,283` types | `2,493,800` tokens)** and checked through Chromium's exact C++ `HunspellEngine` against both `tr-TR-5-0.bdic` and `tr-TR-4-0.bdic`:

| Zemberek Java `0.20.1` Bucket | Unique Types | Running Tokens | **New `tr-TR-5-0.bdic` (`2.57 MB`) Accepted** | **Legacy `tr-TR-4-0.bdic` (`9.64 MB`) Accepted** | Key Takeaway |
| :--- | ---: | ---: | ---: | ---: | :--- |
| **List 1 (All Zemberek-Solved)** | `1,606,823` | `202,277,019` | **`98.97%` tokens** (**`99.42%` Formal** / **`84.82%` types**) | `95.43%` tokens (`93.95%` Formal / `57.42%` types) | **`+27.40 pp` (`+440,304`) more solved types** |
| **↳ 1A. `STRICT_SPELL_OK` (Gold Standard)** | `1,387,662` | `198,780,445` | **`99.83%` tokens** (**`99.88%` Formal** / **`93.84%` types**) | `96.97%` tokens (`95.39%` Formal / `66.03%` types) | **`38.4x` fewer Formal false underlines (`+385,846` types)** |
| **↳ 1B. `CASE_OR_APOS_ONLY`** | `104,969` | `2,260,931` | `40.37%` tokens (`22.08%` Forum / `20.21%` types) | `11.18%` tokens (`6.97%` Forum / `4.96%` types) | Rejects `77.9%` of forum casing/apostrophe errors |
| **↳ 1C. `EXT_OR_INFORMAL`** | `22,126` | `670,023` | **`94.22%` Formal** / **`48.08%` Forum** (`51.9%` rej) | `3.21%` Formal / `2.64%` Forum | Accepts `Dışişleri`/`çevrimiçi`; rejects `birşey`/`herşey`/`orjinal` |
| **↳ 1D. `DYNAMIC_RUNTIME`** | `92,066` | `565,620` | **`71.25%` tokens** (**`74.68%` Formal** / **`25.23%` types**) | `1.01%` tokens (`1.08%` Formal / `0.36%` types) | `1.61B`-word proper/acronym/numeral stems cover `74.7%` Formal! |
| **List 2 (All Zemberek-Unsolved)** | `565,283` | `2,493,800` | **`1.09%` Forum tok** (`0` typo leaks; valid modern names/legal) | `2.47%` Forum tok (`2,971` types w/ `-da/-de` bug) | **`2.27x` lower Forum unsolved accept rate & `0` typo leaks** |

### Key Cross-Evaluation Findings
- **Strict `TurkishSpellChecker` Token Agreement:** **`99.06%`** (`tr-TR-5-0.bdic`) vs. **`96.89%`** (`tr-TR-4-0.bdic` — `3.3x` lower disagreement across `204.8M` tokens).
- **Raw 2-List Agreement (`Solved=Accept`, `Unsolved=Reject`):** **`98.88%` tokens / `88.30%` unique types** (`tr-TR-5-0.bdic`) vs. **`95.46%` tokens / `68.36%` unique types** (`tr-TR-4-0.bdic` — **`+19.94 pp` unique-type gain**).
- **Legacy `tr-TR-4-0.bdic` Defect Uncovered on List 2:** Chrome's 2008 dictionary falsely accepted `2,971` Zemberek-unsolved words (`26,073` forum tokens), including joined `-da/-de/-ki` conjunction errors (`hemde`, `yinede`, `vede`, `değilde`, `onuda`, `sizinde`, `illede`, `elbetteki`) and asciified typos (`kisi`, `cıktı`, `basladı`). `tr-TR-5-0.bdic` rejected **100%** of those errors; List-2 items accepted by `tr-TR-5-0.bdic` are validated modern names, legal compounds, and acronyms (`Elon`, `5G`, `adlî`, `re'sen`, `mirasbırakan`, `mercii`, `BK`, `KMK`, `JASAT`, `Özvar`).

---

## 5. Memory & RSS Footprint Analysis (`mmap` vs. `AffixMgr` C++ Heap)

Full root-cause investigation, Pareto trade-off sweep, and `1.61B`-word corpus-scaling results are documented in [`RSS_OPTIMIZATION_REPORT.md`](https://github.com/mdakin/zemberek-browser/blob/main/hunspell-tr/RSS_OPTIMIZATION_REPORT.md).

### Why Initial 2-Fold Builds Had Higher Heap RSS — and How `tr-TR-5-0.bdic` Eliminated It Losslessly

Chromium's `HUNSPELL_CHROME_CLIENT` (`bdict_reader.cc` + `hashmgr.cxx` + `affixmgr.cxx`) treats stems and suffix rules asymmetrically:
1. **`.dic` Stems Cost `0 Bytes` of C++ Heap (`Shared_Clean` `mmap`):** All `.bdic` stem-trie pages stay in read-only `mmap` shared across Chrome renderer processes; `EmptyHentryCache()` clears transient `hentry` lookups before every `spell()`/`suggest()` call (`0 B` steady-state heap). Adding `+17,353` `1.61B`-word proper/acronym/OOV stems increased `dAnon` C++ heap by just **`+0.14 MiB`**!
2. **`.aff` `SFX` Rules Cost `240 Bytes/Rule` of Per-Renderer Private Heap:** Every `SFX` rule is eagerly parsed into `new SfxEntry` (`224 B` object + `16 B` glibc chunk header = `240 B` in `Private_Dirty` RAM, counting toward `Memory.Renderer.PrivateMemoryFootprint`).
3. **Three Lossless Compiler Passes (`Stage 4.0` + `Stage 4B` + `Stage 4C`):** Deduplicating `84` Layer-2 blocks (`Stage 4.0`), lifting Stage-4B greedy biclique sharing to `<= 56` flags (`1,248` Layer-1 blocks, `max homonyms = 18 <= 32`), and inlining `159` residual blocks serving `<= 5` lowercase stems (`6,328` rules) into the zero-heap `.bdic` stem trie (`Stage 4C`) compressed `1,653,831` paradigm-suffix pairs **`46.3x`** into **`35,725` `SfxEntry` objects** (`-60.3%` vs. `90,088`), cutting `Hunspell` heap RSS delta by **`58.6%`** (`+21.44 MiB` -> **`+8.87 MiB`**) and total single-process RSS to **`11.64 MiB` (`32.3%` lower than Legacy `17.20 MiB`)**.

| `/proc/self/smaps_rollup` & `mallinfo2` Metric | Legacy 2008 `tr-TR-4-0.bdic` (`9.64 MB`) | Initial 2-Fold Capped (`2.85 MB`) | Low-RSS `38.5M` (`2.27 MB`) | **Final `1.61B`-Scaled `tr-TR-5-0.bdic` (`2.57 MB`)** |
| :--- | ---: | ---: | ---: | ---: |
| **Faulted `.bdic` `mmap` (`Shared_Clean`)** | `+9.51 MiB` (`9.64 MB`) | `+2.95 MiB` (`2.85 MB`) | `+2.42 MiB` (`2.27 MB`) | **`+2.77 MiB` (`2.57 MB`, `-70.9%` vs. Legacy)** |
| **`SfxEntry` Heap Objects (`240 B/rule`)** | `20,000` (`4.58 MiB`) | `90,088` (`20.62 MiB`) | `35,602` (`8.15 MiB`) | **`35,725` (`8.18 MiB`, `46.3x` compression)** |
| **`HashMgr::aliasf` (`AF` Flag Arena)** | `21,826` AFs (`~2.80 MiB`, pre-arena `+13.3 MiB`) | `1,229` AFs (`~0.03 MiB`) | `3,069` AFs (`~0.09 MiB`) | **`4,275` AFs (`~0.13 MiB`, `-95.4%` vs. Legacy)** |
| **`mallinfo2().uordblks` Allocated Heap** | `+7.18 MiB` | `+20.99 MiB` | `+8.47 MiB` | **`+8.51 MiB` (`+0.00 MiB` post-traffic)** |
| **Per-Renderer Anonymous Heap (`dAnon` / PMF)** | `+7.33 MiB` | `+20.90 MiB` | `+8.37 MiB` | **`+8.51 MiB` (`-59.3%` vs. `2.85 MB`)** |
| **`bdict_tool` Init Heap RSS Delta** | `+7.69 MiB` *(`+13.3 MiB` historical)* | `+21.44 MiB` (`+21,952 KiB`) | `+8.84 MiB` (`+9,052 KiB`) | **`+8.87 MiB` (`+9,084 KiB`, `-58.6%`)** |
| **Total Single-Process RSS (`mmap` + Heap)** | `17.20 MiB` *(`22.5 MiB` historical)* | `24.14 MiB` | `11.05 MiB` | **`11.64 MiB` (`-32.3%` < Legacy!)** |

---

## 6. Testing Locally in Google Chrome (Linux / macOS / Windows)

Stock Google Chrome (prior to landing the `-4-0` -> `-5-0` version bump in Chromium's `components/spellcheck/common/spellcheck_common.cc`) looks up `tr-TR-4-0.bdic` in Chrome's `Dictionaries` directory. When `tr-TR-4-0.bdic` already exists locally and passes `BDict::Verify()` MD5 validation, Chrome `mmap`s it directly and **does not** overwrite it from Google's CDN.

1. **Copy `tr-TR-5-0.bdic` to Chrome's `Dictionaries` directory as `tr-TR-4-0.bdic`:**
   - **Linux:** `~/.config/google-chrome/Dictionaries/tr-TR-4-0.bdic`
   - **macOS:** `~/Library/Application Support/Google/Chrome/Dictionaries/tr-TR-4-0.bdic` *(note: macOS Chrome uses NSSpellChecker by default unless Hunspell is enabled; Linux, Windows, and ChromeOS use `.bdic` directly)*
   - **Windows:** `%LOCALAPPDATA%\Google\Chrome\User Data\Dictionaries\tr-TR-4-0.bdic`
2. **Enable Turkish Spellcheck in Chrome (works with any Chrome UI language, including English):**
   - Open `chrome://settings/languages`.
   - Under **Spell check**, select **Basic spell check** (*Enhanced spell check* sends text to Google's cloud service instead of local `.bdic` files).
   - Add **Turkish** (if not listed) and toggle **Turkish** **ON** alongside English or any other active languages.
3. **Quick Sanity Test:**
   - **Valid (0 red underlines):** `farkındalık sürdürülebilirlik çevrimiçi resmî Şehitkamil'de WhatsApp'tan 5G'ye Türkiye'yi`
   - **Misspelled (red underlines + right-click suggestions):** `yalnış herkez kitablar sokakda gidicem hemde`

---

## 7. Upstream Chromium Integration Checklist (When Ready)

1. **`chromium/deps/hunspell_dictionaries.git`:**
   - Add `tr-TR-5-0.bdic`, `tr-TR.aff`, `tr-TR.dic`, `README_tr.txt`, and update `README.chromium` (Apache 2.0 license, upstream Zemberek-NLP generator reference).
2. **`chromium/src.git`:**
   - Roll `DEPS` `src/third_party/hunspell_dictionaries` hash.
   - Update `components/spellcheck/common/spellcheck_common.cc` (`{"tr-TR", "-4-0"}` -> `{"tr-TR", "-5-0"}`) so all Chrome clients automatically fetch `tr-TR-5-0.bdic` from Google's CDN on next launch.
