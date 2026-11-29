# Modern Turkish Spellchecker for Chrome (`tr-TR-5-0.bdic`) — Implementation & Evaluation Report

**Status:** Completed & Verified End-to-End (`v2.0.0` — `3,357,563 B` / `3.36 MB` / `3.20 MiB`, 5–6 Morpheme 2-Fold FST Horizon + `1.61B`-Word Leak-Free Corpus Scaling + 4-Pass Zero-Loss RSS Optimization + Live-TDK Circumflex & 2023 12th Ed. Sync + `RootAttribute::Vulgar` `NOSUGGEST` Guard + Live Chrome 158 Verification)  
**License:** Apache License 2.0 (Zemberek-NLP `RootLexicon` & Morphophonemic Paradigm Compiler)

---

## 1. Executive Summary

Google Chrome currently ships an 18-year-old flat Turkish binary dictionary (`tr-TR-4-0.bdic`, `9,644,083 B` / `9.64 MB`, generated in 2008 from `tr-spell` v0.1). Due to `21,826` unclustered `AF` flag groups (`6.49 MB` alone), `40,000` flat `SFX` lines, a frozen pre-2008 vocabulary, missing circumflex/proper-noun apostrophe paradigms, limited suffix depth, and joined `-da/-de/-ki` clitic bugs (`hemde`, `yinede`, `vede`), it falsely underlines modern and complex agglutinative Turkish text at high rates while letting real orthography errors slip through.

We built a deterministic Rust paradigm compiler (`hunspell-tr/generator`) atop Zemberek-NLP's `68,439`-entry lexicon, materialized morphotactic FST (5–6 morpheme horizon), and leak-free `1.61B`-word formal corpus mining (`mine_corpus.rs`), verified directly with Chromium's exact C++ `convert_dict` and `HUNSPELL_CHROME_CLIENT` `BDict` engine (`bdict_reader.cc` + `third_party/hunspell`):

- **Size & Memory:** **`3,357,563 B` (`3.36 MB` / `3.20 MiB`)** — **`65.2%` smaller (`2.87×` reduction)** than `tr-TR-4-0.bdic` (`9.64 MB`), **`47.0 ms` init (`2.4×` faster than post-arena Legacy `114.2 ms` / `6.3×` faster than historical `298 ms`)**, **`+7.96 MiB` `dAnon` per-renderer private heap (`+8,596 KiB` RSS delta; `11.91 MiB` total Cold→Ready `mmap` + heap RSS vs. Legacy's `17.23 MiB` — `30.9%` lower total RAM!)**.
- **5–6 Morpheme Agglutinative Coverage:** **`17,103,577` paradigm–suffix pairs** compressed **`521.1×`** into `34,311` `SFX` lines (**`32,820` `SfxEntry` objects** across `106` deduplicated Layer-2 + `1,385` per-stem homonym-safe biclique Layer-1 blocks, plus `303` low-fanout `<=12`-stem blocks / `8,027` rules inlined into the zero-heap `.bdic` stem trie across `143,807` stems and `5,971` `AF` groups; `alen <= 8`, `max homonyms = 27 <= 32`, zero `bdict_writer.cc` truncation).
- **Complex `>=4`-Suffix Benchmark (`100,000` Held-Out Words):** **`95.98%` (`95,976 / 100,000`)** vs. Legacy `tr-TR-4-0.bdic`'s `61.80%` (**`+34.18 pp` recall gain** on long multi-suffix Turkish words such as `değiştiremiyordum`, `gerçekleştirmenizde`, `öğrencilerimizdendi`, `kucaklaşmaysa`).
- **204.8M-Token Zemberek Java `0.20.1` Strict Recall (`STRICT_SPELL_OK`):** **`99.92%` on 2025 Formal Turkish (`55×` fewer false red underlines than Legacy `95.39%`)**, **`99.90%` overall tokens**, **`97.89%` unique valid types (`1,358,450` vs. Legacy `916,303` = `+442,147` more valid word forms)**, and **`80.09%` Formal `DYNAMIC_RUNTIME` recall**.
- **Precision, Suggestions, Circumflex Policy & Vulgarity Safety:** **`100.00%` (`300 / 300`)** morphophonemic & TDK trap rejection, **`100.00%` detection (`135 / 135`) & `98.52%` Top-1 / `100.00%` Top-5** on modern Turkish typos, **`71.40%` Top-1 / `95.07%` Top-5** on `TRSpell10` (`n = 1,500`, **`+7.80 pp` / `+9.87 pp` over Legacy**), **"Accept Traditional, Suggest Modern" circumflex policy** (`576` pre-2005 obsolete TDK circumflexes + `165` traditional nispet/classical stems accepted via `NOSUGGEST` at `+0 B` heap while keeping `~530+` live-TDK official circumflexes suggestible), July 2023 TDK 12th Edition sync (`ünvan`, `çibörek`, `akçaarmut`, `yakantop`, `yörük`), and **`NOSUGGEST` vulgarity/profanity gating** (`53` bare + softened bound stems).

---

## 2. Architecture & Chromium `BDict` Engineering Constraints

1. **Exact `convert_dict` / `BDict` Compliance:**
   - **UTF-8 + `FLAG num` + `AF <= 65,535`:** Uses numeric affix IDs consolidated into `5,971` unique `AF` groups (`203.3 KB` vs. Legacy's `6.49 MB`).
   - **Zero `kMaxAffixesPerWord` Truncation (`bdict_writer.cc:140`):** Chromium silently truncates stems exceeding `32` `AF` IDs (`MAX_AFFIXES_PER_WORD = 32`) and `ScopedHashEntryFactory` caps per-homonym flags at `kMaxAffixLen = 8` (`7` for free `NOSUGGEST` rows, `6` for bound `NEEDAFFIX + NOSUGGEST` rows). Stage 4B tracks exact per-stem flag budgets (`<= 236` normal / `<= 180` `NOSUGGEST`), keeping `max homonyms = 27 <= 32` enforced by compile-time assertion.
   - **Two-Fold `SFX` FST Factorization (5–6 Morpheme Horizon) + Universal Low-Fanout Trie Inlining:** Hunspell allows two sequential suffix applications (`Stem + SFX_1 + SFX_2`), while `HUNSPELL_CHROME_CLIENT` allocates `240 B` of private C++ heap per `SFX` rule vs. `0 B` of heap for `.bdic` `mmap` stem-trie entries. Combining `74` FST-verified Layer-2 outer-tail families (`106` deduplicated sub-blocks covering nominal plural/possessive/case/copula, verbal participial `-dıklar/-dıkları` & `-acaklar/-acakları`, progressive/future/conditional/past chains, and apostrophe tails), uncapped per-stem Stage-4B biclique sharing (`savings >= 2`), and post-biclique Stage-4C `.dic` trie inlining for all blocks serving `<= 12` base stems (`303` blocks / `8,027` rules) compresses `17.1M` paradigm–suffix pairs **`521.1×`** into **`32,820` `SfxEntry` objects**.
   - **Unanchored `REP` + Turkish `MAP` / `TRY` / `WORDCHARS`:** Includes `1,072` Turkish split, morphophonemic, harmony-expanded (`meyvasına -> meyvesine`, `acentasında -> acentesinde`), and train-mined confusion `REP` pairs; Turkish diacritic `MAP` classes (`iıİIîÎ`, `sşSŞ`, `gğGĞ`, `cçCÇ`, `oöOÖ`, `uüUÜûÛ`, `aâAÂ`); curly-apostrophe `ICONV` normalization (`’`, `‘`, `ʼ` -> `'`); and `.` in `WORDCHARS` with `NOSUGGEST` bare domain segments (`com`, `gov`, `edu`, `tr`, `io`, `ai`, `app`) so domain tokens (`Enpara.com`, `Türkiye.gov.tr`) pass `IsValidContraction` without polluting suggestions.
2. **Morphophonemic & Orthographic Fidelity:**
   - **Bound Stem Allomorphs (`NEEDAFFIX`):** Models consonant softening (`kitap -> kitab+NEEDAFFIX`, `metot -> metod+NEEDAFFIX`, `standart -> standard+NEEDAFFIX`), vowel drop (`ağız -> ağz+NEEDAFFIX`, `burun -> burn+NEEDAFFIX`, `havil -> havl+NEEDAFFIX` for `havlinde`), aorist/progressive vowel narrowing (`başla -> başlı+NEEDAFFIX`, `de -> di+NEEDAFFIX`, `ye -> yi+NEEDAFFIX`), and `su -> suy+NEEDAFFIX`.
   - **Three-Tier Circumflex (`â`, `î`, `û`) & 2023–2026 TDK Orthography ("Accept Traditional, Suggest Modern"):**
     - *Tier 1 (Plain Modern Stems):* Normal suggestible stems (`ciddi`, `adli`, `reklam`, `usul`, `kağıt`, `resmi`, `hala`, `kar`, `ünvan`, `unvan`).
     - *Tier 2 (Official Live-TDK `sozluk.gov.tr` Circumflexes — Suggestible):* Preserves all `~530+` current TDK circumflex lemmas including possessive-colliding front-vowel nispet `-î` adjectives (`resmî`, `gayriresmî`, `millî`, `askerî`, `dinî`, `ilmî`, `tarihî`, `edebî`, `merkezî`, `keyfî`, `şeklî`, `fikrî`, `kalbî`, `cinsî`, `fennî`, `hissî`, `zihnî`, `fiilî`, `nefsî`, `nakdî`, `naklî`, `bedenî`, `beşerî`, `cebrî`, `daimî`, `ismî`, `cismî`, `zatî`, `ilahî`) and palatalized `g/k` / minimal-pair stems (`hükûmet`, `hâlâ`, `kâr`, `hâkim`, `dâhil`, `hâlihazır`, `imkân`, `mekân`, `zekâ`, `kâğıt`, `hikâye`, `dükkân`, `rüzgâr`, `mahkûm`, `şikâyet`).
     - *Tier 3 (Pre-2005 Obsolete & Classical Circumflex Stems — `FLAG_NOSUGGEST` at `+0 B` Heap):* Marks `576` `tdk-obsolete.dict` stems (`reklâm`, `klâsik`, `siyasî`, `kanunî`, `gayriciddî`, `adalî`, etc.) and `165` missing nispet/classical/partial-subset stems (`ciddî`, `ciddîdir`, `adlîdir`, `usûl`, `malûllük`/`malûllüğü`, `ahlâkî`, `lâkin`, `selâm`, `tâkip`/`tâkibi`, `plân`, `pekâla`, `İslâmî`) with `NOSUGGEST` (`65002`) while enabling unquoted noun inflections on `RootAttribute::NoQuote` proper nouns (`İslâma`, `İslâmcılık`, `Sünnîler`, `Musevîler`, `Şiîler`) and keeping suffix/Mojibake/native-word circumflexes (`*kitâp`, `*gelîyor`, `*kitabâ`, `hâla`/`halâ`) strictly rejected.
   - **ALL-CAPS Turkish Dotted `İ` Workaround & `RootAttribute::Vulgar` `NOSUGGEST` Guard:** Emits `NOSUGGEST` on ALL-CAPS stems starting with `İ` (`İSTANBUL`, `İZMİR`, `İBB`) to bypass Hunspell's locale-agnostic `mkallcap`, and marks all `53` `RootAttribute::Vulgar` bare/bound stems with `NOSUGGEST` (`0` vulgar suggestions on near-miss typos).
3. **Chromium Proper-Noun Policy & Three-Tier Coverage:**
   - **Tier 1 (Turkish Gazetteer & Public Acronyms):** All `27,813` `locations-tr.dict` and `4,393` `person-names.dict` entries in both circumflex and plain orthography (`Şehitkâmil`/`Şehitkamil`, `Hakkâri`/`Hakkari`), `1.61B`-word mined Turkish proper nouns/surnames (`Enpara'dan`, `Tüpraş`), public acronyms (`SGK'lı`, `CHP'li`, `TL'lik`, `TSİ`, `DMM`, `MESEM`, `JASAT`, `HAVELSAN`, `BAYKAR`, `TÜSEB`, `MAPEG`), and titles (`Dr`, `Prof`, `Doç`, `Av`).
   - **Tier 2 (`q/w/x` Unlocked Strictly on `ProperNoun`/`Abbreviation` Minus English Stopwords):** Covers `Washington'da`, `Windows'ta`, `Linux'ta`, `Netflix'in`, `WhatsApp'ta`, `YouTube'da`, `DeepSeek`, `X'te` while keeping `q/w/x` blocked on lowercase common stems.
   - **Tier 3 (Alphanumeric Codes & Numerals):** Covers `0..=2100` (`2026'da`, `100'üncü`, `0'lık`) plus Turkish-pronounced alphanumeric codes (`5G'ye`, `PS4'ün`, `T24'ün`, `G20'de`, `B12`, `F16`, `CO2`, `A4`, `D100`, `MP3`, `MP4`).

---

## 3. Benchmark Suite (`tr-TR-4-0.bdic` vs. `tr-TR-5-0.bdic` v2.0.0)

| Metric | Legacy 2008 `tr-TR-4-0.bdic` | Depth-3 Scaled (`2.57 MB`) | **Final v2.0.0 (`3.36 MB`, Depth 5–6)** | Improvement (Final vs. Legacy) |
| :--- | ---: | ---: | ---: | :--- |
| **Compiled `.bdic` Size** | `9,644,083 B` (`9.64 MB` / `9.20 MiB`) | `2,569,930 B` (`2.57 MB`) | **`3,357,563 B` (`3.36 MB` / `3.20 MiB`)** | **65.2% smaller (`2.87×` reduction)** |
| **`AF` Flag-Group Section** | `6,487,281 B` (`21,826` groups) | `136,504 B` (`4,275` groups) | **`203,265 B` (`5,971` groups, `homonyms <= 27`)** | **96.9% smaller (`0` truncation)** |
| **Affix Rules (`SFX`) Section** | `769,555 B` (`20,000` `SfxEntry`s) | `828,546 B` (`35,725` `SfxEntry`s) | **`807,536 B` (`34,311` lines / `32,820` `SfxEntry`s)** | **`521.1×` compression (`17.1M` pairs)** |
| **Stem Prefix Trie (`.dic`)** | `2,387,092 B` (`244,473` stems) | `1,594,620 B` (`105,590` stems) | **`2,326,844 B` (`143,807` stems, `0 B` heap)** | **Zero-heap shared `mmap` trie** |
| **`Hunspell` Init / Total RSS** | `114.2 ms` *(298 ms)* / `17.23 MiB` | `60.9 ms` / `11.64 MiB` (`+8.51 MiB` `dAnon`) | **`47.0 ms` / `11.91 MiB` (`+7.96 MiB` `dAnon`)** | **`2.4×` faster init & `30.9%` lower RSS** |
| **Mevzuat 2025 Legislation (`30,000`)** | `97.19%` (`2.81%` FP) | `99.85%` (`29,955 / 30,000`) | **`99.87%` (`29,961 / 30,000`, `0.13%` FP)** | **`21.6×` fewer false underlines (`8.9 µs/w`)** |
| **2025–2026 Held-Out Types (`25,000`)** | `94.24%` (`5.76%` FP) | `99.81%` (`24,953 / 25,000`) | **`99.84%` (`24,959 / 25,000`, `0.16%` FP)** | **`35.1×` fewer false underlines (`11.2 µs/w`)** |
| **Complex `>=4`-Suffix Words (`100,000`)** | `61.80%` (`61,804 / 100,000`) | `79.27%` (`79,274 / 100,000`) | **`95.98%` (`95,976 / 100,000`, `27.6 µs/w`)** | **`+34.18 pp` (`+34,172` complex words)** |
| **2010–2026 Modern & Proper (`221`)** | `57.47%` (`42.53%` FP) | `100.00%` (`221 / 221`) | **`100.00%` (`221 / 221`, `0.00%` FP)** | **`+42.53 pp` (`221 / 221` accepted)** |
| **Morphophonemic & TDK Traps (`300`)** | `97.33%` (`292 / 300`) | `100.00%` (`300 / 300`) | **`100.00%` (`300 / 300` rejected)** | **`100%` true-negative rejection (`0` leaks)** |
| **Real-World Modern Typos (`n = 135`)** | `46.67%` Top-1 / `72.59%` Top-5 | `98.52%` / `100.00%` | **`98.52%` Top-1 / `100.00%` Top-5 (`135 / 135`)** | **`100%` detected & `2.11×` Top-1** |
| **TRSpell10 Noisy Web (`n = 1,500`)** | `63.60%` Top-1 / `85.20%` Top-5 | `71.00%` / `93.60%` | **`71.40%` Top-1 / `95.07%` Top-5** | **`+7.80 pp` Top-1 & `+9.87 pp` Top-5** |

---

## 4. Large-Scale `204.8M`-Token Zemberek Java `0.20.1` Cross-Evaluation

Evaluated across **1.63 GB (`204,770,819` running tokens | `2,172,106` unique surface words)** of strictly held-out corpora (`eval_vault/formal_2025` `101.2M` tokens + `eval_vault/noisy_forum_eval` `103.6M` tokens) via Chromium's exact C++ `HUNSPELL_CHROME_CLIENT`:

| Zemberek Java `0.20.1` Bucket | Unique Types | Running Tokens | **New `tr-TR-5-0.bdic` (`3.36 MB`) Accepted** | **Legacy `tr-TR-4-0.bdic` (`9.64 MB`) Accepted** | Key Takeaway |
| :--- | ---: | ---: | ---: | ---: | :--- |
| **List 1 (All Zemberek-Solved)** | `1,606,823` | `202,277,019` | **`99.07%` tokens** (**`99.49%` Formal** / **`89.07%` types**) | `95.43%` tokens (`93.95%` Formal / `57.42%` types) | **`+31.65 pp` (`+508,675`) more solved types** |
| **↳ 1A. `STRICT_SPELL_OK` (Gold Standard)** | `1,387,662` | `198,780,445` | **`99.90%` tokens** (**`99.92%` Formal** / **`97.89%` types**) | `96.97%` tokens (`95.39%` Formal / `66.03%` types) | **`55×` fewer Formal false underlines (`+442,147` types)** |
| **↳ 1B. `CASE_OR_APOS_ONLY`** | `104,969` | `2,260,931` | `41.52%` tokens (`23.25%` Forum / `21.86%` types) | `11.18%` tokens (`6.97%` Forum / `4.96%` types) | Rejects `76.8%` of forum casing/apostrophe errors |
| **↳ 1C. `EXT_OR_INFORMAL`** | `22,126` | `670,023` | **`94.81%` Formal** / **`46.92%` Forum** (`53.1%` rej) | `3.21%` Formal / `2.64%` Forum | Accepts `Dışişleri`/`makinasına`; rejects `birşey`/`herşey`/`heryerde` |
| **↳ 1D. `DYNAMIC_RUNTIME`** | `92,066` | `565,620` | **`76.17%` tokens** (**`80.09%` Formal** / **`36.32%` types**) | `1.01%` tokens (`1.08%` Formal / `0.36%` types) | Proper/acronym/numeral stems cover `80.1%` Formal! |
| **List 2 (All Zemberek-Unsolved)** | `565,283` | `2,493,800` | `2.79%` Forum tok (valid names, `ünvan`, `adlî`, `usûl`, `ciddî`) | `2.47%` Forum tok (`2,971` types w/ `-da/-de` clitic bug) | **`100%` of Legacy `-da/-de/-ki` clitic bugs eliminated** |

---

## 5. Memory & RSS Footprint Analysis (`mmap` vs. `AffixMgr` C++ Heap)

Full root-cause investigation and step-by-step compiler pass measurements are documented in [`RSS_OPTIMIZATION_REPORT.md`](https://github.com/mdakin/zemberek-browser/blob/main/hunspell-tr/RSS_OPTIMIZATION_REPORT.md).

| `/proc/self/smaps_rollup` & `mallinfo2` Metric | Legacy 2008 `tr-TR-4-0.bdic` (`9.64 MB`) | Depth-3 Scaled (`2.57 MB`) | Depth 5–6 Pre-Memory Pass (`3.13 MB`) | **Final v2.0.0 `tr-TR-5-0.bdic` (`3.36 MB`)** |
| :--- | ---: | ---: | ---: | ---: |
| **Faulted `.bdic` `mmap` (`Shared_Clean`)** | `+9.51 MiB` (`9.64 MB`) | `+2.77 MiB` (`2.57 MB`) | `+3.37 MiB` (`3.13 MB`) | **`+3.56 MiB` (`3.36 MB`, `-62.6%` vs. Legacy)** |
| **`SfxEntry` Heap Objects (`240 B/rule`)** | `20,000` (`4.58 MiB`) | `35,725` (`8.18 MiB`) | `41,219` (`9.43 MiB`) | **`32,820` (`7.51 MiB`, `521.1×` compression)** |
| **`HashMgr::aliasf` (`AF` Flag Arena)** | `21,826` AFs (`~2.80 MiB`) | `4,275` AFs (`~0.13 MiB`) | `4,295` AFs (`~0.14 MiB`) | **`5,971` AFs (`~0.19 MiB`, `-93.2%` vs. Legacy)** |
| **`mallinfo2().uordblks` Allocated Heap** | `+7.18 MiB` | `+8.51 MiB` | `+9.80 MiB` | **`+7.96 MiB` (`+0.00 MiB` post-traffic)** |
| **Per-Renderer Anonymous Heap (`dAnon` / PMF)** | `+7.33 MiB` | `+8.51 MiB` | `~+9.80 MiB` | **`+7.96 MiB` (`0.55 MiB` lower than `2.57 MB` build!)** |
| **`bdict_tool` Init Heap RSS Delta** | `+7.90 MiB` *(`+13.3 MiB` historical)* | `+9.16 MiB` (`+9,156 KiB`) | `+10.18 MiB` (`+10,428 KiB`) | **`+8.39 MiB` (`+8,596 KiB`)** |
| **Total Single-Process RSS (`mmap` + Heap)** | `17.23 MiB` *(`22.5 MiB` historical)* | `11.64 MiB` | `13.17 MiB` | **`11.91 MiB` (`-30.9%` < Legacy!)** |

---

## 6. Testing Locally in Google Chrome (Linux / macOS / Windows)

1. **Linux & Windows (`.bdic` engine):** Copy `tr-TR-5-0.bdic` to Chrome's `Dictionaries` folder as `tr-TR-4-0.bdic` (`~/.config/google-chrome/Dictionaries/tr-TR-4-0.bdic` on Linux; `%LOCALAPPDATA%\Google\Chrome\User Data\Dictionaries\tr-TR-4-0.bdic` on Windows), enable **Basic spell check** + **Turkish** in `chrome://settings/languages`, and restart Chrome. *(On macOS, Chrome delegates spellchecking to `NSSpellChecker` / `AppleSpell`, which loads `tr-TR.aff` + `tr-TR.dic` renamed to `tr_TR.aff` + `tr_TR.dic` inside `~/Library/Spelling/`.)*
2. **Quick Sanity Test:**
   - **Valid (`0` red underlines):** `farkındalık sürdürülebilirlik çevrimiçi ünvan resmî ciddî değiştiremiyordum gerçekleştirmenizde öğrencilerimizdendi Şehitkamil'de WhatsApp'tan PS4'ün 5G'ye Türkiye'yi`
   - **Misspelled (red underlines + right-click suggestions):** `yalnış herkez kitablar sokakda gidicem hemde herneyse`

---

## 7. Upstream Chromium Integration Checklist

1. **`chromium/deps/hunspell_dictionaries.git` (CL #1):**
   - Add `tr-TR-5-0.bdic` alongside `tr-TR-4-0.bdic`, update `tr.aff`, `tr.dic`, `README_tr.txt`, and update `README.chromium` (`COPYING.Apache`, `hunspell-tr-v2.0.0` release tag).
2. **`chromium/src.git` (CL #2, once `tr-tr-5-0.bdic` returns `HTTP 200` on EdgeDL / Lorry):**
   - Update `components/spellcheck/common/spellcheck_common.cc` (`{"tr-TR", "-4-0"}` -> `{"tr-TR", "-5-0"}`).
