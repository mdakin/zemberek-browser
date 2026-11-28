#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use zemberek_core::{PrimaryPos, SecondaryPos};
use zemberek_morph::{AnalysisItem, LexiconGraph, SingleAnalysis, TurkishMorphology, WordAnalysis};
use zemberek_pack::morph_fst::MorphFstView;
use zemberek_pack::mphf::MphfI16WeightTableView;
use zemberek_pack::{PackError, ZmbkPack, SECT_AMBIG_QWT};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DecodeMode {
    #[default]
    Viterbi,
    Beam(usize),
    Greedy,
}

#[derive(Clone, Debug)]
pub struct SentenceWordAnalysis {
    pub best_analysis: SingleAnalysis,
    pub word_analysis: WordAnalysis,
}

#[derive(Clone, Debug)]
pub struct SentenceAnalysis {
    pub sentence: String,
    pub word_analyses: Vec<SentenceWordAnalysis>,
    pub score: f32,
}

const F20_PREFIXES: [&str; 16] = [
    "20:0-", "20:1-", "20:2-", "20:3-", "20:4-", "20:5-", "20:6-", "20:7-", "20:8-", "20:9-",
    "20:10-", "20:11-", "20:12-", "20:13-", "20:14-", "20:15-",
];

const F22_KEYS: [&str; 16] = [
    "22:0", "22:1", "22:2", "22:3", "22:4", "22:5", "22:6", "22:7", "22:8", "22:9", "22:10",
    "22:11", "22:12", "22:13", "22:14", "22:15",
];

const POW31: [i32; 256] = {
    let mut arr = [1i32; 256];
    let mut i = 1;
    while i < 256 {
        arr[i] = arr[i - 1].wrapping_mul(31);
        i += 1;
    }
    arr
};

#[inline]
const fn const_java_hc(bytes: &[u8]) -> i32 {
    let mut h = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        h = h.wrapping_mul(31).wrapping_add(bytes[i] as i32);
        i += 1;
    }
    h
}

const HC_2_COLON: i32 = const_java_hc(b"2:");
const HC_3_COLON: i32 = const_java_hc(b"3:");
const HC_4_COLON: i32 = const_java_hc(b"4:");
const HC_9_COLON: i32 = const_java_hc(b"9:");
const HC_10_COLON: i32 = const_java_hc(b"10:");
const HC_10B_COLON: i32 = const_java_hc(b"10b:");
const HC_10C_COLON: i32 = const_java_hc(b"10c:");
const HC_15_COLON: i32 = const_java_hc(b"15:");
const HC_17_COLON: i32 = const_java_hc(b"17:");
const HC_P_INIT_PROPER: i32 = const_java_hc(b"P:INIT_PROPER:");
const HC_P_PROPER: i32 = const_java_hc(b"P:PROPER:");

const HC_20_PREFIXES: [i32; 16] = [
    const_java_hc(b"20:0-"),
    const_java_hc(b"20:1-"),
    const_java_hc(b"20:2-"),
    const_java_hc(b"20:3-"),
    const_java_hc(b"20:4-"),
    const_java_hc(b"20:5-"),
    const_java_hc(b"20:6-"),
    const_java_hc(b"20:7-"),
    const_java_hc(b"20:8-"),
    const_java_hc(b"20:9-"),
    const_java_hc(b"20:10-"),
    const_java_hc(b"20:11-"),
    const_java_hc(b"20:12-"),
    const_java_hc(b"20:13-"),
    const_java_hc(b"20:14-"),
    const_java_hc(b"20:15-"),
];

fn java_hc_and_u16_len(s: &str) -> (i32, u16) {
    let mut h: i32 = 0;
    let mut len: u16 = 0;
    if s.is_ascii() {
        for &b in s.as_bytes() {
            h = h.wrapping_mul(31).wrapping_add(b as i32);
        }
        len = s.len() as u16;
    } else {
        let mut buf = [0u16; 2];
        for ch in s.chars() {
            if (ch as u32) <= 0xFFFF {
                h = h.wrapping_mul(31).wrapping_add(ch as i32);
                len += 1;
            } else {
                for &u in ch.encode_utf16(&mut buf).iter() {
                    h = h.wrapping_mul(31).wrapping_add(u as i32);
                    len += 1;
                }
            }
        }
    }
    (h, len)
}

#[inline]
fn append_hc(h_prefix: i32, suffix_hc: i32, suffix_u16_len: u16) -> Option<i32> {
    let l = suffix_u16_len as usize;
    if l < POW31.len() {
        Some(h_prefix.wrapping_mul(POW31[l]).wrapping_add(suffix_hc))
    } else {
        None
    }
}

#[inline]
fn append_dash(h: i32) -> i32 {
    h.wrapping_mul(31).wrapping_add(b'-' as i32)
}

fn hash64_str(s: &str) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

#[inline]
fn mix_slot<const BITS: u32>(key: u64) -> usize {
    let mut z = (key ^ (key >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z >> (64 - BITS)) as usize
}

/// Exact structural key for `AnalysisItem::Static` candidates (`<= 14` morphemes).
#[derive(Clone, Copy, PartialEq, Eq)]
struct ExactCandKey {
    item_id: u32,
    surf_flags: u8,
    morph_len: u8,
    morph_ids: [u8; 14],
}

#[inline]
fn compute_surf_flags(sa: &SingleAnalysis, sec_pos: SecondaryPos) -> u8 {
    let stem = sa.stem();
    let has_ending = sa.morphemes.iter().skip(1).any(|m| !m.surface.is_empty());
    let is_dot = stem == "." && !has_ending;
    let starts_lt = stem.starts_with('<') || (stem.is_empty() && sa.ending().starts_with('<'));
    let case_bits = if !starts_lt && sec_pos == SecondaryPos::ProperNoun {
        let first_ch = stem
            .chars()
            .next()
            .or_else(|| sa.morphemes.iter().skip(1).find_map(|m| m.surface.chars().next()));
        match first_ch {
            Some(c) if c.is_uppercase() => 1u8,
            Some(c) if c.is_lowercase() => 2u8,
            _ => 0u8,
        }
    } else {
        0u8
    };
    case_bits | (if is_dot { 4 } else { 0 }) | (if starts_lt { 8 } else { 0 })
}

impl ExactCandKey {
    #[inline]
    fn from_analysis(sa: &SingleAnalysis, sec_pos: SecondaryPos) -> Option<(Self, u64)> {
        let AnalysisItem::Static(item_id) = sa.item else {
            return None;
        };
        if sa.morphemes.len() > 14 {
            return None;
        }
        let surf_flags = compute_surf_flags(sa, sec_pos);

        let mut morph_ids = [0u8; 14];
        let mut h = (item_id as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((surf_flags as u64) << 40);
        for (i, md) in sa.morphemes.iter().enumerate() {
            morph_ids[i] = md.morpheme_id;
            h = (h ^ (md.morpheme_id as u64)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        Some((
            Self {
                item_id,
                surf_flags,
                morph_len: sa.morphemes.len() as u8,
                morph_ids,
            },
            h,
        ))
    }
}

const RUNTIME_CAND_BITS: u32 = 9; // 512 2-way slots (~22 KiB) for numerals, dates, and OOV proper nouns
const RUNTIME_CAND_SIZE: usize = 1 << RUNTIME_CAND_BITS;
const RUNTIME_CAND_MASK: usize = RUNTIME_CAND_SIZE - 1;

#[derive(Clone, Copy, PartialEq, Eq)]
struct RuntimeCandKey {
    lemma_len: u8,
    lemma_bytes: [u8; 23],
    primary_pos: u8,
    sec_pos: u8,
    surf_flags: u8,
    morph_len: u8,
    morph_ids: [u8; 14],
}

impl RuntimeCandKey {
    #[inline]
    fn from_analysis(sa: &SingleAnalysis) -> Option<(Self, u64)> {
        let AnalysisItem::Runtime {
            ref lemma,
            primary_pos,
            secondary_pos,
            ..
        } = sa.item
        else {
            return None;
        };
        let lb = lemma.as_bytes();
        if lb.len() > 23 || sa.morphemes.len() > 14 {
            return None;
        }
        let surf_flags = compute_surf_flags(sa, secondary_pos);
        let mut lemma_bytes = [0u8; 23];
        lemma_bytes[..lb.len()].copy_from_slice(lb);

        let mut h = 0xCBF2_9CE4_8422_2325u64
            ^ ((primary_pos as u64) << 16)
            ^ ((secondary_pos as u64) << 24)
            ^ ((surf_flags as u64) << 32);
        for &b in lb {
            h = (h ^ (b as u64)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        let mut morph_ids = [0u8; 14];
        for (i, md) in sa.morphemes.iter().enumerate() {
            morph_ids[i] = md.morpheme_id;
            h = (h ^ (md.morpheme_id as u64)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        Some((
            Self {
                lemma_len: lb.len() as u8,
                lemma_bytes,
                primary_pos: primary_pos as u8,
                sec_pos: secondary_pos as u8,
                surf_flags,
                morph_len: sa.morphemes.len() as u8,
                morph_ids,
            },
            h,
        ))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct IgSpan {
    start: u16,
    end: u16,
    hc: i32,
    u16_len: u16,
}

#[derive(Debug)]
struct CandTemplate {
    r_ig: String,
    lemma_len: u16,
    lemma_hc: i32,
    lemma_u16_len: u16,
    ig_count: u8,
    igs_inline: [IgSpan; 4],
    igs_extra: Vec<IgSpan>,
    r_ig_hc: i32,
    r_ig_u16_len: u16,
    last_group_hc: i32,
    last_group_u16_len: u16,
    f2_prefix_hc: Option<i32>,
    f3_prefix_hc: Option<i32>,
    f9_prefix_hc: Option<i32>,
    f17_prefix_hc: Option<i32>,
    f15_part1_hc: Option<i32>,
    uni_non_init: f32,
    uni_init: f32,
    c10b_score: f32,
    c10c_score: f32,
    is_non_begin_verb: bool,
    is_end_or_dot: bool,
    last_group_hash: u64,
    ig_joined_hash: u64,
    r_ig_hash: u64,
    bi_state_hash: u64,
}

impl CandTemplate {
    #[inline]
    fn lemma_str(&self) -> &str {
        &self.r_ig[..self.lemma_len as usize]
    }

    #[inline]
    fn ig_len(&self) -> usize {
        self.ig_count as usize
    }

    #[inline]
    fn ig_at(&self, idx: usize) -> (IgSpan, &str) {
        let sp = if idx < 4 {
            self.igs_inline[idx]
        } else {
            self.igs_extra[idx - 4]
        };
        (sp, &self.r_ig[sp.start as usize..sp.end as usize])
    }

    #[inline]
    fn last_group_str(&self) -> &str {
        let n = self.ig_count as usize;
        if n == 0 {
            ""
        } else {
            self.ig_at(n - 1).1
        }
    }
}

#[derive(Clone, Debug)]
struct CandRef {
    tpl: Rc<CandTemplate>,
    uni_score: f32,
}

impl CandRef {
    #[inline]
    fn new(tpl: Rc<CandTemplate>, is_sentence_initial: bool) -> Self {
        let uni_score = if is_sentence_initial {
            tpl.uni_init
        } else {
            tpl.uni_non_init
        };
        Self { tpl, uni_score }
    }
}

#[derive(Clone, Copy, Debug)]
struct HypNode {
    parent_hyp: u32,
    prev_cand_idx: u16,
    curr_cand_idx: u16,
    score: f32,
}

impl HypNode {
    const NONE: u32 = u32::MAX;
}

const CACHE_BITS: u32 = 14; // 16,384 interleaved slots (1.0 MiB total across 4 tables — fits in L2/L3!)
const CACHE_SIZE: usize = 1 << CACHE_BITS;
const CACHE_MASK: usize = CACHE_SIZE - 1;

const CAND_CACHE_BITS: u32 = 14; // 16,384 2-way slots
const CAND_CACHE_SIZE: usize = 1 << CAND_CACHE_BITS;
const CAND_CACHE_MASK: usize = CAND_CACHE_SIZE - 1;

const FP_BITMAP_BITS: u32 = 24; // 16,777,216 bits = 2 MiB exact 24-bit pre-filter (~98% reject rate!)
const FP_BITMAP_MASK: u32 = (1 << FP_BITMAP_BITS) - 1;
const FP_BITMAP_U64S: usize = (1 << FP_BITMAP_BITS) / 64;

#[repr(C)]
#[derive(Clone, Copy)]
struct TransSlot {
    key: u64,
    val: f32,
}

impl TransSlot {
    const EMPTY: Self = Self {
        key: u64::MAX,
        val: 0.0,
    };
}

/// Strictly bounded L1 candidate, transition, and DP scratch space (`0` per-word heap allocations).
pub struct DisambigScratch {
    cand_l1: Vec<Option<(ExactCandKey, Rc<CandTemplate>)>>,
    runtime_cand_l1: Vec<Option<(RuntimeCandKey, Rc<CandTemplate>)>>,
    unk_non_dot_tpl: Option<Rc<CandTemplate>>,
    bi_cache: Vec<TransSlot>,
    f2_cache: Vec<TransSlot>,
    f15_cache: Vec<TransSlot>,
    f17_cache: Vec<TransSlot>,
    hyp_arena: Vec<HypNode>,
    current_hyps: Vec<u32>,
    next_hyps: Vec<u32>,
    bi_scores: Vec<f32>,
    f2_scores: Vec<f32>,
    best_score_grid: Vec<f32>,
    best_parent_grid: Vec<u32>,
    pp_cands_buf: Vec<CandRef>,
    p_cands_buf: Vec<CandRef>,
    cur_cands_buf: Vec<CandRef>,
}

impl Default for DisambigScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl DisambigScratch {
    pub fn new() -> Self {
        Self {
            cand_l1: alloc::vec![None; CAND_CACHE_SIZE],
            runtime_cand_l1: alloc::vec![None; RUNTIME_CAND_SIZE],
            unk_non_dot_tpl: None,
            bi_cache: alloc::vec![TransSlot::EMPTY; CACHE_SIZE],
            f2_cache: alloc::vec![TransSlot::EMPTY; CACHE_SIZE],
            f15_cache: alloc::vec![TransSlot::EMPTY; CACHE_SIZE],
            f17_cache: alloc::vec![TransSlot::EMPTY; CACHE_SIZE],
            hyp_arena: Vec::with_capacity(256),
            current_hyps: Vec::with_capacity(64),
            next_hyps: Vec::with_capacity(64),
            bi_scores: Vec::with_capacity(64),
            f2_scores: Vec::with_capacity(64),
            best_score_grid: Vec::with_capacity(64),
            best_parent_grid: Vec::with_capacity(64),
            pp_cands_buf: Vec::with_capacity(16),
            p_cands_buf: Vec::with_capacity(16),
            cur_cands_buf: Vec::with_capacity(16),
        }
    }
}

#[inline]
fn fast_lookup_parts(
    weights: &MphfI16WeightTableView<'_>,
    fp_bitmap: &[u64; FP_BITMAP_U64S],
    parts: &[&str],
    prefix_hc: i32,
    suf_hc: i32,
    suf_u16_len: u16,
) -> f32 {
    if let Some(hc) = append_hc(prefix_hc, suf_hc, suf_u16_len) {
        let fp27 = (hc as u32) & 0x07FF_FFFF;
        let b = (fp27 & FP_BITMAP_MASK) as usize;
        if (fp_bitmap[b >> 6] & (1u64 << (b & 63))) == 0 {
            return 0.0;
        }
        return weights.get_with_fp27(parts, fp27);
    }
    weights.get_str_parts(parts)
}

impl CandTemplate {
    fn from_special(
        tok: &str,
        r_ig_str: &str,
        is_end_or_dot: bool,
        weights: &MphfI16WeightTableView<'_>,
        fp_bitmap: &[u64; FP_BITMAP_U64S],
        f22_weights: &[f32; 16],
    ) -> Rc<Self> {
        let (lemma_hc, lemma_u16_len) = java_hc_and_u16_len(tok);
        let r_ig = String::from(r_ig_str);
        let (r_ig_hc, r_ig_u16_len) = java_hc_and_u16_len(&r_ig);
        let ig_start = (tok.len() + 1) as u16;
        let ig_end = r_ig.len() as u16;
        let mut igs_inline = [IgSpan::default(); 4];
        igs_inline[0] = IgSpan {
            start: ig_start,
            end: ig_end,
            hc: lemma_hc,
            u16_len: lemma_u16_len,
        };

        let base_uni = compute_base_uni_score(
            &r_ig,
            tok.len(),
            lemma_hc,
            lemma_u16_len,
            r_ig_hc,
            r_ig_u16_len,
            1,
            &igs_inline,
            &[],
            weights,
            fp_bitmap,
            f22_weights,
        );
        let c10b_score = fast_lookup_parts(
            weights,
            fp_bitmap,
            &["10b:", tok],
            HC_10B_COLON,
            lemma_hc,
            lemma_u16_len,
        );
        let c10c_score = fast_lookup_parts(
            weights,
            fp_bitmap,
            &["10c:", tok],
            HC_10C_COLON,
            lemma_hc,
            lemma_u16_len,
        );

        let f2_prefix_hc = append_hc(HC_2_COLON, r_ig_hc, r_ig_u16_len).map(append_dash);
        let f3_prefix_hc = append_hc(HC_3_COLON, r_ig_hc, r_ig_u16_len).map(append_dash);
        let f9_prefix_hc = append_hc(HC_9_COLON, lemma_hc, lemma_u16_len).map(append_dash);
        let f17_prefix_hc = append_hc(HC_17_COLON, lemma_hc, lemma_u16_len).map(append_dash);
        let f15_part1_hc = append_hc(HC_15_COLON, lemma_hc, lemma_u16_len).map(append_dash);

        let last_group_hash = hash64_str(tok);
        let ig_joined_hash = last_group_hash;
        let r_ig_hash = hash64_str(&r_ig);
        let bi_state_hash = (r_ig_hash << 2) | (if is_end_or_dot { 1 } else { 0 });

        Rc::new(Self {
            r_ig,
            lemma_len: tok.len() as u16,
            lemma_hc,
            lemma_u16_len,
            ig_count: 1,
            igs_inline,
            igs_extra: Vec::new(),
            r_ig_hc,
            r_ig_u16_len,
            last_group_hc: lemma_hc,
            last_group_u16_len: lemma_u16_len,
            f2_prefix_hc,
            f3_prefix_hc,
            f9_prefix_hc,
            f17_prefix_hc,
            f15_part1_hc,
            uni_non_init: base_uni,
            uni_init: base_uni,
            c10b_score,
            c10c_score,
            is_non_begin_verb: false,
            is_end_or_dot,
            last_group_hash,
            ig_joined_hash,
            r_ig_hash,
            bi_state_hash,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn from_analysis(
        sa: &SingleAnalysis,
        graph: &LexiconGraph<'_>,
        fst: &MorphFstView<'_>,
        weights: &MphfI16WeightTableView<'_>,
        fp_bitmap: &[u64; FP_BITMAP_U64S],
        f22_weights: &[f32; 16],
        proper_weight: f32,
        lower_proper_weight: f32,
    ) -> Rc<Self> {
        let lemma_cow = sa.item.lemma(graph);
        let lemma_ref = lemma_cow.as_ref();
        let (lemma_hc, lemma_u16_len) = java_hc_and_u16_len(lemma_ref);
        let sec_pos = sa.item.secondary_pos(graph);
        let sp = if sec_pos == SecondaryPos::None {
            ""
        } else {
            sec_pos.name()
        };

        let group_count = sa.group_count();
        let mut r_ig = String::with_capacity(
            lemma_ref.len() + 1 + sp.len() + sa.morphemes.len() * 5 + group_count,
        );
        r_ig.push_str(lemma_ref);
        let lemma_len = lemma_ref.len();
        r_ig.push('+');
        let ig_joined_start = r_ig.len();

        let mut igs_inline = [IgSpan::default(); 4];
        let mut igs_extra = if group_count > 4 {
            Vec::with_capacity(group_count - 4)
        } else {
            Vec::new()
        };

        for g in 0..group_count {
            if g > 0 {
                r_ig.push('+');
            }
            let start = r_ig.len();
            if g == 0 && !sp.is_empty() {
                r_ig.push_str(sp);
            }
            for md in sa.group_slice(g) {
                r_ig.push_str(fst.morpheme_id_str(md.morpheme_id));
            }
            let end = r_ig.len();
            let (hc, u16_len) = java_hc_and_u16_len(&r_ig[start..end]);
            let sp_item = IgSpan {
                start: start as u16,
                end: end as u16,
                hc,
                u16_len,
            };
            if let Some(slot) = igs_inline.get_mut(g) {
                *slot = sp_item;
            } else {
                igs_extra.push(sp_item);
            }
        }
        let (r_ig_hc, r_ig_u16_len) = java_hc_and_u16_len(&r_ig);

        let stem = sa.stem();
        let has_ending = sa.morphemes.iter().skip(1).any(|m| !m.surface.is_empty());
        let is_end_or_dot = stem == "." && !has_ending;
        let is_special =
            stem.starts_with('<') || (stem.is_empty() && sa.ending().starts_with('<'));
        let is_proper = !is_special && sec_pos == SecondaryPos::ProperNoun;
        let is_verb = !is_special && sa.item.primary_pos(graph) == PrimaryPos::Verb;

        let (first_upper_proper, first_lower_proper) = if is_proper {
            let fc_opt = stem
                .chars()
                .next()
                .or_else(|| sa.morphemes.iter().skip(1).find_map(|m| m.surface.chars().next()));
            match fc_opt {
                Some(fc) => (fc.is_uppercase(), fc.is_lowercase()),
                None => (false, false),
            }
        } else {
            (false, false)
        };

        let base_uni = compute_base_uni_score(
            &r_ig,
            lemma_len,
            lemma_hc,
            lemma_u16_len,
            r_ig_hc,
            r_ig_u16_len,
            group_count,
            &igs_inline,
            &igs_extra,
            weights,
            fp_bitmap,
            f22_weights,
        );
        let lemma_in_rig = &r_ig[..lemma_len];
        let (uni_init, uni_non_init) = if first_upper_proper {
            (
                base_uni
                    + fast_lookup_parts(
                        weights,
                        fp_bitmap,
                        &["P:INIT_PROPER:", lemma_in_rig],
                        HC_P_INIT_PROPER,
                        lemma_hc,
                        lemma_u16_len,
                    ),
                base_uni
                    + proper_weight
                    + fast_lookup_parts(
                        weights,
                        fp_bitmap,
                        &["P:PROPER:", lemma_in_rig],
                        HC_P_PROPER,
                        lemma_hc,
                        lemma_u16_len,
                    ),
            )
        } else if first_lower_proper {
            let u = base_uni + lower_proper_weight;
            (u, u)
        } else {
            (base_uni, base_uni)
        };

        let c10b_score = fast_lookup_parts(
            weights,
            fp_bitmap,
            &["10b:", lemma_in_rig],
            HC_10B_COLON,
            lemma_hc,
            lemma_u16_len,
        );
        let c10c_score = fast_lookup_parts(
            weights,
            fp_bitmap,
            &["10c:", lemma_in_rig],
            HC_10C_COLON,
            lemma_hc,
            lemma_u16_len,
        );

        let ig_joined_hash = hash64_str(&r_ig[ig_joined_start..]);
        let (last_group_str, last_group_hc, last_group_u16_len) = if group_count == 0 {
            ("", 0, 0)
        } else {
            let lsp = if group_count <= 4 {
                igs_inline[group_count - 1]
            } else {
                igs_extra[group_count - 5]
            };
            (
                &r_ig[lsp.start as usize..lsp.end as usize],
                lsp.hc,
                lsp.u16_len,
            )
        };
        let f2_prefix_hc = append_hc(HC_2_COLON, r_ig_hc, r_ig_u16_len).map(append_dash);
        let f3_prefix_hc = append_hc(HC_3_COLON, r_ig_hc, r_ig_u16_len).map(append_dash);
        let f9_prefix_hc = append_hc(HC_9_COLON, lemma_hc, lemma_u16_len).map(append_dash);
        let f17_prefix_hc =
            append_hc(HC_17_COLON, last_group_hc, last_group_u16_len).map(append_dash);
        let f15_part1_hc =
            append_hc(HC_15_COLON, last_group_hc, last_group_u16_len).map(append_dash);
        let last_group_hash = hash64_str(last_group_str);
        let r_ig_hash = hash64_str(&r_ig);
        let bi_state_hash = (r_ig_hash << 2)
            | (if is_verb { 2 } else { 0 })
            | (if is_end_or_dot { 1 } else { 0 });

        Rc::new(Self {
            r_ig,
            lemma_len: lemma_len as u16,
            lemma_hc,
            lemma_u16_len,
            ig_count: group_count as u8,
            igs_inline,
            igs_extra,
            r_ig_hc,
            r_ig_u16_len,
            last_group_hc,
            last_group_u16_len,
            f2_prefix_hc,
            f3_prefix_hc,
            f9_prefix_hc,
            f17_prefix_hc,
            f15_part1_hc,
            uni_non_init,
            uni_init,
            c10b_score,
            c10c_score,
            is_non_begin_verb: is_verb,
            is_end_or_dot,
            last_group_hash,
            ig_joined_hash,
            r_ig_hash,
            bi_state_hash,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_base_uni_score(
    r_ig: &str,
    lemma_len: usize,
    lemma_hc: i32,
    lemma_u16_len: u16,
    r_ig_hc: i32,
    r_ig_u16_len: u16,
    ig_count: usize,
    igs_inline: &[IgSpan; 4],
    igs_extra: &[IgSpan],
    weights: &MphfI16WeightTableView<'_>,
    fp_bitmap: &[u64; FP_BITMAP_U64S],
    f22_weights: &[f32; 16],
) -> f32 {
    let f22_val = if ig_count < f22_weights.len() {
        f22_weights[ig_count]
    } else {
        let f22_owned = alloc::format!("22:{ig_count}");
        weights.get_str_parts(&[&f22_owned])
    };

    let lemma = &r_ig[..lemma_len];
    let mut base = fast_lookup_parts(
        weights,
        fp_bitmap,
        &["4:", r_ig],
        HC_4_COLON,
        r_ig_hc,
        r_ig_u16_len,
    ) + fast_lookup_parts(
        weights,
        fp_bitmap,
        &["10:", lemma],
        HC_10_COLON,
        lemma_hc,
        lemma_u16_len,
    ) + f22_val;

    for k in 0..ig_count {
        let sp = igs_inline
            .get(k)
            .copied()
            .unwrap_or_else(|| igs_extra[k - 4]);
        let ig_txt = &r_ig[sp.start as usize..sp.end as usize];
        if k < F20_PREFIXES.len() {
            base += fast_lookup_parts(
                weights,
                fp_bitmap,
                &[F20_PREFIXES[k], ig_txt],
                HC_20_PREFIXES[k],
                sp.hc,
                sp.u16_len,
            );
        } else {
            let p20 = alloc::format!("20:{k}-");
            base += weights.get_str_parts(&[&p20, ig_txt]);
        }
    }
    base
}

/// Zero-copy port of `FastPerceptronAmbiguityResolver` backed by `MphfI16WeightTableView`.
#[derive(Clone)]
pub struct FastPerceptronDisambiguator<'a> {
    pub weights: MphfI16WeightTableView<'a>,
    fp_bitmap: Rc<[u64; FP_BITMAP_U64S]>,
    f22_weights: [f32; 16],
    proper_weight: f32,
    lower_proper_weight: f32,
    ends_verb_weight: f32,
    begin_ctx: CandRef,
    end_ctx: CandRef,
}

impl<'a> FastPerceptronDisambiguator<'a> {
    pub fn from_pack(pack: &ZmbkPack<'a>) -> Result<Self, PackError> {
        let (_, bytes) = pack.section_bytes(SECT_AMBIG_QWT)?;
        let weights = MphfI16WeightTableView::from_section_bytes(bytes)?;
        Ok(Self::from_weights(weights))
    }

    pub fn from_weights(weights: MphfI16WeightTableView<'a>) -> Self {
        let mut bm: Box<[u64; FP_BITMAP_U64S]> =
            alloc::vec![0u64; FP_BITMAP_U64S].into_boxed_slice().try_into().unwrap();
        for &fp in weights.fingerprints() {
            let b = (fp & FP_BITMAP_MASK) as usize;
            bm[b >> 6] |= 1u64 << (b & 63);
        }
        let mut f22_weights = [0.0f32; 16];
        for (i, &k) in F22_KEYS.iter().enumerate() {
            f22_weights[i] = weights.get_str_parts(&[k]);
        }

        let proper_weight = weights.get_str_parts(&["P:PROPER"]);
        let lower_proper_weight = weights.get_str_parts(&["P:LOWER_PROPER"]);
        let ends_verb_weight = weights.get_str_parts(&["P:ENDSVERB"]);
        let begin_ctx = CandRef::new(
            CandTemplate::from_special("<s>", "<s>+<s>", false, &weights, &bm, &f22_weights),
            false,
        );
        let end_ctx = CandRef::new(
            CandTemplate::from_special("</s>", "</s>+</s>", true, &weights, &bm, &f22_weights),
            false,
        );
        Self {
            weights,
            fp_bitmap: Rc::from(bm),
            f22_weights,
            proper_weight,
            lower_proper_weight,
            ends_verb_weight,
            begin_ctx,
            end_ctx,
        }
    }

    #[inline]
    fn fast_get_2(&self, parts: &[&str], prefix_hc: Option<i32>, suf_hc: i32, suf_len: u16) -> f32 {
        if let Some(phc) = prefix_hc {
            if let Some(hc) = append_hc(phc, suf_hc, suf_len) {
                let fp27 = (hc as u32) & 0x07FF_FFFF;
                let b = (fp27 & FP_BITMAP_MASK) as usize;
                if (self.fp_bitmap[b >> 6] & (1u64 << (b & 63))) == 0 {
                    return 0.0;
                }
                return self.weights.get_with_fp27(parts, fp27);
            }
        }
        self.weights.get_str_parts(parts)
    }

    pub fn disambiguate(
        &self,
        morph: &TurkishMorphology<'_>,
        sentence: &str,
        word_analyses: Vec<WordAnalysis>,
        mode: DecodeMode,
        scratch: &mut DisambigScratch,
    ) -> SentenceAnalysis {
        if word_analyses.is_empty() {
            return SentenceAnalysis {
                sentence: String::from(sentence),
                word_analyses: Vec::new(),
                score: 0.0,
            };
        }
        let (chosen_indices, score) = self.best_indices(morph, &word_analyses, mode, scratch);

        let mut out = Vec::with_capacity(word_analyses.len());
        for (wa, idx) in word_analyses.into_iter().zip(chosen_indices) {
            let best = if wa.analyses.is_empty() {
                SingleAnalysis::unknown(&wa.input)
            } else {
                wa.analyses[idx].clone()
            };
            out.push(SentenceWordAnalysis {
                best_analysis: best,
                word_analysis: wa,
            });
        }

        SentenceAnalysis {
            sentence: String::from(sentence),
            word_analyses: out,
            score,
        }
    }

    pub fn best_indices(
        &self,
        morph: &TurkishMorphology<'_>,
        word_analyses: &[WordAnalysis],
        mode: DecodeMode,
        scratch: &mut DisambigScratch,
    ) -> (Vec<usize>, f32) {
        if word_analyses.is_empty() {
            return (Vec::new(), 0.0);
        }
        match mode {
            DecodeMode::Greedy => self.best_path_greedy(morph, word_analyses, scratch),
            DecodeMode::Viterbi => self.best_path_dp(morph, word_analyses, None, scratch),
            DecodeMode::Beam(b) => self.best_path_dp(
                morph,
                word_analyses,
                if b > 0 { Some(b) } else { None },
                scratch,
            ),
        }
    }

    #[inline]
    fn get_or_build_cand(
        &self,
        morph: &TurkishMorphology<'_>,
        sa: &SingleAnalysis,
        is_sentence_initial: bool,
        scratch: &mut DisambigScratch,
    ) -> CandRef {
        let sec_pos = sa.item.secondary_pos(&morph.graph);
        if let Some((key, h)) = ExactCandKey::from_analysis(sa, sec_pos) {
            let slot = mix_slot::<CAND_CACHE_BITS>(h);
            if let Some((ref k1, ref tpl1)) = scratch.cand_l1[slot] {
                if *k1 == key {
                    return CandRef::new(Rc::clone(tpl1), is_sentence_initial);
                }
            }
            let slot2 = (slot + 1) & CAND_CACHE_MASK;
            if let Some((ref k2, ref tpl2)) = scratch.cand_l1[slot2] {
                if *k2 == key {
                    return CandRef::new(Rc::clone(tpl2), is_sentence_initial);
                }
            }
            let created = CandTemplate::from_analysis(
                sa,
                &morph.graph,
                &morph.fst,
                &self.weights,
                &self.fp_bitmap,
                &self.f22_weights,
                self.proper_weight,
                self.lower_proper_weight,
            );
            scratch.cand_l1[slot2] = scratch.cand_l1[slot].take();
            scratch.cand_l1[slot] = Some((key, Rc::clone(&created)));
            return CandRef::new(created, is_sentence_initial);
        }

        if let Some((rkey, rh)) = RuntimeCandKey::from_analysis(sa) {
            let slot = mix_slot::<RUNTIME_CAND_BITS>(rh);
            if let Some((ref k1, ref tpl1)) = scratch.runtime_cand_l1[slot] {
                if *k1 == rkey {
                    return CandRef::new(Rc::clone(tpl1), is_sentence_initial);
                }
            }
            let slot2 = (slot + 1) & RUNTIME_CAND_MASK;
            if let Some((ref k2, ref tpl2)) = scratch.runtime_cand_l1[slot2] {
                if *k2 == rkey {
                    return CandRef::new(Rc::clone(tpl2), is_sentence_initial);
                }
            }
            let created = CandTemplate::from_analysis(
                sa,
                &morph.graph,
                &morph.fst,
                &self.weights,
                &self.fp_bitmap,
                &self.f22_weights,
                self.proper_weight,
                self.lower_proper_weight,
            );
            scratch.runtime_cand_l1[slot2] = scratch.runtime_cand_l1[slot].take();
            scratch.runtime_cand_l1[slot] = Some((rkey, Rc::clone(&created)));
            return CandRef::new(created, is_sentence_initial);
        }

        if sa.is_unknown() && sa.stem() != "." && !sa.stem().starts_with('<') {
            if let Some(ref tpl) = scratch.unk_non_dot_tpl {
                return CandRef::new(Rc::clone(tpl), is_sentence_initial);
            }
            let created = CandTemplate::from_analysis(
                sa,
                &morph.graph,
                &morph.fst,
                &self.weights,
                &self.fp_bitmap,
                &self.f22_weights,
                self.proper_weight,
                self.lower_proper_weight,
            );
            scratch.unk_non_dot_tpl = Some(Rc::clone(&created));
            return CandRef::new(created, is_sentence_initial);
        }

        let created = CandTemplate::from_analysis(
            sa,
            &morph.graph,
            &morph.fst,
            &self.weights,
            &self.fp_bitmap,
            &self.f22_weights,
            self.proper_weight,
            self.lower_proper_weight,
        );
        CandRef::new(created, is_sentence_initial)
    }

    fn fill_word_candidates(
        &self,
        morph: &TurkishMorphology<'_>,
        wa: &WordAnalysis,
        is_sentence_initial: bool,
        scratch: &mut DisambigScratch,
    ) {
        scratch.cur_cands_buf.clear();
        if wa.analyses.is_empty() {
            if wa.input != "." && !wa.input.starts_with('<') {
                if let Some(ref tpl) = scratch.unk_non_dot_tpl {
                    scratch
                        .cur_cands_buf
                        .push(CandRef::new(Rc::clone(tpl), is_sentence_initial));
                    return;
                }
            }
            let unk = SingleAnalysis::unknown(&wa.input);
            let c = self.get_or_build_cand(morph, &unk, is_sentence_initial, scratch);
            scratch.cur_cands_buf.push(c);
            return;
        }
        for sa in &wa.analyses {
            let c = self.get_or_build_cand(morph, sa, is_sentence_initial, scratch);
            scratch.cur_cands_buf.push(c);
        }
    }

    fn best_path_dp(
        &self,
        morph: &TurkishMorphology<'_>,
        sentence: &[WordAnalysis],
        beam_opt: Option<usize>,
        scratch: &mut DisambigScratch,
    ) -> (Vec<usize>, f32) {
        let sent_len = sentence.len();

        scratch.hyp_arena.clear();
        scratch.hyp_arena.push(HypNode {
            parent_hyp: HypNode::NONE,
            prev_cand_idx: 0,
            curr_cand_idx: 0,
            score: 0.0,
        });

        scratch.current_hyps.clear();
        scratch.current_hyps.push(0);

        scratch.pp_cands_buf.clear();
        scratch.pp_cands_buf.push(self.begin_ctx.clone());
        scratch.p_cands_buf.clear();
        scratch.p_cands_buf.push(self.begin_ctx.clone());

        for (word_idx, wa) in sentence.iter().enumerate() {
            self.fill_word_candidates(morph, wa, word_idx == 0, scratch);
            let cands = core::mem::take(&mut scratch.cur_cands_buf);
            let mut pp_vec = core::mem::take(&mut scratch.pp_cands_buf);
            let p_vec = core::mem::take(&mut scratch.p_cands_buf);

            let k_len = cands.len();
            let pp_ref: &[CandRef] = &pp_vec;
            let p_ref: &[CandRef] = &p_vec;

            if scratch.current_hyps.len() == 1 {
                let h_id = scratch.current_hyps[0];
                let h = scratch.hyp_arena[h_id as usize];
                let w1 = &pp_ref[h.prev_cand_idx as usize].tpl;
                let w2 = &p_ref[h.curr_cand_idx as usize].tpl;
                let w2_idx = h.curr_cand_idx;

                if k_len == 1 {
                    let cand = &cands[0];
                    let total_score = h.score
                        + cand.uni_score
                        + self.cached_bigram(scratch, w2, &cand.tpl)
                        + self.cached_f2(scratch, w1, &cand.tpl)
                        + self.cached_f15(scratch, w1, w2, &cand.tpl);
                    let next_id = scratch.hyp_arena.len() as u32;
                    scratch.hyp_arena.push(HypNode {
                        parent_hyp: h_id,
                        prev_cand_idx: w2_idx,
                        curr_cand_idx: 0,
                        score: total_score,
                    });
                    scratch.current_hyps[0] = next_id;
                } else {
                    scratch.next_hyps.clear();
                    for (k, cand) in cands.iter().enumerate() {
                        let total_score = h.score
                            + cand.uni_score
                            + self.cached_bigram(scratch, w2, &cand.tpl)
                            + self.cached_f2(scratch, w1, &cand.tpl)
                            + self.cached_f15(scratch, w1, w2, &cand.tpl);
                        let next_id = scratch.hyp_arena.len() as u32;
                        scratch.hyp_arena.push(HypNode {
                            parent_hyp: h_id,
                            prev_cand_idx: w2_idx,
                            curr_cand_idx: k as u16,
                            score: total_score,
                        });
                        scratch.next_hyps.push(next_id);
                    }
                    if let Some(beam_sz) = beam_opt {
                        if scratch.next_hyps.len() > beam_sz {
                            let arena_ref = &scratch.hyp_arena;
                            scratch.next_hyps.sort_by(|&a, &b| {
                                arena_ref[b as usize]
                                    .score
                                    .total_cmp(&arena_ref[a as usize].score)
                            });
                            scratch.next_hyps.truncate(beam_sz);
                        }
                    }
                    core::mem::swap(&mut scratch.current_hyps, &mut scratch.next_hyps);
                }
                pp_vec.clear();
                scratch.cur_cands_buf = pp_vec;
                scratch.pp_cands_buf = p_vec;
                scratch.p_cands_buf = cands;
                continue;
            }

            let pp_len = pp_ref.len();
            let p_len = p_ref.len();

            if p_len == 1 && k_len == 1 {
                let w2 = &p_ref[0].tpl;
                let cand = &cands[0];
                let base_score = cand.uni_score + self.cached_bigram(scratch, w2, &cand.tpl);
                let mut best_parent = scratch.current_hyps[0];
                let mut best_score = -f32::MAX;
                for hyp_i in 0..scratch.current_hyps.len() {
                    let h_id = scratch.current_hyps[hyp_i];
                    let h = scratch.hyp_arena[h_id as usize];
                    let w1 = &pp_ref[h.prev_cand_idx as usize].tpl;
                    let s = h.score
                        + base_score
                        + self.cached_f2(scratch, w1, &cand.tpl)
                        + self.cached_f15(scratch, w1, w2, &cand.tpl);
                    if s > best_score {
                        best_score = s;
                        best_parent = h_id;
                    }
                }
                let next_id = scratch.hyp_arena.len() as u32;
                scratch.hyp_arena.push(HypNode {
                    parent_hyp: best_parent,
                    prev_cand_idx: 0,
                    curr_cand_idx: 0,
                    score: best_score,
                });
                scratch.current_hyps.clear();
                scratch.current_hyps.push(next_id);
                pp_vec.clear();
                scratch.cur_cands_buf = pp_vec;
                scratch.pp_cands_buf = p_vec;
                scratch.p_cands_buf = cands;
                continue;
            }

            let pk = p_len * k_len;
            scratch.bi_scores.clear();
            scratch.bi_scores.resize(pk, 0.0);
            for j in 0..p_len {
                let p = &p_ref[j].tpl;
                if let Some(same_j) =
                    (0..j).find(|&j0| p_ref[j0].tpl.bi_state_hash == p.bi_state_hash)
                {
                    scratch
                        .bi_scores
                        .copy_within(same_j * k_len..(same_j + 1) * k_len, j * k_len);
                    continue;
                }
                for k in 0..k_len {
                    let ct = &cands[k].tpl;
                    let v = if let Some(same_k) =
                        (0..k).find(|&k0| cands[k0].tpl.bi_state_hash == ct.bi_state_hash)
                    {
                        scratch.bi_scores[j * k_len + same_k]
                    } else {
                        self.cached_bigram(scratch, p, ct)
                    };
                    scratch.bi_scores[j * k_len + k] = v;
                }
            }

            let ppk = pp_len * k_len;
            scratch.f2_scores.clear();
            scratch.f2_scores.resize(ppk, 0.0);
            for pp in 0..pp_len {
                let prev_prev = &pp_ref[pp].tpl;
                if let Some(same_pp) =
                    (0..pp).find(|&pp0| pp_ref[pp0].tpl.r_ig_hash == prev_prev.r_ig_hash)
                {
                    scratch
                        .f2_scores
                        .copy_within(same_pp * k_len..(same_pp + 1) * k_len, pp * k_len);
                    continue;
                }
                for k in 0..k_len {
                    let ct = &cands[k].tpl;
                    let v = if let Some(same_k) =
                        (0..k).find(|&k0| cands[k0].tpl.r_ig_hash == ct.r_ig_hash)
                    {
                        scratch.f2_scores[pp * k_len + same_k]
                    } else {
                        self.cached_f2(scratch, prev_prev, ct)
                    };
                    scratch.f2_scores[pp * k_len + k] = v;
                }
            }

            scratch.best_score_grid.clear();
            scratch.best_score_grid.resize(pk, -f32::MAX);
            scratch.best_parent_grid.clear();
            scratch.best_parent_grid.resize(pk, HypNode::NONE);

            for hyp_i in 0..scratch.current_hyps.len() {
                let h_id = scratch.current_hyps[hyp_i];
                let h = scratch.hyp_arena[h_id as usize];
                let prev_idx = h.curr_cand_idx as usize;
                let pp_idx = h.prev_cand_idx as usize;
                let w1 = &pp_ref[pp_idx].tpl;
                let w2 = &p_ref[prev_idx].tpl;
                let grid_off = prev_idx * k_len;
                let f2_off = pp_idx * k_len;

                for k in 0..k_len {
                    let cand = &cands[k];
                    let bi_val = scratch.bi_scores[grid_off + k];
                    let f2_val = scratch.f2_scores[f2_off + k];
                    let f15_val = self.cached_f15(scratch, w1, w2, &cand.tpl);
                    let total_score = h.score + cand.uni_score + bi_val + f2_val + f15_val;
                    let idx = grid_off + k;
                    if total_score > scratch.best_score_grid[idx] {
                        scratch.best_score_grid[idx] = total_score;
                        scratch.best_parent_grid[idx] = h_id;
                    }
                }
            }

            scratch.next_hyps.clear();
            for j in 0..p_len {
                let grid_off = j * k_len;
                for k in 0..k_len {
                    let idx = grid_off + k;
                    let parent = scratch.best_parent_grid[idx];
                    if parent != HypNode::NONE {
                        let next_id = scratch.hyp_arena.len() as u32;
                        scratch.hyp_arena.push(HypNode {
                            parent_hyp: parent,
                            prev_cand_idx: j as u16,
                            curr_cand_idx: k as u16,
                            score: scratch.best_score_grid[idx],
                        });
                        scratch.next_hyps.push(next_id);
                    }
                }
            }

            if let Some(beam_sz) = beam_opt {
                if scratch.next_hyps.len() > beam_sz {
                    let arena_ref = &scratch.hyp_arena;
                    scratch.next_hyps.sort_by(|&a, &b| {
                        arena_ref[b as usize]
                            .score
                            .total_cmp(&arena_ref[a as usize].score)
                    });
                    scratch.next_hyps.truncate(beam_sz);
                }
            }

            core::mem::swap(&mut scratch.current_hyps, &mut scratch.next_hyps);
            pp_vec.clear();
            scratch.cur_cands_buf = pp_vec;
            scratch.pp_cands_buf = p_vec;
            scratch.p_cands_buf = cands;
        }

        let pp_vec = core::mem::take(&mut scratch.pp_cands_buf);
        let p_vec = core::mem::take(&mut scratch.p_cands_buf);
        let pp_ref: &[CandRef] = &pp_vec;
        let p_ref: &[CandRef] = &p_vec;
        let end_uni = self.end_ctx.uni_score;
        let end_tpl = &self.end_ctx.tpl;

        let (best_hyp_id, best_total_score) = if scratch.current_hyps.len() == 1 {
            let h_id = scratch.current_hyps[0];
            let h = scratch.hyp_arena[h_id as usize];
            let w1 = &pp_ref[h.prev_cand_idx as usize].tpl;
            let w2 = &p_ref[h.curr_cand_idx as usize].tpl;
            let s = h.score
                + (end_uni
                    + self.cached_bigram(scratch, w2, end_tpl)
                    + self.cached_f2(scratch, w1, end_tpl)
                    + self.cached_f15(scratch, w1, w2, end_tpl));
            (h_id, s)
        } else {
            let p_len = p_ref.len();
            let pp_len = pp_ref.len();
            scratch.bi_scores.clear();
            scratch.bi_scores.resize(p_len, 0.0);
            for j in 0..p_len {
                let v = if let Some(same_j) = (0..j)
                    .find(|&j0| p_ref[j0].tpl.bi_state_hash == p_ref[j].tpl.bi_state_hash)
                {
                    scratch.bi_scores[same_j]
                } else {
                    self.cached_bigram(scratch, &p_ref[j].tpl, end_tpl)
                };
                scratch.bi_scores[j] = v;
            }
            scratch.f2_scores.clear();
            scratch.f2_scores.resize(pp_len, 0.0);
            for pp in 0..pp_len {
                let v = if let Some(same_pp) =
                    (0..pp).find(|&pp0| pp_ref[pp0].tpl.r_ig_hash == pp_ref[pp].tpl.r_ig_hash)
                {
                    scratch.f2_scores[same_pp]
                } else {
                    self.cached_f2(scratch, &pp_ref[pp].tpl, end_tpl)
                };
                scratch.f2_scores[pp] = v;
            }

            let mut best_id = scratch.current_hyps[0];
            let mut best_s = -f32::MAX;
            for i in 0..scratch.current_hyps.len() {
                let h_id = scratch.current_hyps[i];
                let h = scratch.hyp_arena[h_id as usize];
                let w1 = &pp_ref[h.prev_cand_idx as usize].tpl;
                let w2 = &p_ref[h.curr_cand_idx as usize].tpl;
                let eb = scratch.bi_scores[h.curr_cand_idx as usize];
                let ef2 = scratch.f2_scores[h.prev_cand_idx as usize];
                let ef15 = self.cached_f15(scratch, w1, w2, end_tpl);
                let s = h.score + (end_uni + eb + ef2 + ef15);
                if i == 0 || s > best_s {
                    best_s = s;
                    best_id = h_id;
                }
            }
            (best_id, best_s)
        };

        let mut chosen = alloc::vec![0usize; sent_len];
        let mut cur = best_hyp_id;
        let mut pos = sent_len;
        while cur != HypNode::NONE
            && scratch.hyp_arena[cur as usize].parent_hyp != HypNode::NONE
            && pos > 0
        {
            pos -= 1;
            chosen[pos] = scratch.hyp_arena[cur as usize].curr_cand_idx as usize;
            cur = scratch.hyp_arena[cur as usize].parent_hyp;
        }
        scratch.pp_cands_buf = pp_vec;
        scratch.p_cands_buf = p_vec;
        (chosen, best_total_score)
    }

    fn best_path_greedy(
        &self,
        morph: &TurkishMorphology<'_>,
        sentence: &[WordAnalysis],
        scratch: &mut DisambigScratch,
    ) -> (Vec<usize>, f32) {
        let mut chosen = Vec::with_capacity(sentence.len());
        let mut total_score = 0.0f32;
        let mut prev_prev: Option<CandRef> = None;
        let mut prev: Option<CandRef> = None;

        for (word_idx, wa) in sentence.iter().enumerate() {
            self.fill_word_candidates(morph, wa, word_idx == 0, scratch);
            let mut cands = core::mem::take(&mut scratch.cur_cands_buf);
            let w1 = &prev_prev.as_ref().unwrap_or(&self.begin_ctx).tpl;
            let w2 = &prev.as_ref().unwrap_or(&self.begin_ctx).tpl;

            let mut best_k = 0usize;
            let mut best_step = -f32::MAX;
            for (k, cand) in cands.iter().enumerate() {
                let step = cand.uni_score
                    + self.cached_bigram(scratch, w2, &cand.tpl)
                    + self.cached_f2(scratch, w1, &cand.tpl)
                    + self.cached_f15(scratch, w1, w2, &cand.tpl);
                if k == 0 || step > best_step {
                    best_step = step;
                    best_k = k;
                }
            }
            total_score += best_step;
            chosen.push(best_k);
            prev_prev = prev;
            prev = Some(cands[best_k].clone());
            cands.clear();
            scratch.cur_cands_buf = cands;
        }

        let w1 = &prev_prev.as_ref().unwrap_or(&self.begin_ctx).tpl;
        let w2 = &prev.as_ref().unwrap_or(&self.begin_ctx).tpl;
        let end_tpl = &self.end_ctx.tpl;
        total_score += self.end_ctx.uni_score
            + self.cached_bigram(scratch, w2, end_tpl)
            + self.cached_f2(scratch, w1, end_tpl)
            + self.cached_f15(scratch, w1, w2, end_tpl);

        (chosen, total_score)
    }

    fn cached_f17(&self, scratch: &mut DisambigScratch, w2: &CandTemplate, w3: &CandTemplate) -> f32 {
        let key = w2
            .last_group_hash
            .rotate_left(31)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ w3.ig_joined_hash;
        let slot = mix_slot::<CACHE_BITS>(key);
        if key != u64::MAX {
            let s1 = scratch.f17_cache[slot];
            if s1.key == key {
                return s1.val;
            }
            let slot2 = (slot + 1) & CACHE_MASK;
            let s2 = scratch.f17_cache[slot2];
            if s2.key == key {
                return s2.val;
            }
        }
        let mut s17 = 0.0f32;
        let w2_lg = w2.last_group_str();
        for idx in 0..w3.ig_len() {
            let (ig_sp, ig_txt) = w3.ig_at(idx);
            s17 += self.fast_get_2(
                &["17:", w2_lg, "-", ig_txt],
                w2.f17_prefix_hc,
                ig_sp.hc,
                ig_sp.u16_len,
            );
        }
        if key != u64::MAX {
            let slot2 = (slot + 1) & CACHE_MASK;
            scratch.f17_cache[slot2] = scratch.f17_cache[slot];
            scratch.f17_cache[slot] = TransSlot { key, val: s17 };
        }
        s17
    }

    fn cached_bigram(
        &self,
        scratch: &mut DisambigScratch,
        w2: &CandTemplate,
        w3: &CandTemplate,
    ) -> f32 {
        let key = w2
            .bi_state_hash
            .rotate_left(29)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ w3.bi_state_hash;
        let slot = mix_slot::<CACHE_BITS>(key);
        if key != u64::MAX {
            let s1 = scratch.bi_cache[slot];
            if s1.key == key {
                return s1.val;
            }
            let slot2 = (slot + 1) & CACHE_MASK;
            let s2 = scratch.bi_cache[slot2];
            if s2.key == key {
                return s2.val;
            }
        }
        let s3 = self.fast_get_2(
            &["3:", &w2.r_ig, "-", &w3.r_ig],
            w2.f3_prefix_hc,
            w3.r_ig_hc,
            w3.r_ig_u16_len,
        );
        let s9 = self.fast_get_2(
            &["9:", w2.lemma_str(), "-", w3.lemma_str()],
            w2.f9_prefix_hc,
            w3.lemma_hc,
            w3.lemma_u16_len,
        );
        let mut score = s3 + s9 + w2.c10b_score + self.cached_f17(scratch, w2, w3);
        if w3.is_end_or_dot && w2.is_non_begin_verb {
            score += self.ends_verb_weight;
        }
        if key != u64::MAX {
            let slot2 = (slot + 1) & CACHE_MASK;
            scratch.bi_cache[slot2] = scratch.bi_cache[slot];
            scratch.bi_cache[slot] = TransSlot { key, val: score };
        }
        score
    }

    fn cached_f2(
        &self,
        scratch: &mut DisambigScratch,
        w1: &CandTemplate,
        w3: &CandTemplate,
    ) -> f32 {
        let key = w1
            .r_ig_hash
            .rotate_left(27)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ w3.r_ig_hash;
        let slot = mix_slot::<CACHE_BITS>(key);
        if key != u64::MAX {
            let s1 = scratch.f2_cache[slot];
            if s1.key == key {
                return s1.val;
            }
            let slot2 = (slot + 1) & CACHE_MASK;
            let s2 = scratch.f2_cache[slot2];
            if s2.key == key {
                return s2.val;
            }
        }
        let s2 = self.fast_get_2(
            &["2:", &w1.r_ig, "-", &w3.r_ig],
            w1.f2_prefix_hc,
            w3.r_ig_hc,
            w3.r_ig_u16_len,
        );
        let score = s2 + w1.c10c_score;
        if key != u64::MAX {
            let slot2 = (slot + 1) & CACHE_MASK;
            scratch.f2_cache[slot2] = scratch.f2_cache[slot];
            scratch.f2_cache[slot] = TransSlot { key, val: score };
        }
        score
    }

    fn cached_f15(
        &self,
        scratch: &mut DisambigScratch,
        w1: &CandTemplate,
        w2: &CandTemplate,
        w3: &CandTemplate,
    ) -> f32 {
        let key = w1
            .last_group_hash
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(23)
            ^ w2.last_group_hash
                .wrapping_mul(0xBF58_476D_1CE4_E5B9)
                .rotate_left(13)
            ^ w3.ig_joined_hash;
        let slot = mix_slot::<CACHE_BITS>(key);
        if key != u64::MAX {
            let s1 = scratch.f15_cache[slot];
            if s1.key == key {
                return s1.val;
            }
            let slot2 = (slot + 1) & CACHE_MASK;
            let s2 = scratch.f15_cache[slot2];
            if s2.key == key {
                return s2.val;
            }
        }

        let prefix12_hc = w1.f15_part1_hc.and_then(|p1| {
            append_hc(p1, w2.last_group_hc, w2.last_group_u16_len).map(append_dash)
        });

        let mut score = 0.0f32;
        let w1_lg = w1.last_group_str();
        let w2_lg = w2.last_group_str();
        for idx in 0..w3.ig_len() {
            let (ig_sp, ig_txt) = w3.ig_at(idx);
            score += self.fast_get_2(
                &["15:", w1_lg, "-", w2_lg, "-", ig_txt],
                prefix12_hc,
                ig_sp.hc,
                ig_sp.u16_len,
            );
        }
        if key != u64::MAX {
            let slot2 = (slot + 1) & CACHE_MASK;
            scratch.f15_cache[slot2] = scratch.f15_cache[slot];
            scratch.f15_cache[slot] = TransSlot { key, val: score };
        }
        score
    }
}
