use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use zemberek_core::{PrimaryPos, RootAttribute, SecondaryPos, TurkishAlphabet};
use zemberek_morph::{AnalyzerScratch, MorphologyConfig, TurkishMorphology};
use zemberek_pack::norm::NormKnowledgeView;
use zemberek_pack::{ZmbkPack, SECT_NORM_KNOWLEDGE};

#[derive(Clone, Copy, Default)]
struct WordStat {
    total: u32,
    modern: u32,
    mid_cap: u32,
    file_mask: u32,
}

#[derive(Clone, Copy, Default)]
struct SlotVotes {
    // 12 NOUN_PROPER_S slots + 4 P3SG slots = 16 slots
    // 0: VOW_a_ı, 1: VOW_e_i, 2: VOW_o_u, 3: VOW_ö_ü
    // 4: CONS_VOICED_a_ı, 5: CONS_VLESS_a_ı
    // 6: CONS_VOICED_e_i, 7: CONS_VLESS_e_i
    // 8: CONS_VOICED_o_u, 9: CONS_VLESS_o_u
    // 10: CONS_VOICED_ö_ü, 11: CONS_VLESS_ö_ü
    // 12: P3SG_a_ı, 13: P3SG_e_i, 14: P3SG_o_u, 15: P3SG_ö_ü
    votes: [u32; 16],
    apos_total: u32,
    file_mask: u32,
}

const SLOT_NAMES: [&str; 16] = [
    "VOW_a_ı",
    "VOW_e_i",
    "VOW_o_u",
    "VOW_ö_ü",
    "CONS_VOICED_a_ı",
    "CONS_VLESS_a_ı",
    "CONS_VOICED_e_i",
    "CONS_VLESS_e_i",
    "CONS_VOICED_o_u",
    "CONS_VLESS_o_u",
    "CONS_VOICED_ö_ü",
    "CONS_VLESS_ö_ü",
    "P3SG_a_ı",
    "P3SG_e_i",
    "P3SG_o_u",
    "P3SG_ö_ü",
];

fn read_aligned_pack(path: &Path) -> Vec<u64> {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let words_len = bytes.len().div_ceil(8);
    let mut aligned = vec![0u64; words_len];
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), aligned.as_mut_ptr() as *mut u8, bytes.len());
    }
    aligned
}

fn pack_slice(aligned: &[u64]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(aligned.as_ptr() as *const u8, aligned.len() * 8) }
}

fn has_foreign_qwx(s: &str) -> bool {
    s.chars().any(|c| matches!(c, 'q' | 'w' | 'x' | 'Q' | 'W' | 'X'))
}

fn is_valid_tr_chars(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| {
            c.is_ascii_alphabetic()
                || matches!(
                    c,
                    'ç' | 'ğ'
                        | 'ı'
                        | 'ö'
                        | 'ş'
                        | 'ü'
                        | 'Ç'
                        | 'Ğ'
                        | 'İ'
                        | 'I'
                        | 'Ö'
                        | 'Ş'
                        | 'Ü'
                        | 'â'
                        | 'î'
                        | 'û'
                        | 'Â'
                        | 'Î'
                        | 'Û'
                )
        })
}

fn build_file_chunks(files: &[(PathBuf, u32, bool)], chunk_bytes: u64) -> Vec<(usize, u64, u64)> {
    let mut chunks = Vec::new();
    for (fidx, (path, _, _)) in files.iter().enumerate() {
        let Ok(meta) = fs::metadata(path) else { continue };
        let len = meta.len();
        if len == 0 {
            continue;
        }
        let mut f = File::open(path).expect("open corpus file");
        let mut start = 0u64;
        while start < len {
            let mut end = (start + chunk_bytes).min(len);
            if end < len {
                f.seek(SeekFrom::Start(end)).unwrap();
                let mut probe = [0u8; 4096];
                loop {
                    let n = f.read(&mut probe).unwrap();
                    if n == 0 {
                        end = len;
                        break;
                    }
                    if let Some(pos) = probe[..n].iter().position(|&b| b == b'\n') {
                        end += (pos + 1) as u64;
                        break;
                    }
                    end += n as u64;
                }
            }
            chunks.push((fidx, start, end));
            start = end;
        }
    }
    chunks
}

#[inline]
fn shard_idx(s: &str, num_shards: usize) -> usize {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    (h as usize) & (num_shards - 1)
}

fn is_valid_tr_or_alnum_proper_base(s: &str) -> bool {
    if is_valid_tr_chars(s) {
        return s.chars().next().is_some_and(char::is_uppercase);
    }
    let clen = s.chars().count();
    if !(2..=14).contains(&clen) {
        return false;
    }
    let has_upper = s.chars().any(char::is_uppercase);
    let has_digit = s.chars().any(|c| c.is_ascii_digit());
    let first_ok = s
        .chars()
        .next()
        .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit());
    has_upper
        && has_digit
        && first_ok
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    'ç' | 'ğ'
                        | 'ı'
                        | 'ö'
                        | 'ş'
                        | 'ü'
                        | 'Ç'
                        | 'Ğ'
                        | 'İ'
                        | 'I'
                        | 'Ö'
                        | 'Ş'
                        | 'Ü'
                )
        })
}

fn trailing_digit_tr_phonology(base: &str) -> Option<(char, bool, bool)> {
    let last = base.chars().last()?;
    if !last.is_ascii_digit() {
        return None;
    }
    let prev = base.chars().rev().nth(1);
    match last {
        '1' => Some(('i', false, false)), // bir
        '2' => Some(('i', true, false)),  // iki
        '3' => Some(('ü', false, true)),  // üç
        '4' => Some(('ö', false, true)),  // dört
        '5' => Some(('e', false, true)),  // beş
        '6' => Some(('ı', true, false)),  // altı
        '7' => Some(('i', true, false)),  // yedi
        '8' => Some(('i', false, false)), // sekiz
        '9' => Some(('u', false, false)), // dokuz
        '0' => match prev {
            Some('1') => Some(('o', false, false)), // on
            Some('2') => Some(('i', true, false)),  // yirmi
            Some('3') => Some(('u', false, false)), // otuz
            Some('4') => Some(('ı', false, true)),  // kırk
            Some('5') => Some(('i', true, false)),  // elli
            Some('6') => Some(('ı', false, true)),  // atmış
            Some('7') => Some(('i', false, true)),  // yetmiş
            Some('8') => Some(('e', false, false)), // seksen
            Some('9') => Some(('a', false, false)), // doksan
            _ => Some(('u', false, false)),         // sıfır / yüz / bin
        },
        _ => None,
    }
}

/// Votes for 0..16 phonological slots from an apostrophe suffix (`suf` without leading `'`), weighted by token count `cnt`.
fn vote_apos_suffix(base: &str, suf: &str, cnt: u32, votes: &mut [u32; 16]) {
    let dig_phono = trailing_digit_tr_phonology(base);
    let last_vow = dig_phono.map(|x| x.0).or_else(|| {
        TurkishAlphabet::to_lower_tr(base)
            .chars()
            .rev()
            .find(|&c| TurkishAlphabet::is_vowel(c))
    });
    let is_round_hint = matches!(last_vow, Some('o' | 'u' | 'ö' | 'ü' | 'û'));
    let ends_vow = dig_phono.map(|x| x.1).unwrap_or_else(|| {
        base.chars().last().is_some_and(|c| {
            TurkishAlphabet::is_vowel(
                TurkishAlphabet::to_lower_tr(&c.to_string())
                    .chars()
                    .next()
                    .unwrap_or(c),
            )
        })
    });
    let add = |slot: &mut u32, mult: u32| {
        *slot = slot.saturating_add(cnt.saturating_mul(mult));
    };

    match suf {
        // Unambiguous P3sg pronominal-n locative/ablative/dative
        "nda" | "ndan" | "ndaki" | "ndakiler" => {
            if is_round_hint {
                add(&mut votes[14], 3);
            } else {
                add(&mut votes[12], 3);
            }
        }
        "nde" | "nden" | "ndeki" | "ndekiler" => {
            if is_round_hint {
                add(&mut votes[15], 3);
            } else {
                add(&mut votes[13], 3);
            }
        }
        // Unambiguous vowel-ending buffer genitive / accusative / dative
        "nın" | "yı" | "ya" | "yla" => {
            if suf == "ya" || suf == "yla" {
                if is_round_hint {
                    add(&mut votes[2], 1);
                } else {
                    add(&mut votes[0], 1);
                }
            } else {
                add(&mut votes[0], 3);
            }
        }
        "nin" | "yi" | "ye" | "yle" => {
            if suf == "ye" || suf == "yle" {
                if is_round_hint {
                    add(&mut votes[3], 1);
                } else {
                    add(&mut votes[1], 1);
                }
            } else {
                add(&mut votes[1], 3);
            }
        }
        "nun" | "yu" => add(&mut votes[2], 3),
        "nün" | "yü" => add(&mut votes[3], 3),

        // Consonant-ending genitive / accusative
        "ın" | "ı" | "ınla" => {
            add(&mut votes[4], 2);
            add(&mut votes[5], 2);
        }
        "in" | "i" | "inle" => {
            add(&mut votes[6], 2);
            add(&mut votes[7], 2);
        }
        "un" | "u" | "unla" => {
            add(&mut votes[8], 2);
            add(&mut votes[9], 2);
        }
        "ün" | "ü" | "ünle" => {
            add(&mut votes[10], 2);
            add(&mut votes[11], 2);
        }
        "a" => {
            if is_round_hint {
                add(&mut votes[8], 1);
                add(&mut votes[9], 1);
            } else {
                add(&mut votes[4], 1);
                add(&mut votes[5], 1);
            }
        }
        "e" => {
            if is_round_hint {
                add(&mut votes[10], 1);
                add(&mut votes[11], 1);
            } else {
                add(&mut votes[6], 1);
                add(&mut votes[7], 1);
            }
        }
        // Voiced vs Voiceless consonant-ending locative/ablative!
        "ta" | "tan" | "taki" | "tır" => {
            if is_round_hint {
                add(&mut votes[9], 3);
            } else {
                add(&mut votes[5], 3);
            }
        }
        "te" | "ten" | "teki" | "tir" => {
            if is_round_hint {
                add(&mut votes[11], 3);
            } else {
                add(&mut votes[7], 3);
            }
        }
        "tur" => add(&mut votes[9], 3),
        "tür" => add(&mut votes[11], 3),
        "da" | "dan" | "daki" => {
            if ends_vow {
                if is_round_hint {
                    add(&mut votes[2], 1);
                } else {
                    add(&mut votes[0], 1);
                }
            } else if is_round_hint {
                add(&mut votes[8], 2);
            } else {
                add(&mut votes[4], 2);
            }
        }
        "de" | "den" | "deki" => {
            if ends_vow {
                if is_round_hint {
                    add(&mut votes[3], 1);
                } else {
                    add(&mut votes[1], 1);
                }
            } else if is_round_hint {
                add(&mut votes[10], 2);
            } else {
                add(&mut votes[6], 2);
            }
        }
        _ => {}
    }
}

fn generate_1edit_neighbors(word: &str, alphabet: &[char], out: &mut Vec<String>) {
    out.clear();
    let chars: Vec<char> = word.chars().collect();
    let n = chars.len();
    if n < 2 || n > 24 {
        return;
    }
    // Deletions
    for i in 0..n {
        let mut s = String::with_capacity(word.len());
        for (j, &c) in chars.iter().enumerate() {
            if i != j {
                s.push(c);
            }
        }
        out.push(s);
    }
    // Adjacent transpositions
    for i in 0..(n - 1) {
        if chars[i] != chars[i + 1] {
            let mut c2 = chars.clone();
            c2.swap(i, i + 1);
            out.push(c2.into_iter().collect());
        }
    }
    // Substitutions
    for i in 0..n {
        let orig = chars[i];
        for &ac in alphabet {
            if ac != orig {
                let mut s = String::with_capacity(word.len() + 4);
                for (j, &c) in chars.iter().enumerate() {
                    s.push(if i == j { ac } else { c });
                }
                out.push(s);
            }
        }
    }
    // Insertions
    for i in 0..=n {
        for &ac in alphabet {
            let mut s = String::with_capacity(word.len() + 4);
            for &c in &chars[..i] {
                s.push(c);
            }
            s.push(ac);
            for &c in &chars[i..] {
                s.push(c);
            }
            out.push(s);
        }
    }
}

fn main() {
    let t0 = Instant::now();
    let corpus_root = std::env::var("TURKISH_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join("data/turkish")
        });
    let out_dir = corpus_root.join("lexicon_mining");
    fs::create_dir_all(&out_dir).expect("create lexicon_mining dir");

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lite_pack_path = {
        let local = manifest_dir.join("../../testdata/zemberek_lite.zmbk");
        if local.exists() {
            local
        } else {
            manifest_dir.join("../../../zemberek-rs/testdata/zemberek_lite.zmbk")
        }
    };
    let studio_pack_path = {
        let dist_pack = manifest_dir.join("../../extension-mv3/dist/zemberek_studio.zmbk");
        let td_pack = manifest_dir.join("../../testdata/zemberek_studio.zmbk");
        if dist_pack.exists() {
            dist_pack
        } else if td_pack.exists() {
            td_pack
        } else {
            manifest_dir.join("../../../zemberek-rs/testdata/zemberek_step2.zmbk")
        }
    };

    let lite_aligned = read_aligned_pack(&lite_pack_path);
    let lite_pack = ZmbkPack::parse(pack_slice(&lite_aligned), true).expect("parse lite zmbk");
    let morph = TurkishMorphology::from_pack(&lite_pack, MorphologyConfig::default())
        .expect("load TurkishMorphology");

    let freqs_tsv = out_dir.join("formal_word_freqs_min2.tsv");
    let mut word_stats: FxHashMap<Box<str>, WordStat> = FxHashMap::default();
    let rebuild_raw = std::env::args().any(|a| a == "--rescan") || !freqs_tsv.exists();

    if rebuild_raw {
        // Collect strictly train-only formal corpus files (NEVER touching eval_vault!)
        let mut files: Vec<(PathBuf, u32, bool)> = Vec::new();
        let mod_dir = corpus_root.join("corpora/formal_modern_2020_2024");
        let arch_dir = corpus_root.join("corpora/formal_archive_pre2020");

        for (dir, is_mod) in [(&mod_dir, true), (&arch_dir, false)] {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()))
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.extension().is_some_and(|ext| ext == "txt"))
                .collect();
            entries.sort();
            for p in entries {
                assert!(
                    !p.to_string_lossy().contains("2025") && !p.to_string_lossy().contains("part2"),
                    "LEAKAGE GUARD TRIGGERED on {}",
                    p.display()
                );
                let idx = files.len() as u32;
                assert!(idx < 32, "exceeded 32-bit file_mask");
                files.push((p, idx, is_mod));
            }
        }

        let chunks = build_file_chunks(&files, 64 * 1024 * 1024);
        println!(
            "[1/5] Scanning {} train-only formal files ({} x 64 MiB chunks) ...",
            files.len(),
            chunks.len()
        );

        const NUM_SHARDS: usize = 128;
        let shards: Vec<Mutex<FxHashMap<Box<str>, WordStat>>> =
            (0..NUM_SHARDS).map(|_| Mutex::new(FxHashMap::default())).collect();

        let total_tokens: u64 = chunks
            .par_iter()
            .map(|&(fidx, start, end)| {
                let (ref path, bit_idx, is_mod) = files[fidx];
                let fbit = 1u32 << bit_idx;
                let mut f = File::open(path).expect("open chunk file");
                f.seek(SeekFrom::Start(start)).unwrap();
                let len = (end - start) as usize;
                let mut buf = vec![0u8; len];
                f.read_exact(&mut buf).unwrap();
                let text = String::from_utf8_lossy(&buf);

                let mut local: Vec<FxHashMap<String, (u32, u32)>> =
                    (0..NUM_SHARDS).map(|_| FxHashMap::default()).collect();
                let mut tok_cnt = 0u64;

                for line in text.lines() {
                    let mut cur = String::with_capacity(32);
                    let mut is_first_word_in_sent = true;

                    let flush_tok = |cur: &mut String,
                                     first_in_sent: &mut bool,
                                     local: &mut [FxHashMap<String, (u32, u32)>],
                                     tok_cnt: &mut u64| {
                        let trimmed = cur.trim_matches('\'');
                        if trimmed.len() >= 2 && trimmed.len() <= 64 {
                            *tok_cnt += 1;
                            let is_mid_cap = !*first_in_sent
                                && trimmed.chars().next().is_some_and(char::is_uppercase);
                            let sidx = shard_idx(trimmed, NUM_SHARDS);
                            let ent = local[sidx].entry(trimmed.to_string()).or_insert((0, 0));
                            ent.0 = ent.0.saturating_add(1);
                            if is_mid_cap {
                                ent.1 = ent.1.saturating_add(1);
                            }
                            *first_in_sent = false;
                        }
                        cur.clear();
                    };

                    for ch in line.chars() {
                        let norm_ch = match ch {
                            '’' | '‘' | 'ʼ' => '\'',
                            c => c,
                        };
                        if norm_ch.is_alphanumeric() || norm_ch == '\'' {
                            cur.push(norm_ch);
                        } else {
                            if !cur.is_empty() {
                                flush_tok(
                                    &mut cur,
                                    &mut is_first_word_in_sent,
                                    &mut local,
                                    &mut tok_cnt,
                                );
                            }
                            if matches!(
                                norm_ch,
                                '.' | '!' | '?' | ':' | ';' | '"' | '“' | '«' | '(' | '['
                            ) {
                                is_first_word_in_sent = true;
                            }
                        }
                    }
                    if !cur.is_empty() {
                        flush_tok(&mut cur, &mut is_first_word_in_sent, &mut local, &mut tok_cnt);
                    }
                }

                for (sidx, lmap) in local.into_iter().enumerate() {
                    if lmap.is_empty() {
                        continue;
                    }
                    let mut guard = shards[sidx].lock().unwrap();
                    for (k, (cnt, mid_c)) in lmap {
                        if let Some(st) = guard.get_mut(k.as_str()) {
                            st.total = st.total.saturating_add(cnt);
                            if is_mod {
                                st.modern = st.modern.saturating_add(cnt);
                            }
                            st.mid_cap = st.mid_cap.saturating_add(mid_c);
                            st.file_mask |= fbit;
                        } else {
                            guard.insert(
                                k.into_boxed_str(),
                                WordStat {
                                    total: cnt,
                                    modern: if is_mod { cnt } else { 0 },
                                    mid_cap: mid_c,
                                    file_mask: fbit,
                                },
                            );
                        }
                    }
                }
                tok_cnt
            })
            .sum();

        for sh in shards {
            let map = sh.into_inner().unwrap();
            word_stats.reserve(map.len());
            for (k, v) in map {
                word_stats.insert(k, v);
            }
        }

        println!(
            "      Scanned {} running formal tokens ({} unique surface types) in {:.2} s",
            total_tokens,
            word_stats.len(),
            t0.elapsed().as_secs_f64()
        );
    } else {
        println!("[1/5] Loading cached formal_word_freqs_min2.tsv ...");
        let raw_txt = fs::read_to_string(&freqs_tsv).expect("read formal_word_freqs_min2.tsv");
        word_stats.reserve(4_000_000);
        for line in raw_txt.lines() {
            let mut it = line.split('\t');
            let Some(tok) = it.next() else { continue };
            let tot: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let md: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let mc: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let fc: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            let mask = if fc >= 32 { u32::MAX } else { (1u32 << fc) - 1 };
            word_stats.insert(
                tok.into(),
                WordStat {
                    total: tot,
                    modern: md,
                    mid_cap: mc,
                    file_mask: mask,
                },
            );
        }
        println!(
            "      Loaded {} cached formal word types in {:.2} s",
            word_stats.len(),
            t0.elapsed().as_secs_f64()
        );
    }

    // Write `formal_word_freqs_min2.tsv` if freshly scanned
    let mut freq_rows: Vec<(&str, WordStat)> = word_stats
        .iter()
        .filter_map(|(k, &st)| {
            if st.total >= 2 && k.chars().any(char::is_alphabetic) {
                Some((k.as_ref(), st))
            } else {
                None
            }
        })
        .collect();
    freq_rows.sort_unstable_by(|a, b| b.1.total.cmp(&a.1.total).then_with(|| a.0.cmp(b.0)));

    if rebuild_raw {
        let t_wf = Instant::now();
        let mut w = BufWriter::with_capacity(
            1 << 22,
            File::create(&freqs_tsv).unwrap(),
        );
        for &(tok, st) in &freq_rows {
            writeln!(
                w,
                "{}\t{}\t{}\t{}\t{}",
                tok,
                st.total,
                st.modern,
                st.mid_cap,
                st.file_mask.count_ones()
            )
            .unwrap();
        }
        println!(
            "[2/5] Wrote formal_word_freqs_min2.tsv ({} types >= 2) in {:.2} s",
            freq_rows.len(),
            t_wf.elapsed().as_secs_f64()
        );
    } else {
        println!("[2/5] Using existing formal_word_freqs_min2.tsv ({} types)", freq_rows.len());
    }

    // Collect existing Zemberek ProperNouns, Abbreviations, and Common lemmas
    let mut existing_proper_or_abbr: FxHashSet<String> = FxHashSet::default();
    let mut existing_common_lemmas: FxHashSet<String> = FxHashSet::default();
    for id in 0..(morph.graph.item_count() as u32) {
        let it = morph.graph.item(id);
        let spos = it.secondary_pos();
        let lemma = it.lemma();
        if spos == SecondaryPos::Abbreviation || spos == SecondaryPos::RegularAbbreviation {
            existing_proper_or_abbr.insert(TurkishAlphabet::to_upper_tr(&lemma));
        } else if spos == SecondaryPos::ProperNoun {
            existing_proper_or_abbr.insert(lemma.to_string());
            existing_proper_or_abbr.insert(TurkishAlphabet::normalize_circumflex(&lemma));
        } else {
            existing_common_lemmas.insert(lemma.to_string());
        }
    }

    // Mine Apostrophe Slot Votes across 1.73B formal words (`1_existing_proper_pr_fixes.tsv` & `4_new_proper_and_acronyms_with_apos.tsv`)
    let mut prop_votes: FxHashMap<String, (SlotVotes, Vec<(String, u32)>)> = FxHashMap::default();
    for &(tok, st) in &freq_rows {
        let Some(apos_idx) = tok.find('\'') else { continue };
        if apos_idx < 2 || tok[apos_idx + 1..].contains('\'') {
            continue;
        }
        let base = &tok[..apos_idx];
        let suf = &tok[apos_idx + 1..];
        if suf.is_empty()
            || !is_valid_tr_or_alnum_proper_base(base)
            || !is_valid_tr_chars(suf)
            || has_foreign_qwx(suf)
        {
            continue;
        }
        let ent = prop_votes
            .entry(base.to_string())
            .or_insert_with(|| (SlotVotes::default(), Vec::new()));
        vote_apos_suffix(base, suf, st.total, &mut ent.0.votes);
        ent.0.apos_total = ent.0.apos_total.saturating_add(st.total);
        ent.0.file_mask |= st.file_mask;
        if ent.1.len() < 6 {
            ent.1.push((suf.to_string(), st.total));
        }
    }

    let english_stopwords: FxHashSet<&'static str> = [
        "the", "new", "world", "news", "show", "my", "all", "one", "in", "to", "me", "up",
        "air", "red", "white", "west", "down", "next", "watch", "power", "quick", "will", "wall",
        "web", "now", "how", "who", "why", "what", "when", "where", "with", "from", "this", "that",
        "have", "your", "just", "like", "time", "good", "more", "make", "only", "over", "take",
        "year", "some", "into", "back", "work", "well", "play", "game", "live", "love", "life",
        "home", "page", "free", "view", "open", "high", "best", "team", "club", "star", "and",
        "for", "bi", "ks", "dd", "off",
    ]
    .into_iter()
    .collect();

    let mut pr_fixes_rows = Vec::new();
    let mut new_prop_rows = Vec::new();

    for (base, (sv, examples)) in &prop_votes {
        let low = TurkishAlphabet::to_lower_tr(base);
        if english_stopwords.contains(low.as_str()) {
            continue;
        }
        // Softened Turkish proper-noun typo guard (`*Sinob'un`, `*Zonguldağ'ın`, `*İzmiğ'in`)
        if base.ends_with('ğ') || base.ends_with('Ğ') {
            let mut unsoft: Vec<char> = base.chars().collect();
            *unsoft.last_mut().unwrap() = if base.ends_with('ğ') { 'k' } else { 'K' };
            let k_form: String = unsoft.into_iter().collect();
            if existing_proper_or_abbr.contains(&k_form) {
                continue;
            }
        }

        let mut resolved_votes = sv.votes;
        // Collapse ambiguous voiced/voiceless pairs (`4/5`, `6/7`, `8/9`, `10/11`): if one side won clearly, keep winner; if tied (only genitive `'ın` seen), pick orthographic Turkish voicing!
        for pair_base in [4usize, 6, 8, 10] {
            let v_voiced = resolved_votes[pair_base];
            let v_vless = resolved_votes[pair_base + 1];
            if v_voiced > 0 && v_vless > 0 {
                if v_voiced >= v_vless * 2 {
                    resolved_votes[pair_base + 1] = 0;
                } else if v_vless >= v_voiced * 2 {
                    resolved_votes[pair_base] = 0;
                } else {
                    let is_vless = trailing_digit_tr_phonology(base).map(|x| x.2).unwrap_or_else(|| {
                        let last_ch = low.chars().last().unwrap_or('n');
                        matches!(last_ch, 'f' | 's' | 't' | 'k' | 'ç' | 'ş' | 'h' | 'p')
                    });
                    if is_vless {
                        resolved_votes[pair_base] = 0;
                    } else {
                        resolved_votes[pair_base + 1] = 0;
                    }
                }
            }
        }
        // If P3SG (`12..16`) has strong `'nda/'nde` evidence, suppress corresponding `VOW_*` duplicate vote from `'nın/'nin`
        for v_idx in 0..4 {
            if resolved_votes[12 + v_idx] >= 15 && resolved_votes[12 + v_idx] * 2 >= resolved_votes[v_idx] {
                resolved_votes[v_idx] = 0;
            }
        }

        let vote_sum: u32 = resolved_votes.iter().sum();
        if vote_sum == 0 {
            continue;
        }
        let ex_str = examples
            .iter()
            .map(|(s, c)| format!("'{s}:{c}"))
            .collect::<Vec<_>>()
            .join(",");
        let fcnt = sv.file_mask.count_ones();
        let has_digit = base.chars().any(|c| c.is_ascii_digit());
        let is_acro = base.chars().count() >= 2 && base.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
        let bare_mid = word_stats.get(base.as_str()).map_or(0, |x| x.mid_cap);

        for (sidx, &v) in resolved_votes.iter().enumerate() {
            if (v as f64) / (vote_sum as f64) < 0.20 {
                continue;
            }
            if existing_proper_or_abbr.contains(base) {
                if v >= 24 && sv.apos_total >= 25 && fcnt >= 2 {
                    pr_fixes_rows.push((sv.apos_total, base.clone(), SLOT_NAMES[sidx], v, fcnt, ex_str.clone()));
                }
            } else {
                let standard_ok = v >= 20 && sv.apos_total >= 20 && fcnt >= 2 && (bare_mid >= 5 || sv.apos_total >= 40 || has_digit);
                let high_mid_cap_ok = bare_mid >= 40 && v >= 8 && sv.apos_total >= 10 && fcnt >= 4;
                if standard_ok || high_mid_cap_ok {
                    new_prop_rows.push((
                        sv.apos_total,
                        base.clone(),
                        is_acro,
                        SLOT_NAMES[sidx],
                        bare_mid,
                        fcnt,
                        ex_str.clone(),
                    ));
                }
            }
        }
    }

    pr_fixes_rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    new_prop_rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    {
        let mut w = BufWriter::new(File::create(out_dir.join("1_existing_proper_pr_fixes.tsv")).unwrap());
        for (tot, base, sname, v, fcnt, ex) in &pr_fixes_rows {
            writeln!(w, "{base}\t{sname}\t{tot}\t{v}\t{fcnt}\t{ex}").unwrap();
        }
    }
    {
        let mut w = BufWriter::new(File::create(out_dir.join("4_new_proper_and_acronyms_with_apos.tsv")).unwrap());
        for (tot, base, is_acro, sname, mid, fcnt, ex) in &new_prop_rows {
            writeln!(w, "{base}\t{is_acro}\t{sname}\t{tot}\t{mid}\t{fcnt}\t{ex}").unwrap();
        }
    }
    println!(
        "[3/5] Mined {} existing Pr:/bimodal proper slots and {} new leak-free proper/acronym stems",
        pr_fixes_rows.len(),
        new_prop_rows.len()
    );

    // Mine Leak-Free Common OOV Noun/Adjective Lemmas (`3_common_oov_paradigm_candidates.tsv`)
    let tr_alphabet: Vec<char> = "abcçdefgğhıijklmnoöprsştuüvyzâîû".chars().collect();
    let allowed_compound_prefixes = [
        "biyo", "mikro", "makro", "nöro", "eko", "oto", "tele", "siber", "kripto", "multi",
        "anti", "hiper", "süper", "ultra", "mega", "giga", "nano", "jeo", "sosyo", "psiko",
        "elektro", "hidro", "termo", "kardiyo", "radyo", "foto", "öz", "ön", "eş", "alt", "üst",
    ];

    let oov_cands: Vec<(&str, WordStat)> = freq_rows
        .iter()
        .copied()
        .filter(|&(w, st)| {
            st.total >= 50
                && st.file_mask.count_ones() >= 3
                && w.chars().count() >= 5
                && w.chars().all(char::is_lowercase)
                && !w.contains('\'')
                && !has_foreign_qwx(w)
                && is_valid_tr_chars(w)
                && w.chars().any(TurkishAlphabet::is_vowel)
        })
        .collect();

    let mut oov_rows = Vec::new();
    let mut scratch = AnalyzerScratch::default();
    let mut edit_buf = Vec::with_capacity(1024);

    let mut accepted_oov_set: FxHashSet<String> = FxHashSet::default();
    let explicit_block_oov: FxHashSet<&'static str> = [
        "metod", "standard", "yalnış", "yanlız", "herkez", "orjinal", "şarz", "süpriz",
        "tesbit", "tastik", "meyva", "proğram", "döküman", "hastahane",
        "dersane", "egzos", "egzost", "şöför", "stajer", "karekter", "komser", "parelel",
        "parlemento", "laboratuar", "konservatuar", "repertuar", "iddaa", "idda", "herşey",
        "birşey", "pekçok", "hergün", "hertürlü", "doğalgaz", "hammadde", "onbir", "oniki",
        "onüç", "ondört", "onbeş", "onaltı", "onyedi", "onsekiz", "ondokuz", "yirmibeş",
        "haftasonu", "haftaiçi", "katmadeğer", "elyazmaları", "onbirinci", "şuan", "şuanda",
        "herneyse", "buarada", "birsürü", "tabiki", "hemde", "yinede", "enazından", "birşekilde",
    ]
    .into_iter()
    .collect();

    for (w, st) in oov_cands {
        if explicit_block_oov.contains(w) {
            continue;
        }
        let ana = morph.analyze_word(w, None, &mut scratch);
        let already_lower_known = ana
            .analyses
            .iter()
            .any(|a| a.item.secondary_pos(&morph.graph) != SecondaryPos::ProperNoun);
        if already_lower_known {
            continue;
        }
        // Skip if `w` is an inflected form of an already-accepted higher-frequency OOV lemma (e.g. `internetin` from `internet`, `merciin` from `mercii`)!
        let mut covered_by_accepted_oov = false;
        for (bidx, _) in w.char_indices().skip(4) {
            if accepted_oov_set.contains(&w[..bidx]) {
                covered_by_accepted_oov = true;
                break;
            }
        }
        if covered_by_accepted_oov {
            continue;
        }

        // Open-compound run-on guard: if `w` splits into `u + v` (`u >= 2` chars, `v >= 3` chars, both common Zemberek lemmas),
        // reject unless `u` is an established neoclassical/Turkish closed-compound prefix or `v == "sever"`!
        let char_indices: Vec<usize> = w.char_indices().map(|(i, _)| i).collect();
        let mut is_glued_open_compound = false;
        if char_indices.len() >= 5 {
            for &split_byte in &char_indices[2..char_indices.len() - 2] {
                let left = &w[..split_byte];
                let right = &w[split_byte..];
                if right.chars().count() >= 3
                    && right != "sever"
                    && !allowed_compound_prefixes.contains(&left)
                    && existing_common_lemmas.contains(left)
                    && existing_common_lemmas.contains(right)
                {
                    is_glued_open_compound = true;
                    break;
                }
            }
        }
        if is_glued_open_compound {
            continue;
        }

        // 1-edit & diacritic typo guard: reject if any 1-edit neighbor has >= 6x higher formal frequency!
        generate_1edit_neighbors(w, &tr_alphabet, &mut edit_buf);
        let max_neighbor_freq = edit_buf
            .iter()
            .filter_map(|nb| word_stats.get(nb.as_str()).map(|x| x.total))
            .max()
            .unwrap_or(0);
        if max_neighbor_freq >= st.total.saturating_mul(6) {
            continue;
        }
        let mut soft_w = w.to_string();
        let mut voicing = false;
        if w.ends_with('k') || w.ends_with('p') || w.ends_with('ç') {
            let mut chs: Vec<char> = w.chars().collect();
            let last = *chs.last().unwrap();
            *chs.last_mut().unwrap() = match last {
                'k' => 'ğ',
                'p' => 'b',
                'ç' => 'c',
                c => c,
            };
            soft_w = chs.into_iter().collect();
        }

        let probe_infs = [
            (format!("{w}lar"), false),
            (format!("{w}ler"), false),
            (format!("{w}da"), false),
            (format!("{w}de"), false),
            (format!("{w}ta"), false),
            (format!("{w}te"), false),
            (format!("{w}dan"), false),
            (format!("{w}den"), false),
            (format!("{w}tan"), false),
            (format!("{w}ten"), false),
            (format!("{w}la"), false),
            (format!("{w}le"), false),
            (format!("{w}ın"), false),
            (format!("{w}in"), false),
            (format!("{w}un"), false),
            (format!("{w}ün"), false),
            (format!("{w}ı"), false),
            (format!("{w}i"), false),
            (format!("{w}u"), false),
            (format!("{w}ü"), false),
            (format!("{w}nın"), false),
            (format!("{w}nin"), false),
            (format!("{w}nun"), false),
            (format!("{w}nün"), false),
            (format!("{w}ya"), false),
            (format!("{w}ye"), false),
            (format!("{w}sı"), false),
            (format!("{w}si"), false),
            (format!("{w}su"), false),
            (format!("{w}sü"), false),
            (format!("{soft_w}ı"), true),
            (format!("{soft_w}i"), true),
            (format!("{soft_w}u"), true),
            (format!("{soft_w}ü"), true),
            (format!("{soft_w}ın"), true),
            (format!("{soft_w}in"), true),
            (format!("{soft_w}un"), true),
            (format!("{soft_w}ün"), true),
            (format!("{soft_w}a"), true),
            (format!("{soft_w}e"), true),
        ];

        let mut slot_hits = 0usize;
        let mut inf_sum = 0u32;
        let mut soft_sum = 0u32;
        let mut unsoft_vow_sum = 0u32;
        let mut front_hits = 0u32;
        let mut back_hits = 0u32;
        let mut sample_vec = Vec::new();

        for (inf, is_soft) in &probe_infs {
            if (*is_soft && soft_w == w) || existing_common_lemmas.contains(inf.as_str()) {
                continue;
            }
            let cnt = word_stats.get(inf.as_str()).map_or(0, |x| x.total);
            if cnt >= 5 {
                slot_hits += 1;
                inf_sum = inf_sum.saturating_add(cnt);
                if *is_soft {
                    soft_sum += cnt;
                } else if matches!(
                    inf.strip_prefix(w),
                    Some("ı" | "i" | "u" | "ü" | "ın" | "in" | "un" | "ün" | "a" | "e")
                ) {
                    unsoft_vow_sum += cnt;
                }
                let suf_part = if *is_soft {
                    inf.strip_prefix(&soft_w).unwrap_or("")
                } else {
                    inf.strip_prefix(w).unwrap_or("")
                };
                if suf_part.chars().any(|c| matches!(c, 'e' | 'i' | 'ö' | 'ü')) {
                    front_hits += cnt;
                } else if suf_part.chars().any(|c| matches!(c, 'a' | 'ı' | 'o' | 'u')) {
                    back_hits += cnt;
                }
                if sample_vec.len() < 5 {
                    sample_vec.push(format!("{inf}({cnt})"));
                }
            }
        }

        // Also skip if `w` is itself an already-pluralized form (`*mühimmatlar` where `mühimmat` exists)
        if let Some(base_sg) = w.strip_suffix("lar").or_else(|| w.strip_suffix("ler")) {
            if word_stats.get(base_sg).map_or(0, |x| x.total) >= 20 {
                continue;
            }
        }

        // Require bare lemma to appear at least 1/6th as often as its probed inflections (prevents truncated-root ghosts like `mücade` -> `mücadele`)!
        if slot_hits >= 3 && inf_sum >= 25 && st.total.saturating_mul(6) >= inf_sum {
            accepted_oov_set.insert(w.to_string());
            if soft_w != w && soft_sum > unsoft_vow_sum * 2 {
                voicing = true;
            }
            let last_v = w.chars().rev().find(|&c| TurkishAlphabet::is_vowel(c));
            let ortho_back = matches!(last_v, Some('a' | 'ı' | 'o' | 'u' | 'â' | 'û'));
            let inv_harmony = ortho_back && front_hits > back_hits.saturating_mul(3) && front_hits >= 20;
            oov_rows.push((
                st.total + inf_sum,
                w.to_string(),
                voicing,
                inv_harmony,
                st.total,
                inf_sum,
                slot_hits,
                st.file_mask.count_ones(),
                sample_vec.join(", "),
            ));
        }
    }

    oov_rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    {
        let mut w = BufWriter::new(File::create(out_dir.join("3_common_oov_paradigm_candidates.tsv")).unwrap());
        for (_, lemma, voic, inv_h, bare, inf_s, slots, fcnt, ex) in &oov_rows {
            writeln!(
                w,
                "{lemma}\t{voic}\t{inv_h}\t{bare}\t{inf_s}\t{slots}\t{fcnt}\t{ex}"
            )
            .unwrap();
        }
    }
    println!(
        "[4/5] Mined {} validated leak-free common OOV lemmas",
        oov_rows.len()
    );

    // Lever 3: Zero-Frequency "Ghost-Stem" Typo-Collision Detector (`7_zero_freq_ghost_collisions.tsv`)
    // Build prefix-summed frequency index (for prefixes of length 3..=16) so we can check in O(1)
    // whether ANY inflected form starting with a Zemberek stem ever appeared in 1.73B formal words!
    let mut prefix_freq: FxHashMap<String, u64> = FxHashMap::default();
    for &(tok, st) in &freq_rows {
        if !tok.chars().next().is_some_and(char::is_lowercase) {
            continue;
        }
        let mut c_count = 0usize;
        for (bidx, _) in tok.char_indices() {
            if c_count >= 3 && c_count <= 14 {
                *prefix_freq.entry(tok[..bidx].to_string()).or_insert(0) += st.total as u64;
            }
            c_count += 1;
        }
        if c_count >= 3 && c_count <= 14 {
            *prefix_freq.entry(tok.to_string()).or_insert(0) += st.total as u64;
        }
    }

    let mut ghost_rows = Vec::new();
    for id in 0..(morph.graph.item_count() as u32) {
        let it = morph.graph.item(id);
        let ppos = it.primary_pos();
        let spos = it.secondary_pos();
        let rattrs = it.root_attrs();
        if spos != SecondaryPos::None
            || rattrs.contains(RootAttribute::Dummy)
            || rattrs.contains(RootAttribute::CompoundP3sg)
            || rattrs.contains(RootAttribute::CompoundP3sgRoot)
        {
            continue;
        }
        let lemma = it.lemma();
        if TurkishAlphabet::contains_circumflex(&lemma) {
            continue;
        }
        let root_str = if ppos == PrimaryPos::Verb {
            lemma
                .strip_suffix("mak")
                .or_else(|| lemma.strip_suffix("mek"))
                .unwrap_or(&lemma)
        } else {
            lemma.as_ref()
        };
        let char_len = root_str.chars().count();
        if !(3..=12).contains(&char_len) || !root_str.chars().all(char::is_lowercase) {
            continue;
        }
        let fam_freq = prefix_freq.get(root_str).copied().unwrap_or(0);
        let bare_freq = word_stats.get(lemma.as_ref()).map_or(0, |x| x.total) as u64;
        let max_seen = fam_freq.max(bare_freq);
        if max_seen > 1 {
            continue;
        }

        // Check if `root_str` sits within 1 edit of a high-frequency stem/word (`prefix_freq >= 15_000`)!
        generate_1edit_neighbors(root_str, &tr_alphabet, &mut edit_buf);
        let mut best_nb: Option<(String, u64)> = None;
        for nb in &edit_buf {
            if nb.chars().count() < 3 {
                continue;
            }
            let nbf = prefix_freq.get(nb.as_str()).copied().unwrap_or(0);
            if nbf >= 15_000 && best_nb.as_ref().is_none_or(|b| nbf > b.1) {
                best_nb = Some((nb.clone(), nbf));
            }
        }
        if let Some((nb_str, nb_freq)) = best_nb {
            ghost_rows.push((
                nb_freq,
                root_str.to_string(),
                lemma.to_string(),
                format!("{ppos:?}"),
                rattrs.contains(RootAttribute::Ext),
                max_seen,
                nb_str,
            ));
        }
    }
    ghost_rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    {
        let mut w = BufWriter::new(File::create(out_dir.join("7_zero_freq_ghost_collisions.tsv")).unwrap());
        for (nbf, rstr, lem, pos_s, is_ext, fseen, nb) in &ghost_rows {
            writeln!(w, "{rstr}\t{lem}\t{pos_s}\t{is_ext}\t{fseen}\t{nb}\t{nbf}").unwrap();
        }
    }

    // Lever 4: Mine High-Precision Train-Only `REP` Pairs from `zemberek_studio.zmbk` `SECT_NORM_KNOWLEDGE`
    let mut rep_rows: Vec<(u32, String, String, &'static str)> = Vec::new();
    if studio_pack_path.exists() {
        let st_aligned = read_aligned_pack(&studio_pack_path);
        let st_pack = ZmbkPack::parse(pack_slice(&st_aligned), true).expect("parse studio zmbk");
        if let Ok((_, nk_bytes)) = st_pack.section_bytes(SECT_NORM_KNOWLEDGE) {
            let nk = NormKnowledgeView::from_section_bytes(nk_bytes).expect("parse norm knowledge");

            // A. Suffix confusion rules (`support >= 15`, `precision >= 0.85`, `len >= 3 chars`)
            for ch in "abcçdefgğhıijklmnoöprsştuüvyz".chars() {
                for sr in nk.suffix_rules_for_last_char(ch) {
                    if sr.support >= 15
                        && sr.precision >= 0.85
                        && sr.raw_suffix != sr.norm_suffix
                        && sr.raw_suffix.chars().count() >= 3
                        && sr.norm_suffix.chars().count() >= 3
                        && sr.raw_suffix.len() <= 20
                        && is_valid_tr_chars(sr.raw_suffix)
                        && is_valid_tr_chars(sr.norm_suffix)
                        && !has_foreign_qwx(sr.raw_suffix)
                    {
                        rep_rows.push((
                            sr.support,
                            sr.raw_suffix.to_string(),
                            sr.norm_suffix.to_string(),
                            "suffix",
                        ));
                    }
                }
            }

            // B. Whole-word / split `parallel1ToN` confusions (`count >= 5`, `keep_count == 0`, not already a valid formal Turkish word!)
            for idx in 0..nk.p1_len() {
                let (raw_w, rev) = nk.p1_entry_at(idx);
                if rev.keep_count > 0
                    || rev.is_empty()
                    || raw_w.chars().count() < 4
                    || raw_w.len() > 22
                    || has_foreign_qwx(raw_w)
                    || !is_valid_tr_chars(raw_w)
                {
                    continue;
                }
                if raw_w.starts_with("makina") {
                    continue;
                }
                let (best_norm, best_cnt) = rev.target(0);
                let is_split_target = best_norm.contains(' ');
                // Skip if `raw_w` is frequent in formal prose UNLESS it is a genuine 2-word split typo!
                if !is_split_target && word_stats.get(raw_w).map_or(0, |x| x.total) >= 25 {
                    continue;
                }
                let ana = morph.analyze_word(raw_w, None, &mut scratch);
                let valid_non_ext = ana.analyses.iter().any(|a| {
                    let rat = a.item.root_attrs(&morph.graph);
                    !rat.contains(RootAttribute::Ext) && !rat.contains(RootAttribute::Informal)
                });
                if valid_non_ext && !matches!(raw_w, "şuan" | "şuanda") {
                    continue;
                }

                if best_cnt < 5
                    || (best_cnt as f32) / (rev.total_count.max(1) as f32) < 0.75
                    || best_norm == raw_w
                {
                    continue;
                }
                let rep_target = best_norm.replace(' ', "_");
                if rep_target
                    .split('_')
                    .all(|part| is_valid_tr_chars(part) && !has_foreign_qwx(part))
                {
                    let same_len = raw_w.chars().count() == rep_target.chars().count() && !rep_target.contains('_');
                    if same_len {
                        let diffs: Vec<(char, char)> = raw_w
                            .chars()
                            .zip(rep_target.chars())
                            .filter(|(a, b)| a != b)
                            .collect();
                        if diffs.len() == 1 {
                            let (ca, cb) = diffs[0];
                            let is_map_pair = matches!(
                                (ca, cb),
                                ('c', 'ç')
                                    | ('ç', 'c')
                                    | ('s', 'ş')
                                    | ('ş', 's')
                                    | ('g', 'ğ')
                                    | ('ğ', 'g')
                                    | ('i', 'ı')
                                    | ('ı', 'i')
                                    | ('o', 'ö')
                                    | ('ö', 'o')
                                    | ('u', 'ü')
                                    | ('ü', 'u')
                            );
                            if is_map_pair {
                                continue;
                            }
                        }
                    }
                    rep_rows.push((best_cnt, raw_w.to_string(), rep_target, "word"));
                }
            }
        }
    }

    rep_rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut seen_rep = FxHashSet::default();
    {
        let mut w = BufWriter::new(File::create(out_dir.join("8_mined_rep_pairs.tsv")).unwrap());
        let mut kept = 0usize;
        for (sup, pat, rep, kind) in &rep_rows {
            if seen_rep.insert((pat.clone(), rep.clone())) {
                writeln!(w, "{pat}\t{rep}\t{sup}\t{kind}").unwrap();
                kept += 1;
                if kept >= 800 {
                    break;
                }
            }
        }
        println!(
            "[5/5] Mined {} zero-freq 1-edit ghost stems and {} train-only REP pairs in {:.2} s total!",
            ghost_rows.len(),
            kept,
            t0.elapsed().as_secs_f64()
        );
    }
}
