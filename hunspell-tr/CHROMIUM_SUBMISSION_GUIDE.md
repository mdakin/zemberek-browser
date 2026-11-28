# Upstreaming the Modern Turkish Hunspell Dictionary (`tr-TR-5-0.bdic`) to Chromium with Minimum Friction

**Target Artifact:** `tr-TR-5-0.bdic` (`2,569,930 B` / `2.57 MB`, replacing 2008 `tr-TR-4-0.bdic` at `9.64 MB`)  
**Source & Tooling Directory:** `/home/dndara/work/zemberek-browser/hunspell-tr`  
**Generated Dictionary Outputs:** `/home/dndara/work/zemberek-browser/hunspell-tr/dict`

---

## 1. Quick Reference: Local Deliverables & Official Chromium Links

### Local Files in Your Workspace
| File | Location | Role in Submission |
| :--- | :--- | :--- |
| Compiled Chromium binary dictionary (`2.57 MB`) | `/home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR-5-0.bdic` | Added to `chromium/deps/hunspell_dictionaries` (CL #1) |
| Hunspell affix grammar (`863 KB`, UTF-8) | `/home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR.aff` | Replaces Turkish `.aff` source in `hunspell_dictionaries` (CL #1) |
| Hunspell stem dictionary (`12.45 MB`, `105,590` stems) | `/home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR.dic` | Replaces Turkish `.dic` source in `hunspell_dictionaries` (CL #1) |
| Turkish dictionary metadata & summary | `/home/dndara/work/zemberek-browser/hunspell-tr/dict/README_tr.txt` | Replaces/updates Turkish README in `hunspell_dictionaries` (CL #1) |
| License file (`Apache-2.0`) | `/home/dndara/work/zemberek-browser/hunspell-tr/dict/LICENSE` | Referenced in `README.chromium` (`Apache-2.0` allowlisted) |
| Architecture & `204.8M`-token benchmark report | `/home/dndara/work/zemberek-browser/hunspell-tr/IMPLEMENTATION_PLAN.md` | Evidence source for Chromium Issue & CL descriptions |
| Per-renderer RSS / `dAnon` memory report | `/home/dndara/work/zemberek-browser/hunspell-tr/RSS_OPTIMIZATION_REPORT.md` | Pre-empts reviewer `PrivateMemoryFootprint` questions |
| End-to-end `convert_dict` + `BDict` + Chrome 158 verifier | `/home/dndara/work/zemberek-browser/hunspell-tr/verify_all.sh` | Local pre-flight verification before uploading CLs |

### Official Chromium & Ecosystem URLs
| Resource | URL |
| :--- | :--- |
| **Google CLA Portal (Mandatory First Step)** | https://cla.developers.google.com/ |
| **Chromium Issue Tracker (`UI > Browser > Spellcheck`)** | https://issues.chromium.org/issues/new?component=1457469 |
| **Chromium Gerrit Code Review** | https://chromium-review.googlesource.com/ |
| **Chromium Git/Gerrit Password (`.gitcookies`) Generator** | https://chromium.googlesource.com/new-password |
| **Repo #1: `chromium/deps/hunspell_dictionaries.git`** | https://chromium.googlesource.com/chromium/deps/hunspell_dictionaries/+/refs/heads/main |
| **Repo #2: `spellcheck_common.cc` (Version Mapping)** | https://source.chromium.org/chromium/chromium/src/+/main:components/spellcheck/common/spellcheck_common.cc |
| **Repo #2: `components/spellcheck/OWNERS`** | https://source.chromium.org/chromium/chromium/src/+/main:components/spellcheck/OWNERS |
| **Repo #2: `third_party/hunspell_dictionaries` `DEPS` Entry** | https://source.chromium.org/chromium/chromium/src/+/main:DEPS |
| **`depot_tools` Installation & `git cl` Guide** | https://commondatastorage.googleapis.com/chrome-infra-docs/flat/depot_tools/docs/html/depot_tools_tutorial.html |
| **Adding Third-Party Code / `README.chromium` Spec** | https://chromium.googlesource.com/chromium/src/+/main/docs/adding_to_third_party.md |
| **Chrome Dictionary CDN Mirror (Post-Merge Check)** | https://redirector.gvt1.com/edgedl/chrome/dict/ |
| **Bonus Ecosystem Target (`LibreOffice/dictionaries`)** | https://github.com/LibreOffice/dictionaries |

---

## 2. How Chromium's Dictionary Architecture Works (Why It Takes 2 CLs)

Chromium does **not** store spellcheck dictionaries directly inside `chromium/src.git`, nor does it bundle `.bdic` files inside the Chrome installer. Instead:

```text
[CL #1: chromium/deps/hunspell_dictionaries.git]
   tr-TR.aff + tr-TR.dic + tr-TR-5-0.bdic + README_tr.txt + README.chromium
          │
          ├──► Automatically mirrored by Google infra to CDN:
          │    https://redirector.gvt1.com/edgedl/chrome/dict/tr-TR-5-0.bdic
          ▼
[CL #2: chromium/src.git]
   1. DEPS: roll `src/third_party/hunspell_dictionaries` to CL #1's merged commit SHA
   2. components/spellcheck/common/spellcheck_common.cc:
      change {"tr-TR", "-4-0"}  ──►  {"tr-TR", "-5-0"}
   3. AUTHORS: add your name/email (if this is your first Chromium commit)
```

### Why `-4-0` Becomes `-5-0` (Major Bump, Not `-4-1`)
Chromium's `.bdic` version suffix is `-<major>-<minor>`:
- **`<major>`** (`4` → `5`) is incremented whenever the upstream `.dic`/`.aff` dictionary itself is upgraded.
- **`<minor>`** (`0` → `1`) is reserved for Chromium-only `.dic_delta` additions or `convert_dict` binary format re-runs on the same upstream `.dic`/`.aff`.
- Once `"tr-TR-5-0"` ships in `spellcheck_common.cc`, every Windows, Linux, and ChromeOS user with Turkish Basic Spellcheck enabled automatically downloads `tr-TR-5-0.bdic` (`2.57 MB` instead of `9.64 MB`) into their profile `Dictionaries/` folder on browser launch.

---

## 3. Four Classic Chromium Review Friction Points — and How to Avoid Every One

1. **Friction #1: Deleting Legacy `tr-TR-4-0.bdic` Breaks Older Chrome Versions on the CDN!**
   - **Rule:** In CL #1 (`chromium/deps/hunspell_dictionaries`), **DO NOT `git rm tr-TR-4-0.bdic`** (or earlier `tr-TR-*.bdic` files) unless a reviewer explicitly instructs you to! Google's `redirector.gvt1.com/edgedl/chrome/dict/` CDN serves directly from HEAD of `hunspell_dictionaries`; older Chrome milestones (Stable/Extended Stable/ChromeOS LTS) still request `tr-TR-4-0.bdic`. Add `tr-TR-5-0.bdic` *alongside* `tr-TR-4-0.bdic`.
2. **Friction #2: Renderer Heap Memory (`Memory.Renderer.PrivateMemoryFootprint`) Scrutiny**
   - Chromium spellcheck `OWNERS` scrutinize agglutinative `.bdic` updates because Hunspell parses `.aff` `SFX` lines into per-renderer `SfxEntry` C++ heap objects (`240 B/rule`), whereas `.bdic` `.dic` stems live in zero-heap `Shared_Clean` `mmap`.
   - **How we pre-empt it:** Include the exact `/proc/self/smaps_rollup` + `mallinfo2` numbers right in your tracking bug and CL #1 commit message (`2.57 MB` vs `9.64 MB` `-73.4%` download/mmap, `60.9 ms` vs `118.1 ms` init, `+8.51 MiB` `dAnon` heap, and **`11.64 MiB` vs `17.20 MiB` `-32.3%` lower total single-process RSS**).
   - **Contingency in your back pocket:** If a memory sheriff ever asks for strict `dAnon <= legacy (+7.33 MiB)` even at the cost of extra `.bdic` `mmap` bytes, `RSS_OPTIMIZATION_REPORT.md` already documents a drop-in single-constant rebuild (`T2A`: `fanout <= 15` stem-trie inlining → `1.63 MB` `.bdic`, `+5.65 MiB` `dAnon`, `7.42 MiB` total RSS) you can generate in `< 30` seconds without changing architecture.
3. **Friction #3: Third-Party Provenance & License Audit (`README.chromium`)**
   - Chromium requires every third-party asset (`Security Critical: yes`) to point to a permanent, reproducible public upstream URL/tag and an allowlisted license.
   - `Apache-2.0` (inherited from `ahmetaa/zemberek-nlp` + `zemberek-browser/hunspell-tr`) is **pre-approved** on Chromium's allowlist (`//docs/adding_to_third_party.md`). Tagging an immutable GitHub release (Step 0) gives reviewers a clean `URL:` + `Version:` + SHA-256 trail.
4. **Friction #4: Matching `convert_dictionaries.py` Source Filenames**
   - Historically, `chromium/deps/hunspell_dictionaries` stored Turkish sources as `tr.aff` / `tr.dic` (or `tr-TR.aff` / `tr-TR.dic` depending on `convert_dictionaries.py`'s mapping table). In Step 4, check `convert_dictionaries.py` in the cloned checkout and either keep its expected source stem (`tr.aff`/`tr.dic` or `tr-TR.aff`/`tr-TR.dic`) or update its tuple in the same commit so `python3 convert_dictionaries.py` cleanly regenerates `tr-TR-5-0.bdic` with zero manual steps.

---

## 4. Step-by-Step Upstreaming Procedure

### Step 0: Sign the Google CLA & Cut a Clean Upstream GitHub Release

1. **Sign the Google Contributor License Agreement (takes 2 minutes):**
   - Visit https://cla.developers.google.com/ and sign the **Individual CLA** (or verify Corporate CLA coverage) using the **exact email address** you will configure in `git config user.email` and Chromium Gerrit. Gerrit's `Commit-Queue` robot automatically blocks any CL whose author email lacks a verified CLA.
2. **Create a Tagged Public Release on GitHub (`hunspell-tr-v2.0.0`):**
   - Commit the finalized `hunspell-tr/` files to `https://github.com/mdakin/zemberek-browser` and create a GitHub Release tag (e.g., `hunspell-tr-v2.0.0`) attaching `tr-TR.aff`, `tr-TR.dic`, `tr-TR-5-0.bdic`, `LICENSE`, and `README_tr.txt`.
   - Why this lowers friction: Chromium third-party reviewers strongly prefer a stable release URL + git tag in `README.chromium` over an untagged branch tip.

---

### Step 1: Run Local Pre-Flight Verification (`verify_all.sh`)

Before filing the bug or uploading CLs, run the full 5-stage local verification script (compiles `tr-TR-5-0.bdic` via Chromium's exact `convert_dict`, runs `BDict::Verify()`, benchmarks recall/traps/suggestions, verifies 100% `spell()` parity against upstream Hunspell, checks the `NOSUGGEST` vulgarity guard, and tests live inside Chrome):

```bash
cd /home/dndara/work/zemberek-browser/hunspell-tr
./verify_all.sh
```

Record the SHA-256 of `dict/tr-TR-5-0.bdic`:
```bash
sha256sum /home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR-5-0.bdic
```

---

### Step 2: File the Tracking Issue on `issues.chromium.org`

Every Chromium Gerrit CL needs a `Bug: <ISSUE_ID>` footer. Filing a crisp, data-backed issue first lets `components/spellcheck/OWNERS` agree with the upgrade immediately.

1. Open: https://issues.chromium.org/issues/new (select **Component:** `Chromium > UI > Browser > Spellcheck`, or search component `Spellcheck` — Component ID `1457469`).
2. **Issue Title:**
   ```text
   Update Turkish Hunspell dictionary from 2008 tr-TR-4-0.bdic (9.64 MB) to modern Zemberek-based tr-TR-5-0.bdic (2.57 MB, -73.4% size, -32.3% RSS)
   ```
3. **Issue Description (Copy-Paste Ready):**
   ```markdown
   ### Summary
   Chrome currently ships an 18-year-old Turkish spellcheck dictionary (`tr-TR-4-0.bdic`, `9,644,083 B` / `9.64 MB`, generated in 2008 from `tr-spell` v0.1). Because of `21,826` unclustered `AF` flag groups (`6.49 MB` alone), a frozen 2007 lexicon, missing Turkish circumflex and proper-noun apostrophe paradigms, and joined `-da/-de/-ki` clitic bugs, it produces high false-positive rates on modern Turkish while failing to flag common orthographic errors.

   We have built and verified a modern replacement (`tr-TR-5-0.bdic`, **Apache-2.0**, generated deterministically from [Zemberek-NLP](https://github.com/ahmetaa/zemberek-nlp)'s audited 68,439-entry `RootLexicon` and morphotactic FST via [`zemberek-browser/hunspell-tr`](https://github.com/mdakin/zemberek-browser/tree/main/hunspell-tr)) specifically engineered for Chromium's `convert_dict` and `HUNSPELL_CHROME_CLIENT` (`bdict_reader.cc`).

   ### Concrete Reproductions Fixed
   - **Valid modern Turkish falsely red-underlined in `tr-TR-4-0.bdic` (now accepted):**
     `farkındalık`, `sürdürülebilirlik`, `çevrimiçi`, `resmî`, `Şehitkamil'de`, `WhatsApp'tan`, `5G'ye`, `2026'da`, `İSTANBUL`
   - **Real Turkish spelling/clitic errors missed by `tr-TR-4-0.bdic` (now caught with Top-1 suggestions):**
     joined conjunctions `hemde` (`hem de`), `yinede` (`yine de`), `vede` (`ve de`), `değilde` (`değil de`); morphophonemic errors `kitablar` (`kitaplar`), `sokakda` (`sokakta`), `yalnış` (`yanlış`), `herkez` (`herkes`).
   - **Vulgarity safety (`NOSUGGEST`):** Intentional vulgar stems are not falsely underlined, while near-miss typos never suggest profanity.

   ### Size, Renderer Memory (`smaps_rollup` / `mallinfo2`), and Accuracy vs. `tr-TR-4-0.bdic`

   | Metric | Legacy `tr-TR-4-0.bdic` (2008) | New `tr-TR-5-0.bdic` | Delta |
   | :--- | ---: | ---: | :--- |
   | **Compiled `.bdic` Size (CDN download & `mmap`)** | `9,644,083 B` (`9.64 MB`) | **`2,569,930 B` (`2.57 MB`)** | **`-73.4%` (`3.75x` smaller)** |
   | **`AF` Flag Groups (`bdict_writer` `<= 32` homonyms)** | `21,826` (`6.49 MB`) | **`4,275` (`136.5 KB`, `0` truncation)** | **`-97.9%`** |
   | **`Hunspell` Init Latency** | `118.1 ms` | **`60.9 ms`** | **`1.94x` faster** |
   | **Per-Renderer `dAnon` Heap (`mallinfo2`)** | `+7.33 MiB` | **`+8.51 MiB` (`+0.00 MiB` post-traffic)** | Bounded (`35,725` `SfxEntry` rules) |
   | **Total Single-Process RSS (`mmap` + Heap)** | `17.20 MiB` | **`11.64 MiB`** | **`-32.3%` lower total RAM** |
   | **2025 Formal Turkish Recall (`101.2M` tokens)** | `95.39%` (`4.61%` false underline) | **`99.88%` (`0.12%` false underline)** | **`38.4x` fewer false underlines** |
   | **Morphophonemic & TDK Trap Rejection (`300` traps)** | `97.33%` | **`100.00%` (`0` typo leaks)** | **`+2.67 pp`** |
   | **TRSpell10 Benchmark Suggestions (`n = 1,500`)** | `63.60%` Top-1 / `85.20%` Top-5 | **`71.00%` Top-1 / `93.60%` Top-5** | **`+7.40 pp` / `+8.40 pp`** |

   ### Planned Gerrit CLs
   1. `chromium/deps/hunspell_dictionaries`: Update Turkish `.aff`/`.dic`/`README_tr.txt`, add `tr-TR-5-0.bdic` (retaining `tr-TR-4-0.bdic` for older Chrome clients on the CDN), and update `README.chromium` (`License: Apache-2.0`).
   2. `chromium/src`: Roll `src/third_party/hunspell_dictionaries` in `DEPS` and bump `{"tr-TR", "-4-0"}` -> `{"tr-TR", "-5-0"}` in `components/spellcheck/common/spellcheck_common.cc`.
   ```
4. Submit the issue and note its numeric **`<ISSUE_ID>`** (e.g., `40xxxxxxx`).

---

### Step 3: Set Up `depot_tools` & Chromium Gerrit Credentials

```bash
# 1. Install depot_tools (skip if already installed)
git clone https://chromium.googlesource.com/chromium/tools/depot_tools.git "$HOME/depot_tools"
export PATH="$HOME/depot_tools:$PATH"

# 2. Ensure git identity matches your Google CLA email!
git config --global user.name "Your Full Name"
git config --global user.email "your-cla-email@example.com"
```

3. **Generate Gerrit `.gitcookies`:**
   - Visit https://chromium.googlesource.com/new-password while signed into your CLA Google Account, and run the displayed `sh` snippet in your terminal so `git cl upload` can authenticate to `chromium-review.googlesource.com`.
   - Also visit https://chromium-review.googlesource.com/ once in your browser and sign in so your Gerrit account record exists before `git cl upload`.

---

### Step 4: Upload CL #1 (`chromium/deps/hunspell_dictionaries.git`)

You do **not** need a 50 GB full Chromium checkout to prepare and upload CL #1 — `hunspell_dictionaries` is a standalone repository!

```bash
mkdir -p ~/work/chromium-hunspell && cd ~/work/chromium-hunspell
git clone https://chromium.googlesource.com/chromium/deps/hunspell_dictionaries.git
cd hunspell_dictionaries
git checkout -b tr-tr-5-0 origin/main
```

#### 4.1 Check Existing Turkish Filenames & `convert_dictionaries.py`
Run:
```bash
ls -la *tr* *TR*
grep -n -i "tr" convert_dictionaries.py README.chromium
```
- **Important check:** Notice how `convert_dictionaries.py` maps Turkish (`tr.aff` + `tr.dic` vs `tr-TR.aff` + `tr-TR.dic`, and checks if any `tr.dic_delta` exists):
  - Copy `/home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR.aff` and `tr-TR.dic` onto the exact Turkish `.aff`/`.dic` filename expected by `convert_dictionaries.py` (or update `convert_dictionaries.py`'s Turkish entry to `("tr-TR.dic", "tr-TR-5-0.bdic")` and `git rm` any obsolete 2008 `tr.dic_delta` whose words are now natively covered — verify with `bdict_tool --query` first so zero `dic_delta` words regress!).
  - Copy `/home/dndara/work/zemberek-browser/hunspell-tr/dict/tr-TR-5-0.bdic` into the repo root (and verify running `/home/dndara/work/zemberek-browser/hunspell-tr/chromium-tools/build/convert_dict` on the staged `.aff`/`.dic` produces the **exact same SHA-256** as `tr-TR-5-0.bdic`).
  - **Keep `tr-TR-4-0.bdic` untouched in git** (do NOT delete it).
  - Copy `/home/dndara/work/zemberek-browser/hunspell-tr/dict/README_tr.txt` (or update `README_tr_TR.txt` matching existing naming) and include `LICENSE` (`Apache-2.0`) if per-language license files are stored alongside READMEs.

#### 4.2 Update `README.chromium`
Update the Turkish section in `README.chromium` following Chromium's `//docs/adding_to_third_party.md` schema:
```text
Name: Modern Turkish Hunspell Dictionary (zemberek-hunspell-tr)
Short Name: hunspell-tr
URL: https://github.com/mdakin/zemberek-browser/releases/tag/hunspell-tr-v2.0.0
Version: 2.0.0 (tr-TR-5-0)
Date: 2026-11-28
License: Apache-2.0
License File: LICENSE
Security Critical: yes
Shipped: yes
Description:
Modern Turkish Hunspell dictionary (.aff/.dic and compiled tr-TR-5-0.bdic)
generated deterministically from Zemberek-NLP's RootLexicon and Turkish
morphotactic FST (Apache-2.0). Replaces the 2008 tr-spell v0.1 dictionary
(tr-TR-4-0.bdic), reducing .bdic size by 73.4% (9.64 MB -> 2.57 MB) and
single-process RSS by 32.3% (17.20 MiB -> 11.64 MiB).
```

#### 4.3 Commit & Upload CL #1 to Gerrit
```bash
git status
git add -A
git commit -m "Update Turkish dictionary to tr-TR-5-0.bdic (2.57 MB, Zemberek-NLP)

Replaces the 2008 Turkish Hunspell source files with the modern
Zemberek-NLP-generated Turkish dictionary (v2.0.0, Apache-2.0) and adds
compiled tr-TR-5-0.bdic while retaining tr-TR-4-0.bdic for older Chrome
clients on the dictionary CDN.

Key metrics (verified via convert_dict + HUNSPELL_CHROME_CLIENT):
- Binary size: 9,644,083 B (9.64 MB) -> 2,569,930 B (2.57 MB, -73.4%)
- Init latency: 118.1 ms -> 60.9 ms (1.94x faster)
- Single-process RSS (mmap + heap): 17.20 MiB -> 11.64 MiB (-32.3%)
- 2025 Formal Turkish recall (101.2M tokens): 95.39% -> 99.88%
- 0 bdict_writer homonym truncations (max homonyms = 18 <= 32, alen <= 8)
- NOSUGGEST vulgarity guard enabled

Bug: <ISSUE_ID>"

git cl upload
```

4. Open the Gerrit URL printed by `git cl upload`, click **Add Reviewers** / **Suggest Owners** (Gerrit automatically suggests `OWNERS` of `hunspell_dictionaries` / `components/spellcheck`), and click **Reply / Start Review**.
5. Wait for **CL #1 to receive `Code-Review +1` and merge** onto `chromium/deps/hunspell_dictionaries` `main`. Copy the **40-character merged commit SHA** (`<NEW_HUNSPELL_SHA>`).

---

### Step 5: Upload CL #2 (`chromium/src`: `DEPS` Roll + `spellcheck_common.cc`)

Once CL #1 has landed in `chromium/deps/hunspell_dictionaries` and you have `<NEW_HUNSPELL_SHA>`:

#### 5.1 Inside a `chromium/src` Checkout
*(Tip: If you don't already have a `chromium/src` checkout on disk, use `fetch --nohooks --no-history chromium` to save >70% disk & download time, then `gclient sync`.)*

```bash
cd /path/to/chromium/src
git checkout -b roll-tr-tr-5-0 origin/main
```

1. **Roll `src/third_party/hunspell_dictionaries` in `DEPS`:**
   ```bash
   roll-dep src/third_party/hunspell_dictionaries --roll-to <NEW_HUNSPELL_SHA>
   # (Or manually update the `hunspell_dictionaries` commit hash in `DEPS`)
   ```
2. **Bump `"tr-TR"` from `"-4-0"` to `"-5-0"` in `components/spellcheck/common/spellcheck_common.cc`:**
   - Locate the `SpellCheckLanguages` version table in `components/spellcheck/common/spellcheck_common.cc`:
     ```cpp
     // Before:
     {"tr-TR", "-4-0"},
     // After:
     {"tr-TR", "-5-0"},
     ```
   - Search the codebase for any hardcoded test assertions referencing `"tr-TR-4-0"`:
     ```bash
     git grep "tr-TR-4-0"
     ```
     Update any matching unit-test expectations to `"tr-TR-5-0"`.
3. **Add Yourself to `AUTHORS` (First-Time Chromium Contributors Only!):**
   - Check `git grep -i "your-cla-email@example.com" AUTHORS`.
   - If you are not listed yet (and not committing under a corporate `*.google.com` / wildcard entry in `AUTHORS`), add `Your Full Name <your-cla-email@example.com>` in alphabetical order at the bottom of `/path/to/chromium/src/AUTHORS` — otherwise `git cl presubmit` will block your CL!

#### 5.2 Run Spellcheck Unit Tests Locally (or via Gerrit Trybots)
```bash
autoninja -C out/Default convert_dict components_unittests
./out/Default/components_unittests --gtest_filter='*SpellCheck*'
```

#### 5.3 Commit & Upload CL #2
```bash
git add DEPS components/spellcheck/common/spellcheck_common.cc AUTHORS
git commit -m "[Spellcheck] Roll hunspell_dictionaries and update tr-TR to 5-0

Rolls src/third_party/hunspell_dictionaries to <NEW_HUNSPELL_SHA> and
updates the Turkish spellcheck dictionary version from tr-TR-4-0 to
tr-TR-5-0 (9.64 MB -> 2.57 MB, -73.4% download size, -32.3% RSS).

Bug: <ISSUE_ID>"

git cl upload
```

- In the Gerrit UI for CL #2:
  1. Add the same reviewer from CL #1 (from `components/spellcheck/OWNERS`; plus if `AUTHORS` or `DEPS` needs an owner stamp, click **Suggest Owners**).
  2. Ask the reviewer (or if you have tryjob access, click **CQ Dry Run / `Commit-Queue +1`**) to run the trybots (`linux-rel`, `win-rel`, `chromeos-amd64-generic-rel`). Once `Code-Review +1` passes, the reviewer sets `Commit-Queue +2` to land!

---

### Step 6: Post-Merge Verification (CDN & Canary)

1. **CDN Propagation Check:** Within hours of CL #1 landing in `chromium/deps/hunspell_dictionaries`, verify Google's dictionary CDN serves your exact binary:
   ```bash
   curl -fIL https://redirector.gvt1.com/edgedl/chrome/dict/tr-TR-5-0.bdic
   curl -fsSL https://redirector.gvt1.com/edgedl/chrome/dict/tr-TR-5-0.bdic | sha256sum
   ```
2. **Chrome Canary Verification:** Two days after CL #2 lands in `chromium/src`, launch Chrome Canary with Turkish Basic Spellcheck enabled (`chrome://settings/languages`) and confirm `Dictionaries/tr-TR-5-0.bdic` is automatically fetched and active.

---

## 5. Recommended Parallel Bonus: Upstream `tr-TR.aff` + `tr-TR.dic` to `LibreOffice/dictionaries`

Submitting a parallel PR to **https://github.com/LibreOffice/dictionaries** (`tr_TR/` directory) takes `< 15` minutes because `verify_all.sh` Step 4 already confirmed **100% `spell()` parity** between `tr-TR.aff`/`tr-TR.dic` on upstream `hunspell` and Chrome `BDict`:

- **Why it helps your Chromium CL too:** Chromium spellcheck `OWNERS` love seeing that a dictionary is *also* maintained upstream in the standard open-source Hunspell ecosystem rather than being a one-off fork.
- **Ecosystem reach:** Landing in `LibreOffice/dictionaries` automatically propagates modern Turkish spellchecking to **LibreOffice, Mozilla Firefox, Thunderbird, and Linux distributions (`hunspell-tr` packages in Debian/Ubuntu/Fedora/Arch)**.
- **Licensing tip for `LibreOffice/dictionaries`:** LibreOffice requires dictionaries bundled in its core repo to be compatible with `MPL-2.0` (or dual/quad-licensed `Apache-2.0 OR MPL-2.0+`). Since Zemberek-NLP is `Apache-2.0` and `Apache-2.0` + `MPL-2.0` are compatible for original paradigm-compiler outputs you author, double-check `LibreOffice/dictionaries` license headers if submitting there while keeping pure `Apache-2.0` for Chromium!
