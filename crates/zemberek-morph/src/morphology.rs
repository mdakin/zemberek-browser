use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use zemberek_core::{PrimaryPos, RootAttribute, SecondaryPos, TurkishAlphabet};
use zemberek_pack::morph_fst::MorphFstView;
use zemberek_pack::{PackError, ZmbkPack, SECT_MORPH_FST};
use zemberek_tok::{Token, TokenType, TurkishTokenizer};
use crate::analysis::{SharedAnalyses, SingleAnalysis, WordAnalysis};
use crate::analyzer::{
    AnalyzerScratch, RuleBasedAnalyzer, WordCacheSlot, MAX_ANALYZABLE_WORD_BYTES, WORD_CACHE_MASK,
    WORD_CACHE_MAX_KEY_LEN, WORD_CACHE_SETS,
};
use crate::dynamic::DynamicStemTrie;
use crate::generator::{InformalAnalysisConverter, WordGenerator};
use crate::lexicon::LexiconGraph;
use crate::unidentified::UnidentifiedTokenAnalyzer;

#[derive(Clone, Copy, Debug)]
pub struct MorphologyConfig {
    pub use_informal: bool,
    pub ignore_diacritics: bool,
    pub use_unidentified_token_analyzer: bool,
}

impl Default for MorphologyConfig {
    fn default() -> Self {
        Self {
            use_informal: false,
            ignore_diacritics: false,
            use_unidentified_token_analyzer: true,
        }
    }
}

/// Complete zero-copy port of `zemberek.morphology.TurkishMorphology`.
#[derive(Clone, Copy, Debug)]
pub struct TurkishMorphology<'a> {
    pub graph: LexiconGraph<'a>,
    pub fst: MorphFstView<'a>,
    pub config: MorphologyConfig,
}

const TAG_ANALYZE_WORD: u8 = 0x1F;

impl<'a> TurkishMorphology<'a> {
    #[inline]
    fn cfg_bits(&self) -> u8 {
        (if self.config.use_informal { 1 } else { 0 })
            | (if self.config.ignore_diacritics { 2 } else { 0 })
            | (if self.config.use_unidentified_token_analyzer {
                4
            } else {
                0
            })
    }

    #[inline]
    fn word_cache_hash(&self, tag: u8, has_builtin_dyn: bool, word: &str) -> u64 {
        let dyn_bit: u64 = if has_builtin_dyn { 0x1000 } else { 0 };
        let mut h: u64 = 0xcbf2_9ce4_8422_2325
            ^ ((self.cfg_bits() as u64) << 8)
            ^ dyn_bit
            ^ (tag as u64);
        for &b in word.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= h >> 32;
        if h == 0 {
            1
        } else {
            h
        }
    }

    #[inline]
    fn ensure_word_cache(&self, scratch: &mut AnalyzerScratch) {
        let fid = self.fst.arcs.as_ptr() as usize;
        if scratch.word_cache_fst_id != fid || scratch.word_cache.len() != WORD_CACHE_SETS * 2 {
            scratch.word_cache.clear();
            scratch
                .word_cache
                .resize_with(WORD_CACHE_SETS * 2, WordCacheSlot::default);
            scratch.word_cache_fst_id = fid;
        }
    }

    #[inline]
    fn lookup_word_cache(
        &self,
        hash: u64,
        word: &str,
        scratch: &mut AnalyzerScratch,
    ) -> Option<(bool, SharedAnalyses, usize)> {
        self.ensure_word_cache(scratch);
        let wb = word.as_bytes();
        let base = ((hash as usize) & WORD_CACHE_MASK) * 2;
        for way in 0..2 {
            let idx = base + way;
            let s = &scratch.word_cache[idx];
            if s.hash == hash
                && (s.key_len as usize) == wb.len()
                && &s.key_inline[..wb.len()] == wb
            {
                if let Some(ref ans) = s.analyses {
                    let norm_diff = s.norm_differs;
                    let cloned = ans.clone();
                    if way == 1 {
                        scratch.word_cache.swap(base, base + 1);
                        return Some((norm_diff, cloned, base));
                    }
                    return Some((norm_diff, cloned, idx));
                }
            }
        }
        None
    }

    #[inline]
    fn insert_word_cache(
        &self,
        hash: u64,
        word: &str,
        norm_input: &str,
        analyses: &SharedAnalyses,
        scratch: &mut AnalyzerScratch,
    ) {
        self.ensure_word_cache(scratch);
        let wb = word.as_bytes();
        let base = ((hash as usize) & WORD_CACHE_MASK) * 2;
        scratch.word_cache.swap(base, base + 1);
        let slot = &mut scratch.word_cache[base];
        slot.hash = hash;
        slot.key_len = wb.len() as u8;
        slot.key_inline[..wb.len()].copy_from_slice(wb);
        if norm_input == word {
            slot.norm_differs = false;
            slot.normalized.clear();
        } else {
            slot.norm_differs = true;
            slot.normalized.clear();
            slot.normalized.push_str(norm_input);
        }
        slot.analyses = Some(analyses.clone());
    }

    /// Zero-string-allocation word analysis returning `SharedAnalyses` directly from the bounded 2-way cache.
    pub fn analyze_word_analyses(
        &self,
        word: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> SharedAnalyses {
        if word.is_empty() || word.len() > MAX_ANALYZABLE_WORD_BYTES {
            return scratch.shared_empty();
        }
        let cacheable =
            dynamic.is_none_or(|d| !d.has_user_words()) && word.len() <= WORD_CACHE_MAX_KEY_LEN;
        let has_builtin_dyn = dynamic.is_some_and(|d| !d.items().is_empty());
        if is_pure_lower_tr_word(word) {
            let h = if cacheable {
                let h = self.word_cache_hash(TokenType::Word as u8, has_builtin_dyn, word);
                if let Some((_, ans, _)) = self.lookup_word_cache(h, word, scratch) {
                    return ans;
                }
                h
            } else {
                0
            };
            let fake = Token {
                content: word,
                token_type: TokenType::Word,
                utf8_start: 0,
                utf8_end: word.len(),
                utf16_start: 0,
                utf16_end: 0,
            };
            let ans = self.compute_clean_token_analyses(&fake, dynamic, scratch);
            if cacheable {
                self.insert_word_cache(h, word, word, &ans, scratch);
            }
            return ans;
        }
        if cacheable {
            let h = self.word_cache_hash(TAG_ANALYZE_WORD, has_builtin_dyn, word);
            if let Some((_, ans, _)) = self.lookup_word_cache(h, word, scratch) {
                return ans;
            }
            let wa = self.analyze_word_uncached(word, dynamic, scratch);
            self.insert_word_cache(h, word, &wa.normalized_input, &wa.analyses, scratch);
            return wa.analyses;
        }
        self.analyze_word_uncached(word, dynamic, scratch).analyses
    }

    pub fn from_pack(pack: &ZmbkPack<'a>, config: MorphologyConfig) -> Result<Self, PackError> {
        let graph = LexiconGraph::from_pack(pack)?;
        let (_, fst_bytes) = pack.section_bytes(SECT_MORPH_FST)?;
        let fst = MorphFstView::from_section_bytes(fst_bytes)?;
        Ok(Self { graph, fst, config })
    }

    #[inline]
    pub fn analyzer(&self) -> RuleBasedAnalyzer<'a> {
        RuleBasedAnalyzer {
            graph: self.graph,
            fst: self.fst,
            allow_informal: self.config.use_informal,
            ascii_tolerant: self.config.ignore_diacritics,
        }
    }

    #[inline]
    pub fn word_generator(&self) -> WordGenerator<'a> {
        WordGenerator {
            graph: self.graph,
            fst: self.fst,
            allow_informal: self.config.use_informal,
        }
    }

    #[inline]
    pub fn informal_converter(&self) -> InformalAnalysisConverter<'a> {
        InformalAnalysisConverter::new(self.graph, self.fst)
    }

    pub fn analyze_word(
        &self,
        word: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> WordAnalysis {
        if word.is_empty() || word.len() > MAX_ANALYZABLE_WORD_BYTES {
            return WordAnalysis {
                input: String::from(word),
                normalized_input: String::from(word),
                analyses: scratch.shared_empty(),
            };
        }
        let cacheable =
            dynamic.is_none_or(|d| !d.has_user_words()) && word.len() <= WORD_CACHE_MAX_KEY_LEN;
        let has_builtin_dyn = dynamic.is_some_and(|d| !d.items().is_empty());
        if is_pure_lower_tr_word(word) {
            if cacheable {
                let h = self.word_cache_hash(TokenType::Word as u8, has_builtin_dyn, word);
                if let Some((_, ans, _)) = self.lookup_word_cache(h, word, scratch) {
                    return WordAnalysis {
                        input: String::from(word),
                        normalized_input: String::from(word),
                        analyses: ans,
                    };
                }
                let fake = Token {
                    content: word,
                    token_type: TokenType::Word,
                    utf8_start: 0,
                    utf8_end: word.len(),
                    utf16_start: 0,
                    utf16_end: 0,
                };
                let ans = self.compute_clean_token_analyses(&fake, dynamic, scratch);
                self.insert_word_cache(h, word, word, &ans, scratch);
                return WordAnalysis {
                    input: String::from(word),
                    normalized_input: String::from(word),
                    analyses: ans,
                };
            }
            let fake = Token {
                content: word,
                token_type: TokenType::Word,
                utf8_start: 0,
                utf8_end: word.len(),
                utf16_start: 0,
                utf16_end: 0,
            };
            let ans = self.compute_clean_token_analyses(&fake, dynamic, scratch);
            return WordAnalysis {
                input: String::from(word),
                normalized_input: String::from(word),
                analyses: ans,
            };
        }
        if cacheable {
            let h = self.word_cache_hash(TAG_ANALYZE_WORD, has_builtin_dyn, word);
            if let Some((norm_diff, ans, slot_idx)) = self.lookup_word_cache(h, word, scratch) {
                let norm = if norm_diff {
                    scratch.word_cache[slot_idx].normalized.clone()
                } else {
                    String::from(word)
                };
                return WordAnalysis {
                    input: String::from(word),
                    normalized_input: norm,
                    analyses: ans,
                };
            }
            let wa = self.analyze_word_uncached(word, dynamic, scratch);
            self.insert_word_cache(h, word, &wa.normalized_input, &wa.analyses, scratch);
            return wa;
        }
        self.analyze_word_uncached(word, dynamic, scratch)
    }

    fn analyze_word_uncached(
        &self,
        word: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> WordAnalysis {
        let mut tok_spans = core::mem::take(&mut scratch.tok_spans);
        TurkishTokenizer::DEFAULT.tokenize_spans_into(word, &mut tok_spans);
        if tok_spans.len() != 1 {
            let multi = tok_spans.len() > 1;
            scratch.tok_spans = tok_spans;
            if multi && TurkishAlphabet::contains_apostrophe(word) && !word.contains(' ') {
                let fake = Token {
                    content: word,
                    token_type: TokenType::WordAlphanumerical,
                    utf8_start: 0,
                    utf8_end: word.len(),
                    utf16_start: 0,
                    utf16_end: 0,
                };
                return self.analyze_token_uncached(&fake, dynamic, scratch);
            }
            return WordAnalysis {
                input: String::from(word),
                normalized_input: String::from(word),
                analyses: scratch.shared_empty(),
            };
        }
        let sp = tok_spans[0];
        scratch.tok_spans = tok_spans;
        let tok = Token {
            content: &word[sp.utf8_start..sp.utf8_end],
            token_type: sp.token_type,
            utf8_start: sp.utf8_start,
            utf8_end: sp.utf8_end,
            utf16_start: sp.utf16_start,
            utf16_end: sp.utf16_end,
        };
        self.analyze_token_uncached(&tok, dynamic, scratch)
    }

    #[inline]
    fn compute_clean_token_analyses(
        &self,
        token: &Token<'_>,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> SharedAnalyses {
        let word = token.content;
        let analyzer = self.analyzer();
        let mut result =
            analyzer.analyze_with_search_input(word, word, false, dynamic, &[], scratch);
        if result.is_empty() && self.config.use_unidentified_token_analyzer {
            result = UnidentifiedTokenAnalyzer::analyze(&analyzer, token, dynamic, scratch);
        }
        if result.len() == 1 && result[0].is_unknown() {
            result.clear();
        }
        if result.is_empty() {
            scratch.shared_empty()
        } else {
            SharedAnalyses::from_vec(result)
        }
    }

    pub fn analyze_token(
        &self,
        token: &Token<'_>,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> WordAnalysis {
        let word = token.content;
        if word.is_empty() || word.len() > MAX_ANALYZABLE_WORD_BYTES {
            return WordAnalysis {
                input: String::from(word),
                normalized_input: String::from(word),
                analyses: scratch.shared_empty(),
            };
        }
        let cacheable =
            dynamic.is_none_or(|d| !d.has_user_words()) && word.len() <= WORD_CACHE_MAX_KEY_LEN;
        if cacheable {
            let has_builtin_dyn = dynamic.is_some_and(|d| !d.items().is_empty());
            let h = self.word_cache_hash(token.token_type as u8, has_builtin_dyn, word);
            if let Some((norm_diff, ans, slot_idx)) = self.lookup_word_cache(h, word, scratch) {
                let norm = if norm_diff {
                    scratch.word_cache[slot_idx].normalized.clone()
                } else {
                    String::from(word)
                };
                return WordAnalysis {
                    input: String::from(word),
                    normalized_input: norm,
                    analyses: ans,
                };
            }
            let wa = self.analyze_token_uncached(token, dynamic, scratch);
            self.insert_word_cache(h, word, &wa.normalized_input, &wa.analyses, scratch);
            return wa;
        }
        self.analyze_token_uncached(token, dynamic, scratch)
    }

    fn analyze_token_uncached(
        &self,
        token: &Token<'_>,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> WordAnalysis {
        let word = token.content;
        if word.is_empty() {
            return WordAnalysis {
                input: String::new(),
                normalized_input: String::new(),
                analyses: scratch.shared_empty(),
            };
        }

        // Fast path: 90%+ of tokens are already lowercase without dots, circumflexes, or apostrophes!
        let is_simple_clean = !word.bytes().any(|b| b.is_ascii_uppercase() || b == b'.' || b == b'\'' || b == b'`')
            && !word.chars().any(|c| {
                !c.is_ascii()
                    && (c.is_uppercase()
                        || TurkishAlphabet::normalize_circumflex_char(c) != c
                        || matches!(
                            c,
                            '\u{0091}'
                                | '\u{0092}'
                                | '\u{00B4}'
                                | '\u{2018}'
                                | '\u{2019}'
                                | '\u{2032}'
                                | '\u{0307}'
                        ))
            });

        if is_simple_clean {
            let ans = self.compute_clean_token_analyses(token, dynamic, scratch);
            return WordAnalysis {
                input: String::from(word),
                normalized_input: String::from(word),
                analyses: ans,
            };
        }

        let analyzer = self.analyzer();
        let mut raw_normalized = normalize_preserving_circumflex(word);
        if raw_normalized.is_empty() {
            return WordAnalysis {
                input: String::new(),
                normalized_input: String::new(),
                analyses: scratch.shared_empty(),
            };
        }

        let has_circumflex = TurkishAlphabet::contains_circumflex(&raw_normalized);
        let mut s = if has_circumflex {
            TurkishAlphabet::normalize_circumflex(&raw_normalized)
        } else {
            raw_normalized.clone()
        };

        let mut result = if TurkishAlphabet::contains_apostrophe(&raw_normalized) {
            raw_normalized = TurkishAlphabet::normalize_apostrophe(&raw_normalized);
            s = if has_circumflex {
                TurkishAlphabet::normalize_apostrophe(&s)
            } else {
                raw_normalized.clone()
            };
            if raw_normalized.chars().count() > 1 {
                self.analyze_words_with_apostrophe(&raw_normalized, dynamic, scratch)
            } else {
                analyzer.analyze_with_search_input(
                    &raw_normalized,
                    &s,
                    has_circumflex,
                    dynamic,
                    &[],
                    scratch,
                )
            }
        } else {
            analyzer.analyze_with_search_input(
                &raw_normalized,
                &s,
                has_circumflex,
                dynamic,
                &[],
                scratch,
            )
        };

        if result.is_empty() && self.config.use_unidentified_token_analyzer {
            result = UnidentifiedTokenAnalyzer::analyze(&analyzer, token, dynamic, scratch);
        } else if self.config.use_unidentified_token_analyzer
            && s.find('\'').is_some_and(|idx| idx > 0)
            && word.chars().next().is_some_and(char::is_uppercase)
            && self.should_add_proper_noun_for_apostrophe(&s, &result)
        {
            let prop_analyses =
                UnidentifiedTokenAnalyzer::analyze(&analyzer, token, dynamic, scratch);
            for prop in prop_analyses {
                let spos = prop.item.secondary_pos(&self.graph);
                if (spos == SecondaryPos::ProperNoun || spos == SecondaryPos::Abbreviation)
                    && !result.iter().any(|ex| ex.equals_analysis(&prop, &self.graph))
                {
                    result.push(prop);
                }
            }
        }

        if result.len() == 1 && result[0].is_unknown() {
            result.clear();
        }
        let shared = if result.is_empty() {
            scratch.shared_empty()
        } else {
            SharedAnalyses::from_vec(result)
        };

        WordAnalysis {
            input: String::from(word),
            normalized_input: s,
            analyses: shared,
        }
    }

    pub fn analyze_sentence(
        &self,
        sentence: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Vec<WordAnalysis> {
        let normalized = normalize_quotes_hyphens_cow(sentence);
        let mut tok_spans = core::mem::take(&mut scratch.tok_spans);
        TurkishTokenizer::DEFAULT.tokenize_spans_into(&normalized, &mut tok_spans);
        let mut out = Vec::with_capacity(tok_spans.len());
        for sp in &tok_spans {
            let tok = Token {
                content: &normalized[sp.utf8_start..sp.utf8_end],
                token_type: sp.token_type,
                utf8_start: sp.utf8_start,
                utf8_end: sp.utf8_end,
                utf16_start: sp.utf16_start,
                utf16_end: sp.utf16_end,
            };
            out.push(self.analyze_token(&tok, dynamic, scratch));
        }
        scratch.tok_spans = tok_spans;
        out
    }

    fn analyze_words_with_apostrophe(
        &self,
        word: &str,
        dynamic: Option<&DynamicStemTrie>,
        scratch: &mut AnalyzerScratch,
    ) -> Vec<SingleAnalysis> {
        let Some(index) = word.rfind('\'') else {
            return Vec::new();
        };
        if index == 0 || index + 1 >= word.len() {
            return Vec::new();
        }
        let stem_raw = &word[..index];
        let stem = TurkishAlphabet::normalize_circumflex(&TurkishAlphabet::normalize(
            &stem_raw.replace('\'', ""),
        ));
        let without_quote = word.replace('\'', "");
        let parses = self.analyzer().analyze(&without_quote, dynamic, scratch);
        let p3sg_id = self.fst.header.p3sg_morpheme_id;
        parses
            .into_iter()
            .filter(|a| {
                a.item.primary_pos(&self.graph) == PrimaryPos::Noun
                    && (a.contains_morpheme(p3sg_id) || a.stem() == stem)
            })
            .collect()
    }

    fn should_add_proper_noun_for_apostrophe(
        &self,
        normalized: &str,
        result: &[SingleAnalysis],
    ) -> bool {
        let Some(index) = normalized.rfind('\'') else {
            return false;
        };
        if index == 0 || index + 1 >= normalized.len() {
            return false;
        }
        let stem = TurkishAlphabet::normalize(&normalized[..index].replace('\'', ""));
        let mut has_direct_common = false;
        for a in result {
            let spos = a.item.secondary_pos(&self.graph);
            if spos != SecondaryPos::None && spos != SecondaryPos::Time {
                return false;
            }
            if a.stem() == stem
                && !a
                    .item
                    .root_attrs(&self.graph)
                    .contains(RootAttribute::CompoundP3sg)
            {
                has_direct_common = true;
            }
        }
        has_direct_common
    }
}

#[inline]
fn is_pure_lower_tr_word(word: &str) -> bool {
    let bytes = word.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_lowercase() {
            i += 1;
            continue;
        }
        if b >= 0x80 {
            break;
        }
        return false;
    }
    if i == bytes.len() {
        return true;
    }
    word[i..]
        .chars()
        .all(|c| c.is_ascii_lowercase() || matches!(c, 'ç' | 'ğ' | 'ı' | 'ö' | 'ş' | 'ü'))
}

fn normalize_preserving_circumflex(word: &str) -> String {
    let s = TurkishAlphabet::to_lower_tr(word);
    let mut no_dot = s.replace('.', "");
    if no_dot.is_empty() {
        no_dot = s;
    }
    let mut out = String::with_capacity(no_dot.len());
    for c in no_dot.chars() {
        let mapped = if matches!(
            c,
            '`' | '\u{0091}' | '\u{0092}' | '\u{00B4}' | '\u{2018}' | '\u{2019}' | '\u{2032}'
        ) {
            '\''
        } else {
            c
        };
        out.push(mapped);
    }
    out
}

fn normalize_quotes_hyphens_cow(input: &str) -> Cow<'_, str> {
    if !input.contains("''")
        && !input.chars().any(|c| {
            matches!(
                c,
                '\u{201C}'
                    | '\u{201D}'
                    | '\u{00BB}'
                    | '\u{00AB}'
                    | '\u{2033}'
                    | '\u{0093}'
                    | '\u{0094}'
                    | '\u{0091}'
                    | '\u{0092}'
                    | '\u{2032}'
                    | '\u{00B4}'
                    | '`'
                    | '\u{2019}'
                    | '\u{2018}'
                    | '\u{0096}'
                    | '\u{0097}'
                    | '\u{2013}'
            )
        })
    {
        return Cow::Borrowed(input);
    }
    Cow::Owned(normalize_quotes_hyphens(input))
}

/// Exact port of `TextUtil.normalizeQuotesHyphens`.
pub fn normalize_quotes_hyphens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut it = input.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\'' && it.peek() == Some(&'\'') {
            it.next();
            out.push('"');
            continue;
        }
        let mapped = match c {
            '\u{201C}' | '\u{201D}' | '\u{00BB}' | '\u{00AB}' | '\u{2033}' | '\u{0093}'
            | '\u{0094}' => '"',
            '\u{0091}' | '\u{0092}' | '\u{2032}' | '\u{00B4}' | '`' | '\u{2019}' | '\u{2018}' => {
                '\''
            }
            '\u{0096}' | '\u{0097}' | '\u{2013}' => '-',
            _ => c,
        };
        out.push(mapped);
    }
    out
}
