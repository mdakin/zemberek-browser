use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::cmp::Ordering;
use zemberek_core::{PrimaryPos, RootAttribute, SecondaryPos, TurkishAlphabet};
use zemberek_morph::{
    AnalyzerScratch, DynamicStemTrie, InformalAnalysisConverter, LexiconGraph, MorphologyConfig,
    SingleAnalysis, TurkishMorphology, WordGenerator,
};
use zemberek_pack::clean_lm::CleanWordLmView;
use zemberek_pack::morph_fst::MorphFstView;
use crate::types::{
    compute_weighted_edit_cost, count_diacritic_diffs, slice_chars, take_first_chars, to_ascii,
    tr_capitalize, tr_lower, u16_len, HEAD_SYNTAX_FINITE_OR_CONVERB, HEAD_SYNTAX_NOMINAL,
    HEAD_SYNTAX_OTHER, HEAD_SYNTAX_PRON_ADV_CONJ, SRC_FORMAL_MORPH, SRC_INFORMAL_EXACT,
    SRC_INFORMAL_MORPH,
};

const SUPPORT_CACHE_SETS: usize = 1024; // 2,048 2-way slots per table with inline [u8; 31] keys
const SUPPORT_KEY_MAX: usize = 31;

const NEG_VERB_ASCII_INFIXES: &[&str] = &[
    "miyor", "muyor", "mayacak", "meyecek", "micak", "micek", "mucak", "mucek",
];

const NEG_VERB_ASCII_SUFFIXES: &[&str] = &[
    "miyo", "muyo", "miyolar", "muyolar", "mazlar", "mezler", "mazsin", "mezsin",
];

pub fn is_detached_num_suffix(s: &str) -> bool {
    matches!(
        s,
        "da" | "de"
            | "ta"
            | "te"
            | "dan"
            | "den"
            | "tan"
            | "ten"
            | "a"
            | "e"
            | "ya"
            | "ye"
            | "ı"
            | "i"
            | "u"
            | "ü"
            | "yı"
            | "yi"
            | "yu"
            | "yü"
            | "ın"
            | "in"
            | "un"
            | "ün"
            | "nın"
            | "nin"
            | "nun"
            | "nün"
            | "la"
            | "le"
            | "yla"
            | "yle"
            | "ar"
            | "er"
            | "şar"
            | "şer"
            | "ıncı"
            | "inci"
            | "uncu"
            | "üncü"
            | "ncı"
            | "nci"
            | "ncu"
            | "ncü"
            | "sini"
            | "sını"
            | "sunu"
            | "sünü"
            | "ini"
            | "ını"
            | "unu"
            | "ünü"
            | "si"
            | "sı"
            | "su"
            | "sü"
            | "nde"
            | "nda"
            | "nden"
            | "ndan"
            | "lı"
            | "li"
            | "lu"
            | "lü"
            | "lık"
            | "lik"
            | "luk"
            | "lük"
            | "lılar"
            | "liler"
            | "lular"
            | "lüler"
            | "lar"
            | "ler"
            | "dı"
            | "di"
            | "du"
            | "dü"
            | "tı"
            | "ti"
            | "tu"
            | "tü"
            | "dır"
            | "dir"
            | "dur"
            | "dür"
            | "tır"
            | "tir"
            | "tur"
            | "tür"
    )
}

pub fn is_detached_word_apostrophe_suffix(s: &str) -> bool {
    matches!(
        s,
        "da" | "de"
            | "ta"
            | "te"
            | "dan"
            | "den"
            | "tan"
            | "ten"
            | "a"
            | "e"
            | "ya"
            | "ye"
            | "ı"
            | "i"
            | "u"
            | "ü"
            | "yı"
            | "yi"
            | "yu"
            | "yü"
            | "ın"
            | "in"
            | "un"
            | "ün"
            | "nın"
            | "nin"
            | "nun"
            | "nün"
            | "ini"
            | "ını"
            | "unu"
            | "ünü"
            | "si"
            | "sı"
            | "su"
            | "sü"
            | "nde"
            | "nda"
            | "nden"
            | "ndan"
            | "la"
            | "le"
            | "yla"
            | "yle"
            | "lı"
            | "li"
            | "lu"
            | "lü"
            | "lık"
            | "lik"
            | "luk"
            | "lük"
            | "lılar"
            | "liler"
            | "lular"
            | "lüler"
            | "lar"
            | "ler"
            | "dı"
            | "di"
            | "du"
            | "dü"
            | "tı"
            | "ti"
            | "tu"
            | "tü"
    )
}

#[derive(Clone, Copy, Debug)]
pub struct MorphSummary {
    pub coarse_tag: i16,
    pub syntax_class: u8,
    pub verb_person: u8,
    pub verb_polarity: i8,
    pub is_regular: bool,
    pub is_proper_or_abbr: bool,
    pub is_strict_regular_common: bool,
    pub is_vulgar_only: bool,
}

#[derive(Clone, Debug)]
pub struct CachedMorphItem {
    pub fixed_proper_surface: Option<String>,
    pub norm_lower: String,
    pub source_mask: u32,
    pub suffix_precision: f32,
    pub edit_cost: f32,
    pub diacritic_diffs: u32,
}

#[derive(Clone, Copy)]
struct MorphIdTable {
    case_code: [u8; 256],
    verb_person: [u8; 256],
    is_neg_or_unable: [bool; 256],
    a3pl_id: u8,
}

impl MorphIdTable {
    fn from_fst(fst: &MorphFstView<'_>) -> Self {
        let mut t = Self {
            case_code: [0; 256],
            verb_person: [0; 256],
            is_neg_or_unable: [false; 256],
            a3pl_id: 255,
        };
        let n = (fst.header.morpheme_count as usize).min(256);
        for id in 0..n {
            match fst.morpheme_id_str(id as u8) {
                "Nom" => t.case_code[id] = 1,
                "Acc" => t.case_code[id] = 2,
                "Dat" => t.case_code[id] = 3,
                "Loc" => t.case_code[id] = 4,
                "Abl" => t.case_code[id] = 5,
                "Gen" => t.case_code[id] = 6,
                "Ins" => t.case_code[id] = 7,
                "A1sg" => t.verb_person[id] = 1,
                "A2sg" => t.verb_person[id] = 2,
                "A3sg" => t.verb_person[id] = 3,
                "A1pl" => t.verb_person[id] = 4,
                "A2pl" => t.verb_person[id] = 5,
                "A3pl" => {
                    t.verb_person[id] = 6;
                    t.a3pl_id = id as u8;
                }
                "Neg" | "Unable" => t.is_neg_or_unable[id] = true,
                _ => {}
            }
        }
        t
    }
}

struct TwoWayCacheSlot<V> {
    hash: u64,
    key_len: u8,
    key_inline: [u8; SUPPORT_KEY_MAX],
    val: Option<V>,
}

impl<V> Default for TwoWayCacheSlot<V> {
    fn default() -> Self {
        Self {
            hash: 0,
            key_len: 0,
            key_inline: [0; SUPPORT_KEY_MAX],
            val: None,
        }
    }
}

struct TwoWayStrCache<V, const SETS: usize> {
    slots: Vec<TwoWayCacheSlot<V>>,
}

impl<V, const SETS: usize> Default for TwoWayStrCache<V, SETS> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<V: Clone, const SETS: usize> TwoWayStrCache<V, SETS> {
    #[inline]
    fn clear(&mut self) {
        for s in &mut self.slots {
            s.hash = 0;
            s.val = None;
        }
    }

    #[inline]
    fn hash_str(key: &str) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in key.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= h >> 32;
        if h == 0 { 1 } else { h }
    }

    #[inline]
    fn get(&mut self, key: &str, hash: u64) -> Option<V> {
        if self.slots.len() != SETS * 2 {
            return None;
        }
        let kb = key.as_bytes();
        let base = ((hash as usize) & (SETS - 1)) * 2;
        for way in 0..2 {
            let idx = base + way;
            let s = &self.slots[idx];
            if s.hash == hash && (s.key_len as usize) == kb.len() && &s.key_inline[..kb.len()] == kb
            {
                if let Some(ref v) = s.val {
                    let out = v.clone();
                    if way == 1 {
                        self.slots.swap(base, base + 1);
                    }
                    return Some(out);
                }
            }
        }
        None
    }

    #[inline]
    fn insert(&mut self, key: &str, hash: u64, val: V) {
        let kb = key.as_bytes();
        if kb.len() > SUPPORT_KEY_MAX {
            return;
        }
        if self.slots.len() != SETS * 2 {
            self.slots.resize_with(SETS * 2, TwoWayCacheSlot::default);
        }
        let base = ((hash as usize) & (SETS - 1)) * 2;
        self.slots.swap(base, base + 1);
        let s = &mut self.slots[base];
        s.hash = hash;
        s.key_len = kb.len() as u8;
        s.key_inline[..kb.len()].copy_from_slice(kb);
        s.val = Some(val);
    }
}

#[derive(Default)]
struct SupportCaches {
    summary: TwoWayStrCache<MorphSummary, SUPPORT_CACHE_SETS>,
    realize_word: TwoWayStrCache<Option<Rc<str>>, SUPPORT_CACHE_SETS>,
    morph_realize: TwoWayStrCache<Rc<[CachedMorphItem]>, 512>,
    question_vowel: TwoWayStrCache<char, 512>,
}

#[derive(Clone, Copy)]
struct SuffixChainFilter {
    char_mask: u32,
    start_char_mask: u32,
    end_char_mask: u32,
    next_mask: [u32; 32],
}

impl SuffixChainFilter {
    fn from_fst(fst: &MorphFstView<'_>) -> Self {
        let mut char_mask = 0u32;
        let mut start_mask = 0u32;
        let mut end_mask = 0u32;
        let mut next_mask = [0u32; 32];
        let limit = fst.header.surf_count as usize;
        for sid in 1..limit {
            let s = fst.surface_str(sid as u16);
            if s.is_empty() {
                continue;
            }
            let mut prev_idx: Option<usize> = None;
            let mut first = true;
            for ch in s.chars() {
                let idx = fold_suffix_char_idx(ch);
                char_mask |= 1u32 << idx;
                if first {
                    start_mask |= 1u32 << idx;
                    first = false;
                }
                if let Some(p) = prev_idx {
                    next_mask[p] |= 1u32 << idx;
                }
                prev_idx = Some(idx);
            }
            if let Some(last) = prev_idx {
                end_mask |= 1u32 << last;
            }
        }
        for (e, nm) in next_mask.iter_mut().enumerate() {
            if (end_mask & (1u32 << e)) != 0 {
                *nm |= start_mask;
            }
        }
        Self {
            char_mask,
            start_char_mask: start_mask,
            end_char_mask: end_mask,
            next_mask,
        }
    }

    #[inline]
    fn can_cover_tail(&self, t1_lower: &str, t2_lower: &str) -> bool {
        let mut prev_idx: Option<usize> = None;
        for ch in t2_lower.chars() {
            let idx = fold_suffix_char_idx(ch);
            if (self.char_mask & (1u32 << idx)) == 0 {
                return false;
            }
            if let Some(p) = prev_idx {
                if (self.next_mask[p] & (1u32 << idx)) == 0 {
                    return false;
                }
            } else if (self.start_char_mask & (1u32 << idx)) == 0 {
                // `idx` cannot start a new suffix; it can only continue an open suffix across `t1 -> t2`!
                let Some(t1_last) = t1_lower.chars().next_back() else {
                    return false;
                };
                let p = fold_suffix_char_idx(t1_last);
                if (self.char_mask & (1u32 << p)) == 0 || (self.next_mask[p] & (1u32 << idx)) == 0
                {
                    return false;
                }
            }
            prev_idx = Some(idx);
        }
        match prev_idx {
            Some(last) => (self.end_char_mask & (1u32 << last)) != 0,
            None => false,
        }
    }
}

#[inline]
fn fold_suffix_char_idx(c: char) -> usize {
    let folded = match c {
        'ç' | 'Ç' => b'c',
        'ğ' | 'Ğ' => b'g',
        'ı' | 'İ' | 'I' => b'i',
        'ö' | 'Ö' => b'o',
        'ş' | 'Ş' => b's',
        'ü' | 'Ü' => b'u',
        'A'..='Z' => (c as u8) + 32,
        _ if (c as u32) < 0x80 => c as u8,
        _ => 0,
    };
    if folded.is_ascii_lowercase() {
        (folded - b'a') as usize
    } else {
        31 // "other" bucket so any exotic punctuation/char in FST stays conservatively allowed
    }
}

/// Exact zero-copy port of `zemberek.normalization.v2.LatticeMorphologySupport`.
pub struct LatticeMorphSupport<'a> {
    pub strict_morph: TurkishMorphology<'a>,
    exact_informal_morph: TurkishMorphology<'a>,
    informal_ascii_morph: TurkishMorphology<'a>,
    strict_generator: WordGenerator<'a>,
    informal_converter: InformalAnalysisConverter<'a>,
    clean_lm: CleanWordLmView<'a>,
    ids: MorphIdTable,
    suffix_filter: SuffixChainFilter,
    caches: RefCell<SupportCaches>,
}

impl<'a> LatticeMorphSupport<'a> {
    pub fn new(
        graph: LexiconGraph<'a>,
        fst: MorphFstView<'a>,
        clean_lm: CleanWordLmView<'a>,
    ) -> Self {
        let strict_morph = TurkishMorphology {
            graph,
            fst,
            config: MorphologyConfig {
                use_informal: false,
                ignore_diacritics: false,
                use_unidentified_token_analyzer: true,
            },
        };
        let exact_informal_morph = TurkishMorphology {
            graph,
            fst,
            config: MorphologyConfig {
                use_informal: true,
                ignore_diacritics: false,
                use_unidentified_token_analyzer: true,
            },
        };
        let informal_ascii_morph = TurkishMorphology {
            graph,
            fst,
            config: MorphologyConfig {
                use_informal: true,
                ignore_diacritics: true,
                use_unidentified_token_analyzer: true,
            },
        };
        let strict_generator = WordGenerator {
            graph,
            fst,
            allow_informal: false,
        };
        let informal_converter = InformalAnalysisConverter::new(graph, fst);
        let ids = MorphIdTable::from_fst(&fst);
        let suffix_filter = SuffixChainFilter::from_fst(&fst);

        Self {
            strict_morph,
            exact_informal_morph,
            informal_ascii_morph,
            strict_generator,
            informal_converter,
            clean_lm,
            ids,
            suffix_filter,
            caches: RefCell::new(SupportCaches::default()),
        }
    }

    pub fn invalidate_caches(&self) {
        let mut c = self.caches.borrow_mut();
        c.summary.clear();
        c.realize_word.clear();
        c.morph_realize.clear();
        c.question_vowel.clear();
    }

    #[inline]
    pub fn a3pl_morpheme_id(&self) -> u8 {
        self.ids.a3pl_id
    }

    pub fn summarize_morph(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> MorphSummary {
        let can_cache = dynamic.is_none() && word_lower.len() <= SUPPORT_KEY_MAX;
        let h = if can_cache {
            let h = TwoWayStrCache::<MorphSummary, SUPPORT_CACHE_SETS>::hash_str(word_lower);
            if let Some(cached) = self.caches.borrow_mut().summary.get(word_lower, h) {
                return cached;
            }
            h
        } else {
            0
        };
        let computed = self.compute_morph_summary(word_lower, dynamic, scratch);
        if can_cache {
            self.caches
                .borrow_mut()
                .summary
                .insert(word_lower, h, computed);
        }
        computed
    }

    fn compute_morph_summary(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> MorphSummary {
        let ap_opt = word_lower.find('\'');
        let query_cow: String;
        let query = match ap_opt {
            Some(ap) if ap > 0 => {
                query_cow = alloc::format!("{}{}", &word_lower[..ap], &word_lower[ap + 1..]);
                query_cow.as_str()
            }
            _ => word_lower,
        };
        let has_apos = matches!(ap_opt, Some(ap) if ap > 0);

        let analyses = self.strict_morph.analyze_word_analyses(query, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let fst = &self.strict_morph.fst;

        let mut best_reg: Option<&SingleAnalysis> = None;
        let mut best_any: Option<&SingleAnalysis> = None;
        let mut seen_neg_verb = false;
        let mut seen_pos_verb = false;
        let mut seen_non_verb = false;
        let mut seen_vulgar = false;
        let mut seen_clean_lexical = false;

        for a in &analyses {
            if a.is_unknown() {
                continue;
            }
            if !a.is_runtime(graph) {
                if a.is_vulgar(graph) {
                    seen_vulgar = true;
                } else {
                    seen_clean_lexical = true;
                }
            }
            if best_any.is_none() {
                best_any = Some(a);
            }
            if is_regular_word(a, graph) && !is_ext_interjection(a, graph) {
                if best_reg.is_none() {
                    best_reg = Some(a);
                }
                if a.pos(fst) == PrimaryPos::Verb {
                    let has_neg = a
                        .morphemes
                        .iter()
                        .any(|m| self.ids.is_neg_or_unable[m.morpheme_id as usize]);
                    if has_neg {
                        seen_neg_verb = true;
                    } else {
                        seen_pos_verb = true;
                    }
                } else {
                    seen_non_verb = true;
                }
            }
        }

        let Some(chosen) = best_reg.or(best_any) else {
            let clean_attested = self.clean_lm.unigram_count(word_lower) >= 8;
            return MorphSummary {
                coarse_tag: 0,
                syntax_class: if clean_attested {
                    HEAD_SYNTAX_NOMINAL
                } else {
                    HEAD_SYNTAX_OTHER
                },
                verb_person: 0,
                verb_polarity: 0,
                is_regular: clean_attested,
                is_proper_or_abbr: has_apos,
                is_strict_regular_common: false,
                is_vulgar_only: false,
            };
        };

        let mut polarity = 0i8;
        if !seen_non_verb && seen_neg_verb != seen_pos_verb {
            polarity = if seen_neg_verb { -1 } else { 1 };
        }

        let root_pos = chosen.item.primary_pos(graph);
        let spos = chosen.item.secondary_pos(graph);
        let final_pos = chosen.pos(fst);
        let mut last_case_code = 0u8;
        let mut person = 0u8;
        let is_verb = final_pos == PrimaryPos::Verb;

        for md in &chosen.morphemes {
            let cc = self.ids.case_code[md.morpheme_id as usize];
            if cc != 0 {
                last_case_code = cc;
            }
            if is_verb {
                let p = self.ids.verb_person[md.morpheme_id as usize];
                if p != 0 {
                    person = p;
                }
            }
        }

        let has_end = analysis_has_ending(chosen);
        let proper_no_quote_deriv = spos == SecondaryPos::ProperNoun
            && has_end
            && !proper_noun_takes_apostrophe_tdk(chosen, graph, fst);
        let takes_apostrophe = spos == SecondaryPos::Abbreviation
            || (spos == SecondaryPos::ProperNoun && !proper_no_quote_deriv);
        let has_reg = best_reg.is_some();

        MorphSummary {
            coarse_tag: encode_morph_tag(Some(final_pos), last_case_code),
            syntax_class: classify_syntax_role(root_pos, final_pos),
            verb_person: person,
            verb_polarity: polarity,
            is_regular: has_reg || proper_no_quote_deriv,
            is_proper_or_abbr: takes_apostrophe,
            is_strict_regular_common: !has_apos && has_reg,
            is_vulgar_only: seen_vulgar && !seen_clean_lexical,
        }
    }

    #[inline]
    pub fn has_regular_strict_analysis(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        !word_lower.is_empty()
            && !word_lower.contains('\'')
            && self
                .summarize_morph(word_lower, dynamic, scratch)
                .is_strict_regular_common
    }

    #[inline]
    pub fn is_vulgar_only(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        if word_lower.is_empty() {
            return false;
        }
        if dynamic.is_none()
            && !word_lower.contains('\'')
            && !self.strict_morph.graph.has_vulgar_stem_prefix(word_lower)
        {
            return false;
        }
        self.summarize_morph(word_lower, dynamic, scratch)
            .is_vulgar_only
    }

    pub fn contains_vulgar_word(
        &self,
        norm_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        if !norm_lower.contains(' ') {
            return self.is_vulgar_only(norm_lower, dynamic, scratch);
        }
        norm_lower
            .split(' ')
            .any(|part| self.is_vulgar_only(part, dynamic, scratch))
    }

    pub fn is_strict_proper_or_abbr_only(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        let analyses = self
            .strict_morph
            .analyze_word_analyses(word_lower, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let mut has_prop = false;
        for a in &analyses {
            if !a.is_known_lexical(graph) {
                continue;
            }
            let spos = a.item.secondary_pos(graph);
            if spos == SecondaryPos::ProperNoun || spos == SecondaryPos::Abbreviation {
                if !analysis_has_ending(a) {
                    has_prop = true;
                }
            } else {
                return false;
            }
        }
        has_prop
    }

    pub fn is_bare_imperative_verb_only(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        let analyses = self
            .strict_morph
            .analyze_word_analyses(word_lower, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let mut has_bare_verb = false;
        for a in &analyses {
            if !a.is_known_lexical(graph) {
                continue;
            }
            if a.item.primary_pos(graph) == PrimaryPos::Verb && !analysis_has_ending(a) {
                has_bare_verb = true;
            } else {
                return false;
            }
        }
        has_bare_verb
    }

    pub fn is_verb_root_candidate(
        &self,
        stem_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        let analyses = self
            .informal_ascii_morph
            .analyze_word_analyses(stem_lower, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        analyses.iter().any(|a| {
            a.is_known_lexical(graph)
                && a.item.primary_pos(graph) == PrimaryPos::Verb
                && !analysis_has_ending(a)
        })
    }

    pub fn is_known_strict_abbreviation(
        &self,
        word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        let analyses = self
            .strict_morph
            .analyze_word_analyses(word_lower, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        analyses.iter().any(|a| {
            a.is_known_lexical(graph)
                && !analysis_has_ending(a)
                && a.item.secondary_pos(graph) == SecondaryPos::Abbreviation
        })
    }

    pub fn has_raw_negative_verb_cue(
        &self,
        raw_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> bool {
        let r_chars = u16_len(raw_lower);
        if r_chars < 5 {
            return false;
        }
        let ms = self.summarize_morph(raw_lower, dynamic, scratch);
        if ms.verb_polarity != 0 {
            return ms.verb_polarity < 0;
        }
        let asc = to_ascii(raw_lower);
        if NEG_VERB_ASCII_INFIXES.iter().any(|&inf| asc.contains(inf)) {
            return true;
        }
        if NEG_VERB_ASCII_SUFFIXES.iter().any(|&suf| asc.ends_with(suf)) {
            return true;
        }
        if (asc.ends_with("marlar") || asc.ends_with("merler")) && r_chars >= 8 {
            return self.is_verb_root_candidate(
                take_first_chars(raw_lower, r_chars - 6),
                dynamic,
                scratch,
            );
        }
        false
    }

    pub fn morph_realizations(
        &self,
        low: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Rc<[CachedMorphItem]> {
        let can_cache = dynamic.is_none() && low.len() <= SUPPORT_KEY_MAX;
        let h = if can_cache {
            let h = TwoWayStrCache::<Rc<[CachedMorphItem]>, 512>::hash_str(low);
            if let Some(cached) = self.caches.borrow_mut().morph_realize.get(low, h) {
                return cached;
            }
            h
        } else {
            0
        };
        let items: Rc<[CachedMorphItem]> =
            Rc::from(self.compute_morph_realizations(low, dynamic, scratch));
        if can_cache {
            self.caches
                .borrow_mut()
                .morph_realize
                .insert(low, h, Rc::clone(&items));
        }
        items
    }

    fn compute_morph_realizations(
        &self,
        low: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Vec<CachedMorphItem> {
        let mut out = Vec::with_capacity(6);
        for nl in self.collect_exact_informal_realizations(low, low, usize::MAX, dynamic, scratch) {
            let cost = compute_weighted_edit_cost(low, &nl);
            let diffs = count_diacritic_diffs(low, &nl);
            out.push(CachedMorphItem {
                fixed_proper_surface: None,
                norm_lower: nl,
                source_mask: SRC_INFORMAL_EXACT | SRC_INFORMAL_MORPH,
                suffix_precision: 0.93,
                edit_cost: cost,
                diacritic_diffs: diffs,
            });
        }

        let mut ascii_pool = Vec::with_capacity(8);
        let graph = &self.strict_morph.graph;
        let fst = &self.strict_morph.fst;

        self.for_each_ascii_realization(low, low, dynamic, scratch, |a, nl, informal| {
            if informal {
                ascii_pool.push(CachedMorphItem {
                    fixed_proper_surface: None,
                    norm_lower: String::from(nl),
                    source_mask: SRC_INFORMAL_MORPH,
                    suffix_precision: 0.82,
                    edit_cost: compute_weighted_edit_cost(low, nl),
                    diacritic_diffs: count_diacritic_diffs(low, nl),
                });
            } else {
                let is_prop = a.item.secondary_pos(graph) == SecondaryPos::ProperNoun;
                if nl != low || is_prop {
                    let fixed_prop = if is_prop {
                        format_proper_or_abbr_tdk(a, Some(nl), graph, fst)
                    } else {
                        None
                    };
                    let final_low = match &fixed_prop {
                        Some(fp) => tr_lower(fp),
                        None => String::from(nl),
                    };
                    let cost = compute_weighted_edit_cost(low, &final_low);
                    let diffs = count_diacritic_diffs(low, &final_low);
                    ascii_pool.push(CachedMorphItem {
                        fixed_proper_surface: fixed_prop,
                        norm_lower: final_low,
                        source_mask: SRC_FORMAL_MORPH,
                        suffix_precision: 0.0,
                        edit_cost: cost,
                        diacritic_diffs: diffs,
                    });
                }
            }
        });

        if ascii_pool.len() > 1 {
            ascii_pool.sort_by(|x, y| {
                let py = self.clean_lm.unigram_log_prob(Some(&y.norm_lower));
                let px = self.clean_lm.unigram_log_prob(Some(&x.norm_lower));
                py.partial_cmp(&px).unwrap_or(Ordering::Equal)
            });
        }
        out.extend(ascii_pool.into_iter().take(6));
        out
    }

    /// Fast check before allocating `t1_low + t2_low`: if `t2` can be covered by suffix bigrams, returns `Some(true)`;
    /// if `t1_chars >= max_stem_char_len` (so no stem can cross `t1`), returns `Some(false)` with 0 allocations;
    /// otherwise returns `None` so caller checks `has_ascii_stem_longer_than` on `concat_raw`.
    #[inline]
    pub fn quick_concat_gate(
        &self,
        t1_lower: &str,
        t1_chars: usize,
        t2_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
    ) -> Option<bool> {
        if self.suffix_filter.can_cover_tail(t1_lower, t2_lower) {
            return Some(true);
        }
        let max_dyn = dynamic
            .map_or(0, |d| d.stems().keys().map(|k| k.chars().count()).max().unwrap_or(0));
        let max_len = self.strict_morph.graph.stem_trie.max_stem_char_len().max(max_dyn);
        if t1_chars >= max_len {
            return Some(false);
        }
        None
    }

    /// Exact fast reject for 2-token concatenation `concat_raw = t1_low + t2_low`:
    /// returns `false` only when it is mathematically impossible for `concat_raw` to parse as a
    /// single word in `strict`, `exact_informal`, or `informal_ascii` modes.
    #[inline]
    pub fn can_possibly_parse_concat(
        &self,
        concat_raw: &str,
        t1_lower: &str,
        t1_chars: usize,
        t2_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
    ) -> bool {
        if self.suffix_filter.can_cover_tail(t1_lower, t2_lower) {
            return true;
        }
        self.strict_morph
            .graph
            .has_ascii_stem_longer_than(concat_raw, t1_chars, dynamic)
    }

    pub fn realize_valid_word_or_null(
        &self,
        candidate_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Option<String> {
        if candidate_lower.is_empty() {
            return None;
        }
        let can_cache = dynamic.is_none() && candidate_lower.len() <= SUPPORT_KEY_MAX;
        let h = if can_cache {
            let h = TwoWayStrCache::<Option<Rc<str>>, SUPPORT_CACHE_SETS>::hash_str(candidate_lower);
            if let Some(cached) = self.caches.borrow_mut().realize_word.get(candidate_lower, h) {
                return cached.map(|s| String::from(&*s));
            }
            h
        } else {
            0
        };
        let computed = self.compute_realize_valid_word_or_null(candidate_lower, dynamic, scratch);
        if can_cache {
            let rc_opt = computed.as_deref().map(Rc::<str>::from);
            self.caches
                .borrow_mut()
                .realize_word
                .insert(candidate_lower, h, rc_opt);
        }
        computed
    }

    fn compute_realize_valid_word_or_null(
        &self,
        candidate_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Option<String> {
        if self.has_regular_strict_analysis(candidate_lower, dynamic, scratch) {
            return Some(String::from(candidate_lower));
        }
        if let Some(exact_inf) =
            self.first_exact_informal_or_null(candidate_lower, candidate_lower, dynamic, scratch)
        {
            return Some(exact_inf);
        }

        let mut best_regular: Option<String> = None;
        let mut best_regular_lp = -1000.0f32;
        let mut fallback_proper: Option<String> = None;
        let graph = &self.strict_morph.graph;

        self.for_each_ascii_realization(
            candidate_lower,
            candidate_lower,
            dynamic,
            scratch,
            |a, nl, _informal| {
                let spos = a.item.secondary_pos(graph);
                if spos == SecondaryPos::Abbreviation {
                    return;
                }
                if spos != SecondaryPos::ProperNoun {
                    let lp = self.clean_lm.unigram_log_prob(Some(nl));
                    if best_regular.is_none() || lp > best_regular_lp {
                        best_regular = Some(String::from(nl));
                        best_regular_lp = lp;
                    }
                } else if fallback_proper.is_none() {
                    fallback_proper = Some(String::from(nl));
                }
            },
        );
        best_regular.or(fallback_proper)
    }

    pub fn first_exact_informal_or_null(
        &self,
        query: &str,
        raw_for_diac_check: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Option<String> {
        self.collect_exact_informal_realizations(query, raw_for_diac_check, 1, dynamic, scratch)
            .into_iter()
            .next()
    }

    fn collect_exact_informal_realizations(
        &self,
        query: &str,
        raw_for_diac_check: &str,
        limit: usize,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Vec<String> {
        let mut out = Vec::with_capacity(limit.min(4));
        let analyses = self
            .exact_informal_morph
            .analyze_word_analyses(query, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let fst = &self.strict_morph.fst;

        for a in &analyses {
            if !a.is_known_lexical(graph)
                || !a.contains_informal_morpheme(fst)
                || is_ext_interjection(a, graph)
                || a.is_vulgar(graph)
            {
                continue;
            }
            if let Some(conv) = self.informal_converter.convert_with_dynamic(query, a, dynamic) {
                if !strips_explicit_stem_diacritic(raw_for_diac_check, &conv.surface) {
                    out.push(tr_lower(&conv.surface));
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        out
    }

    pub fn for_each_ascii_realization<F>(
        &self,
        query: &str,
        raw_for_diac_check: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
        mut consumer: F,
    ) where
        F: FnMut(&SingleAnalysis, &str, bool),
    {
        let analyses = self
            .informal_ascii_morph
            .analyze_word_analyses(query, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let fst = &self.strict_morph.fst;
        let mut morph_ids = Vec::with_capacity(16);

        for a in &analyses {
            if !a.is_known_lexical(graph) || is_ext_interjection(a, graph) || a.is_vulgar(graph) {
                continue;
            }
            if a.contains_informal_morpheme(fst) {
                if let Some(conv) = self.informal_converter.convert_with_dynamic(query, a, dynamic)
                {
                    if !strips_explicit_stem_diacritic(raw_for_diac_check, &conv.surface) {
                        let low = tr_lower(&conv.surface);
                        consumer(a, &low, true);
                    }
                }
            } else if a.item.secondary_pos(graph) != SecondaryPos::Abbreviation {
                morph_ids.clear();
                morph_ids.extend(a.morphemes.iter().map(|m| m.morpheme_id));
                for r in
                    self.strict_generator
                        .generate_for_analysis_item(&a.item, &morph_ids, dynamic)
                {
                    if TurkishAlphabet::equals_ignore_diacritics(query, &r.surface) {
                        let nl = tr_lower(&r.surface);
                        if !strips_explicit_diacritic(raw_for_diac_check, &nl) {
                            consumer(a, &nl, false);
                        }
                    }
                }
            }
        }
    }

    pub fn expected_turkish_question_vowel(
        &self,
        prev_word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> char {
        if prev_word_lower.is_empty() {
            return '\0';
        }
        if let Some(ap_b) = prev_word_lower.rfind('\'') {
            if ap_b == 0 || ap_b + 1 >= prev_word_lower.len() {
                return '\0';
            }
            let suf = &prev_word_lower[ap_b + 1..];
            if !is_detached_num_suffix(suf) && !is_detached_word_apostrophe_suffix(suf) {
                return '\0';
            }
            return vowel_to_question_high_vowel(last_turkish_vowel(suf));
        }
        let can_cache = dynamic.is_none() && prev_word_lower.len() <= SUPPORT_KEY_MAX;
        let h = if can_cache {
            let h = TwoWayStrCache::<char, 512>::hash_str(prev_word_lower);
            if let Some(cached) = self.caches.borrow_mut().question_vowel.get(prev_word_lower, h) {
                return cached;
            }
            h
        } else {
            0
        };
        let computed = self.compute_expected_question_vowel(prev_word_lower, dynamic, scratch);
        if can_cache {
            self.caches
                .borrow_mut()
                .question_vowel
                .insert(prev_word_lower, h, computed);
        }
        computed
    }

    fn compute_expected_question_vowel(
        &self,
        prev_word_lower: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> char {
        let analyses = self
            .strict_morph
            .analyze_word_analyses(prev_word_lower, dynamic, scratch);
        let graph = &self.strict_morph.graph;
        let mut has_inverse = false;
        let mut has_normal = false;

        for a in &analyses {
            let attrs = a.item.root_attrs(graph);
            if !is_regular_word(a, graph)
                || attrs.contains(RootAttribute::LocaleEn)
                || is_ext_interjection(a, graph)
            {
                continue;
            }
            if !analysis_has_ending(a) && attrs.contains(RootAttribute::InverseHarmony) {
                has_inverse = true;
            } else {
                has_normal = true;
            }
        }
        if has_inverse == has_normal {
            return '\0';
        }
        let mut lv = last_turkish_vowel(prev_word_lower);
        if lv == '\0' {
            return '\0';
        }
        if has_inverse {
            lv = match lv {
                'a' | 'â' => 'e',
                'ı' => 'i',
                'o' => 'ö',
                'u' | 'û' => 'ü',
                _ => lv,
            };
        }
        vowel_to_question_high_vowel(lv)
    }
}

#[inline]
pub fn encode_morph_tag(pos: Option<PrimaryPos>, case_code: u8) -> i16 {
    let p = match pos {
        Some(pp) => (pp as i16) + 1,
        None => 0,
    };
    (p << 4) | (case_code as i16)
}

fn classify_syntax_role(root_pos: PrimaryPos, final_pos: PrimaryPos) -> u8 {
    if final_pos == PrimaryPos::Verb
        || (root_pos == PrimaryPos::Verb && final_pos == PrimaryPos::Adverb)
    {
        return HEAD_SYNTAX_FINITE_OR_CONVERB;
    }
    if matches!(
        final_pos,
        PrimaryPos::Pronoun
            | PrimaryPos::Adverb
            | PrimaryPos::Conjunction
            | PrimaryPos::PostPositive
    ) {
        return HEAD_SYNTAX_PRON_ADV_CONJ;
    }
    if matches!(
        final_pos,
        PrimaryPos::Noun | PrimaryPos::Adjective | PrimaryPos::Numeral
    ) {
        return HEAD_SYNTAX_NOMINAL;
    }
    HEAD_SYNTAX_OTHER
}

#[inline]
pub fn analysis_has_ending(a: &SingleAnalysis) -> bool {
    a.morphemes.iter().skip(1).any(|m| !m.surface.is_empty())
}

#[inline]
pub fn is_regular_word(a: &SingleAnalysis, graph: &LexiconGraph<'_>) -> bool {
    let spos = a.item.secondary_pos(graph);
    a.is_known_lexical(graph)
        && spos != SecondaryPos::ProperNoun
        && spos != SecondaryPos::Abbreviation
}

#[inline]
pub fn is_ext_interjection(a: &SingleAnalysis, graph: &LexiconGraph<'_>) -> bool {
    a.item.primary_pos(graph) == PrimaryPos::Interjection
        && a.item.root_attrs(graph).contains(RootAttribute::Ext)
}

pub fn proper_noun_takes_apostrophe_tdk(
    a: &SingleAnalysis,
    graph: &LexiconGraph<'_>,
    fst: &MorphFstView<'_>,
) -> bool {
    if !analysis_has_ending(a) || a.item.root_attrs(graph).contains(RootAttribute::NoQuote) {
        return false;
    }
    for md in a.morphemes.iter().skip(1) {
        if !md.surface.is_empty() {
            let m_str = fst.morpheme_id_str(md.morpheme_id);
            let is_deriv = fst.morphemes[md.morpheme_id as usize].is_derivational();
            return m_str != "A3pl" && !is_deriv;
        }
    }
    false
}

pub fn format_proper_or_abbr_tdk(
    a: &SingleAnalysis,
    generated_lower_or_null: Option<&str>,
    graph: &LexiconGraph<'_>,
    fst: &MorphFstView<'_>,
) -> Option<String> {
    let spos = a.item.secondary_pos(graph);
    let attrs = a.item.root_attrs(graph);
    let norm_lemma = a.item.normalized_lemma(graph);
    let ending = resolve_analysis_ending(a, &norm_lemma, generated_lower_or_null);

    if spos == SecondaryPos::Abbreviation {
        let upper_lemma = if attrs.contains(RootAttribute::LocaleEn) {
            norm_lemma.to_uppercase()
        } else {
            TurkishAlphabet::to_upper_tr(&norm_lemma)
        };
        return if ending.is_empty() {
            Some(upper_lemma)
        } else {
            Some(alloc::format!("{upper_lemma}'{ending}"))
        };
    }
    if spos == SecondaryPos::ProperNoun {
        let title_lemma = tr_capitalize(&norm_lemma);
        if ending.is_empty() {
            return Some(title_lemma);
        }
        if proper_noun_takes_apostrophe_tdk(a, graph, fst) {
            return Some(alloc::format!("{title_lemma}'{ending}"));
        }
        if let Some(gen_low) = generated_lower_or_null {
            return Some(tr_capitalize(gen_low));
        }
        let stem_surf: &str = if attrs.contains(RootAttribute::NoQuote) {
            &norm_lemma
        } else {
            a.stem()
        };
        return Some(tr_capitalize(&alloc::format!("{stem_surf}{ending}")));
    }
    None
}

fn resolve_analysis_ending(
    a: &SingleAnalysis,
    norm_lemma: &str,
    generated_lower_or_null: Option<&str>,
) -> String {
    let ending = a.ending();
    if let Some(gen_low) = generated_lower_or_null {
        if !ending.is_empty() {
            let lemma_low = tr_lower(norm_lemma);
            let gen_chars = u16_len(gen_low);
            let stem_len = if gen_low.starts_with(&lemma_low) {
                u16_len(&lemma_low)
            } else {
                gen_chars.min(u16_len(a.stem()))
            };
            if stem_len < gen_chars && gen_low.chars().count() == gen_chars {
                return String::from(slice_chars(gen_low, stem_len, gen_chars));
            }
        }
    }
    ending
}

fn vowel_to_question_high_vowel(v: char) -> char {
    match v {
        'e' | 'i' | 'î' => 'i',
        'ö' | 'ü' => 'ü',
        'o' | 'u' | 'û' => 'u',
        'a' | 'ı' | 'â' => 'ı',
        _ => '\0',
    }
}

#[inline]
pub fn last_turkish_vowel(s: &str) -> char {
    TurkishAlphabet::last_vowel(s).char_value
}

#[inline]
pub fn is_front_vowel(v: char) -> bool {
    matches!(v, 'e' | 'i' | 'ö' | 'ü' | 'î')
}

#[inline]
pub fn strips_explicit_diacritic(src_lower: &str, cand_lower: &str) -> bool {
    TurkishAlphabet::strips_explicit_turkish_diacritic(src_lower, cand_lower)
}

#[inline]
pub fn strips_explicit_stem_diacritic(src_lower: &str, cand_surface: &str) -> bool {
    let cl = tr_lower(cand_surface);
    let n = 3usize
        .min(src_lower.chars().count())
        .min(cl.chars().count());
    n > 0
        && TurkishAlphabet::strips_explicit_turkish_diacritic(
            take_first_chars(src_lower, n),
            take_first_chars(&cl, n),
        )
}
