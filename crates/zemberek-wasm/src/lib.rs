use std::alloc::{alloc, alloc_zeroed, dealloc, Layout};
use std::cell::UnsafeCell;
use zemberek_core::{SecondaryPos, TurkishAlphabet};
use zemberek_deasc::{CircumflexMode, LatticeDeasciifier};
use zemberek_disambig::{DecodeMode, DisambigScratch, FastPerceptronDisambiguator};
use zemberek_morph::orthography::{self, OrthographyRewriteKind};
use zemberek_morph::{
    AnalyzerScratch, CaseType, DynamicStemTrie, LexiconGraph, MorphologyConfig, TurkishMorphology,
    WordAnalysisSurfaceFormatter,
};
use zemberek_norm::{IssueKind, SpanIssue, SpanLatticePerceptronNormalizer};
use zemberek_pack::clean_lm::CleanWordLmView;
use zemberek_pack::deasc::DeascModelView;
use zemberek_pack::dict::LexiconView;
use zemberek_pack::ending_trie::EndingTrieView;
use zemberek_pack::mphf::{MphfI16WeightTableView, QuantizedWeightTableView};
use zemberek_pack::norm::{NormKnowledgeView, NormPerceptronView};
use zemberek_pack::{
    ZmbkPack, SECT_AMBIG_QWT, SECT_CLEAN_LM, SECT_DEASC, SECT_ENDING_TRIE, SECT_LEXICON,
    SECT_MORPH_FST, SECT_NORM_KNOWLEDGE, SECT_NORM_PERCEPTRON, SECT_QWT_MPHF, ZMBK_ALIGNMENT,
};
use zemberek_spell::CompactStemEndingSpellChecker;
use zemberek_tok::{span_tokenize, CasingShape, TurkishSentenceExtractor};

pub const INPUT_BUF_CAP: usize = 64 * 1024;
pub const OUTPUT_BUF_CAP: usize = 128 * 1024;
pub const MAX_ANALYZE_TOKENS: usize = 300;

pub const CAP_MORPH: u32 = 1 << 0;
pub const CAP_SPELL: u32 = 1 << 1;
pub const CAP_DISAMBIG: u32 = 1 << 2;
pub const CAP_DEASC: u32 = 1 << 3;
pub const CAP_NORM_STUDIO: u32 = 1 << 4;

pub const CHECK_FLAG_FORCE_LITE: u32 = 1 << 0;
pub const CHECK_FLAG_BYPASS_CACHE: u32 = 1 << 1;

const LITE_WORD_CACHE_SIZE: usize = 16_384;
const LITE_WORD_CACHE_MASK: usize = LITE_WORD_CACHE_SIZE - 1;
const PARA_CACHE_SLOTS: usize = 128;
const PARA_CACHE_MASK: usize = PARA_CACHE_SLOTS - 1;
const MAX_CACHED_PARA_OUT_BYTES: usize = 2048;

struct SharedIoBuffers {
    input_ptr: UnsafeCell<*mut u8>,
    output_ptr: UnsafeCell<*mut u8>,
}

// Single-threaded Dedicated Web Worker per Wasm instance.
unsafe impl Sync for SharedIoBuffers {}

static IO_BUFS: SharedIoBuffers = SharedIoBuffers {
    input_ptr: UnsafeCell::new(core::ptr::null_mut()),
    output_ptr: UnsafeCell::new(core::ptr::null_mut()),
};

#[inline]
unsafe fn ensure_io_ptrs() -> (*mut u8, *mut u8) {
    let mut in_p = *IO_BUFS.input_ptr.get();
    if in_p.is_null() {
        let layout = Layout::from_size_align_unchecked(INPUT_BUF_CAP, ZMBK_ALIGNMENT);
        in_p = alloc_zeroed(layout);
        *IO_BUFS.input_ptr.get() = in_p;
    }
    let mut out_p = *IO_BUFS.output_ptr.get();
    if out_p.is_null() {
        let layout = Layout::from_size_align_unchecked(OUTPUT_BUF_CAP, ZMBK_ALIGNMENT);
        out_p = alloc_zeroed(layout);
        *IO_BUFS.output_ptr.get() = out_p;
    }
    (in_p, out_p)
}

#[derive(Clone, Copy)]
struct LiteWordSlot {
    hash: u64,
    valid: bool,
}

#[derive(Clone, Default)]
struct ParaCacheEntry {
    hash: u64,
    flags: u32,
    in_len: u32,
    out_len: u32,
    payload: Vec<u8>,
}

/// Strictly bounded caches (`<= 384 KiB` ceiling) guaranteeing `0 B` linear-memory growth
/// across arbitrarily long browser sessions (`100,000+` sentences).
struct BoundedWorkerCaches {
    lite_words: Vec<LiteWordSlot>,
    para_ring: Vec<ParaCacheEntry>,
}

impl BoundedWorkerCaches {
    fn new() -> Self {
        Self {
            lite_words: vec![
                LiteWordSlot {
                    hash: 0,
                    valid: false
                };
                LITE_WORD_CACHE_SIZE
            ],
            para_ring: (0..PARA_CACHE_SLOTS)
                .map(|_| ParaCacheEntry::default())
                .collect(),
        }
    }

    fn invalidate_all(&mut self) {
        for w in &mut self.lite_words {
            w.hash = 0;
        }
        for p in &mut self.para_ring {
            p.hash = 0;
            p.payload.clear();
        }
    }
}

struct FullPipeline<'a> {
    pack: ZmbkPack<'a>,
    graph: LexiconGraph<'a>,
    morph_strict: TurkishMorphology<'a>,
    morph_informal: TurkishMorphology<'a>,
    clean_lm: Option<CleanWordLmView<'a>>,
    has_ending_trie: bool,
    has_disambig: bool,
    has_deasc: bool,
    has_norm: bool,
    spell: Option<CompactStemEndingSpellChecker<'a>>,
    spell_stems_dirty: bool,
    disambig: Option<(FastPerceptronDisambiguator<'a>, DisambigScratch)>,
    deasc: Option<LatticeDeasciifier<'a>>,
    norm: Option<SpanLatticePerceptronNormalizer<'a>>,
    dynamic_trie: DynamicStemTrie,
    scratch: AnalyzerScratch,
    caches: BoundedWorkerCaches,
    capabilities: u32,
}

impl<'a> FullPipeline<'a> {
    fn ensure_spell_ready(&mut self) {
        if !self.has_ending_trie {
            return;
        }
        let dyn_opt = if self.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&self.dynamic_trie)
        };
        if self.spell.is_none() {
            if let Ok(mut sp) =
                CompactStemEndingSpellChecker::from_pack(&self.pack, &self.graph, dyn_opt)
            {
                sp.set_modern_orthography(true);
                self.spell = Some(sp);
                self.spell_stems_dirty = false;
            }
        } else if self.spell_stems_dirty {
            if let Some(ref mut sp) = self.spell {
                sp.rebuild_stems(&self.graph, dyn_opt);
            }
            if let Some(ref mut nm) = self.norm {
                nm.rebuild_dynamic_caches(dyn_opt);
            }
            if let Some(ref dc) = self.deasc {
                dc.invalidate_cache();
            }
            self.spell_stems_dirty = false;
        }
    }

    fn ensure_norm_ready(&mut self) {
        if !self.has_norm {
            return;
        }
        let dyn_opt = if self.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&self.dynamic_trie)
        };
        if self.norm.is_none() {
            if let Ok(mut nm) = SpanLatticePerceptronNormalizer::from_pack(&self.pack, dyn_opt) {
                nm.set_modern_orthography(true);
                self.norm = Some(nm);
            }
        } else if self.spell_stems_dirty {
            if let Some(ref mut nm) = self.norm {
                nm.rebuild_dynamic_caches(dyn_opt);
            }
            if let Some(ref mut sp) = self.spell {
                sp.rebuild_stems(&self.graph, dyn_opt);
            }
            if let Some(ref dc) = self.deasc {
                dc.invalidate_cache();
            }
            self.spell_stems_dirty = false;
        }
    }

    fn ensure_deasc_ready(&mut self) {
        if !self.has_deasc {
            return;
        }
        if self.deasc.is_none() {
            if let Ok(dc) = LatticeDeasciifier::from_pack(&self.pack) {
                self.deasc = Some(dc);
            }
        } else if self.spell_stems_dirty {
            if let Some(ref dc) = self.deasc {
                dc.invalidate_cache();
            }
        }
    }

    fn ensure_disambig_ready(&mut self) {
        if !self.has_disambig || self.disambig.is_some() {
            return;
        }
        if let Ok(d) = FastPerceptronDisambiguator::from_pack(&self.pack) {
            self.disambig = Some((d, DisambigScratch::new()));
        }
    }
}

struct EngineSlot {
    last_pack_alloc: Option<(*mut u8, Layout)>,
    lexicon: Option<LexiconView<'static>>,
    qwt: Option<QuantizedWeightTableView<'static>>,
    pipeline: Option<Box<FullPipeline<'static>>>,
}

struct SingletonEngine(UnsafeCell<EngineSlot>);
unsafe impl Sync for SingletonEngine {}

static ENGINE: SingletonEngine = SingletonEngine(UnsafeCell::new(EngineSlot {
    last_pack_alloc: None,
    lexicon: None,
    qwt: None,
    pipeline: None,
}));

#[inline]
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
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

/// Allocates a 64-byte-aligned buffer in Wasm linear memory to receive the `.zmbk` packfile
/// via chunked `ReadableStream` writes (avoiding any `2×` buffer spike).
/// Automatically frees any previously allocated `.zmbk` pack when switching `Lite` <-> `Studio`.
#[no_mangle]
pub extern "C" fn zmbk_alloc_pack(byte_len: usize) -> *mut u8 {
    if byte_len == 0 {
        return core::ptr::null_mut();
    }
    let Ok(layout) = Layout::from_size_align(byte_len, ZMBK_ALIGNMENT) else {
        return core::ptr::null_mut();
    };
    unsafe {
        let slot = &mut *ENGINE.0.get();
        // Drop active zero-copy views before releasing previous pack allocation
        slot.pipeline = None;
        slot.lexicon = None;
        slot.qwt = None;
        if let Some((old_ptr, old_layout)) = slot.last_pack_alloc.take() {
            dealloc(old_ptr, old_layout);
        }
        let ptr = alloc(layout);
        if !ptr.is_null() {
            slot.last_pack_alloc = Some((ptr, layout));
        }
        ptr
    }
}

#[no_mangle]
pub extern "C" fn zmbk_input_ptr() -> *mut u8 {
    unsafe { ensure_io_ptrs().0 }
}

#[no_mangle]
pub extern "C" fn zmbk_input_cap() -> u32 {
    INPUT_BUF_CAP as u32
}

#[no_mangle]
pub extern "C" fn zmbk_output_ptr() -> *const u8 {
    unsafe { ensure_io_ptrs().1 as *const u8 }
}

#[no_mangle]
pub extern "C" fn zmbk_output_cap() -> u32 {
    OUTPUT_BUF_CAP as u32
}

#[no_mangle]
pub extern "C" fn zmbk_capabilities() -> u32 {
    unsafe {
        (*ENGINE.0.get())
            .pipeline
            .as_ref()
            .map_or(0, |p| p.capabilities)
    }
}

/// Maps the `.zmbk` packfile at `(ptr, len)` in `O(sections)` zero-copy time.
/// Supports Step 0 mini packs (`LEXICON + QWT`), Core Lite packs (`LEX + TRIE + BRIDGE + FST + LITE_LM + ENDING`),
/// and full Studio packs (`+ AMBIG_QWT + DEASC + NORM_KNOWLEDGE + NORM_PERCEPTRON`).
///
/// # Safety
/// `ptr` must point to a valid 64-byte-aligned allocation of `len` bytes inside Wasm linear memory.
#[no_mangle]
pub unsafe extern "C" fn zmbk_init(ptr: *const u8, len: usize, verify_crc: u32) -> u32 {
    if ptr.is_null() || len == 0 {
        return 100;
    }
    let bytes: &'static [u8] = core::slice::from_raw_parts(ptr, len);
    let pack = match ZmbkPack::parse(bytes, verify_crc != 0) {
        Ok(p) => p,
        Err(e) => return (e as u32) + 1,
    };

    let (_, lex_bytes) = match pack.section_bytes(SECT_LEXICON) {
        Ok(s) => s,
        Err(e) => return (e as u32) + 1,
    };
    let lexicon = match LexiconView::from_section_bytes(lex_bytes) {
        Ok(v) => v,
        Err(e) => return (e as u32) + 1,
    };

    let qwt = match pack.section_bytes(SECT_QWT_MPHF) {
        Ok((_, qb)) => match QuantizedWeightTableView::from_section_bytes(qb) {
            Ok(v) => Some(v),
            Err(e) => return (e as u32) + 1,
        },
        Err(_) => None,
    };

    let slot = &mut *ENGINE.0.get();
    slot.lexicon = Some(lexicon);
    slot.qwt = qwt;
    slot.pipeline = None;

    // Initialize full morphological/spelling/deasc/normalization pipeline if `SECT_MORPH_FST` is present
    if pack.section_bytes(SECT_MORPH_FST).is_ok() {
        let graph = match LexiconGraph::from_pack(&pack) {
            Ok(g) => g,
            Err(e) => return (e as u32) + 1,
        };
        let morph_strict = match TurkishMorphology::from_pack(&pack, MorphologyConfig::default()) {
            Ok(m) => m,
            Err(e) => return (e as u32) + 1,
        };
        let morph_informal = match TurkishMorphology::from_pack(
            &pack,
            MorphologyConfig {
                use_informal: true,
                ignore_diacritics: false,
                use_unidentified_token_analyzer: true,
            },
        ) {
            Ok(m) => m,
            Err(e) => return (e as u32) + 1,
        };
        let mut caps = CAP_MORPH;

        let clean_lm = match pack.section_bytes(SECT_CLEAN_LM) {
            Ok((_, b)) => match CleanWordLmView::from_section_bytes(b) {
                Ok(v) => Some(v),
                Err(e) => return (e as u32) + 1,
            },
            Err(_) => None,
        };

        let has_ending_trie = match pack.section_bytes(SECT_ENDING_TRIE) {
            Ok((_, b)) => match EndingTrieView::from_section_bytes(b) {
                Ok(_) => {
                    caps |= CAP_SPELL;
                    true
                }
                Err(e) => return (e as u32) + 1,
            },
            Err(_) => false,
        };

        let has_disambig = match pack.section_bytes(SECT_AMBIG_QWT) {
            Ok((_, b)) => match MphfI16WeightTableView::from_section_bytes(b) {
                Ok(_) => {
                    caps |= CAP_DISAMBIG;
                    true
                }
                Err(e) => return (e as u32) + 1,
            },
            Err(_) => false,
        };

        let has_deasc = match pack.section_bytes(SECT_DEASC) {
            Ok((_, b)) => match DeascModelView::from_section_bytes(b) {
                Ok(_) => {
                    caps |= CAP_DEASC;
                    true
                }
                Err(e) => return (e as u32) + 1,
            },
            Err(_) => false,
        };

        let has_norm = match (
            pack.section_bytes(SECT_NORM_KNOWLEDGE),
            pack.section_bytes(SECT_NORM_PERCEPTRON),
        ) {
            (Ok((_, kb)), Ok((_, pb))) => {
                if let Err(e) = NormKnowledgeView::from_section_bytes(kb) {
                    return (e as u32) + 1;
                }
                if let Err(e) = NormPerceptronView::from_section_bytes(pb) {
                    return (e as u32) + 1;
                }
                caps |= CAP_NORM_STUDIO;
                true
            }
            _ => false,
        };

        let mut dynamic_trie = DynamicStemTrie::new(lexicon.len() as u32);
        orthography::seed_builtin_modern_lexicon(&mut dynamic_trie, &graph.bridge);
        slot.pipeline = Some(Box::new(FullPipeline {
            pack,
            graph,
            morph_strict,
            morph_informal,
            clean_lm,
            has_ending_trie,
            has_disambig,
            has_deasc,
            has_norm,
            spell: None,
            spell_stems_dirty: false,
            disambig: None,
            deasc: None,
            norm: None,
            dynamic_trie,
            scratch: AnalyzerScratch::default(),
            caches: BoundedWorkerCaches::new(),
            capabilities: caps,
        }));
    }

    0
}

#[inline]
unsafe fn read_input_utf8<'a>(in_len: u32) -> Result<&'a str, i32> {
    let n = in_len as usize;
    if n > INPUT_BUF_CAP {
        return Err(-2);
    }
    let (base, _) = ensure_io_ptrs();
    let slice = core::slice::from_raw_parts(base, n);
    core::str::from_utf8(slice).map_err(|_| -3)
}

#[inline]
unsafe fn write_output_bytes(src: &[u8]) -> i32 {
    if src.len() > OUTPUT_BUF_CAP {
        return -4;
    }
    let (_, base) = ensure_io_ptrs();
    let dst = core::slice::from_raw_parts_mut(base, src.len());
    dst.copy_from_slice(src);
    src.len() as i32
}

struct OutputWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> OutputWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[inline]
    fn write_u8(&mut self, v: u8) -> bool {
        if self.pos + 1 > self.buf.len() {
            return false;
        }
        self.buf[self.pos] = v;
        self.pos += 1;
        true
    }

    #[inline]
    fn write_u16_le(&mut self, v: u16) -> bool {
        if self.pos + 2 > self.buf.len() {
            return false;
        }
        self.buf[self.pos..self.pos + 2].copy_from_slice(&v.to_le_bytes());
        self.pos += 2;
        true
    }

    #[inline]
    fn write_u32_le(&mut self, v: u32) -> bool {
        if self.pos + 4 > self.buf.len() {
            return false;
        }
        self.buf[self.pos..self.pos + 4].copy_from_slice(&v.to_le_bytes());
        self.pos += 4;
        true
    }

    #[inline]
    fn write_bytes(&mut self, b: &[u8]) -> bool {
        if self.pos + b.len() > self.buf.len() {
            return false;
        }
        self.buf[self.pos..self.pos + b.len()].copy_from_slice(b);
        self.pos += b.len();
        true
    }

    #[inline]
    fn write_len_prefixed_str(&mut self, s: &str) -> bool {
        let b = s.as_bytes();
        if b.len() > u16::MAX as usize {
            return false;
        }
        self.write_u16_le(b.len() as u16) && self.write_bytes(b)
    }
}

fn encode_issues_into(issues: &[SpanIssue], out_buf: &mut [u8]) -> Option<usize> {
    let mut w = OutputWriter::new(out_buf);
    if !w.write_u32_le(0) {
        return None;
    }
    let mut written_count = 0u32;
    for iss in issues {
        let kind_code: u8 = match iss.kind {
            IssueKind::Spelling => 1,
            IssueKind::CliticSplitMerge => 2,
            IssueKind::DeasciifyOrColloquial => 3,
        };
        let sug_count = iss.suggestions.len().min(5) as u8;
        if sug_count == 0 {
            continue;
        }
        let checkpoint = w.pos;
        let ok = w.write_u32_le(iss.utf16_start as u32)
            && w.write_u32_le(iss.utf16_end as u32)
            && w.write_u32_le(iss.utf8_start as u32)
            && w.write_u32_le(iss.utf8_end as u32)
            && w.write_u8(kind_code)
            && w.write_u8(sug_count)
            && w.write_u16_le(0)
            && iss
                .suggestions
                .iter()
                .take(sug_count as usize)
                .all(|s| w.write_len_prefixed_str(s));
        if !ok {
            w.pos = checkpoint;
            break;
        }
        written_count += 1;
    }
    w.buf[0..4].copy_from_slice(&written_count.to_le_bytes());
    Some(w.pos)
}

fn is_strict_valid_word(pipe: &mut FullPipeline<'static>, surface: &str) -> bool {
    if orthography::is_corrupted_proper_or_allcaps_surface(surface) {
        return false;
    }
    let has_user_dyn = pipe.dynamic_trie.has_user_words();
    let wh = fnv1a64(surface.as_bytes());
    let slot_idx = (wh as usize) & LITE_WORD_CACHE_MASK;
    if !has_user_dyn && pipe.caches.lite_words[slot_idx].hash == wh {
        return pipe.caches.lite_words[slot_idx].valid;
    }
    let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
        None
    } else {
        Some(&pipe.dynamic_trie)
    };
    let surf_low = TurkishAlphabet::to_lower_tr(surface);
    let surf_has_circ = TurkishAlphabet::contains_circumflex(surface);
    let uni_cnt = pipe
        .clean_lm
        .as_ref()
        .map_or(0, |lm| lm.unigram_count(&surf_low));
    let analyses = pipe
        .morph_strict
        .analyze_word_analyses(surface, dyn_opt, &mut pipe.scratch);
    let case_type = WordAnalysisSurfaceFormatter::guess_case(surface);
    let apos = if surface.contains('’') {
        Some("’")
    } else if surface.contains('\'') {
        Some("'")
    } else {
        None
    };
    let mut ok = analyses.iter().any(|a| {
        if a.is_unknown()
            || a.is_runtime(&pipe.graph)
            || orthography::is_forbidden_non_tdk_analysis(a, &pipe.graph, surface, &surf_low)
            || orthography::is_unattested_ghost_analysis(a, &pipe.graph, &surf_low, uni_cnt)
        {
            return false;
        }
        if case_type == CaseType::MixedCase {
            let spos = a.item.secondary_pos(&pipe.graph);
            if spos != SecondaryPos::ProperNoun && spos != SecondaryPos::Abbreviation {
                return false;
            }
            let fmt = WordAnalysisSurfaceFormatter::format(a, &pipe.graph, apos);
            fmt == surface
                || (!surf_has_circ && TurkishAlphabet::normalize_circumflex(&fmt) == surface)
        } else {
            if !WordAnalysisSurfaceFormatter::can_be_formatted(a, &pipe.graph, case_type) {
                return false;
            }
            let fmt = WordAnalysisSurfaceFormatter::format_to_case(a, &pipe.graph, case_type, apos);
            fmt == surface
                || (!surf_has_circ && TurkishAlphabet::normalize_circumflex(&fmt) == surface)
        }
    });
    if !ok && surf_has_circ {
        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&pipe.dynamic_trie)
        };
        ok = orthography::is_accepted_traditional_circumflex_word(
            surface,
            &pipe.morph_strict,
            dyn_opt,
            &mut pipe.scratch,
        );
    }
    if !has_user_dyn {
        pipe.caches.lite_words[slot_idx] = LiteWordSlot { hash: wh, valid: ok };
    }
    ok
}

fn is_in_adjacent_domain_chain(toks: &[zemberek_tok::SpanToken], idx: usize) -> bool {
    if idx >= toks.len() {
        return false;
    }
    let mut start = idx;
    while start > 0 && toks[start].adjacent_to_prev {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < toks.len() && toks[end].adjacent_to_prev {
        end += 1;
    }
    if end - start < 3 {
        return false;
    }
    for k in (start + 1)..(end - 1) {
        if toks[k].surface == "."
            && toks[k - 1].surface.chars().any(char::is_alphanumeric)
            && orthography::is_domain_segment(&toks[k + 1].lower)
        {
            return true;
        }
    }
    false
}

fn is_makina_makine_equivalence(raw: &str, rep: &str) -> bool {
    let r_low = TurkishAlphabet::to_lower_tr(raw);
    let p_low = TurkishAlphabet::to_lower_tr(rep);
    let (Some(r_tail), Some(p_tail)) = (r_low.strip_prefix("makina"), p_low.strip_prefix("makine"))
    else {
        return false;
    };
    if r_tail == p_tail {
        return true;
    }
    let r_shifted: String = r_tail
        .chars()
        .map(|c| match c {
            'a' => 'e',
            'ı' => 'i',
            'o' => 'ö',
            'u' => 'ü',
            _ => c,
        })
        .collect();
    r_shifted == p_tail
}

fn suggest_for_token(
    pipe: &mut FullPipeline<'static>,
    toks: &[zemberek_tok::SpanToken],
    idx: usize,
) -> Vec<String> {
    pipe.ensure_spell_ready();
    let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
        None
    } else {
        Some(&pipe.dynamic_trie)
    };
    let has_bigrams = pipe
        .clean_lm
        .as_ref()
        .is_some_and(|lm| !lm.bigrams.is_empty());
    let prev_low = if has_bigrams && idx > 0 && !toks[idx - 1].is_immutable() {
        Some(toks[idx - 1].lower.as_str())
    } else {
        None
    };
    let next_low = if has_bigrams && idx + 1 < toks.len() && !toks[idx + 1].is_immutable() {
        Some(toks[idx + 1].lower.as_str())
    } else {
        None
    };
    let surface = &toks[idx].surface;
    let ranked = match (&pipe.spell, &pipe.clean_lm) {
        (Some(sp_chk), Some(lm)) => sp_chk.suggest_ranked(
            surface,
            prev_low,
            next_low,
            lm,
            &pipe.morph_strict,
            dyn_opt,
            &mut pipe.scratch,
        ),
        (Some(sp_chk), None) => sp_chk
            .suggest_scored(surface, &pipe.morph_strict, dyn_opt, &mut pipe.scratch)
            .into_iter()
            .map(|c| c.surface)
            .collect(),
        _ => Vec::new(),
    };
    let input_is_lower = toks[idx].shape == CasingShape::Lower;
    let mut out = Vec::with_capacity(3);
    for s in ranked {
        if s == *surface
            || orthography::is_corrupted_proper_or_allcaps_surface(&s)
            || orthography::is_forbidden_non_tdk_stem_or_lemma(&TurkishAlphabet::to_lower_tr(&s))
        {
            continue;
        }
        if input_is_lower {
            let s_low = TurkishAlphabet::to_lower_tr(&s);
            if out
                .iter()
                .any(|ex: &String| TurkishAlphabet::to_lower_tr(ex) == s_low)
            {
                continue;
            }
        } else if out.contains(&s) {
            continue;
        }
        out.push(s);
        if out.len() >= 3 {
            break;
        }
    }
    out
}

fn suggest_with_orthography_for_token(
    pipe: &mut FullPipeline<'static>,
    toks: &[zemberek_tok::SpanToken],
    idx: usize,
) -> Option<(IssueKind, Vec<String>)> {
    let surface = &toks[idx].surface;
    let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
        None
    } else {
        Some(&pipe.dynamic_trie)
    };
    let rw = orthography::rewrite_non_tdk_or_runon(
        surface,
        &pipe.morph_strict,
        dyn_opt,
        &mut pipe.scratch,
    );
    let spell_sugs = suggest_for_token(pipe, toks, idx);

    if let Some((rw_kind, rw_rep)) = rw {
        let mut sugs = Vec::with_capacity(3);
        sugs.push(rw_rep.clone());
        let low = TurkishAlphabet::to_lower_tr(surface);
        if (low == "hâla" || low == "halâ") && sugs.len() < 3 {
            let plain_alt = TurkishAlphabet::normalize_circumflex(&rw_rep);
            if plain_alt != *surface && !sugs.contains(&plain_alt) {
                sugs.push(plain_alt);
            }
        }
        for s in spell_sugs {
            if sugs.len() >= 3 {
                break;
            }
            if s != *surface && !sugs.contains(&s) {
                sugs.push(s);
            }
        }
        let kind = match rw_kind {
            OrthographyRewriteKind::SplitMerge => IssueKind::CliticSplitMerge,
            OrthographyRewriteKind::LexicalSpelling => {
                if TurkishAlphabet::equals_ignore_diacritics(surface, &rw_rep) {
                    IssueKind::DeasciifyOrColloquial
                } else {
                    IssueKind::Spelling
                }
            }
        };
        return Some((kind, sugs));
    }

    if spell_sugs.is_empty() {
        return None;
    }
    let primary = &spell_sugs[0];
    let kind = if TurkishAlphabet::equals_ignore_diacritics(surface, primary) {
        IssueKind::DeasciifyOrColloquial
    } else {
        IssueKind::Spelling
    };
    Some((kind, spell_sugs))
}

fn should_preserve_studio_raw_span(
    pipe: &mut FullPipeline<'static>,
    raw_text: &str,
    replacement: &str,
) -> bool {
    if raw_text.is_empty() || raw_text.contains(' ') {
        return false;
    }
    // 1. Preserve valid traditional nispet `-î` & classical circumflexes (`ciddî`, `usûl`, `lâkin`, `selâm`)
    if TurkishAlphabet::contains_circumflex(raw_text)
        && TurkishAlphabet::normalize_circumflex(raw_text) == replacement
        && is_strict_valid_word(pipe, raw_text)
    {
        return true;
    }
    // 2. Accept both `makina*` and `makine*` without underline
    if is_makina_makine_equivalence(raw_text, replacement) && is_strict_valid_word(pipe, raw_text) {
        return true;
    }
    // 3. Preserve TDK 2023 `yakantop` (do not split into `yakan top`) and lowercase `yörük*`
    let raw_low = TurkishAlphabet::to_lower_tr(raw_text);
    if (raw_low.starts_with("yakantop")
        || raw_low.starts_with("yörük")
        || raw_low.starts_with("yörüğ"))
        && is_strict_valid_word(pipe, raw_text)
    {
        return true;
    }
    // 4. Preserve valid ALL-CAPS acronyms & mixed-case brands (`TOGG`, `TEKNOFEST`, `DeepSeek`, `AJet`, `OpenAI`)
    if !orthography::is_corrupted_proper_or_allcaps_surface(raw_text)
        && is_strict_valid_word(pipe, raw_text)
        && (TurkishAlphabet::to_upper_tr(replacement) == raw_text
            || raw_text.chars().skip(1).any(char::is_uppercase))
    {
        return true;
    }
    false
}

fn postprocess_studio_issues(
    pipe: &mut FullPipeline<'static>,
    sent_toks: &[(zemberek_tok::SentenceSpan, Vec<zemberek_tok::SpanToken>)],
    issues: &mut Vec<SpanIssue>,
) {
    let mut keep_idx = 0usize;
    for i in 0..issues.len() {
        let mut drop_issue = false;
        let u8_s = issues[i].utf8_start;
        let u8_e = issues[i].utf8_end;

        // Suppress false diagnostics inside inline dot-separated domain chains (`Türkiye.gov.tr`, `Enpara.com`)
        for (sp, toks) in sent_toks {
            if u8_s >= sp.utf8_start && u8_e <= sp.utf8_end {
                let rel_s = u8_s - sp.utf8_start;
                let rel_e = u8_e - sp.utf8_start;
                if toks.iter().enumerate().any(|(t_idx, t)| {
                    t.utf8_start < rel_e
                        && t.utf8_end > rel_s
                        && is_in_adjacent_domain_chain(toks, t_idx)
                }) {
                    drop_issue = true;
                }
                break;
            }
        }
        if drop_issue {
            continue;
        }

        let raw_clone = issues[i].raw_text.clone();
        let rep_clone = issues[i].replacement.clone();
        if should_preserve_studio_raw_span(pipe, &raw_clone, &rep_clone) {
            continue;
        }

        // Upgrade single-token Studio rewrites when deterministic TDK orthography rule applies
        // (e.g. `acentasında -> macentasında` upgraded to `acentasında -> acentesinde`)
        if issues[i].end_tok == issues[i].start_tok + 1 && !raw_clone.contains(' ') {
            let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            if let Some((rw_kind, rw_rep)) = orthography::rewrite_non_tdk_or_runon(
                &raw_clone,
                &pipe.morph_strict,
                dyn_opt,
                &mut pipe.scratch,
            ) {
                issues[i].kind = match rw_kind {
                    OrthographyRewriteKind::SplitMerge => IssueKind::CliticSplitMerge,
                    OrthographyRewriteKind::LexicalSpelling => {
                        if TurkishAlphabet::equals_ignore_diacritics(&raw_clone, &rw_rep) {
                            IssueKind::DeasciifyOrColloquial
                        } else {
                            IssueKind::Spelling
                        }
                    }
                };
                issues[i].replacement = rw_rep.clone();
                issues[i].suggestions.retain(|s| s != &rw_rep);
                issues[i].suggestions.insert(0, rw_rep);
                if issues[i].suggestions.len() > 3 {
                    issues[i].suggestions.truncate(3);
                }
            }
        }

        issues[i].suggestions.retain(|s| {
            s != &raw_clone
                && !orthography::is_corrupted_proper_or_allcaps_surface(s)
                && !orthography::is_forbidden_non_tdk_stem_or_lemma(&TurkishAlphabet::to_lower_tr(
                    s,
                ))
        });
        if issues[i].suggestions.is_empty() {
            continue;
        }
        issues[i].replacement = issues[i].suggestions[0].clone();
        if keep_idx != i {
            issues[keep_idx] = issues[i].clone();
        }
        keep_idx += 1;
    }
    issues.truncate(keep_idx);
}

/// Supplements conservative `SpanLatticePerceptronNormalizer` span diagnostics with
/// `CompactStemEndingSpellChecker` + 2023–2026 TDK orthography rules for any uncovered OOV or
/// non-TDK spelling mistakes (such as `"konrol"`, `"elyazması"`, `"meyvasına"`, `"uluşacaktı"`).
fn append_uncovered_spell_issues(
    pipe: &mut FullPipeline<'static>,
    sent_toks: &[(zemberek_tok::SentenceSpan, Vec<zemberek_tok::SpanToken>)],
    issues: &mut Vec<SpanIssue>,
) {
    if sent_toks.is_empty() || !pipe.has_ending_trie {
        return;
    }
    let initial_len = issues.len();

    for (sp, toks) in sent_toks {
        for idx in 0..toks.len() {
            let tok = &toks[idx];
            if tok.is_immutable()
                || tok.surface.len() > 192
                || tok.contains_digit()
                || tok.surface.chars().count() < 3
                || tok.lower.bytes().any(|b| matches!(b, b'w' | b'x' | b'q'))
                || is_in_adjacent_domain_chain(toks, idx)
            {
                continue;
            }
            let explicitly_corrupted =
                orthography::is_corrupted_proper_or_allcaps_surface(&tok.surface);
            if !explicitly_corrupted
                && (tok.shape == CasingShape::Upper
                    || (idx > 0 && tok.shape == CasingShape::Title))
            {
                continue;
            }
            let u8_start = sp.utf8_start + tok.utf8_start;
            let u8_end = sp.utf8_start + tok.utf8_end;
            if issues[..initial_len]
                .iter()
                .any(|iss| iss.utf8_start < u8_end && iss.utf8_end > u8_start)
            {
                continue;
            }
            if is_strict_valid_word(pipe, &tok.surface) {
                continue;
            }

            let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            let has_orthography_rw = orthography::rewrite_non_tdk_or_runon(
                &tok.surface,
                &pipe.morph_strict,
                dyn_opt,
                &mut pipe.scratch,
            )
            .is_some();

            if !explicitly_corrupted
                && !has_orthography_rw
                && pipe
                    .clean_lm
                    .as_ref()
                    .is_some_and(|lm| lm.unigram_count(&tok.lower) >= 25)
            {
                continue;
            }

            let Some((kind, suggestions)) = suggest_with_orthography_for_token(pipe, toks, idx)
            else {
                continue;
            };
            let primary = suggestions[0].clone();
            issues.push(SpanIssue {
                start_tok: idx,
                end_tok: idx + 1,
                utf8_start: u8_start,
                utf8_end: u8_end,
                utf16_start: sp.utf16_start + tok.utf16_start,
                utf16_end: sp.utf16_start + tok.utf16_end,
                kind,
                raw_text: tok.surface.clone(),
                replacement: primary,
                suggestions,
            });
        }
    }

    if issues.len() > initial_len {
        issues.sort_by_key(|i| i.utf8_start);
    }
}

/// Preserves valid traditional circumflexes, `makina*`, `yakantop*`, and ALL-CAPS/mixed-case
/// brands in `zmbk_normalize` when the social-media normalizer stripped or downcased them, and
/// upgrades any mis-repaired non-TDK `Ext` stems (`acentasında -> macentasında`).
fn normalize_sentence_with_orthography(
    pipe: &mut FullPipeline<'static>,
    raw_sent: &str,
) -> String {
    let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
        None
    } else {
        Some(&pipe.dynamic_trie)
    };
    let Some(ref nm) = pipe.norm else {
        return String::from(raw_sent);
    };
    let (norm_sent, sent_issues, _) =
        nm.check_sentence_with_tokens(raw_sent, dyn_opt, &mut pipe.scratch);
    if sent_issues.is_empty() {
        return repair_residual_lowercase_typos(pipe, norm_sent);
    }

    // Check if any SpanIssue needs to be reverted (e.g. `ciddî -> ciddi`, `makinasına -> makinesine`,
    // `TOGG -> Togg`, `DeepSeek -> Deep'sek`) or upgraded (`acentasında -> acentesinde`).
    let mut needs_custom_rebuild = false;
    for iss in &sent_issues {
        if should_preserve_studio_raw_span(pipe, &iss.raw_text, &iss.replacement) {
            needs_custom_rebuild = true;
            break;
        }
        if iss.end_tok == iss.start_tok + 1 && !iss.raw_text.contains(' ') {
            let dyn_opt2 = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            if let Some((_, rw_rep)) = orthography::rewrite_non_tdk_or_runon(
                &iss.raw_text,
                &pipe.morph_strict,
                dyn_opt2,
                &mut pipe.scratch,
            ) {
                if rw_rep != iss.replacement {
                    needs_custom_rebuild = true;
                    break;
                }
            }
        }
    }

    if !needs_custom_rebuild {
        return repair_residual_lowercase_typos(pipe, norm_sent);
    }

    let mut rebuilt = String::with_capacity(raw_sent.len() + 8);
    let mut cursor = 0usize;
    for iss in &sent_issues {
        if iss.utf8_start < cursor || iss.utf8_end > raw_sent.len() {
            continue;
        }
        rebuilt.push_str(&raw_sent[cursor..iss.utf8_start]);
        if should_preserve_studio_raw_span(pipe, &iss.raw_text, &iss.replacement) {
            rebuilt.push_str(&iss.raw_text);
        } else if iss.end_tok == iss.start_tok + 1 && !iss.raw_text.contains(' ') {
            let dyn_opt2 = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            if let Some((_, rw_rep)) = orthography::rewrite_non_tdk_or_runon(
                &iss.raw_text,
                &pipe.morph_strict,
                dyn_opt2,
                &mut pipe.scratch,
            ) {
                rebuilt.push_str(&rw_rep);
            } else {
                rebuilt.push_str(&iss.replacement);
            }
        } else {
            rebuilt.push_str(&iss.replacement);
        }
        cursor = iss.utf8_end;
    }
    rebuilt.push_str(&raw_sent[cursor..]);
    repair_residual_lowercase_typos(pipe, rebuilt)
}

/// Repairs clear residual lowercase OOV 1-edit typos and non-TDK `Ext` forms left behind as
/// `IDENTITY` by the conservative social-media sentence normalizer (e.g., `"konrol" -> "kontrol"`,
/// `"kitablar" -> "kitaplar"`, `"elyazması" -> "el yazması"`, `"uluşacaktı" -> "buluşacaktı"`),
/// without touching capitalized names, acronyms, foreign `w/q/x` words, or attested loanwords.
fn repair_residual_lowercase_typos(
    pipe: &mut FullPipeline<'static>,
    normalized_sent: String,
) -> String {
    if normalized_sent.is_empty() || !pipe.has_ending_trie {
        return normalized_sent;
    }
    let toks = span_tokenize(&normalized_sent);
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    for idx in 0..toks.len() {
        let tok = &toks[idx];
        let char_len = tok.surface.chars().count();
        if tok.is_immutable()
            || tok.contains_digit()
            || tok.lower.bytes().any(|b| matches!(b, b'w' | b'x' | b'q'))
            || is_in_adjacent_domain_chain(&toks, idx)
        {
            continue;
        }

        // 1. Explicit TDK orthography / harmony / corrupted-proper repairs
        let explicitly_corrupted =
            orthography::is_corrupted_proper_or_allcaps_surface(&tok.surface);
        if (tok.shape == CasingShape::Lower || explicitly_corrupted) && (3..=28).contains(&char_len)
            && !is_strict_valid_word(pipe, &tok.surface)
        {
            let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            if let Some((_, rw_rep)) = orthography::rewrite_non_tdk_or_runon(
                &tok.surface,
                &pipe.morph_strict,
                dyn_opt,
                &mut pipe.scratch,
            ) {
                replacements.push((tok.utf8_start, tok.utf8_end, rw_rep));
                continue;
            }
        }

        if tok.shape != CasingShape::Lower
            || !(4..=18).contains(&char_len)
            || is_strict_valid_word(pipe, &tok.surface)
        {
            continue;
        }
        let raw_uni_cnt = pipe
            .clean_lm
            .as_ref()
            .map_or(0, |lm| lm.unigram_count(&tok.lower));
        if raw_uni_cnt >= 25 {
            continue;
        }
        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&pipe.dynamic_trie)
        };
        let analyses = pipe
            .morph_informal
            .analyze_word_analyses(&tok.surface, dyn_opt, &mut pipe.scratch);
        if analyses.iter().any(|a| {
            !a.is_unknown()
                && !a.is_runtime(&pipe.graph)
                && !orthography::is_forbidden_non_tdk_analysis(
                    a,
                    &pipe.graph,
                    &tok.surface,
                    &tok.lower,
                )
                && !orthography::is_unattested_ghost_analysis(
                    a,
                    &pipe.graph,
                    &tok.lower,
                    raw_uni_cnt,
                )
        }) {
            continue;
        }

        pipe.ensure_spell_ready();
        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&pipe.dynamic_trie)
        };
        let scored = match pipe.spell {
            Some(ref sp_chk) => {
                sp_chk.suggest_scored(&tok.surface, &pipe.morph_strict, dyn_opt, &mut pipe.scratch)
            }
            None => continue,
        };
        let ranked = suggest_for_token(pipe, &toks, idx);
        let Some(best_surf) = ranked.into_iter().find(|s| s == &TurkishAlphabet::to_lower_tr(s))
        else {
            continue;
        };
        let within_one_edit = scored
            .iter()
            .any(|sc| sc.surface == best_surf && sc.edit_cost <= 1.0);
        let cand_uni_cnt = pipe
            .clean_lm
            .as_ref()
            .map_or(0, |lm| lm.unigram_count(&best_surf));
        if within_one_edit && cand_uni_cnt >= 40 && cand_uni_cnt >= raw_uni_cnt.saturating_mul(25) {
            replacements.push((tok.utf8_start, tok.utf8_end, best_surf));
        }
    }

    if replacements.is_empty() {
        return normalized_sent;
    }

    let mut rebuilt = String::with_capacity(normalized_sent.len() + 8);
    let mut pos = 0usize;
    for (s, e, rep) in replacements {
        rebuilt.push_str(&normalized_sent[pos..s]);
        rebuilt.push_str(&rep);
        pos = e;
    }
    rebuilt.push_str(&normalized_sent[pos..]);
    rebuilt
}

fn check_paragraph_lite(pipe: &mut FullPipeline<'static>, paragraph: &str) -> Vec<SpanIssue> {
    if paragraph.is_empty() || !pipe.has_ending_trie {
        return Vec::new();
    }
    let sent_spans = TurkishSentenceExtractor::DEFAULT.extract_raw_spans(paragraph);
    let mut out = Vec::new();

    for sp in sent_spans {
        let sent_str = &paragraph[sp.utf8_start..sp.utf8_end];
        let toks = span_tokenize(sent_str);
        for idx in 0..toks.len() {
            let tok = &toks[idx];
            if tok.is_immutable()
                || tok.surface.len() > 192
                || tok.contains_digit()
                || tok.surface.chars().count() < 2
                || is_in_adjacent_domain_chain(&toks, idx)
            {
                continue;
            }
            if is_strict_valid_word(pipe, &tok.surface) {
                continue;
            }
            let Some((kind, suggestions)) = suggest_with_orthography_for_token(pipe, &toks, idx)
            else {
                continue;
            };
            let primary = suggestions[0].clone();
            out.push(SpanIssue {
                start_tok: idx,
                end_tok: idx + 1,
                utf8_start: sp.utf8_start + tok.utf8_start,
                utf8_end: sp.utf8_start + tok.utf8_end,
                utf16_start: sp.utf16_start + tok.utf16_start,
                utf16_end: sp.utf16_start + tok.utf16_end,
                kind,
                raw_text: tok.surface.clone(),
                replacement: primary,
                suggestions,
            });
        }
    }
    out
}

/// Inspects a UTF-8 paragraph in `INPUT_BUF[0..in_len]` and writes packed binary `SpanIssue`
/// records into `OUTPUT_BUF`, returning the output byte length (`>= 4`) or negative error code.
#[no_mangle]
pub extern "C" fn zmbk_check_paragraph(in_len: u32, flags: u32) -> i32 {
    unsafe {
        let Ok(paragraph) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };

        let bypass_cache = (flags & CHECK_FLAG_BYPASS_CACHE) != 0;
        let mode_flags = flags & CHECK_FLAG_FORCE_LITE;
        let ph = fnv1a64(paragraph.as_bytes());
        let p_slot = (ph as usize) & PARA_CACHE_MASK;

        if !bypass_cache {
            let cached = &pipe.caches.para_ring[p_slot];
            if cached.hash == ph && cached.flags == mode_flags && cached.in_len == in_len {
                return write_output_bytes(&cached.payload[..cached.out_len as usize]);
            }
        }

        let force_lite = (flags & CHECK_FLAG_FORCE_LITE) != 0;
        let issues = if !force_lite && pipe.has_norm {
            pipe.ensure_norm_ready();
            let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                None
            } else {
                Some(&pipe.dynamic_trie)
            };
            match pipe.norm {
                Some(ref nm) => {
                    let (mut iss, sent_toks) =
                        nm.check_paragraph_with_tokens(paragraph, dyn_opt, &mut pipe.scratch);
                    postprocess_studio_issues(pipe, &sent_toks, &mut iss);
                    append_uncovered_spell_issues(pipe, &sent_toks, &mut iss);
                    iss
                }
                None => check_paragraph_lite(pipe, paragraph),
            }
        } else {
            if pipe.spell_stems_dirty {
                pipe.ensure_spell_ready();
            }
            check_paragraph_lite(pipe, paragraph)
        };

        let (_, out_base) = ensure_io_ptrs();
        let out_slice = core::slice::from_raw_parts_mut(out_base, OUTPUT_BUF_CAP);
        let Some(written) = encode_issues_into(&issues, out_slice) else {
            return -4;
        };

        if !bypass_cache && written <= MAX_CACHED_PARA_OUT_BYTES {
            let entry = &mut pipe.caches.para_ring[p_slot];
            entry.hash = ph;
            entry.flags = mode_flags;
            entry.in_len = in_len;
            entry.out_len = written as u32;
            entry.payload.clear();
            entry.payload.extend_from_slice(&out_slice[..written]);
        }

        written as i32
    }
}

/// Normalizes multi-sentence UTF-8 text in `INPUT_BUF[0..in_len]` while preserving inter-sentence
/// whitespace and linebreaks, writing the result into `OUTPUT_BUF`.
#[no_mangle]
pub extern "C" fn zmbk_normalize(in_len: u32) -> i32 {
    unsafe {
        let Ok(text) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };
        if text.is_empty() {
            return 0;
        }
        if pipe.has_norm {
            pipe.ensure_norm_ready();
        } else if pipe.has_deasc {
            pipe.ensure_deasc_ready();
        }

        let mut out = String::with_capacity(text.len() + 32);
        let bytes = text.as_bytes();
        let mut line_start = 0usize;

        while line_start < bytes.len() {
            let mut line_end = line_start;
            while line_end < bytes.len() && bytes[line_end] != b'\n' && bytes[line_end] != b'\r' {
                line_end += 1;
            }
            let line = &text[line_start..line_end];

            // Preserve leading and trailing horizontal whitespace on each line verbatim
            let mut trim_s = 0usize;
            for ch in line.chars() {
                if ch.is_whitespace() {
                    trim_s += ch.len_utf8();
                } else {
                    break;
                }
            }
            if trim_s >= line.len() {
                out.push_str(line);
            } else {
                let mut trim_e = line.len();
                for ch in line[trim_s..].chars().rev() {
                    if ch.is_whitespace() {
                        trim_e -= ch.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push_str(&line[..trim_s]);
                let core_line = &line[trim_s..trim_e];

                if core_line.len() <= 1200 {
                    if pipe.norm.is_some() {
                        out.push_str(&normalize_sentence_with_orthography(pipe, core_line));
                    } else if let Some(ref dc) = pipe.deasc {
                        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                            None
                        } else {
                            Some(&pipe.dynamic_trie)
                        };
                        out.push_str(&dc.deasciify(core_line, dyn_opt, &mut pipe.scratch));
                    } else {
                        out.push_str(core_line);
                    }
                } else {
                    let spans = TurkishSentenceExtractor::DEFAULT.from_paragraph_spans(core_line);
                    let mut cursor = 0usize;
                    for sp in spans {
                        out.push_str(&core_line[cursor..sp.utf8_start]);
                        let raw_sent = &core_line[sp.utf8_start..sp.utf8_end];
                        if pipe.norm.is_some() {
                            out.push_str(&normalize_sentence_with_orthography(pipe, raw_sent));
                        } else if let Some(ref dc) = pipe.deasc {
                            let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
                                None
                            } else {
                                Some(&pipe.dynamic_trie)
                            };
                            out.push_str(&dc.deasciify(raw_sent, dyn_opt, &mut pipe.scratch));
                        } else {
                            out.push_str(raw_sent);
                        }
                        cursor = sp.utf8_end;
                    }
                    out.push_str(&core_line[cursor..]);
                }

                out.push_str(&line[trim_e..]);
            }

            // Copy exact `\r` / `\n` sequence between lines
            let mut nl_end = line_end;
            while nl_end < bytes.len() && (bytes[nl_end] == b'\n' || bytes[nl_end] == b'\r') {
                nl_end += 1;
            }
            out.push_str(&text[line_end..nl_end]);
            line_start = nl_end;
        }

        write_output_bytes(out.as_bytes())
    }
}

/// Deasciifies UTF-8 text in `INPUT_BUF[0..in_len]` (`mode`: `0=None`, `1=DisambiguationOnly`, `2=Full`).
#[no_mangle]
pub extern "C" fn zmbk_deasciify(in_len: u32, mode: u32) -> i32 {
    unsafe {
        let Ok(text) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };
        if text.is_empty() {
            return 0;
        }
        pipe.ensure_deasc_ready();
        let Some(ref dc) = pipe.deasc else {
            return write_output_bytes(text.as_bytes());
        };
        let cmode = match mode {
            0 => CircumflexMode::None,
            2 => CircumflexMode::ModernTdk,
            _ => CircumflexMode::DisambiguationOnly,
        };
        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&pipe.dynamic_trie)
        };

        let spans = TurkishSentenceExtractor::DEFAULT.from_paragraph_spans(text);
        if spans.is_empty() {
            return write_output_bytes(text.as_bytes());
        }
        let mut out = String::with_capacity(text.len() + 16);
        let mut cursor = 0usize;
        for sp in spans {
            out.push_str(&text[cursor..sp.utf8_start]);
            let raw_sent = &text[sp.utf8_start..sp.utf8_end];
            out.push_str(&dc.deasciify_with_mode(raw_sent, cmode, dyn_opt, &mut pipe.scratch));
            cursor = sp.utf8_end;
        }
        out.push_str(&text[cursor..]);
        write_output_bytes(out.as_bytes())
    }
}

fn push_json_escaped(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push(' ');
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Analyzes and contextually disambiguates text in `INPUT_BUF[0..in_len]`, segmenting sentences
/// before trigram Viterbi decoding and writing up to `MAX_ANALYZE_TOKENS` compact JSON token
/// analyses into `OUTPUT_BUF` (guaranteed never to overflow `OUTPUT_BUF_CAP`).
#[no_mangle]
pub extern "C" fn zmbk_analyze_disambiguate(in_len: u32) -> i32 {
    unsafe {
        let Ok(text) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };
        if text.trim().is_empty() {
            return write_output_bytes(b"[]");
        }
        pipe.ensure_disambig_ready();
        let dyn_opt = if pipe.dynamic_trie.items().is_empty() {
            None
        } else {
            Some(&pipe.dynamic_trie)
        };

        let spans = TurkishSentenceExtractor::DEFAULT.from_paragraph_spans(text);
        let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(spans.len().max(1));
        if spans.is_empty() {
            ranges.push((0, text.len()));
        } else {
            for sp in spans {
                ranges.push((sp.utf8_start, sp.utf8_end));
            }
        }

        let mut json = String::with_capacity(1024);
        let mut entry_buf = String::with_capacity(256);
        json.push('[');
        let mut emitted = 0usize;

        'sent_loop: for (s_start, s_end) in ranges {
            let sentence = text[s_start..s_end].trim();
            if sentence.is_empty() {
                continue;
            }
            let mut was = pipe
                .morph_strict
                .analyze_sentence(sentence, dyn_opt, &mut pipe.scratch);
            for wa in &mut was {
                if wa.analyses.iter().all(|a| a.is_unknown()) {
                    let inf_wa =
                        pipe.morph_informal
                            .analyze_word(&wa.input, dyn_opt, &mut pipe.scratch);
                    if inf_wa.analyses.iter().any(|a| !a.is_unknown()) {
                        *wa = inf_wa;
                    }
                }
            }
            let chosen_indices = if let Some((ref dis, ref mut dscratch)) = pipe.disambig {
                dis.best_indices(&pipe.morph_informal, &was, DecodeMode::Viterbi, dscratch)
                    .0
            } else {
                vec![0usize; was.len()]
            };

            for (idx, wa) in was.iter().enumerate() {
                if emitted >= MAX_ANALYZE_TOKENS {
                    break 'sent_loop;
                }
                entry_buf.clear();
                if emitted > 0 {
                    entry_buf.push(',');
                }
                let best = wa.analyses.get(chosen_indices[idx]);
                entry_buf.push_str("{\"surface\":");
                push_json_escaped(&mut entry_buf, &wa.input);
                if let Some(sa) = best {
                    let lemma = sa.item.lemma(&pipe.graph);
                    let ppos = sa.pos(&pipe.morph_informal.fst).short_form();
                    let spos = sa.item.secondary_pos(&pipe.graph);
                    let spos_str = if spos == SecondaryPos::None {
                        ""
                    } else {
                        spos.name()
                    };
                    let formatted = sa.format_long(&pipe.graph, &pipe.morph_informal.fst);
                    let known = !sa.is_unknown() && !sa.is_runtime(&pipe.graph);
                    entry_buf.push_str(",\"lemma\":");
                    push_json_escaped(&mut entry_buf, &lemma);
                    entry_buf.push_str(",\"pos\":");
                    push_json_escaped(&mut entry_buf, ppos);
                    entry_buf.push_str(",\"secondaryPos\":");
                    push_json_escaped(&mut entry_buf, spos_str);
                    entry_buf.push_str(",\"analysis\":");
                    push_json_escaped(&mut entry_buf, &formatted);
                    entry_buf.push_str(",\"known\":");
                    entry_buf.push_str(if known { "true" } else { "false" });
                } else {
                    entry_buf.push_str(
                        ",\"lemma\":\"UNK\",\"pos\":\"Unk\",\"secondaryPos\":\"\",\"analysis\":\"?\",\"known\":false",
                    );
                }
                entry_buf.push('}');

                if json.len() + entry_buf.len() + 1 > OUTPUT_BUF_CAP {
                    break 'sent_loop;
                }
                json.push_str(&entry_buf);
                emitted += 1;
            }
        }
        json.push(']');
        write_output_bytes(json.as_bytes())
    }
}

#[no_mangle]
pub extern "C" fn zmbk_add_user_word(in_len: u32) -> i32 {
    unsafe {
        let Ok(word) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };
        if pipe
            .dynamic_trie
            .add_user_word(word, &pipe.graph.bridge)
            .is_some()
        {
            pipe.spell_stems_dirty = true;
            pipe.caches.invalidate_all();
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn zmbk_remove_user_word(in_len: u32) -> i32 {
    unsafe {
        let Ok(word) = read_input_utf8(in_len) else {
            return -2;
        };
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return -1;
        };
        if pipe.dynamic_trie.remove_user_word(word) {
            pipe.spell_stems_dirty = true;
            pipe.caches.invalidate_all();
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn zmbk_clear_user_words() -> u32 {
    unsafe {
        let Some(ref mut pipe) = (*ENGINE.0.get()).pipeline else {
            return 0;
        };
        let prev = pipe.dynamic_trie.clear_user_words();
        if prev > 0 {
            pipe.spell_stems_dirty = true;
            pipe.caches.invalidate_all();
        }
        prev
    }
}

#[no_mangle]
pub extern "C" fn zmbk_user_word_count() -> u32 {
    unsafe {
        (*ENGINE.0.get())
            .pipeline
            .as_ref()
            .map_or(0, |p| p.dynamic_trie.user_word_count())
    }
}

// =========================================================================
// Step 0 Backwards-Compatible Exports (`SECT_LEXICON` & `SECT_QWT_MPHF`)
// =========================================================================

#[no_mangle]
pub extern "C" fn zmbk_dict_count() -> u32 {
    unsafe { (*ENGINE.0.get()).lexicon.map_or(0, |l| l.len() as u32) }
}

#[no_mangle]
pub extern "C" fn zmbk_dict_lemma_span(idx: u32) -> u64 {
    unsafe {
        let Some(lex) = (*ENGINE.0.get()).lexicon else {
            return 0;
        };
        if (idx as usize) >= lex.len() {
            return 0;
        }
        let s = lex.lemma(idx as usize);
        ((s.len() as u64) << 32) | (s.as_ptr() as usize as u64)
    }
}

#[no_mangle]
pub extern "C" fn zmbk_dict_root_attrs(idx: u32) -> u32 {
    unsafe {
        let Some(lex) = (*ENGINE.0.get()).lexicon else {
            return 0;
        };
        lex.items().get(idx as usize).map_or(0, |it| it.root_attrs)
    }
}

#[no_mangle]
pub extern "C" fn zmbk_qwt_len() -> u32 {
    unsafe { (*ENGINE.0.get()).qwt.map_or(0, |q| q.len() as u32) }
}

#[no_mangle]
pub extern "C" fn zmbk_qwt_get(key: u64) -> f32 {
    unsafe { (*ENGINE.0.get()).qwt.map_or(0.0, |q| q.get(key)) }
}

#[no_mangle]
pub extern "C" fn zmbk_qwt_get_bits(key: u64) -> u32 {
    zmbk_qwt_get(key).to_bits()
}
