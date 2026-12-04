use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use zemberek_core::{
    PhonoMask, PhoneticAttribute, PrimaryPos, RootAttribute, SecondaryPos, TurkishAlphabet,
    TurkishNumeralEndingMachine,
};
use zemberek_morph::condition_vm::{eval_condition_rpn, has_excessive_cycle, PathNode, RootCondCtx};
use zemberek_morph::{AnalyzerScratch, MorphologyConfig, TurkishMorphology};
use zemberek_pack::morph_fst::{cond_op, MorphFstView};
use zemberek_pack::stem_trie::PackedStemTarget;
use zemberek_pack::ZmbkPack;

const FLAG_NEEDAFFIX: u16 = 65000;
const FLAG_FORBIDDEN: u16 = 65001;
const FLAG_NOSUGGEST: u16 = 65002;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct ParadigmKey {
    mat_entry_state: u16,
    root_attrs_masked: u32,
    primary_pos: u8,
    secondary_pos: u8,
    special_root_id: u8,
    root_surface_id: u8,
    apostrophe_mode: u8, // 0 = normal, 1 = proper/abbrv apostrophe-only suffixation
}

impl ParadigmKey {
    fn to_root_ctx(self) -> RootCondCtx {
        RootCondCtx {
            root_attrs: self.root_attrs_masked,
            primary_pos: self.primary_pos,
            secondary_pos: self.secondary_pos,
            special_root_id: self.special_root_id,
            root_surface_id: self.root_surface_id,
        }
    }
}

/// Computes the exact masks of `RootCondCtx` fields inspected by any RPN program in `MorphFstView`.
fn compute_active_root_masks(fst: &MorphFstView<'_>) -> (u32, u32, u64) {
    let mut attr_mask = 0u32;
    let mut ppos_mask = 0u32;
    let mut spos_mask = 0u64;
    for &inst in fst.cond_insts {
        let op = (inst & 0xFF) as u8;
        let arg = (inst >> 8) as usize;
        match op {
            cond_op::HAS_ROOT_ATTR => {
                if arg < 32 {
                    attr_mask |= 1u32 << arg;
                }
            }
            cond_op::HAS_ANY_ROOT_ATTR => {
                if arg < fst.set_words.len() {
                    attr_mask |= fst.set_words[arg] as u32;
                }
            }
            cond_op::ROOT_PRIMARY_POS_IS => {
                if arg < 32 {
                    ppos_mask |= 1u32 << arg;
                }
            }
            cond_op::SEC_POS_IS => {
                if arg < 64 {
                    spos_mask |= 1u64 << arg;
                }
            }
            _ => {}
        }
    }
    (attr_mask, ppos_mask, spos_mask)
}

/// Checks whether a paradigm can legally terminate with empty suffix `""` in `MorphFstView`.
fn can_terminate_bare(morph: &TurkishMorphology<'_>, key: ParadigmKey) -> bool {
    let fst = &morph.fst;
    let bridge = &morph.graph.bridge;
    let root_ctx = key.to_root_ctx();
    let abs_state = bridge.mat_state(key.mat_entry_state).abstract_state_id;
    let init_flags = if fst.abstract_states[abs_state as usize].is_derivative() {
        PathNode::FLAG_CONTAINS_DERIVATION
    } else {
        0
    };
    let mut arena = vec![PathNode {
        parent: PathNode::NONE,
        mat_state: key.mat_entry_state,
        abs_state,
        surf_id: 0,
        tail_byte_idx: 0,
        length: 1,
        flags: init_flags,
    }];
    let mut cur_level = vec![0usize];
    let mut next_level = Vec::new();

    for _depth in 0..8 {
        if cur_level.is_empty() {
            break;
        }
        next_level.clear();
        for &idx in &cur_level {
            let path = arena[idx];
            let ms_meta = bridge.mat_state(path.mat_state);
            let is_term = fst.abstract_states[path.abs_state as usize].is_terminal();
            let cannot_term = (ms_meta.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
            if is_term && !cannot_term {
                return true;
            }
            for &arc in fst.outgoing_arcs(path.mat_state) {
                if arc.has_surface_form() || arc.is_informal() {
                    continue;
                }
                if !eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, idx, false) {
                    continue;
                }
                let tgt_mat = arc.target_mat_state();
                let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                let mut fl = path.flags;
                if fst.abstract_states[tgt_abs as usize].is_derivative() {
                    fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                }
                let nidx = arena.len();
                arena.push(PathNode {
                    parent: idx as u16,
                    mat_state: tgt_mat,
                    abs_state: tgt_abs,
                    surf_id: 0,
                    tail_byte_idx: 0,
                    length: path.length.saturating_add(1),
                    flags: fl,
                });
                next_level.push(nidx);
            }
        }
        std::mem::swap(&mut cur_level, &mut next_level);
    }
    false
}

/// Checks whether `suffix` (non-empty) is accepted by `MorphFstView` starting from `ParadigmKey`.
fn fst_accepts_suffix(morph: &TurkishMorphology<'_>, key: ParadigmKey, suffix: &str) -> bool {
    if suffix.is_empty() {
        return can_terminate_bare(morph, key);
    }
    let clean_suf = if key.apostrophe_mode == 1 || key.apostrophe_mode == 3 {
        let Some(rest) = suffix.strip_prefix('\'') else {
            return false;
        };
        if rest.is_empty() {
            return false;
        }
        rest
    } else {
        suffix
    };

    let fst = &morph.fst;
    let bridge = &morph.graph.bridge;
    let root_ctx = key.to_root_ctx();
    let abs_state = bridge.mat_state(key.mat_entry_state).abstract_state_id;
    let init_flags = if fst.abstract_states[abs_state as usize].is_derivative() {
        PathNode::FLAG_CONTAINS_DERIVATION
    } else {
        0
    };
    let mut arena = Vec::with_capacity(64);
    arena.push(PathNode {
        parent: PathNode::NONE,
        mat_state: key.mat_entry_state,
        abs_state,
        surf_id: 0,
        tail_byte_idx: 0,
        length: 1,
        flags: init_flags,
    });
    let mut cur_level = vec![0usize];
    let mut next_level = Vec::new();
    let in_len = clean_suf.len();

    while !cur_level.is_empty() {
        if cur_level.len() > 30 {
            cur_level.retain(|&n_idx| !has_excessive_cycle(&arena, n_idx));
        }
        next_level.clear();
        for &node_idx in &cur_level {
            let path = arena[node_idx];
            let tail_byte = path.tail_byte_idx as usize;
            if tail_byte >= in_len {
                let ms_meta = bridge.mat_state(path.mat_state);
                let is_term = fst.abstract_states[path.abs_state as usize].is_terminal();
                let cannot_term =
                    (ms_meta.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
                if is_term && !cannot_term {
                    return true;
                }
                for &arc in fst.outgoing_arcs(path.mat_state) {
                    if arc.has_surface_form() || arc.is_informal() {
                        continue;
                    }
                    if !eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, node_idx, false)
                    {
                        continue;
                    }
                    let tgt_mat = arc.target_mat_state();
                    let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                    let mut fl = path.flags;
                    if fst.abstract_states[tgt_abs as usize].is_derivative() {
                        fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                    }
                    let nidx = arena.len();
                    arena.push(PathNode {
                        parent: node_idx as u16,
                        mat_state: tgt_mat,
                        abs_state: tgt_abs,
                        surf_id: 0,
                        tail_byte_idx: tail_byte as u16,
                        length: path.length.saturating_add(1),
                        flags: fl,
                    });
                    next_level.push(nidx);
                }
                continue;
            }

            let tail = &clean_suf[tail_byte..];
            for &arc in fst.outgoing_arcs(path.mat_state) {
                if arc.is_informal() {
                    continue;
                }
                if !arc.has_surface_form() {
                    if !eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, node_idx, true)
                    {
                        continue;
                    }
                    let tgt_mat = arc.target_mat_state();
                    let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                    let mut fl = path.flags;
                    if fst.abstract_states[tgt_abs as usize].is_derivative() {
                        fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                    }
                    let nidx = arena.len();
                    arena.push(PathNode {
                        parent: node_idx as u16,
                        mat_state: tgt_mat,
                        abs_state: tgt_abs,
                        surf_id: 0,
                        tail_byte_idx: tail_byte as u16,
                        length: path.length.saturating_add(1),
                        flags: fl,
                    });
                    next_level.push(nidx);
                    continue;
                }

                let surf = fst.surface_str(arc.surf_id());
                let consumed = if surf.is_empty() {
                    0usize
                } else {
                    if tail.as_bytes()[0] != surf.as_bytes()[0] || !tail.starts_with(surf) {
                        continue;
                    }
                    surf.len()
                };
                if !eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, node_idx, true) {
                    continue;
                }
                let tgt_mat = arc.target_mat_state();
                let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                let mut fl = path.flags;
                if fst.abstract_states[tgt_abs as usize].is_derivative() {
                    fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                }
                if !surf.is_empty() {
                    fl |= PathNode::FLAG_CONTAINS_SUFFIX_SURFACE;
                }
                let nidx = arena.len();
                arena.push(PathNode {
                    parent: node_idx as u16,
                    mat_state: tgt_mat,
                    abs_state: tgt_abs,
                    surf_id: arc.surf_id(),
                    tail_byte_idx: (tail_byte + consumed) as u16,
                    length: path.length.saturating_add(1),
                    flags: fl,
                });
                next_level.push(nidx);
            }
        }
        std::mem::swap(&mut cur_level, &mut next_level);
    }
    false
}

/// Bounded BFS over `MorphFstView` starting at `ParadigmKey` to enumerate core grammatical suffixes
/// up to `max_surface_Transitions` non-empty surface morphemes and `max_bytes` UTF-8 length.
fn enumerate_fst_suffixes(
    morph: &TurkishMorphology<'_>,
    key: ParadigmKey,
    max_surf_steps: u8,
    max_derivs: u8,
    max_bytes: usize,
    max_results: usize,
) -> FxHashSet<String> {
    let fst = &morph.fst;
    let bridge = &morph.graph.bridge;
    let root_ctx = key.to_root_ctx();
    let abs_state = bridge.mat_state(key.mat_entry_state).abstract_state_id;
    let init_flags = if fst.abstract_states[abs_state as usize].is_derivative() {
        PathNode::FLAG_CONTAINS_DERIVATION
    } else {
        0
    };

    #[derive(Clone)]
    struct GenExtra {
        suf: String,
        surf_steps: u8,
        deriv_count: u8,
    }

    let mut arena = Vec::with_capacity(4096);
    let mut extras = Vec::with_capacity(4096);
    arena.push(PathNode {
        parent: PathNode::NONE,
        mat_state: key.mat_entry_state,
        abs_state,
        surf_id: 0,
        tail_byte_idx: 0,
        length: 1,
        flags: init_flags,
    });
    extras.push(GenExtra {
        suf: String::new(),
        surf_steps: 0,
        deriv_count: 0,
    });

    let mut cur_level = vec![0usize];
    let mut next_level = Vec::new();
    let mut results = FxHashSet::default();

    for _depth in 0..14 {
        if cur_level.is_empty() || results.len() >= max_results {
            break;
        }
        next_level.clear();
        for &node_idx in &cur_level {
            if results.len() >= max_results {
                break;
            }
            let path = arena[node_idx];
            let ext = extras[node_idx].clone();
            let ms_meta = bridge.mat_state(path.mat_state);
            let is_term = fst.abstract_states[path.abs_state as usize].is_terminal();
            let cannot_term =
                (ms_meta.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
            if is_term && !cannot_term && !ext.suf.is_empty() {
                if key.apostrophe_mode == 1 || key.apostrophe_mode == 3 {
                    results.insert(format!("'{}", ext.suf));
                } else {
                    results.insert(ext.suf.clone());
                }
            }

            if arena.len() > 250_000 || has_excessive_cycle(&arena, node_idx) {
                continue;
            }

            for &arc in fst.outgoing_arcs(path.mat_state) {
                if arc.is_informal() {
                    continue;
                }
                let tgt_mat = arc.target_mat_state();
                let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                let is_deriv = fst.abstract_states[tgt_abs as usize].is_derivative();
                let new_deriv = ext.deriv_count + u8::from(is_deriv);
                if new_deriv > max_derivs {
                    continue;
                }

                let surf = if arc.has_surface_form() {
                    fst.surface_str(arc.surf_id())
                } else {
                    ""
                };
                let new_surf_steps = ext.surf_steps + u8::from(!surf.is_empty());
                if new_surf_steps > max_surf_steps || ext.suf.len() + surf.len() > max_bytes {
                    continue;
                }

                // Check condition for both `has_tail=true` (continuing) or `has_tail=false` (terminating)
                let ok_cont =
                    eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, node_idx, true);
                let ok_term = !arc.has_surface_form()
                    && eval_condition_rpn(
                        fst,
                        arc.cond_prog_idx(),
                        root_ctx,
                        &arena,
                        node_idx,
                        false,
                    );
                if !ok_cont && !ok_term {
                    continue;
                }

                let mut fl = path.flags;
                if is_deriv {
                    fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                }
                if !surf.is_empty() {
                    fl |= PathNode::FLAG_CONTAINS_SUFFIX_SURFACE;
                }
                let mut new_suf = String::with_capacity(ext.suf.len() + surf.len());
                new_suf.push_str(&ext.suf);
                new_suf.push_str(surf);

                let nidx = arena.len();
                if nidx >= u16::MAX as usize - 2 {
                    break;
                }
                arena.push(PathNode {
                    parent: node_idx as u16,
                    mat_state: tgt_mat,
                    abs_state: tgt_abs,
                    surf_id: arc.surf_id(),
                    tail_byte_idx: new_suf.len() as u16,
                    length: path.length.saturating_add(1),
                    flags: fl,
                });
                extras.push(GenExtra {
                    suf: new_suf,
                    surf_steps: new_surf_steps,
                    deriv_count: new_deriv,
                });
                next_level.push(nidx);
            }
        }
        std::mem::swap(&mut cur_level, &mut next_level);
    }
    results
}

fn is_productive_l1_anchor_ending(s: &str) -> bool {
    s.ends_with("yor")
        || s.ends_with("makta")
        || s.ends_with("mekte")
        || s.ends_with("acak")
        || s.ends_with("ecek")
        || s.ends_with("acağ")
        || s.ends_with("eceğ")
        || s.ends_with("dık")
        || s.ends_with("dik")
        || s.ends_with("duk")
        || s.ends_with("dük")
        || s.ends_with("tık")
        || s.ends_with("tik")
        || s.ends_with("tuk")
        || s.ends_with("tük")
        || s.ends_with("dığ")
        || s.ends_with("diğ")
        || s.ends_with("duğ")
        || s.ends_with("düğ")
        || s.ends_with("tığ")
        || s.ends_with("tiğ")
        || s.ends_with("tuğ")
        || s.ends_with("tüğ")
        || s.ends_with("malı")
        || s.ends_with("meli")
        || s.ends_with("sa")
        || s.ends_with("se")
        || s.ends_with("maz")
        || s.ends_with("mez")
        || s.ends_with("bilir")
        || s.ends_with("ır")
        || s.ends_with("ir")
        || s.ends_with("ur")
        || s.ends_with("ür")
        || s.ends_with("ar")
        || s.ends_with("er")
        || s.ends_with("mış")
        || s.ends_with("miş")
        || s.ends_with("muş")
        || s.ends_with("müş")
        || s.ends_with("dı")
        || s.ends_with("di")
        || s.ends_with("du")
        || s.ends_with("dü")
        || s.ends_with("tı")
        || s.ends_with("ti")
        || s.ends_with("tu")
        || s.ends_with("tü")
        || s.ends_with("ma")
        || s.ends_with("me")
        || s.ends_with("mak")
        || s.ends_with("mek")
        || s.ends_with("ası")
        || s.ends_with("esi")
        || s.ends_with("abil")
        || s.ends_with("ebil")
        || s.ends_with("laş")
        || s.ends_with("leş")
        || s.ends_with("laştır")
        || s.ends_with("leştir")
        || s.ends_with("lan")
        || s.ends_with("len")
        || s.ends_with("landır")
        || s.ends_with("lendir")
        || s.ends_with("ıl")
        || s.ends_with("il")
        || s.ends_with("ul")
        || s.ends_with("ül")
        || s.ends_with("ın")
        || s.ends_with("in")
        || s.ends_with("un")
        || s.ends_with("ün")
        || s.ends_with("dır")
        || s.ends_with("dir")
        || s.ends_with("dur")
        || s.ends_with("dür")
        || s.ends_with("tır")
        || s.ends_with("tir")
        || s.ends_with("tur")
        || s.ends_with("tür")
        || s.ends_with("lar")
        || s.ends_with("ler")
        || s.ends_with("ları")
        || s.ends_with("leri")
        || s.ends_with("lık")
        || s.ends_with("lik")
        || s.ends_with("luk")
        || s.ends_with("lük")
        || s.ends_with("lığ")
        || s.ends_with("liğ")
        || s.ends_with("luğ")
        || s.ends_with("lüğ")
        || s.ends_with("ıcı")
        || s.ends_with("ici")
        || s.ends_with("ucu")
        || s.ends_with("ücü")
        || s.ends_with("ki")
}

fn is_non_productive_stacked_deriv_arc(surf: &str) -> bool {
    matches!(
        surf,
        "cık"
            | "cik"
            | "cuk"
            | "cük"
            | "çık"
            | "çik"
            | "çuk"
            | "çük"
            | "cığ"
            | "ciğ"
            | "cuğ"
            | "cüğ"
            | "çığ"
            | "çiğ"
            | "çuğ"
            | "çüğ"
            | "cağız"
            | "ceğiz"
            | "çağız"
            | "çeğiz"
            | "gil"
            | "ımsı"
            | "imsi"
            | "umsu"
            | "ümsü"
            | "msı"
            | "msi"
            | "msu"
            | "msü"
            | "mtırak"
            | "leyin"
            | "cene"
            | "cana"
    )
}

/// Automatically discovers productive Layer-1 prefixes `u` directly from Zemberek's `MorphFstView`
/// up to `3` surface morphemes (`4` for verbal/denominal voice+ability+tense/inf2 chains), enabling
/// a true `5-6` morpheme FST horizon (`L1 <= 3..4` + `L2 <= 2..3`) without hand-maintained probe lists.
fn enumerate_fst_l1_anchors(morph: &TurkishMorphology<'_>, key: ParadigmKey) -> FxHashSet<String> {
    if key.apostrophe_mode != 0 {
        return FxHashSet::default();
    }
    let fst = &morph.fst;
    let bridge = &morph.graph.bridge;
    let root_ctx = key.to_root_ctx();
    let ppos = PrimaryPos::from_u8(key.primary_pos).unwrap_or(PrimaryPos::Noun);
    let abs_state = bridge.mat_state(key.mat_entry_state).abstract_state_id;
    let init_flags = if fst.abstract_states[abs_state as usize].is_derivative() {
        PathNode::FLAG_CONTAINS_DERIVATION
    } else {
        0
    };

    #[derive(Clone)]
    struct AnchorExtra {
        suf: String,
        surf_steps: u8,
        deriv_count: u8,
        is_verbal_chain: bool,
    }

    let mut arena = Vec::with_capacity(4096);
    let mut extras = Vec::with_capacity(4096);
    arena.push(PathNode {
        parent: PathNode::NONE,
        mat_state: key.mat_entry_state,
        abs_state,
        surf_id: 0,
        tail_byte_idx: 0,
        length: 1,
        flags: init_flags,
    });
    extras.push(AnchorExtra {
        suf: String::new(),
        surf_steps: 0,
        deriv_count: 0,
        is_verbal_chain: ppos == PrimaryPos::Verb,
    });

    let mut cur_level = vec![0usize];
    let mut next_level = Vec::new();
    let mut anchors = FxHashSet::default();

    for _depth in 0..14 {
        if cur_level.is_empty() {
            break;
        }
        next_level.clear();
        for &node_idx in &cur_level {
            let path = arena[node_idx];
            let ext = extras[node_idx].clone();
            if arena.len() > 60_000 || has_excessive_cycle(&arena, node_idx) {
                continue;
            }

            for &arc in fst.outgoing_arcs(path.mat_state) {
                if arc.is_informal() {
                    continue;
                }
                let tgt_mat = arc.target_mat_state();
                let tgt_abs = bridge.mat_state(tgt_mat).abstract_state_id;
                let is_deriv = fst.abstract_states[tgt_abs as usize].is_derivative();
                let new_deriv = ext.deriv_count + u8::from(is_deriv);
                if new_deriv > 3 {
                    continue;
                }

                let surf = if arc.has_surface_form() {
                    fst.surface_str(arc.surf_id())
                } else {
                    ""
                };
                if !surf.is_empty() && is_non_productive_stacked_deriv_arc(surf) && ext.surf_steps >= 1 {
                    continue;
                }
                if surf == "gil" || surf == "mtırak" || surf == "leyin" || surf == "cene" || surf == "cana" {
                    continue;
                }

                let is_vchain = ext.is_verbal_chain
                    || matches!(surf, "laş" | "leş" | "lan" | "len");
                let step_cap = if is_vchain { 4u8 } else { 3u8 };
                let new_surf_steps = ext.surf_steps + u8::from(!surf.is_empty());
                if new_surf_steps > step_cap || ext.suf.len() + surf.len() > 24 {
                    continue;
                }

                if !eval_condition_rpn(fst, arc.cond_prog_idx(), root_ctx, &arena, node_idx, true) {
                    continue;
                }

                let mut fl = path.flags;
                if is_deriv {
                    fl |= PathNode::FLAG_CONTAINS_DERIVATION;
                }
                if !surf.is_empty() {
                    fl |= PathNode::FLAG_CONTAINS_SUFFIX_SURFACE;
                }
                let mut new_suf = String::with_capacity(ext.suf.len() + surf.len());
                new_suf.push_str(&ext.suf);
                new_suf.push_str(surf);

                if !surf.is_empty()
                    && !new_suf.ends_with("abile")
                    && !new_suf.ends_with("ebile")
                    && is_productive_l1_anchor_ending(&new_suf)
                {
                    if new_suf.ends_with("dık")
                        || new_suf.ends_with("duk")
                        || new_suf.ends_with("tık")
                        || new_suf.ends_with("tuk")
                        || new_suf.ends_with("acak")
                    {
                        anchors.insert(format!("{new_suf}lar"));
                        anchors.insert(format!("{new_suf}ları"));
                    } else if new_suf.ends_with("dik")
                        || new_suf.ends_with("dük")
                        || new_suf.ends_with("tik")
                        || new_suf.ends_with("tük")
                        || new_suf.ends_with("ecek")
                    {
                        anchors.insert(format!("{new_suf}ler"));
                        anchors.insert(format!("{new_suf}leri"));
                    }
                    anchors.insert(new_suf.clone());
                }

                // Crucial Memory & Precision Guard: Only continue BFS past `surf` if `surf` is a
                // genuine productive stem-forming morpheme:
                // 1) Denominal (`-laş/-leş/-lan/-len` or step-0 `-sız/-siz/-suz/-süz`),
                // 2) Verbal Voice (`Pass/Refl` `-ıl/-ın/-n`, `Caus` `-dır/-tır/-t/-ır/-ar/-ıt/-rt`),
                // 3) Verbal Polarity / Ability (`Neg` `-m/-ma/-me`, `Able` `-(y)abil`, `Unable` `-(y)am/-(y)ama`).
                // Never traverse obscure compound auxiliaries (`-yagör/-yegel`) or stacked nominalizations (`-mezlik+leş`, `-tik+sel+len`, `-cağız+lık`)!
                let is_denom_open = ext.surf_steps == 0
                    && matches!(surf, "laş" | "leş" | "lan" | "len" | "sız" | "siz" | "suz" | "süz");
                let is_after_sız_denom = ext.surf_steps == 1
                    && matches!(ext.suf.as_str(), "sız" | "siz" | "suz" | "süz")
                    && matches!(surf, "laş" | "leş" | "lan" | "len");
                let is_voice_or_pol_arc = is_vchain
                    && ((is_deriv && matches!(surf, "a" | "e" | "ya" | "ye"))
                        || matches!(
                            surf,
                            "ıl" | "il"
                                | "ul"
                                | "ül"
                                | "ın"
                                | "in"
                                | "un"
                                | "ün"
                                | "n"
                                | "ış"
                                | "iş"
                                | "uş"
                                | "üş"
                                | "ş"
                                | "dır"
                                | "dir"
                                | "dur"
                                | "dür"
                                | "tır"
                                | "tir"
                                | "tur"
                                | "tür"
                                | "t"
                                | "ır"
                                | "ir"
                                | "ur"
                                | "ür"
                                | "ar"
                                | "er"
                                | "ıt"
                                | "it"
                                | "ut"
                                | "üt"
                                | "rt"
                                | "m"
                                | "ma"
                                | "me"
                                | "am"
                                | "em"
                                | "yam"
                                | "yem"
                                | "ama"
                                | "eme"
                                | "yama"
                                | "yeme"
                                | "abil"
                                | "ebil"
                                | "yabil"
                                | "yebil"
                        ));
                let is_stem_forming_arc = is_denom_open || is_after_sız_denom || is_voice_or_pol_arc;
                if !surf.is_empty() && !is_stem_forming_arc {
                    continue;
                }

                let nidx = arena.len();
                if nidx >= u16::MAX as usize - 2 {
                    break;
                }
                arena.push(PathNode {
                    parent: node_idx as u16,
                    mat_state: tgt_mat,
                    abs_state: tgt_abs,
                    surf_id: arc.surf_id(),
                    tail_byte_idx: new_suf.len() as u16,
                    length: path.length.saturating_add(1),
                    flags: fl,
                });
                extras.push(AnchorExtra {
                    suf: new_suf,
                    surf_steps: new_surf_steps,
                    deriv_count: new_deriv,
                    is_verbal_chain: is_vchain,
                });
                next_level.push(nidx);
            }
        }
        std::mem::swap(&mut cur_level, &mut next_level);
    }
    anchors
}

/// Traverses `StemTrieView` to collect all `(stem_surface, PackedStemTarget)` pairs.
fn collect_all_stem_transitions(morph: &TurkishMorphology<'_>) -> Vec<(String, PackedStemTarget)> {
    let trie = &morph.graph.stem_trie;
    let pool = morph.graph.lexicon.utf8_pool();
    let mut out = Vec::with_capacity(80_000);
    let mut buf = String::with_capacity(64);

    fn dfs(
        trie: &zemberek_pack::stem_trie::StemTrieView<'_>,
        pool: &str,
        node_idx: usize,
        buf: &mut String,
        out: &mut Vec<(String, PackedStemTarget)>,
    ) {
        if node_idx > 0 {
            let targs = trie.node_targets(node_idx);
            for &t in targs {
                out.push((buf.clone(), t));
            }
        }
        let parent = trie.node(node_idx);
        let base_idx = parent.first_child_idx();
        let children = trie.children_of(node_idx);
        for (off, &child) in children.iter().enumerate() {
            let prev = buf.len();
            buf.push_str(trie.edge_label(child, pool));
            dfs(trie, pool, base_idx + off, buf, out);
            buf.truncate(prev);
        }
    }

    dfs(trie, pool, 0, &mut buf, &mut out);
    out
}

fn has_foreign_chars(s: &str) -> bool {
    s.chars().any(|c| matches!(c, 'q' | 'w' | 'x' | 'Q' | 'W' | 'X'))
}

fn is_valid_tr_stem_chars(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 90
        && s.chars().all(|c| {
            c.is_alphabetic()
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

/// Reapplies circumflex characters from `lemma` onto `stem` when `normalize_circumflex(lemma)`
/// shares the prefix with `stem` (e.g. `lemma = "kâğıt"`, `stem = "kağıd"` -> `"kâğıd"`).
fn reapply_circumflex(lemma: &str, stem: &str) -> Option<String> {
    if !TurkishAlphabet::contains_circumflex(lemma) {
        return None;
    }
    let lemma_chars: Vec<char> = TurkishAlphabet::to_lower_tr(lemma).chars().collect();
    let stem_chars: Vec<char> = stem.chars().collect();
    let mut out = String::with_capacity(stem.len() + 4);
    let mut changed = false;
    for (i, &sc) in stem_chars.iter().enumerate() {
        if i < lemma_chars.len() {
            let lc = lemma_chars[i];
            if TurkishAlphabet::normalize_circumflex_char(lc) == sc && lc != sc {
                out.push(lc);
                changed = true;
                continue;
            }
        }
        out.push(sc);
    }
    if changed {
        Some(out)
    } else {
        None
    }
}

fn resolve_corpus_root() -> std::path::PathBuf {
    if let Ok(r) = std::env::var("TURKISH_CORPUS_ROOT") {
        let p = std::path::PathBuf::from(r);
        if p.is_dir() {
            return p;
        }
    }
    if Path::new("data/turkish").is_dir() {
        return std::path::PathBuf::from("data/turkish");
    }
    if let Ok(home) = std::env::var("HOME") {
        let hp = std::path::PathBuf::from(format!("{home}/data/turkish"));
        if hp.is_dir() {
            return hp;
        }
    }
    std::path::PathBuf::from("data/turkish")
}

/// Loads leak-free word frequencies across 1.61B train-only formal Turkish tokens
/// (`lexicon_mining/formal_word_freqs_min2.tsv`), falling back to `derived/refined_modern_2026` if absent.
/// NEVER touches `eval_vault/` (`mevzuat_2025_clean.txt`, `trwiki_2026_part2_eval.txt`, `wmt_news_2025.txt`)!
fn scan_training_corpora() -> FxHashMap<String, u32> {
    let corpus_root = resolve_corpus_root();
    let precomputed = corpus_root.join("lexicon_mining/formal_word_freqs_min2.tsv");
    if precomputed.is_file() && std::env::var("ZEMBEREK_CORPUS_DIR").is_err() {
        let mut map = FxHashMap::default();
        map.reserve(4_000_000);
        let file = File::open(&precomputed).expect("open formal_word_freqs_min2.tsv");
        let reader = BufReader::with_capacity(1 << 22, file);
        for line_res in reader.lines() {
            let Ok(line) = line_res else { continue };
            let mut it = line.split('\t');
            let Some(tok) = it.next() else { continue };
            let Some(cnt_s) = it.next() else { continue };
            if let Ok(cnt) = cnt_s.parse::<u32>() {
                map.insert(tok.to_string(), cnt);
            }
        }
        return map;
    }

    let data_dir = std::env::var("ZEMBEREK_CORPUS_DIR").unwrap_or_else(|_| {
        let derived = corpus_root.join("derived/refined_modern_2026");
        if derived.is_dir() {
            return derived.to_string_lossy().into_owned();
        }
        let legacy = corpus_root.join("refined_modern_2026");
        legacy.to_string_lossy().into_owned()
    });
    let train_files = [
        ("trwiki_2026_part0.txt", 450_000usize),
        ("trwiki_2026_part1.txt", 400_000),
        ("wmt_news_2020.txt", 350_000),
        ("wmt_news_2021.txt", 350_000),
        ("wmt_news_2022.txt", 350_000),
        ("wmt_news_2023.txt", 350_000),
        ("wmt_news_2024.txt", 450_000),
        ("tbmm-tutanak.txt", 350_000),
        ("yargitay-karar.txt", 350_000),
        ("resmi_gazete_2019_html_clean.txt", 250_000),
    ];

    let per_file: Vec<FxHashMap<String, u32>> = train_files
        .par_iter()
        .map(|(fname, max_lines)| {
            let path = format!("{data_dir}/{fname}");
            let mut local = FxHashMap::default();
            let Ok(file) = File::open(&path) else {
                return local;
            };
            let reader = BufReader::with_capacity(1 << 20, file);
            for (li, line_res) in reader.lines().enumerate() {
                if li >= *max_lines {
                    break;
                }
                let Ok(line) = line_res else { continue };
                let mut cur = String::new();
                for ch in line.chars() {
                    let norm_ch = match ch {
                        '’' | '‘' | 'ʼ' => '\'',
                        c => c,
                    };
                    if norm_ch.is_alphanumeric() || norm_ch == '\'' {
                        cur.push(norm_ch);
                    } else if !cur.is_empty() {
                        let trimmed = cur.trim_matches('\'');
                        if trimmed.len() >= 2 && trimmed.len() <= 64 {
                            *local.entry(trimmed.to_string()).or_insert(0) += 1;
                        }
                        cur.clear();
                    }
                }
                if !cur.is_empty() {
                    let trimmed = cur.trim_matches('\'');
                    if trimmed.len() >= 2 && trimmed.len() <= 64 {
                        *local.entry(trimmed.to_string()).or_insert(0) += 1;
                    }
                }
            }
            local
        })
        .collect();

    let mut merged = FxHashMap::default();
    for map in per_file {
        for (k, v) in map {
            *merged.entry(k).or_insert(0u32) = merged.get(&k).copied().unwrap_or(0).saturating_add(v);
        }
    }
    merged
}

/// Scans disjoint non-eval conversational Turkish corpora (`corpora/conversational_subtitles/`)
/// used EXCLUSIVELY by `mine_empirical_suffixes` (where every suffix must pass `fst_accepts_suffix`,
/// so zero informal/OOV stems ever enter `.dic`!).
fn scan_conversational_suffix_corpora() -> FxHashMap<String, u32> {
    let conv_dir = resolve_corpus_root().join("corpora/conversational_subtitles");
    if !conv_dir.is_dir() {
        return FxHashMap::default();
    }
    let files = [
        ("subtitle-tr-10M-sentences.txt", 3_500_000usize),
        ("onedio.com.txt", 1_500_000usize),
    ];
    let per_file: Vec<FxHashMap<String, u32>> = files
        .par_iter()
        .map(|(fname, max_lines)| {
            let path = conv_dir.join(fname);
            let mut local = FxHashMap::default();
            let Ok(file) = File::open(&path) else {
                return local;
            };
            let reader = BufReader::with_capacity(1 << 20, file);
            for (li, line_res) in reader.lines().enumerate() {
                if li >= *max_lines {
                    break;
                }
                let Ok(line) = line_res else { continue };
                for raw in line.split(|c: char| !c.is_alphabetic()) {
                    if raw.len() >= 6 && raw.len() <= 48 && raw.chars().next().is_some_and(char::is_lowercase) {
                        *local.entry(raw.to_string()).or_insert(0) += 1;
                    }
                }
            }
            local
        })
        .collect();

    let mut merged = FxHashMap::default();
    for map in per_file {
        for (k, v) in map {
            if v >= 2 {
                *merged.entry(k).or_insert(0u32) = merged.get(&k).copied().unwrap_or(0).saturating_add(v);
            }
        }
    }
    merged
}

/// Defines pure, 100%-co-occurring Outer (Layer 2) Suffix Continuation Blocks for high-ratio 2-fold factorization.
fn build_candidate_layer2_blocks() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        // 1. Consonant-initial Nominal Case + Copula + -ki + Plural-P3-Case (no `-ca/-ce` on singular so Participles match 100%, while `-larca`/`-larınca` are universal!)
        ("NomCons_a_ı_voiced", vec![
            "da", "dan", "daki", "dakiler", "la", "dır", "dırlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomCons_a_ı_vless", vec![
            "ta", "tan", "taki", "takiler", "la", "tır", "tırlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomCons_e_i_voiced", vec![
            "de", "den", "deki", "dekiler", "le", "dir", "dirler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        ("NomCons_e_i_vless", vec![
            "te", "ten", "teki", "tekiler", "le", "tir", "tirler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        ("NomCons_o_u_voiced", vec![
            "da", "dan", "daki", "dakiler", "la", "dur", "durlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomCons_o_u_vless", vec![
            "ta", "tan", "taki", "takiler", "la", "tur", "turlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomCons_ö_ü_voiced", vec![
            "de", "den", "deki", "dekiler", "le", "dür", "dürler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        ("NomCons_ö_ü_vless", vec![
            "te", "ten", "teki", "tekiler", "le", "tür", "türler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        // 1b. Infinitive `-mak/-mek` outer case/copula (no plural `-lar`)
        ("InfCons_back", vec!["ta", "tan", "taki", "la", "tır", "tansa", "ken", "sa", "tı", "mış"]),
        ("InfCons_front", vec!["te", "ten", "teki", "le", "tir", "tense", "ken", "se", "ti", "miş"]),
        // 1c. Nominal Case + Plural + P3-Case after Vowel-ending L1 derivations (`-cı/-ci`, `-lı/-li`, `-ca/-ce`)
        ("NomAfterVow_a_ı", vec![
            "da", "dan", "daki", "dakiler", "dır", "dırlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomAfterVow_e_i", vec![
            "de", "den", "deki", "dekiler", "dir", "dirler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        ("NomAfterVow_o_u", vec![
            "da", "dan", "daki", "dakiler", "dur", "durlar",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki", "larca", "lardır", "larıdır", "larınca",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("NomAfterVow_ö_ü", vec![
            "de", "den", "deki", "dekiler", "dür", "dürler",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki", "lerce", "lerdir", "leridir", "lerince",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        // 1d. Invariant tails after ANY `-*ki` suffix (`daki, deki, ndaki, ndeki, mdaki, mdeki, inki, ınki, minki, larınki`)
        // Excludes `"lerce"` (`*anneminkilerce` rejected by Zemberek on Gen+Rel) so `AfterKi_tails` attaches universally to both `-daki` and `-inki`!
        ("AfterKi_tails", vec![
            "ne", "ni", "nin", "nde", "nden", "yle", "dir",
            "ler", "lere", "leri", "lerin", "lerde", "lerden", "lerle", "lerdir",
        ]),
        // 1e. Buffer-vowel Nominal Copula (`kilolusun`, `sabırlıyımdır`, `neşeliyimdir`, `haklısındır`, `evdesindir`, `farkındasındır`)
        ("NomBufCop_a_ı", vec!["yım", "sın", "yız", "sınız", "ydı", "ydım", "ydın", "ydık", "ydınız", "ymış", "ymışım", "ymışsın", "ymışız", "ysa", "ysam", "ysan", "ysak", "ysanız", "yken", "yımdır", "sındır", "yızdır", "sınızdır"]),
        ("NomBufCop_e_i", vec!["yim", "sin", "yiz", "siniz", "ydi", "ydim", "ydin", "ydik", "ydiniz", "ymiş", "ymişim", "ymişsin", "ymişiz", "yse", "ysem", "ysen", "ysek", "yseniz", "yken", "yimdir", "sindir", "yizdir", "sinizdir"]),
        ("NomBufCop_o_u", vec!["yum", "sun", "yuz", "sunuz", "ydu", "ydum", "ydun", "yduk", "ydunuz", "ymuş", "ymuşum", "ymuşsun", "ymuşuz", "ysa", "ysam", "ysan", "ysak", "ysanız", "yken", "yumdur", "sundur", "yuzdur", "sunuzdur"]),
        ("NomBufCop_ö_ü", vec!["yüm", "sün", "yüz", "sünüz", "ydü", "ydüm", "ydün", "ydük", "ydünüz", "ymüş", "ymüşüm", "ymüşsün", "ymüşüz", "yse", "ysem", "ysen", "ysek", "yseniz", "yken", "yümdür", "sündür", "yüzdür", "sünüzdür"]),
        // 1f. Partitive Plural Ablative Copula (`diyenlerdenim`, `edilenlerdendi`, `diyenlerdensen`, `başlayanlardansanız`)
        ("AfterLarAblCop_back", vec!["danım", "dansın", "danız", "dansınız", "dandı", "dandım", "dandın", "dandık", "danmış", "dansam", "dansan", "dansak", "dansanız"]),
        ("AfterLerAblCop_front", vec!["denim", "densin", "deniz", "densiniz", "dendi", "dendim", "dendin", "dendik", "denmiş", "densem", "densen", "densek", "denseniz"]),
        // 2. Pure Case + Possessive-Case + Possessive-Ablative-Copula after Plural `-lar/-ler` (`öğrencilerimizdendi`, `arkadaşlarımızdandı`, `yaptıklarımızdandı`!)
        ("AfterLar_back", vec![
            "ı", "a", "da", "dan", "daki", "ın", "la", "ca", "dır",
            "ım", "ıma", "ımı", "ımda", "ımdan", "ımdandı", "ımdandır", "ımdansa", "ımın", "ımla",
            "ımız", "ımıza", "ımızı", "ımızda", "ımızdan", "ımızdandı", "ımızdandır", "ımızdansa", "ımızın", "ımızla",
            "ınız", "ınıza", "ınızı", "ınızda", "ınızdan", "ınızdandı", "ınızdandır", "ınızdansa", "ınızın", "ınızla",
            "ına", "ını", "ında", "ından", "ındandı", "ındandır", "ındansa", "ındaki", "ındakiler", "ındakileri", "ıyla", "ıdır",
        ]),
        ("AfterLer_front", vec![
            "i", "e", "de", "den", "deki", "in", "le", "ce", "dir",
            "im", "ime", "imi", "imde", "imden", "imdendi", "imdendir", "imdense", "imin", "imle",
            "imiz", "imize", "imizi", "imizde", "imizden", "imizdendi", "imizdendir", "imizdense", "imizin", "imizle",
            "iniz", "inize", "inizi", "inizde", "inizden", "inizdendi", "inizdendir", "inizdense", "inizin", "inizle",
            "ine", "ini", "inde", "inden", "indendi", "indendir", "indense", "indeki", "indekiler", "indekileri", "iyle", "idir",
        ]),
        // 2b. Nominal Plural Locative & Possessive Copulas (`şehirlerdeydik`, `yaşlardasın`, `dostlarınızdır`, `günlerimdi`, `kızlardansa`, `insanlarındanım`)
        ("NomPluralCop_back", vec![
            "dansa", "dayım", "dasın", "dayız", "dasınız", "daydı", "daydım", "daydın", "daydık", "daymış", "dayken",
            "ımdır", "ındır", "ımızdır", "ınızdır", "ımdı", "ındı", "ımızdı", "ınızdı",
            "ındanım", "ındansın", "ımdaydı", "ımızdaydı", "ımızdaydık", "ınızdaydı", "ındaydı",
        ]),
        ("NomPluralCop_front", vec![
            "dense", "deyim", "desin", "deyiz", "desiniz", "deydi", "deydim", "deydin", "deydik", "deymiş", "deyken",
            "imdir", "indir", "imizdir", "inizdir", "imdi", "indi", "imizdi", "inizdi",
            "indenim", "indensin", "imdeydi", "imizdeydi", "imizdeydik", "inizdeydi", "indeydi",
        ]),
        // 3. Vowel-initial Possessive + Case + Copula (fires on `lığ`, `cığ`, `dığ`, `acağ`, `abildiğ`, `abileceğ`, `madığ`, `mayacağ`)
        ("NomVow_a_ı", vec![
            "ı", "a", "ın", "ına", "ını", "ında", "ından", "ındandı", "ındandır", "ındaysa", "ındaydı", "ındaki", "ındakiler", "ındakileri", "ıyla", "ınla", "ının", "ıdır", "ıydı", "ıysa", "ındır",
            "ım", "ıma", "ımı", "ımda", "ımdan", "ımdandı", "ımdandır", "ımdaki", "ımdakileri", "ımın", "ımla", "ımdır",
            "ımız", "ımıza", "ımızı", "ımızda", "ımızdan", "ımızdandı", "ımızdandır", "ımızın", "ımızla", "ımızdır",
            "ınız", "ınıza", "ınızı", "ınızda", "ınızdan", "ınızdandı", "ınızdandır", "ınızın", "ınızla", "ınızdır",
        ]),
        ("NomVow_e_i", vec![
            "i", "e", "in", "ine", "ini", "inde", "inden", "indendi", "indendir", "indeyse", "indeydi", "indeki", "indekiler", "indekileri", "iyle", "inle", "inin", "idir", "iydi", "iyse", "indir",
            "im", "ime", "imi", "imde", "imden", "imdendi", "imdendir", "imdeki", "imdekileri", "imin", "imle", "imdir",
            "imiz", "imize", "imizi", "imizde", "imizden", "imizdendi", "imizdendir", "imizin", "imizle", "imizdir",
            "iniz", "inize", "inizi", "inizde", "inizden", "inizdendi", "inizdendir", "inizin", "inizle", "inizdir",
        ]),
        ("NomVow_o_u", vec![
            "u", "a", "un", "una", "unu", "unda", "undan", "undandı", "undandır", "undaysa", "undaydı", "undaki", "undakiler", "undakileri", "uyla", "unla", "unun", "udur", "uydu", "uysa", "undur",
            "um", "uma", "umu", "umda", "umdan", "umdandı", "umdandır", "umdaki", "umdakileri", "umun", "umla", "umdur",
            "umuz", "umuza", "umuzu", "umuzda", "umuzdan", "umuzdandı", "umuzdandır", "umuzun", "umuzla", "umuzdur",
            "unuz", "unuza", "unuzu", "unuzda", "unuzdan", "unuzdandı", "unuzdandır", "unuzun", "unuzla", "unuzdur",
        ]),
        ("NomVow_ö_ü", vec![
            "ü", "e", "ün", "üne", "ünü", "ünde", "ünden", "ündendi", "ündendir", "ündeyse", "ündeydi", "ündeki", "ündekiler", "ündekileri", "üyle", "ünle", "ünün", "üdür", "üydü", "üyse", "ündür",
            "üm", "üme", "ümü", "ümde", "ümden", "ümdendi", "ümdendir", "ümdeki", "ümdekileri", "ümün", "ümle", "ümdür",
            "ümüz", "ümüze", "ümüzü", "ümüzde", "ümüzden", "ümüzdendi", "ümüzdendir", "ümüzün", "ümüzle", "ümüzdür",
            "ünüz", "ünüze", "ünüzü", "ünüzde", "ünüzden", "ünüzdendi", "ünüzdendir", "ünüzün", "ünüzle", "ünüzdür",
        ]),
        // 4. Buffer-vowel Nominal Case + Possessive (including P2sg `n, na, nı, nda, ndan, nın, nla` & `-mdaki/-ndaki`!)
        ("NomBuf_a_ı", vec![
            "yı", "ya", "nın", "yla",
            "sı", "sına", "sını", "sında", "sından", "sındandı", "sındandır", "sındaki", "sındakiler", "sındakileri", "sıyla", "sının", "sınca", "sındır", "sıdır", "sıydı", "sıydım", "sıydın", "sıydık", "sıymış", "sıysa",
            "m", "ma", "mı", "mda", "mdan", "mdandı", "mdandır", "mdaki", "mdakine", "mdakinin", "mın", "mla", "mdı", "mdır",
            "n", "na", "nı", "nda", "ndan", "ndandı", "ndandır", "ndaki", "ndakine", "ndakinin", "nla", "ndı", "ndır",
            "mız", "mıza", "mızı", "mızda", "mızdan", "mızdandı", "mızdandır", "mızın", "mızla", "mızdı", "mızdır",
            "nız", "nıza", "nızı", "nızda", "nızdan", "nızdandı", "nızdandır", "nızın", "nızla", "nızdı", "nızdır",
        ]),
        ("NomBuf_e_i", vec![
            "yi", "ye", "nin", "yle",
            "si", "sine", "sini", "sinde", "sinden", "sindendi", "sindendir", "sindeki", "sindekiler", "sindekileri", "siyle", "sinin", "since", "sindir", "sidir", "siydi", "siydim", "siydin", "siydik", "siymiş", "siyse",
            "m", "me", "mi", "mde", "mden", "mdendi", "mdendir", "mdeki", "mdekine", "mdekinin", "min", "mle", "mdi", "mdir",
            "n", "ne", "ni", "nde", "nden", "ndendi", "ndendir", "ndeki", "ndekine", "ndekinin", "nle", "ndi", "ndir",
            "miz", "mize", "mizi", "mizde", "mizden", "mizdendi", "mizdendir", "mizin", "mizle", "mizdi", "mizdir",
            "niz", "nize", "nizi", "nizde", "nizden", "nizdendi", "nizdendir", "nizin", "nizle", "nizdi", "nizdir",
        ]),
        ("NomBuf_o_u", vec![
            "yu", "ya", "nun", "yla",
            "su", "suna", "sunu", "sunda", "sundan", "sundandı", "sundandır", "sundaki", "sundakiler", "sundakileri", "suyla", "sunun", "sunca", "sundur", "sudur", "suydu", "suydum", "suydun", "suyduk", "suymuş", "suysa",
            "m", "ma", "mu", "mda", "mdan", "mdandı", "mdandır", "mdaki", "mdakine", "mdakinin", "mun", "mla", "mdu", "mdur",
            "n", "na", "nu", "nda", "ndan", "ndandı", "ndandır", "ndaki", "ndakine", "ndakinin", "nla", "ndu", "ndur",
            "muz", "muza", "muzu", "muzda", "muzdan", "muzdandı", "muzdandır", "muzun", "muzla", "muzdu", "muzdur",
            "nuz", "nuza", "nuzu", "nuzda", "nuzdan", "nuzdandı", "nuzdandır", "nuzun", "nuzla", "nuzdu", "nuzdur",
        ]),
        ("NomBuf_ö_ü", vec![
            "yü", "ye", "nün", "yle",
            "sü", "süne", "sünü", "sünde", "sünden", "sündendi", "sündendir", "sündeki", "sündekiler", "sündekileri", "süyle", "sünün", "sünce", "sündür", "südür", "süydü", "süydüm", "süydün", "süydük", "süymüş", "süyse",
            "m", "me", "mü", "mde", "mden", "mdendi", "mdendir", "mdeki", "mdekine", "mdekinin", "mün", "mle", "mdü", "mdür",
            "n", "ne", "nü", "nde", "nden", "ndendi", "ndendir", "ndeki", "ndekine", "ndekinin", "nle", "ndü", "ndür",
            "müz", "müze", "müzü", "müzde", "müzden", "müzdendi", "müzdendir", "müzün", "müzle", "müzdü", "müzdür",
            "nüz", "nüze", "nüzü", "nüzde", "nüzden", "nüzdendi", "nüzdendir", "nüzün", "nüzle", "nüzdü", "nüzdür",
        ]),
        // 4b. Verbal-Noun (`-ma/-me`, `-tırma/-tirme`, `-laştırma/-leştirme`, `-ılma/-ilme`, `-abilme/-ebilme`) Buffer Case + Possessive + Copula
        ("VNounBuf_a_ı", vec![
            "yı", "ya", "nın", "yla",
            "sı", "sına", "sını", "sında", "sından", "sındandı", "sındandır", "sındaki", "sıyla", "sının", "sıdır", "sıydı", "sıymış", "sıysa",
            "m", "ma", "mı", "mda", "mdan", "mdandır", "mın", "mla", "mdı", "mdır",
            "n", "na", "nı", "nda", "ndan", "ndandır", "nla", "ndı", "ndır",
            "mız", "mıza", "mızı", "mızda", "mızdan", "mızdandır", "mızın", "mızla", "mızdı", "mızdır",
            "nız", "nıza", "nızı", "nızda", "nızdan", "nızdandır", "nızın", "nızla", "nızdı", "nızdır",
        ]),
        ("VNounBuf_e_i", vec![
            "yi", "ye", "nin", "yle",
            "si", "sine", "sini", "sinde", "sinden", "sindendi", "sindendir", "sindeki", "siyle", "sinin", "sidir", "siydi", "siymiş", "siyse",
            "m", "me", "mi", "mde", "mden", "mdendir", "min", "mle", "mdi", "mdir",
            "n", "ne", "ni", "nde", "nden", "ndendir", "nle", "ndi", "ndir",
            "miz", "mize", "mizi", "mizde", "mizden", "mizdendir", "mizin", "mizle", "mizdi", "mizdir",
            "niz", "nize", "nizi", "nizde", "nizden", "nizdendir", "nizin", "nizle", "nizdi", "nizdir",
        ]),
        ("VNounAfterVow_back", vec![
            "da", "dan", "daki", "dır", "ydı", "ymış", "ysa", "yken", "dandı", "dandır", "dansa",
            "lar", "ları", "ların", "lara", "larda", "lardan", "larla", "lardaki",
            "larına", "larını", "larında", "larından", "larıyla", "larındaki",
        ]),
        ("VNounAfterVow_front", vec![
            "de", "den", "deki", "dir", "ydi", "ymiş", "yse", "yken", "dendi", "dendir", "dense",
            "ler", "leri", "lerin", "lere", "lerde", "lerden", "lerle", "lerdeki",
            "lerine", "lerini", "lerinde", "lerinden", "leriyle", "lerindeki",
        ]),
        // 4c. Verbal Desiderative-Participle `-(y)ası/-(y)esi` possessive (`yazasım`, `sorasım`, `ağlayasım`, `gidesim`)
        ("FeelLike_back", vec!["m", "n", "mız", "nız", "ları"]),
        ("FeelLike_front", vec!["m", "n", "miz", "niz", "leri"]),
        // 4d. Verbal Negative Imperative / Optative (`anlattırmayın`, `kullandırtmayın`, `şartlandırmayın`, `karıştırmayayım`)
        ("VerbNegImpOpt_back", vec!["mayın", "mayınız", "mayayım", "mayalım"]),
        ("VerbNegImpOpt_front", vec!["meyin", "meyiniz", "meyeyim", "meyelim"]),
        // 5. P3sg / Plural-Possessive Case + Locative-Copula tails (after `-ları/-leri` or `-sı/-si` or `-ı/-i`!)
        ("P3Case_back", vec![
            "na", "nı", "nda", "ndan", "ndaki", "ndakiler", "ndakileri", "nın", "nındır", "ndadır", "ndansa", "yla", "nca",
            "ndaydı", "ndaydım", "ndaydın", "ndaydık", "ndaydınız", "ndaymış", "ndaymışım", "ndaymışsın", "ndaymışız", "ndayken",
            "ndayım", "ndasın", "ndayız", "ndasınız", "ndasındır",
            "ndaysa", "ndaysam", "ndaysan", "ndaysak", "ndaysanız",
        ]),
        ("P3Case_front", vec![
            "ne", "ni", "nde", "nden", "ndeki", "ndekiler", "ndekileri", "nin", "nindir", "ndedir", "ndense", "yle", "nce",
            "ndeydi", "ndeydim", "ndeydin", "ndeydik", "ndeydiniz", "ndeymiş", "ndeymişim", "ndeymişsin", "ndeymişiz", "ndeyken",
            "ndeyim", "ndesin", "ndeyiz", "ndesiniz", "ndesindir",
            "ndeyse", "ndeysem", "ndeysen", "ndeysek", "ndeyseniz",
        ]),
        // 6. Verbal Person + Copula + Converb after `-yor` (`geçmiyorken`, `sevmiyordur`, `beklemiyorsunuzdur`, `değiştiremiyordum`)
        ("VerbYor_tails", vec![
            "um", "sun", "uz", "sunuz", "lar", "lardı", "larmış", "larsa", "lardır",
            "du", "dum", "dun", "duk", "dunuz", "dular",
            "muş", "muşum", "muşsun", "muşuz", "muşsunuz", "muşlar", "muşçasına",
            "sa", "sam", "san", "sak", "sanız", "salar",
            "dur", "durlar", "umdur", "sundur", "sunuzdur", "ken", "larken",
        ]),
        // 7a. Person endings shared by Verbal Past, Conditional, and Nominal `-ydı/-ydi`
        ("VerbPast_a_ı", vec!["m", "n", "k", "nız", "lar"]),
        ("VerbPast_e_i", vec!["m", "n", "k", "niz", "ler"]),
        ("VerbPast_o_u", vec!["m", "n", "k", "nuz", "lar"]),
        ("VerbPast_ö_ü", vec!["m", "n", "k", "nüz", "ler"]),
        // 7b. Conditional Copula after Verbal Past `-dı/-di/-du/-dü/-tı/-ti/-tu/-tü` (`yapmadıysan`, `anlamadıysan`, `geldiysem`)
        ("VerbPastCond_back", vec!["ysa", "ysam", "ysan", "ysak", "ysanız", "larsa"]),
        ("VerbPastCond_front", vec!["yse", "ysem", "ysen", "ysek", "yseniz", "lerse"]),
        // 7c. Dedicated Verbal Desiderative/Conditional `-sa/-se` Past + Evidential Copula (`anlaşılsaymış`, `gelmeseymiş`, `yapabilseydik`)
        ("VerbDesr_back", vec![
            "ydı", "ydım", "ydın", "ydık", "ydınız", "lardı",
            "ymış", "ymışım", "ymışsın", "ymışız", "ymışsınız", "larmış",
        ]),
        ("VerbDesr_front", vec![
            "ydi", "ydim", "ydin", "ydik", "ydiniz", "lerdi",
            "ymiş", "ymişim", "ymişsin", "ymişiz", "ymişsiniz", "lermiş",
        ]),
        // 8. Verbal Evidential (`-mış/-miş/-muş/-müş`) tails
        ("VerbMiş_a_ı", vec![
            "ım", "sın", "ız", "sınız", "lar", "tır", "lardır", "ımdır", "sındır", "sınızdır",
            "tı", "tım", "tın", "tık", "tınız", "tılar", "lardı",
            "sa", "sam", "san", "sak", "sanız", "larsa", "çasına", "lık", "ken", "larken",
        ]),
        ("VerbMiş_e_i", vec![
            "im", "sin", "iz", "siniz", "ler", "tir", "lerdir", "imdir", "sindir", "sinizdir",
            "ti", "tim", "tin", "tik", "tiniz", "tiler", "lerdi",
            "se", "sem", "sen", "sek", "seniz", "lerse", "çesine", "lik", "ken", "lerken",
        ]),
        ("VerbMiş_o_u", vec![
            "um", "sun", "uz", "sunuz", "lar", "tur", "lardır", "umdur", "sundur", "sunuzdur",
            "tu", "tum", "tun", "tuk", "tunuz", "tular", "lardı",
            "sa", "sam", "san", "sak", "sanız", "larsa", "çasına", "luk", "ken", "larken",
        ]),
        ("VerbMiş_ö_ü", vec![
            "üm", "sün", "üz", "sünüz", "ler", "tür", "lerdir", "ümdür", "sündür", "sünüzdür",
            "tü", "tüm", "tün", "tük", "tünüz", "tüler", "lerdi",
            "se", "sem", "sen", "sek", "seniz", "lerse", "çesine", "lük", "ken", "lerken",
        ]),
        // 9. Verbal Future Consonant (`-acak/-ecek`), Softened Future 1st-Person (`-acağ/-eceğ`), & Negative Aorist (`-maz/-mez`) tails
        ("VerbFut_back", vec![
            "sın", "sınız", "lar", "tır", "lardır", "sındır", "tı", "tım", "tın", "tık", "tınız", "tılar",
            "sa", "sam", "san", "sak", "sanız", "larsa", "lardı", "larmış",
            "mış", "mışım", "mışsın", "mışız", "mışsınız", "mışlar", "ken", "larken",
        ]),
        ("VerbFut_front", vec![
            "sin", "siniz", "ler", "tir", "lerdir", "sindir", "ti", "tim", "tin", "tik", "tiniz", "tiler",
            "se", "sem", "sen", "sek", "seniz", "lerse", "lerdi", "lermiş",
            "miş", "mişim", "mişsin", "mişiz", "mişsiniz", "mişler", "ken", "lerken",
        ]),
        ("VerbFut1p_back", vec!["ım", "ız", "ımdır"]),
        ("VerbFut1p_front", vec!["im", "iz", "imdir"]),
        ("VerbNegAor_back", vec![
            "sın", "sınız", "lar", "dı", "dım", "dın", "dık", "dınız", "dılar",
            "mış", "mışım", "mışsın", "mışız", "mışsınız", "mışlar", "larmış", "lardı", "larsa",
            "sa", "sam", "san", "sak", "sanız", "ken", "larken",
        ]),
        ("VerbNegAor_front", vec![
            "sin", "siniz", "ler", "di", "dim", "din", "dik", "diniz", "diler",
            "miş", "mişim", "mişsin", "mişiz", "mişsiniz", "mişler", "lermiş", "lerdi", "lerse",
            "se", "sem", "sen", "sek", "seniz", "ken", "lerken",
        ]),
        // 10. Verbal Aorist (`-ır/-ir/-ur/-ür/-ar/-er/-r`) tails
        ("VerbAor_a_ı", vec![
            "ım", "sın", "ız", "sınız", "lar", "ımdır", "sındır",
            "dı", "dım", "dın", "dık", "dınız", "dılar",
            "mış", "mışım", "mışsın", "mışız", "mışsınız", "mışlar", "larmış",
            "sa", "sam", "san", "sak", "sanız", "larsa", "lardı", "ken", "larken", "casına",
        ]),
        ("VerbAor_e_i", vec![
            "im", "sin", "iz", "siniz", "ler", "imdir", "sindir",
            "di", "dim", "din", "dik", "diniz", "diler",
            "miş", "mişim", "mişsin", "mişiz", "mişsiniz", "mişler", "lermiş",
            "se", "sem", "sen", "sek", "seniz", "lerse", "lerdi", "ken", "lerken", "cesine",
        ]),
        ("VerbAor_o_u", vec![
            "um", "sun", "uz", "sunuz", "lar", "umdur", "sundur",
            "du", "dum", "dun", "duk", "dunuz", "dular",
            "muş", "muşum", "muşsun", "muşuz", "muşsunuz", "muşlar", "larmış",
            "sa", "sam", "san", "sak", "sanız", "larsa", "lardı", "ken", "larken", "casına",
        ]),
        ("VerbAor_ö_ü", vec![
            "üm", "sün", "üz", "sünüz", "ler", "ümdür", "sündür",
            "dü", "düm", "dün", "dük", "dünüz", "düler",
            "müş", "müşüm", "müşsün", "müşüz", "müşsünüz", "müşler", "lermiş",
            "se", "sem", "sen", "sek", "seniz", "lerse", "lerdi", "ken", "lerken", "cesine",
        ]),
        // 11. Verbal Necessitative (`-malı/-meli`) & Formal Progressive (`-makta/-mekte`) tails
        ("VerbNec_back", vec![
            "yım", "sın", "yız", "sınız", "lar", "dır",
            "ydı", "ydım", "ydın", "ydık", "ydınız", "ymış", "ymışım", "ymışsın", "ymışız",
            "ysa", "ysam", "ysan", "ysak", "ysanız", "yken",
        ]),
        ("VerbNec_front", vec![
            "yim", "sin", "yiz", "siniz", "ler", "dir",
            "ydi", "ydim", "ydin", "ydik", "ydiniz", "ymiş", "ymişim", "ymişsin", "ymişiz",
            "yse", "ysem", "ysen", "ysek", "yseniz", "yken",
        ]),
        // 12. Denominal & Compound Verb Stem Continuations (`-laş/-leş`, `-lan/-len`, `-laştır/-leştir`, `-landır/-lendir`, `-abil/-ebil`, `-tır/-tir`, `-ıl/-il`)
        ("VerbCommon_back", vec![
            "ma", "mak", "makta", "maktadır", "maksızın", "madan", "malı", "malıyım", "malısın", "malıyız", "malısınız", "malıdır",
            "mama", "mamak", "madı", "madım", "madın", "madık", "madınız", "madılar", "mamış",
            "mıyor", "mıyorum", "mıyorsun", "mıyoruz", "mıyordu", "mıyordum", "mıyorduk", "mıyorken", "mıyordur",
            "maz", "mazsa", "mayacak", "mayacağız", "mayan", "mayıp",
            "masa", "masam", "masan", "masın", "masınlar", "masaydı", "masaydım", "masaymış", "mayalım",
            "sa", "sam", "san", "sak", "sanız", "salar", "saydı", "saydım", "saydın", "saydık", "saymış", "saymışım", "saymışsın", "saymışız", "sın", "sınlar",
        ]),
        ("VerbCommon_front", vec![
            "me", "mek", "mekte", "mektedir", "meksizin", "meden", "meli", "meliyim", "melisin", "meliyiz", "melisiniz", "melidir",
            "meme", "memek", "medi", "medim", "medin", "medik", "mediniz", "mediler", "memiş",
            "miyor", "miyorum", "miyorsun", "miyoruz", "miyordu", "miyordum", "miyorduk", "miyorken", "miyordur",
            "mez", "mezse", "meyecek", "meyeceğiz", "meyen", "meyip",
            "mese", "mesem", "mesen", "mesin", "mesinler", "meseydi", "meseydim", "meseymiş", "meyelim",
            "se", "sem", "sen", "sek", "seniz", "seler", "seydi", "seydim", "seydin", "seydik", "seymiş", "seymişim", "seymişsin", "seymişiz", "sin", "sinler",
        ]),
        ("VerbVow_a_ı", vec![
            "ıyor", "ıyorum", "ıyorsun", "ıyoruz", "ıyorsunuz", "ıyorlar", "ıyordu",
            "acak", "acağım", "acaksın", "acağız", "acaksınız", "acaklar", "acaktı", "acaktır",
            "acağı", "acağın", "acağımız", "acağınız", "acakları",
            "an", "anlar", "anları", "anların", "anlara", "arak", "ınca",
            "ır", "ırım", "ırsın", "ırız", "ırsınız", "ırlar", "ırdı", "ırsa", "ırsam", "ırsan", "ırsanız", "ırken",
            "ayım", "alım", "ın", "ınız",
        ]),
        ("VerbVow_e_i", vec![
            "iyor", "iyorum", "iyorsun", "iyoruz", "iyorsunuz", "iyorlar", "iyordu",
            "ecek", "eceğim", "eceksin", "eceğiz", "eceksiniz", "ecekler", "ecekti", "ecektir",
            "eceği", "eceğin", "eceğimiz", "eceğiniz", "ecekleri",
            "en", "enler", "enleri", "enlerin", "enlere", "erek", "ince",
            "ir", "irim", "irsin", "iriz", "irsiniz", "irler", "irdi", "irse", "irsem", "irsen", "irseniz", "irken",
            "eyim", "elim", "in", "iniz",
        ]),
        ("VerbVow_o_u", vec![
            "uyor", "uyorum", "uyorsun", "uyoruz", "uyorsunuz", "uyorlar", "uyordu",
            "acak", "acağım", "acaksın", "acağız", "acaksınız", "acaklar", "acaktı", "acaktır",
            "acağı", "acağın", "acağımız", "acağınız", "acakları",
            "an", "anlar", "anları", "anların", "anlara", "arak", "unca",
            "ur", "urum", "ursun", "uruz", "ursunuz", "urlar", "urdu", "ursa", "ursam", "ursan", "ursanız", "urken",
            "ayım", "alım", "un", "unuz",
        ]),
        ("VerbVow_ö_ü", vec![
            "üyor", "üyorum", "üyorsun", "üyoruz", "üyorsunuz", "üyorlar", "üyordu",
            "ecek", "eceğim", "eceksin", "eceğiz", "eceksiniz", "ecekler", "ecekti", "ecektir",
            "eceği", "eceğin", "eceğimiz", "eceğiniz", "ecekleri",
            "en", "enler", "enleri", "enlerin", "enlere", "erek", "ünce",
            "ür", "ürüm", "ürsün", "ürüz", "ürsünüz", "ürler", "ürdü", "ürse", "ürsem", "ürsen", "ürseniz", "ürken",
            "eyim", "elim", "ün", "ünüz",
        ]),
    ]
}

/// Curated Turkish `REP` replacement pairs (all unanchored and `_`-space-safe for `HUNSPELL_CHROME_CLIENT`!).
fn build_turkish_rep_table() -> Vec<(&'static str, &'static str)> {
    vec![
        // 1. Multi-word split errors ('_' -> ' ' in AffReader::AddReplacement)
        ("herşey", "her_şey"),
        ("herşeyi", "her_şeyi"),
        ("herşeyin", "her_şeyin"),
        ("herşeye", "her_şeye"),
        ("herşeyde", "her_şeyde"),
        ("herşeyden", "her_şeyden"),
        ("herşeyle", "her_şeyle"),
        ("birşey", "bir_şey"),
        ("birşeyi", "bir_şeyi"),
        ("birşeyin", "bir_şeyin"),
        ("birşeye", "bir_şeye"),
        ("birşeyler", "bir_şeyler"),
        ("hiçbirşey", "hiçbir_şey"),
        ("pekçok", "pek_çok"),
        ("hergün", "her_gün"),
        ("hertürlü", "her_türlü"),
        ("herzamanki", "her_zamanki"),
        ("herzaman", "her_zaman"),
        ("birarada", "bir_arada"),
        ("biraraya", "bir_araya"),
        ("birara", "bir_ara"),
        ("yanısıra", "yanı_sıra"),
        ("ardarda", "art_arda"),
        ("peşpeşe", "peş_peşe"),
        ("başbaşa", "baş_başa"),
        ("yanyana", "yan_yana"),
        ("içiçe", "iç_içe"),
        ("yüzüstü", "yüzüstü"),
        ("farket", "fark_et"),
        ("terket", "terk_et"),
        ("arzet", "arz_et"),
        ("sarfet", "sarf_et"),
        ("sağol", "sağ_ol"),
        ("sağolun", "sağ_olun"),
        ("hoşçakal", "hoşça_kal"),
        ("hoşçakalın", "hoşça_kalın"),
        ("hoşgeldin", "hoş_geldin"),
        ("hoşgeldiniz", "hoş_geldiniz"),
        ("hoşgel", "hoş_gel"),
        ("elyazma", "el_yazma"),
        ("onbir", "on_bir"),
        ("inşallah", "inşallah"),
        // 1b. Curated Turkish open-compound & clitic run-on split rules (from Zemberek normalization)
        ("herneyse", "her_neyse"),
        ("heryer", "her_yer"),
        ("biryer", "bir_yer"),
        ("hiçbiryer", "hiçbir_yer"),
        ("bişey", "bir_şey"),
        ("hiçbişey", "hiçbir_şey"),
        ("şuan", "şu_an"),
        ("şuanda", "şu_anda"),
        ("buarada", "bu_arada"),
        ("birsürü", "bir_sürü"),
        ("herhangibir", "herhangi_bir"),
        ("hiçbirzaman", "hiçbir_zaman"),
        ("birşekilde", "bir_şekilde"),
        ("enazından", "en_azından"),
        ("haftaiçi", "hafta_içi"),
        ("haftasonu", "hafta_sonu"),
        ("teşekkürederim", "teşekkür_ederim"),
        ("geçmişolsun", "geçmiş_olsun"),
        ("iyigeceler", "iyi_geceler"),
        ("iyiakşamlar", "iyi_akşamlar"),
        ("iyigünler", "iyi_günler"),
        ("gülegüle", "güle_güle"),
        ("sağsalim", "sağ_salim"),
        ("sıksık", "sık_sık"),
        ("bolbol", "bol_bol"),
        ("tektek", "tek_tek"),
        ("üstüste", "üst_üste"),
        ("artarda", "art_arda"),
        ("ardısıra", "ardı_sıra"),
        ("peşisıra", "peşi_sıra"),
        ("katmadeğer", "katma_değer"),
        ("elyazması", "el_yazması"),
        ("elyazmaları", "el_yazmaları"),
        ("devredışı", "devre_dışı"),
        ("sıradışı", "sıra_dışı"),
        ("yurtiçi", "yurt_içi"),
        ("yurtdışı", "yurt_dışı"),
        ("şehirlerarası", "şehirler_arası"),
        ("kurumlararası", "kurumlar_arası"),
        ("hükümetlerarası", "hükümetler_arası"),
        ("tüpbebek", "tüp_bebek"),
        ("açıkhava", "açık_hava"),
        ("kötüniyet", "kötü_niyet"),
        ("iyiniyet", "iyi_niyet"),
        ("önsöz", "ön_söz"),
        ("bukadar", "bu_kadar"),
        ("okadar", "o_kadar"),
        ("şukadar", "şu_kadar"),
        ("nekadar", "ne_kadar"),
        ("ozaman", "o_zaman"),
        ("buzaman", "bu_zaman"),
        ("nezaman", "ne_zaman"),
        ("hergece", "her_gece"),
        ("bugece", "bu_gece"),
        ("heray", "her_ay"),
        ("heryıl", "her_yıl"),
        ("herdefasında", "her_defasında"),
        ("herseferinde", "her_seferinde"),
        ("birtürlü", "bir_türlü"),
        ("birkez", "bir_kez"),
        ("ilkkez", "ilk_kez"),
        ("çokkez", "çok_kez"),
        ("biriki", "bir_iki"),
        ("birtek", "bir_tek"),
        ("birtane", "bir_tane"),
        ("kaçtane", "kaç_tane"),
        ("birazdaha", "biraz_daha"),
        ("birdaha", "bir_daha"),
        ("bidaha", "bir_daha"),
        ("iyiki", "iyi_ki"),
        ("tabiki", "tabii_ki"),
        ("tabiiki", "tabii_ki"),
        ("demekki", "demek_ki"),
        ("yazıkki", "yazık_ki"),
        ("elbetteki", "elbette_ki"),
        ("diyelimki", "diyelim_ki"),
        ("tutki", "tut_ki"),
        ("kaldıki", "kaldı_ki"),
        ("yeterki", "yeter_ki"),
        ("hemde", "hem_de"),
        ("yinede", "yine_de"),
        ("genede", "gene_de"),
        ("bencede", "bence_de"),
        ("sencede", "sence_de"),
        ("belkide", "belki_de"),
        ("değilde", "değil_de"),
        ("olsada", "olsa_da"),
        ("olmasada", "olmasa_da"),
        ("hiçde", "hiç_de"),
        ("hiçte", "hiç_de"),
        ("pekde", "pek_de"),
        ("pekte", "pek_de"),
        ("varmı", "var_mı"),
        ("yokmu", "yok_mu"),
        ("olurmu", "olur_mu"),
        ("olmazmı", "olmaz_mı"),
        ("değilmi", "değil_mi"),
        ("güzelmi", "güzel_mi"),
        ("tamammı", "tamam_mı"),
        ("kolaymı", "kolay_mı"),
        ("zormu", "zor_mu"),
        ("doğrumu", "doğru_mu"),
        ("yanlışmı", "yanlış_mı"),
        ("mümkünmü", "mümkün_mü"),
        ("gerekirmi", "gerekir_mi"),
        ("olabilirmi", "olabilir_mi"),
        ("edebilirmi", "edebilir_mi"),
        ("yapabilirmi", "yapabilir_mi"),
        ("verebilirmi", "verebilir_mi"),
        ("alabilirmi", "alabilir_mi"),
        ("gelirmi", "gelir_mi"),
        ("gidermi", "gider_mi"),
        ("olacakmı", "olacak_mı"),
        ("oluyormu", "oluyor_mu"),
        ("olmuyormu", "olmuyor_mu"),
        ("geldimi", "geldi_mi"),
        ("oldumu", "oldu_mu"),
        ("olmadımı", "olmadı_mı"),
        ("gittimi", "gitti_mi"),
        ("baktınmı", "baktın_mı"),
        ("gördünmü", "gördün_mü"),
        ("aldınmı", "aldın_mı"),
        ("yaptınmı", "yaptın_mı"),
        ("anladınmı", "anladın_mı"),
        ("duydunmu", "duydun_mu"),
        ("onbirinci", "on_birinci"),
        // 1c. Universal 24 substring multi-char question-clitic splitters (`biliyormusun` -> `biliyor musun`, `alabilirmiyim` -> `alabilir miyim` across ALL Turkish verbs/nouns!)
        ("mısın", "_mısın"),
        ("misin", "_misin"),
        ("musun", "_musun"),
        ("müsün", "_müsün"),
        ("mısınız", "_mısınız"),
        ("misiniz", "_misiniz"),
        ("musunuz", "_musunuz"),
        ("müsünüz", "_müsünüz"),
        ("mıyım", "_mıyım"),
        ("miyim", "_miyim"),
        ("muyum", "_muyum"),
        ("müyüm", "_müyüm"),
        ("mıyız", "_mıyız"),
        ("miyiz", "_miyiz"),
        ("muyuz", "_muyuz"),
        ("müyüz", "_müyüz"),
        ("mıydı", "_mıydı"),
        ("miydi", "_miydi"),
        ("muydu", "_muydu"),
        ("müydü", "_müydü"),
        ("mıdır", "_mıdır"),
        ("midir", "_midir"),
        ("mudur", "_mudur"),
        ("müdür", "_müdür"),
        // 2. High-frequency fossilized Turkish lexical misspellings
        ("alanen", "alenen"),
        ("yalnış", "yanlış"),
        ("yanlız", "yalnız"),
        ("herkez", "herkes"),
        ("orjinal", "orijinal"),
        ("şarz", "şarj"),
        ("süpriz", "sürpriz"),
        ("insiyatif", "inisiyatif"),
        ("muhattap", "muhatap"),
        ("entellektüel", "entelektüel"),
        ("antreman", "antrenman"),
        ("gardolap", "gardırop"),
        ("eşortman", "eşofman"),
        ("kiprik", "kirpik"),
        ("kirbit", "kibrit"),
        ("şöför", "şoför"),
        ("egzos", "egzoz"),
        ("egzost", "egzoz"),
        ("tesbit", "tespit"),
        ("tastik", "tasdik"),
        ("müsayit", "müsait"),
        ("mütahit", "müteahhit"),
        ("müteahit", "müteahhit"),
        ("taahüt", "taahhüt"),
        ("teşebbüz", "teşebbüs"),
        ("tenefüs", "teneffüs"),
        ("vejeteryan", "vejetaryen"),
        ("stajer", "stajyer"),
        ("kolleksiyon", "koleksiyon"),
        ("karekter", "karakter"),
        ("komser", "komiser"),
        ("laboratuar", "laboratuvar"),
        ("konservatuar", "konservatuvar"),
        ("repertuar", "repertuvar"),
        ("aşşağı", "aşağı"),
        ("meraba", "merhaba"),
        ("deil", "değil"),
        ("diil", "değil"),
        ("meyva", "meyve"),
        ("mataryel", "materyal"),
        ("doküman", "doküman"),
        ("döküman", "doküman"),
        ("proğram", "program"),
        ("pardesü", "pardösü"),
        ("poaça", "poğaça"),
        ("pohaça", "poğaça"),
        ("maydonoz", "maydanoz"),
        ("sarmısak", "sarımsak"),
        ("karnıbahar", "karnabahar"),
        ("kurdela", "kurdele"),
        ("ataç", "ataş"),
        ("traş", "tıraş"),
        ("klavuz", "kılavuz"),
        ("klüp", "kulüp"),
        ("kravat", "kravat"),
        ("kıravat", "kravat"),
        ("grup", "grup"),
        ("fiat", "fiyat"),
        ("seyehat", "seyahat"),
        ("hastahane", "hastane"),
        ("postahane", "postane"),
        ("eczaane", "eczane"),
        ("dersane", "dershane"),
        ("antipatik", "antipatik"),
        ("profesör", "profesör"),
        ("profösör", "profesör"),
        ("parelel", "paralel"),
        ("parlemento", "parlamento"),
        ("menapoz", "menopoz"),
        ("metod", "metot"),
        ("standart", "standart"),
        ("standard", "standart"),
        ("espiri", "espri"),
        ("espirili", "esprili"),
        ("afaroz", "aforoz"),
        ("acenta", "acente"),
        ("adele", "adale"),
        ("afilli", "afili"),
        ("ahpap", "ahbap"),
        ("akord", "akort"),
        ("aksesuar", "aksesuar"),
        ("alerji", "alerji"),
        ("allerji", "alerji"),
        ("aliminyum", "alüminyum"),
        ("alüminyum", "alüminyum"),
        ("ambalaj", "ambalaj"),
        ("amfi", "amfi"),
        ("anfi", "amfi"),
        ("antoloji", "antoloji"),
        ("aperatif", "aperitif"),
        ("aparatif", "aperitif"),
        ("arabesk", "arabesk"),
        ("araf", "araf"),
        ("arefe", "arife"),
        ("artiz", "artist"),
        ("asfalt", "asfalt"),
        ("asvalt", "asfalt"),
        ("ataşe", "ataşe"),
        ("ateşe", "ataşe"),
        ("atölye", "atölye"),
        ("avukat", "avukat"),
        ("avkat", "avukat"),
        ("baya", "bayağı"),
        ("bilimum", "bilumum"),
        ("bilader", "birader"),
        ("bisküüt", "bisküvi"),
        ("büsküvi", "bisküvi"),
        ("civa", "cıva"),
        ("cambaz", "cambaz"),
        ("canbaz", "cambaz"),
        ("cımhuriyet", "cumhuriyet"),
        ("çünki", "çünkü"),
        ("çünku", "çünkü"),
        ("dakka", "dakika"),
        ("dekarasyon", "dekorasyon"),
        ("deodarant", "deodorant"),
        ("detay", "detay"),
        ("dinazor", "dinozor"),
        ("distribütör", "distribütör"),
        ("distiribütör", "distribütör"),
        ("doğalgaz", "doğal_gaz"),
        ("döküm", "döküm"),
        ("entegre", "entegre"),
        ("erozyon", "erozyon"),
        ("erezyon", "erozyon"),
        ("esortman", "eşofman"),
        ("farketmez", "fark_etmez"),
        ("fasülye", "fasulye"),
        ("florasan", "floresan"),
        ("gardrop", "gardırop"),
        ("gaste", "gazete"),
        ("gökdelen", "gökdelen"),
        ("gözlem", "gözlem"),
        ("güllaç", "güllaç"),
        ("hafriyat", "hafriyat"),
        ("harfiyat", "hafriyat"),
        ("halisünasyon", "halüsinasyon"),
        ("hammadde", "ham_madde"),
        ("hapşuruk", "hapşırık"),
        ("hristiyan", "Hristiyan"),
        ("hıristiyan", "Hristiyan"),
        ("Hıristiyan", "Hristiyan"),
        ("hoşaf", "hoşaf"),
        ("idda", "iddia"),
        ("iddaa", "iddia"),
        ("illüzyon", "illüzyon"),
        ("ilüzyon", "illüzyon"),
        ("inkilap", "inkılap"),
        ("inziva", "inziva"),
        ("iskonto", "iskonto"),
        ("ıskonto", "iskonto"),
        ("istibarat", "istihbarat"),
        ("itibariyle", "itibarıyla"),
        ("izah", "izah"),
        ("jelatin", "jelatin"),
        ("jilet", "jilet"),
        ("jüri", "jüri"),
        ("kafeterya", "kafeterya"),
        ("kalorifer", "kalorifer"),
        ("kalörifer", "kalorifer"),
        ("kamuflaj", "kamuflaj"),
        ("kanepe", "kanepe"),
        ("kanape", "kanepe"),
        ("kaparo", "kapora"),
        ("karakol", "karakol"),
        ("karoser", "karoser"),
        ("katalog", "katalog"),
        ("katalok", "katalog"),
        ("katolog", "katalog"),
        ("kavun", "kavun"),
        ("zerafet", "zarafet"),
        ("zımbırtı", "zımbırtı"),
        // 3. Spoken / informal verbal contractions -> formal standard Turkish
        ("gidicem", "gideceğim"),
        ("gelicem", "geleceğim"),
        ("yapıcam", "yapacağım"),
        ("alıcam", "alacağım"),
        ("bakıcam", "bakacağım"),
        ("vericem", "vereceğim"),
        ("söylicem", "söyleyeceğim"),
        ("başlıcam", "başlayacağım"),
        ("icem", "eceğim"),
        ("ıcam", "acağım"),
        ("icam", "acağım"),
        ("ucam", "acağım"),
        ("ücem", "eceğim"),
        ("iyom", "iyorum"),
        ("ıyom", "ıyorum"),
        ("uyom", "uyorum"),
        ("üyom", "üyorum"),
        ("iyo", "iyor"),
        ("ıyo", "ıyor"),
        ("uyo", "uyor"),
        ("üyo", "üyor"),
        ("miyecek", "meyecek"),
        ("mıyacak", "mayacak"),
        ("miyeceğ", "meyeceğ"),
        ("mıyacağ", "mayacağ"),
        ("liyacak", "layacak"),
        ("liyecek", "leyecek"),
        ("lıyacak", "layacak"),
        ("miyo", "miyor"),
        ("mıyo", "mıyor"),
        // 4. Common Capitalized Deasciification shortcuts
        ("turkce", "Türkçe"),
        ("turkiye", "Türkiye"),
        ("Turkiye", "Türkiye"),
        ("TÜRKIYE", "TÜRKİYE"),
        ("istanbul", "İstanbul"),
        ("ISTANBUL", "İSTANBUL"),
        ("izmir", "İzmir"),
        ("ankara", "Ankara"),
        // 5. Turkish morphophonemic softening / assimilation / vowel-drop subword repairs
        ("ağızı", "ağzı"),
        ("burunu", "burnu"),
        ("karını", "karnı"),
        ("oğulu", "oğlu"),
        ("beyini", "beyni"),
        ("göğüsü", "göğsü"),
        ("omuzu", "omzu"),
        ("alını", "alnı"),
        ("boyunu", "boynu"),
        ("kitapı", "kitabı"),
        ("sokakı", "sokaktan"),
        ("kda", "kta"),
        ("kdan", "ktan"),
        ("kde", "kte"),
        ("kden", "kten"),
        ("pda", "pta"),
        ("pdan", "ptan"),
        ("pde", "pte"),
        ("pden", "pten"),
        ("çda", "çta"),
        ("çdan", "çtan"),
        ("çde", "çte"),
        ("çden", "çten"),
        ("şda", "şta"),
        ("şdan", "ştan"),
        ("şde", "şte"),
        ("şden", "şten"),
        ("fda", "fta"),
        ("fdan", "ftan"),
        ("fde", "fte"),
        ("fden", "ften"),
        ("hda", "hta"),
        ("hdan", "htan"),
        ("hde", "hte"),
        ("hden", "hten"),
        ("sda", "sta"),
        ("sdan", "stan"),
        ("sde", "ste"),
        ("sden", "sten"),
        ("tda", "tta"),
        ("tdan", "ttan"),
        ("tde", "tte"),
        ("tden", "tten"),
        ("ukca", "ukça"),
        ("ükce", "ükçe"),
        ("akca", "akça"),
        ("ekce", "ekçe"),
        ("aşca", "aşça"),
        ("eşce", "eşçe"),
        ("ışca", "ışça"),
        ("işce", "işçe"),
        ("uşca", "uşça"),
        ("üşce", "üşçe"),
        ("şdi", "şti"),
        ("şdı", "ştı"),
        ("şdu", "ştu"),
        ("şdü", "ştü"),
        ("kdı", "ktı"),
        ("kdi", "kti"),
        ("kdu", "ktu"),
        ("kdü", "ktü"),
        ("pdı", "ptı"),
        ("pdi", "pti"),
        ("pdu", "ptu"),
        ("pdü", "ptü"),
        ("çdı", "çtı"),
        ("çdi", "çti"),
        ("tdı", "ttı"),
        ("tdi", "tti"),
        ("kitablar", "kitaplar"),
        ("ağzlar", "ağızlar"),
        ("programlma", "programlama"),
        ("farketmek", "fark_etmek"),
        ("farketti", "fark_etti"),
        ("terketmek", "terk_etmek"),
        ("terketti", "terk_etti"),
        ("arzetmek", "arz_etmek"),
        ("arzetti", "arz_etti"),
        ("sarfetmek", "sarf_etmek"),
        ("sarfetti", "sarf_etti"),
        ("aktrist", "aktris"),
        ("akibet", "akıbet"),
        ("ambülans", "ambulans"),
    ]
}

fn main() {
    let t_start = Instant::now();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let default_pack = {
        let local = manifest_dir.join("../../testdata/zemberek_lite.zmbk");
        if local.exists() {
            local
        } else {
            manifest_dir.join("../../../zemberek-rs/testdata/zemberek_lite.zmbk")
        }
    };
    let pack_path = std::env::var("ZEMBEREK_PACK_PATH")
        .map(std::path::PathBuf::from)
        .unwrap_or(default_pack);
    let pack_bytes = fs::read(&pack_path)
        .expect("failed to read zemberek_lite.zmbk — run ./tools/fetch_packs.sh first");
    let pack = ZmbkPack::parse(&pack_bytes, true).expect("invalid zmbk pack");
    let morph = TurkishMorphology::from_pack(&pack, MorphologyConfig::default())
        .expect("failed to load TurkishMorphology");

    println!(
        "[1/5] Loaded Zemberek 2026 Lexicon ({} items) & Materialized FST in {:.1} ms",
        morph.graph.item_count(),
        t_start.elapsed().as_secs_f64() * 1000.0
    );

    // Compute exact active masks from RPN condition bytecode
    let (active_attr_mask, _ppos_mask, _spos_mask) = compute_active_root_masks(&morph.fst);

    // Words we MUST NEVER emit into .dic (explicit misspellings / non-TDK run-ons / asciified Ext errors / archaic typo-collision stems)
    let forbidden_stems: FxHashSet<String> = [
        "yalnış", "yanlız", "herkez", "orjinal", "şarz", "süpriz", "herşey", "birşey",
        "hiçbirşey", "pekçok", "hertürlü", "hergün", "insiyatif", "muhattap", "entellektüel",
        "antreman", "gardolap", "eşortman", "kiprik", "kirbit", "şöför", "egzos", "egzost",
        "tesbit", "tastik", "müsayit", "mütahit", "müteahit", "taahüt", "teşebbüz", "tenefüs",
        "vejeteryan", "stajer", "kolleksiyon", "karekter", "komser", "laboratuar", "konservatuar",
        "repertuar", "aşşağı", "meraba", "deil", "diil",
        // Non-TDK run-ons & misspellings present in Zemberek's `non-tdk.dict` & REP table:
        "farket", "farked", "farketmek", "farketmez", "terket", "terked", "terketmek",
        "arzet", "arzed", "arzetmek", "sarfet", "sarfed", "sarfetmek", "altet", "alted", "altetmek",
        "haled", "başet", "başed", "başetmek", "haket", "haked", "haketmek",
        "sözet", "sözed", "sözetmek", "kabulet", "kabuled", "kabuletmek", "zaptet", "zapted", "zaptetmek",
        "boşver", "boşvermek", "hoşgel", "hoşgelmek", "hoşçakalmak", "sağolmak",
        "aktrist", "akibet", "ambülans", "döküman", "proğram", "pardesü", "ataç",
        "klüp", "traş", "klavuz", "kıravat", "meyva", "mataryel",
        "maydonoz", "sarmısak", "sarmısağ", "karnıbahar", "kaparo",
        "fasülye", "florasan", "gardrop", "gaste", "dinazor", "erezyon", "esortman",
        "halisünasyon", "harfiyat", "hapşuruk", "idda", "iddaa", "ilüzyon", "inkilap",
        "istibarat", "kalörifer", "kanape", "katalok", "katolog", "zerafet", "espiri",
        "afaroz", "acenta", "afilli", "ahpap", "akord", "allerji", "aliminyum", "anfi",
        "aperatif", "aparatif", "arefe", "artiz", "asvalt", "avkat", "bilimum", "bilader",
        "bisküüt", "büsküvi", "canbaz", "cımhuriyet", "çünki", "çünku", "dakka",
        "dekarasyon", "deodarant", "distiribütör", "hastahane", "postahane", "eczaane", "dersane",
        "profösör", "parelel", "parlemento", "menapoz", "kurdela", "adele", "alanen",
        "doğalgaz", "hammadde", "ardarda", "peşpeşe", "peşpeşel", "peşpeşele", "başbaşa", "yanyana", "içiçe",
        "birara", "birarada", "biraraya", "yanısıra", "hoşçakal", "hoşgeldin", "hoşgeldiniz", "sağol", "sağolun",
        "haftasonu", "haftason", "haftaiçi", "haftaiç", "katmadeğer", "elyazması", "elyazmaları", "elyazma",
        "herzaman", "üstüste", "sıradışı", "yurtiçi", "yurtiç", "yurtdışı", "yurtdış", "iyiniyet", "önsöz",
        "onbirinci", "onbir", "onbirin", "onbiraylık", "onbiraylığ", "şuan", "şuanda",
        "herneyse", "buarada", "birsürü", "tabiki", "hemde", "yinede", "enazından", "birşekilde", "heryer", "biryer",
        // Strict ASCII degradations found in Zemberek's `Ext` (`non-tdk.dict`) that mask real typos:
        "degişim", "cizik", "geciş", "geciştir", "geciştirmek", "kacak", "ödünc", "yığıt",
        "ıklım", "bız", "hur", "eşkiya", "gayrımenkul", "gayrımüslim", "gayrıresmi", "aşcıbaşı",
        "civa", "istakoz", "ıskonto", "regülator", "simulasyon", "transistor", "armatur",
        "küsürat", "konteynır", "tereya", "mode",
        // Spoken/dialectal contractions & typo-collision stems that mask high-frequency modern typos:
        "basari", "degiş", "gidicem", "gelicem", "yapıcam",
        "alıcam", "bakıcam", "vericem", "geliyom", "gidiyom", "yapıyom", "biliyom",
        "cel",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    // Non-inflecting 2-letter musical notes / letter names that would cause typo collisions (`*dülerle`) if given full noun paradigms
    let bare_only_2char_nouns: FxHashSet<&'static str> = [
        "dü", "re", "mi", "fa", "la", "si", "do", "be", "ce", "fe", "ge", "ğe", "he", "je", "ka",
        "ke", "le", "me", "pe", "ra", "se", "şe", "te", "ze",
    ]
    .into_iter()
    .collect();

    // Map lowercase words that have `InverseHarmony` in Zemberek (`kemal`, `hilal`, `celal`, `cemal`, `bilal`, `resul`, `betül`, `gönül`, `istiklal`, `alkol`, `kontrol`, `gol`, `saat`, `harf`, `kalp`)
    // so capitalized ProperNouns (`Kemal`, `Hilal`, etc.) inherit `InverseHarmony` even when `person-names.dict` omitted `[A:InverseHarmony]`!
    let mut inverse_harmony_lower: FxHashSet<String> = [
        "kemal", "hilal", "celal", "cemal", "bilal", "meral", "zülal", "şevval", "istiklal",
        "resul", "betül", "gönül", "hal", "hâl", "saat", "harf", "kalp", "gol", "alkol",
        "kontrol", "petrol", "sembol", "rol", "idol", "mentol", "protokol", "festival", "moral",
        "normal", "orijinal", "terminal", "materyal", "kardinal", "liberal", "radikal", "lokal",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for id in 0..(morph.graph.item_count() as u32) {
        let it = morph.graph.item(id);
        if it.root_attrs().contains(RootAttribute::InverseHarmony) {
            inverse_harmony_lower.insert(TurkishAlphabet::to_lower_tr(&it.lemma()));
        }
    }

    // Strictly vowel-dropping common nouns whose un-dropped stem must NOT take vowel-initial suffixes
    // (e.g. `burun` -> `burnu` is valid, `*burunu` must be rejected!)
    let strict_vowel_drop_lemmas: FxHashSet<&'static str> = [
        "ağız", "burun", "karın", "alın", "boyun", "göğüs", "omuz", "beyin", "oğul", "bağır",
    ]
    .into_iter()
    .collect();

    // Scan training corpora (strictly disjoint from held-out benchmarks!)
    let t_corp = Instant::now();
    let train_counts = scan_training_corpora();
    println!(
        "[2/5] Scanned disjoint training corpora: {} unique surface tokens in {:.2} s",
        train_counts.len(),
        t_corp.elapsed().as_secs_f64()
    );

    // Collect all stem transitions from StemTrieView
    let raw_transitions = collect_all_stem_transitions(&morph);
    println!("      Raw StemTrie transitions: {}", raw_transitions.len());

    // Allowed 2-letter/3-letter ALL-CAPS abbreviations (either frequent in train corpus or well-known TR acronyms)
    let known_short_abbrvs: FxHashSet<&'static str> = [
        "AB", "ABD", "AFAD", "AGİT", "AİHM", "AKM", "AKP", "ALES", "ANAP", "AOÇ", "AÖF", "ARGE",
        "ASELSAN", "ASKİ", "ASO", "AŞ", "ATA", "ATM", "ATO", "ATP", "ATV", "AVM", "AYM", "BAE",
        "BAĞKUR", "BDDK", "BDP", "BES", "BİK", "BİST", "BJK", "BKM", "BKZ", "BLD", "BM", "BOTAŞ",
        "BTK", "BÜ", "CHP", "CIA", "CMK", "Cumhurbaşkanlığı", "ÇYDD", "DİB", "DİSK", "DMİ", "DNA",
        "DOĞAKA", "DPT", "DSİ", "DSÖ", "DTP", "EBA", "EBK", "EGO", "EGM", "EKPSS", "EMEP", "EPDK",
        "AB", "EÜ", "FB", "FBI", "FED", "FETÖ", "FIFA", "FİFA", "GAP", "GATA", "GDO", "GS",
        "GSM", "GSYH", "GÜ", "HABERTÜRK", "HDP", "HGS", "HSK", "HSYK", "THY", "İBB", "İDO",
        "İETT", "İHD", "İHH", "İMK", "İMKB", "İng", "İSO", "İŞKUR", "İSKİ", "İTO", "İTÜ", "İYİ",
        "JİTEM", "KHK", "KİK", "KİT", "KKTC", "KOBİ", "KOSGEB", "KPDS", "KPSS", "KTÜ", "KVKK",
        "KYK", "LGS", "LÖSEV", "MAK", "MEB", "MGK", "MHP", "MİT", "MKE", "MKYK", "MSB", "MSÜ",
        "MTV", "MÜSİAD", "NATO", "NTV", "ODTÜ", "OECD", "OGM", "OHAL", "OKS", "ÖSYM", "ÖTV",
        "ÖZEL", "PKK", "PFDK", "PTT", "ArGe", "REKABET", "ROKETSAN", "RTÜK", "TBMM", "TC", "TCDD",
        "TCMB", "TCK", "TDK", "TEB", "TEDAŞ", "TEFE", "TEKNOFEST", "TEMA", "TEOG", "TESK", "TFF",
        "TGK", "THK", "THY", "TİB", "TİKA", "TİM", "TİP", "TJK", "TL", "TMMOB", "TMO", "TMSF",
        "TOBB", "TOGG", "TOKİ", "TRT", "TSİ", "TSK", "TSE", "TTB", "TTK", "TUSAŞ", "TÜBA", "TÜBİTAK",
        "TÜFE", "TÜİK", "TÜPRAŞ", "TÜRKSAT", "TÜSEB", "TÜSİAD", "TÜVTÜRK", "TV", "UEFA", "UNESCO",
        "UNICEF", "UNRWA", "UYAP", "ÜFE", "ÜNİVERSİTESİ", "VAKIFBANK", "VB", "VD", "VS", "Yargıtay", "YDS",
        "YKS", "YÖK", "YSK", "YTÜ", "YY", "MAPEG", "TİHEK", "SPK", "KS",
        "DMM", "MESEM", "JASAT", "HAVELSAN", "BAYKAR", "ABB", "İZBAN", "MARMARAY", "DW", "BMW",
    ]
    .into_iter()
    .collect();

    // Common English stopwords / ordinary words present in `proper-from-corpus.dict` or movie/brand titles that must NOT be added as Turkish proper nouns
    let english_proper_blocklist: FxHashSet<&'static str> = [
        "the", "new", "world", "news", "show", "my", "all", "one", "in", "to", "me", "up",
        "air", "red", "white", "west", "down", "next", "watch", "power", "quick", "will", "wall",
        "web", "now", "how", "who", "why", "what", "when", "where", "with", "from", "this", "that",
        "have", "your", "just", "like", "time", "good", "more", "make", "only", "over", "take",
        "year", "some", "into", "back", "work", "well", "play", "game", "live", "love", "life",
        "home", "page", "free", "view", "open", "city", "high", "best", "team", "club", "star",
        "gold", "black", "blue", "green", "house", "night", "light", "right", "left", "long",
        "full", "real", "true", "dark", "hard", "fast", "last", "main", "line", "part", "case",
        "week", "point", "group", "state", "force", "order", "local", "model", "press", "media",
        "video", "music", "movie", "quote", "bi", "ks", "dd", "off",
        "man", "men", "big", "you", "law", "cat", "dog", "boy", "girl", "old", "bad", "hot",
        "top", "sun", "sky", "sea", "war", "art", "car", "day", "way", "out", "get", "set",
        "put", "run", "see", "end", "use", "try", "ask", "and", "for", "not", "are",
        "but", "his", "her", "its", "our", "may", "new", "young", "south", "north", "east",
        "am", "is", "be", "do", "no", "so", "we", "he", "us", "it", "at", "on", "by", "or", "as",
        "if", "of", "amk", "aq", "amq", "oç", "hasiktir", "hassiktir", "siktir", "sikik", "siker",
        "ssik",
    ]
    .into_iter()
    .collect();

    // Valid TDK vowel-dropping / glottal legal `-etmek` compound verbs that carry `Ext` in Zemberek
    let allowed_ext_etmek_verbs: FxHashSet<&'static str> = [
        "rehnetmek", "celbetmek", "haczetmek", "defetmek", "menetmek", "katetmek", "vadetmek",
        "atfetmek", "feshetmek", "gasbetmek", "dercetmek", "nezretmek", "refetmek",
    ]
    .into_iter()
    .collect();

    // Lever 3: Load 0-frequency 1-edit typo-collision "ghost stems" mined across 1.61B formal words (`7_zero_freq_ghost_collisions.tsv`)
    let mut zero_freq_ghost_ext_lemmas: FxHashSet<String> = FxHashSet::default();
    let mut zero_freq_ghost_common_lemmas: FxHashSet<String> = [
        "uluşmak", "esirmek", "dolunmak", "fak", "ergi",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let ghost_tsv = resolve_corpus_root().join("lexicon_mining/7_zero_freq_ghost_collisions.tsv");
    if ghost_tsv.is_file() {
        if let Ok(txt) = fs::read_to_string(&ghost_tsv) {
            for line in txt.lines() {
                let mut cols = line.split('\t');
                let Some(_rstr) = cols.next() else { continue };
                let Some(lem) = cols.next() else { continue };
                let Some(_pos) = cols.next() else { continue };
                let is_ext = cols.next() == Some("true");
                let fseen: u64 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(99);
                let _nb = cols.next();
                let nb_freq: u64 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                if fseen <= 1 {
                    if is_ext {
                        zero_freq_ghost_ext_lemmas.insert(lem.to_string());
                    } else if nb_freq >= 50_000 && lem != "havil" {
                        zero_freq_ghost_common_lemmas.insert(lem.to_string());
                    }
                }
            }
        }
    }

    // Pre-2005 TDK circumflex lemmas (`tdk-obsolete.dict`) whose circumflexes were dropped in modern TDK
    // (`sozluk.gov.tr`): keep 100% VALID across all inflections, but mark `NOSUGGEST` so typo suggestions
    // always prefer modern circumflex-free spellings (`ciddi`, `reklam`, `klasik`, `adlidir`, `siyasi`)!
    let tdk_obsolete_circumflex_lemmas: FxHashSet<&'static str> = [
        "Allahüâlem", "Aramîce", "Azerîce", "Babıâli", "Celâlî", "Eflâk",
        "Flâmanca", "Guatemalâlı", "Hamî", "Mevlevîhane", "Musevî", "Nasranî",
        "Nusayrî", "Sünnî", "Süryanîce", "abadî", "abanî", "abidevî",
        "acemkürdî", "adalî", "ahlâtıerbaa", "aklî", "alelâcayip", "alelâde",
        "alelâdelik", "alenî", "aleykümselâm", "anîde", "aslî", "aşarî",
        "bayatîaraban", "bayatîbuselik", "bağdadî", "bedevî", "bedihî", "bektaşîkavuğu",
        "belâ", "belâgat", "berrî", "beyzî", "bismillâh", "bîçare",
        "celâdet", "celâl", "celâllenmek", "cismanî", "cühelâ", "ekselâns",
        "evlâ", "evlâdiyelik", "evlâdüıyal", "evlât", "ezanî", "fahrî",
        "fanilâ", "farazî", "fağfurî", "fedaî", "fellâh", "felâh",
        "felâket", "felâketzede", "fenafillâh", "ferahî", "fevkalâde", "fevkanî",
        "fevrî", "filotillâ", "filâman", "filântrop", "filâriz", "filârmoni",
        "filârmonik", "firarî", "fisebilillâh", "fizikî", "flâma", "flâmangiller",
        "flâmingo", "flândra", "flânel", "flâvta", "flâş", "flâşör",
        "fulâr", "fuzulî", "fülûs", "fındıkî", "fıtrî", "galvanoplâsti",
        "galâksi", "garamî", "garbî", "garpkârî", "gastrulâ", "gayriahlâkî",
        "gayriciddî", "gayriihtiyarî", "gayriinsanî", "gayriiradî", "gayrikanunî", "gayrinizamî",
        "gayrisıhhî", "gayritabiî", "gayrişahsî", "gerillâ", "gilâburu", "glâdyatör",
        "glâse", "glâsyolog", "glâsyoloji", "glâyöl", "gulyabanî", "gulâş",
        "güllâbi", "güllâç", "gümüşî", "hakikî", "halkavî", "halâs",
        "halâskâr", "halâvet", "hamasî", "harabatî", "harekî", "harikulâde",
        "hasbetenlillâh", "hasbî", "hasbıhâl", "havarî", "havaî", "haydarî",
        "hayvanî", "hazarî", "helezonî", "helâ", "helâk", "helâl",
        "helâlleşmek", "helâlzade", "hendesî", "hercaî", "hesabî", "heyelân",
        "heyulâ", "hicrî", "hilâf", "hilâfet", "hilâl", "horasanî",
        "hulâsa", "hulâsaten", "hususî", "hâdisat", "hâdise", "hâsıla",
        "hâsılat", "hâsılı", "hâsılıkelâm", "hükmî", "hüseynî", "hüsnütelâkki",
        "hırpanî", "ibdaî", "iblâğ", "idadî", "idarî", "iflâh",
        "iflâs", "ihlâl", "ihlâs", "ihtilâf", "ihtilâl", "ihtilâm",
        "ihtilâs", "ihtilât", "ihtilâç", "ihtiyarî", "ihtiyatî", "ihzarî",
        "illâ", "illâki", "illâllah", "iltihabî", "iltisakî", "iltizamî",
        "ilâ", "ilâh", "ilâhe", "ilâhiyat", "ilâhî", "ilâm",
        "ilân", "ilânen", "ilânıaşk", "ilâve", "ilâveten", "ilâç",
        "imalât", "imalâthane", "imlâ", "indifaî", "indî", "infilâk",
        "inhilâl", "inkılâp", "insirafî", "insiyakî", "intanî", "inzibatî",
        "iptidaî", "iptilâ", "iradî", "irticaî", "iskalârya", "iskarpelâ",
        "istidlâl", "istihlâk", "istiklâl", "istilâ", "istimlâk", "istisnaî",
        "itibarî", "itilâ", "itilâf", "itlâf", "izafî", "izmihlâl",
        "izolâsyon", "izolâtör", "içtimaî", "kalevî", "kalubelâ", "kamuflâj",
        "kandelâ", "kanunuesasî", "kanunî", "kapelâ", "kapitülâsyon", "karakuşî",
        "karalâhana", "karamelâ", "kastî", "katî", "kavelâ", "kekâ",
        "kelâm", "kelâmıkibar", "kemanî", "kiklâ", "kimyevî", "kimyonî",
        "kitabî", "kloroplâst", "klâkson", "klân", "klâpa", "klâs",
        "klâsik", "klâsisizm", "klâsman", "klâsör", "klâvsen", "klâvye",
        "kolâj", "kompilâsyon", "kontrgerillâ", "kontrplâk", "korelâsyon", "kromoplâst",
        "kurşunî", "kutsî", "kuzgunî", "küheylân", "küllî", "külâh",
        "kürdî", "kürevî", "kılâde", "kırmızılâhana", "kısmî", "kıyasî",
        "lafzî", "lahurî", "lahutî", "laubalî", "leylâk", "leylâkî",
        "leylî", "limonî", "lökoplâst", "maddî", "maderşahî", "mahlâs",
        "mahrutî", "mahsulât", "makferlân", "malî", "mamulât", "manevî",
        "manipülâsyon", "manipülâtör", "manivelâ", "mantıkî", "marazî", "marmelât",
        "maî", "meblâğ", "mecazî", "meccanî", "medenî", "mehdî",
        "melâs", "merlânos", "meselâ", "meslekî", "mesnevî", "mevhibeiilâhiye",
        "mevlâ", "mevziî", "meçhulât", "meşrutî", "midevî", "milâdî",
        "milât", "mimarî", "mizahî", "modelâj", "modülâsyon", "morulâ",
        "muallâk", "muamelât", "mugalâta", "muhayyerkürdî", "mulâj", "musikâr",
        "mutallâka", "muğlâk", "mübalâğa", "mücellâ", "müddeiumumî", "mülkî",
        "müptelâ", "mütalâa", "müştemilât", "mıknatısî", "nazarî", "nebatî",
        "nebevî", "nefsanî", "neharî", "neoplâzma", "neuzübillâh", "nihaî",
        "nikelâj", "nisaî", "nispî", "nizamî", "nohudî", "nuranî",
        "oligoklâz", "ortoklâz", "otoklâv", "otoplâsti", "paralâks", "parlâmentarizm",
        "parlâmenter", "parlâmento", "parselâsyon", "patlıcanî", "pederşahî", "perukâr",
        "pilâki", "pilâv", "prostelâ", "protoplâzma", "pürmelâl", "pürtelâş",
        "rabbanî", "rahmanî", "rebiyülâhır", "reglân", "regülâtör", "reklâm",
        "riyazî", "rondelâ", "rubaî", "ruhanî", "ruhî", "rustaî",
        "rölâns", "rölânti", "rölâtif", "rölâtivist", "rölâtivite", "rölâtivizm",
        "salisilât", "salâ", "salâbet", "salâh", "salâhiyet", "salâhiyettar",
        "salât", "salâvat", "samanî", "santurî", "sathî", "sebkihindî",
        "sellemehüsselâm", "selâm", "selâmet", "selâmünaleyküm", "selâset", "selâtin",
        "semaî", "senevî", "seyelân", "siklâmen", "silâh", "silâhendaz",
        "silâhhane", "silâhlanmak", "silâhlık", "silâhsızlanmak", "silâhtar", "silâhçı",
        "silâhşor", "sincabî", "sirkülâsyon", "sitoplâzma", "siyahî", "siyasî",
        "skolâstik", "spekülâsyon", "spekülâtif", "spekülâtör", "stagflâsyon", "stalâgmit",
        "stalâktit", "sultanî", "sultanîbuselik", "sultanîhüzzam", "sultanîyegâh", "suzidilâra",
        "süflî", "sülâle", "sülûk", "sümbülî", "sütlâç", "sıhhî",
        "sıhrî", "sınaî", "tabelâ", "tadilât", "tafsilât", "tahsilât",
        "tahvilât", "takdiriilâhî", "talâk", "talâkat", "tamburî", "tarçınî",
        "tasavvufî", "tebeddülât", "tecrübî", "tedafüî", "tellâk", "tellâl",
        "telâ", "telâffuz", "telâfi", "telâki", "telâkki", "telâlama",
        "telâtin", "telâş", "telâşlanmak", "telâşsız", "tenzilât", "terbiyevî",
        "termoplâst", "teşkilât", "teşkilâtlanmak", "teşriî", "tilâvet", "tonilâto",
        "tufeylî", "tulânî", "tâbiiyet", "tıbbî", "udî", "ufkî",
        "uhrevî", "ukalâ", "ulvî", "usturlâp", "uzvî", "vahşî",
        "vantilâtör", "vatanî", "vaveylâ", "velhâsıl", "velhâsılıkelâm", "velâdet",
        "velâyet", "velâyetname", "vesselâm", "vicdanî", "viglâ", "villâ",
        "vilâdî", "vilâyet", "volân", "vükelâ", "yabanî", "yayınispî",
        "yevmî", "zamkıarabî", "zarurî", "zatıâlileri", "zatıâliniz", "zebanî",
        "zebellâ", "zeytunî", "zimmî", "ziraî", "zuhurî", "zülâl",
        "zümrüdî", "zımnî", "ömrübillâh", "örfî", "ülûhiyet", "ümmî",
        "üryanî", "üstüvanî", "İbranîce", "İslâvca", "ırkî", "ıstırarî",
        "ıtrî", "şakulî", "şalakî", "şarabî", "şarkî", "şeddadî",
        "şehevî", "şehlâ", "şehvanî", "şelâle", "şerî", "şeyhülislâm",
        "şeytanî", "şifahî",
    ]
    .into_iter()
    .collect();

    // Map each stem string -> set of ParadigmKeys (and track synthetic ALL-CAPS `İ*` + ghost + Vulgar + obsolete circumflex stems for NOSUGGEST)
    let mut stem_to_paradigms: BTreeMap<String, Vec<ParadigmKey>> = BTreeMap::new();
    let mut paradigm_stems_count: FxHashMap<ParadigmKey, usize> = FxHashMap::default();
    let mut all_caps_nosuggest: FxHashSet<String> = FxHashSet::default();
    let mut vulgar_stems: FxHashSet<String> = FxHashSet::default();
    let mut clean_stems: FxHashSet<String> = FxHashSet::default();
    let mut suggestible_stems: FxHashSet<String> = FxHashSet::default();
    let mut obsolete_circ_stems: FxHashSet<String> = FxHashSet::default();

    let noun_abs_top = morph
        .graph
        .bridge
        .root_abstract_state(zemberek_pack::stem_trie::root_slot::NOUN_S);

    for (raw_surf, target) in &raw_transitions {
        let item = morph.graph.item(target.item_id());
        let ppos = item.primary_pos();
        let spos = item.secondary_pos();
        let rattrs = item.root_attrs();

        if matches!(ppos, PrimaryPos::Punctuation | PrimaryPos::Unknown) {
            continue;
        }
        if matches!(
            spos,
            SecondaryPos::Email
                | SecondaryPos::Url
                | SecondaryPos::Mention
                | SecondaryPos::HashTag
                | SecondaryPos::Emoticon
        ) {
            continue;
        }
        // NOTE: Do NOT skip `RootAttribute::Dummy`! All 928 `Dummy` items in Zemberek are `CompoundP3sgRoot` bound stems
        // (`gözyaş`, `ipuç`, `işbirlik`, `havaalan`, `havaliman`, `başkanvekil`, `üzer`, `malvarlık`, `atasöz`, etc.)
        // guarded by `CannotTerminate` -> `FLAG_NEEDAFFIX`!
        if rattrs.contains(RootAttribute::Informal)
            || rattrs.contains(RootAttribute::Runtime)
            || rattrs.contains(RootAttribute::Unknown)
        {
            continue;
        }
        if !is_valid_tr_stem_chars(raw_surf) {
            continue;
        }

        let lemma = item.lemma();
        let is_vulgar_item = rattrs.contains(RootAttribute::Vulgar)
            || item
                .reference_item_id()
                .is_some_and(|ref_id| morph.graph.item(ref_id).root_attrs().contains(RootAttribute::Vulgar))
            || matches!(
                lemma.as_ref(),
                "bokböceği" | "piç" | "kahpe" | "kahpelenmek" | "fahişe"
            );
        let is_obsolete_circ_lemma = tdk_obsolete_circumflex_lemmas.contains(lemma.as_ref());
        // Keep `Ext` words (needed for `ölçeklenebilir` and legal `Mevzuat` terms!), relying on `forbidden_stems` for archaic typo collisions.
        if strict_vowel_drop_lemmas.contains(lemma.as_ref())
            && !rattrs.contains(RootAttribute::LastVowelDrop)
        {
            // Skip duplicate non-dropping homonym for strict body-part/kinship vowel-drop nouns like `burun`
            continue;
        }

        let mat_state = target.mat_entry_state();

        if spos == SecondaryPos::Abbreviation || spos == SecondaryPos::RegularAbbreviation {
            let upper = TurkishAlphabet::to_upper_tr(&lemma);
            if upper.chars().count() < 2
                || english_proper_blocklist.contains(TurkishAlphabet::to_lower_tr(&upper).as_str())
                || matches!(
                    upper.as_str(),
                    "ISTANBUL" | "TÜRKIYE" | "IZMIR" | "İZMIR" | "ISLAM" | "IĞDIR" | "IŞID"
                        | "İŞID" | "AIHM" | "BIST" | "GSYIH" | "IMKB" | "IKSV" | "ITSO"
                        | "IDEF" | "IKDP" | "IHA"
                )
            {
                continue;
            }
            let freq = train_counts.get(&upper).copied().unwrap_or(0)
                + train_counts.get(&format!("{upper}'nin")).copied().unwrap_or(0)
                + train_counts.get(&format!("{upper}'ın")).copied().unwrap_or(0)
                + train_counts.get(&format!("{upper}'de")).copied().unwrap_or(0)
                + train_counts.get(&format!("{upper}'da")).copied().unwrap_or(0);
            if upper.chars().count() <= 3 && freq < 5 && !known_short_abbrvs.contains(upper.as_str())
            {
                continue;
            }
            // `apostrophe_mode = 3` for ALL-CAPS abbreviations (`SGK'lı`, `CHP'li`, `TL'lik`, `TOBB'dur` — TDK requires apostrophe before `-lı`/`-lık` on abbreviations, unlike word proper nouns!)
            let pkey = ParadigmKey {
                mat_entry_state: mat_state,
                root_attrs_masked: rattrs.0 & active_attr_mask,
                primary_pos: ppos as u8,
                secondary_pos: spos as u8,
                special_root_id: item.special_root_id(),
                root_surface_id: target.root_surface_id(),
                apostrophe_mode: 3,
            };
            let entry = stem_to_paradigms.entry(upper).or_default();
            if !entry.contains(&pkey) {
                entry.push(pkey);
                *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
            }
            continue;
        }

        if spos == SecondaryPos::ProperNoun {
            let cap_stem = if lemma.chars().next().is_some_and(char::is_uppercase)
                && raw_surf.chars().count() == lemma.chars().count()
            {
                // Preserve exact internal capitalization/circumflex of lemma (`AJet`, `Âdem`, `Türkiye`, `WhatsApp`)
                if *raw_surf == TurkishAlphabet::normalize_circumflex(&TurkishAlphabet::to_lower_tr(&lemma))
                {
                    lemma.to_string()
                } else {
                    TurkishAlphabet::capitalize_tr(raw_surf)
                }
            } else {
                TurkishAlphabet::capitalize_tr(raw_surf)
            };

            let low_proper = TurkishAlphabet::to_lower_tr(&cap_stem);
            if matches!(
                cap_stem.as_str(),
                "Istanbul" | "Islam" | "Islamic" | "Izmir" | "Iğdir" | "İzmır" | "TÜrkiye"
                    | "Türkİye" | "Türkıye" | "Turkiye" | "Beşıktaş" | "Dışışleri" | "Benım" | "Kadiköy"
                    | "Yenikapi" | "Hrıstiyan" | "Hırıstiyan" | "Hiristiyan" | "Cebıt" | "Emıtt"
                    | "Insıder" | "Internatıonal" | "Lınkedın" | "Mcıntyre" | "Reıdın" | "Shıeld"
                    | "Unıversıade" | "Tıkrit" | "Tıkriti" | "İşid" | "Işid" | "Ilk" | "Iki"
                    | "Valla" | "Sağol" | "Yaa" | "Yav" | "Eee" | "Ooo" | "Nerde" | "Nerden"
            ) || cap_stem.starts_with("Hıristiyan")
                || cap_stem.starts_with("Hrıstiyan")
                || cap_stem.starts_with("Hırıstiyan")
                || cap_stem.starts_with("Hiristiyan")
                || forbidden_stems.contains(&low_proper)
                || english_proper_blocklist.contains(low_proper.as_str())
            {
                continue;
            }

            let ms_meta = morph.graph.bridge.mat_state(mat_state);
            let cannot_term =
                (ms_meta.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
            if cannot_term {
                continue;
            }

            let lower_cap = TurkishAlphabet::normalize_circumflex(&low_proper);
            let mut clean_phono = ms_meta.phono_bits
                & !(PhoneticAttribute::ExpectsConsonant.bit()
                    | PhoneticAttribute::ExpectsVowel.bit()
                    | PhoneticAttribute::CannotTerminate.bit());
            let mut eff_rattrs = rattrs.0 & !RootAttribute::Voicing.bit();
            if inverse_harmony_lower.contains(&lower_cap) {
                eff_rattrs |= RootAttribute::InverseHarmony.bit();
                clean_phono = (clean_phono & !PhoneticAttribute::LastVowelBack.bit())
                    | PhoneticAttribute::LastVowelFrontal.bit();
            }
            let apos_mat = morph
                .graph
                .bridge
                .resolve_entry_state(ms_meta.abstract_state_id, clean_phono)
                .unwrap_or(mat_state);

            let pkey = ParadigmKey {
                mat_entry_state: apos_mat,
                root_attrs_masked: eff_rattrs & active_attr_mask,
                primary_pos: ppos as u8,
                secondary_pos: spos as u8,
                special_root_id: item.special_root_id(),
                root_surface_id: target.root_surface_id(),
                apostrophe_mode: 1,
            };
            let deriv_pkey = ParadigmKey {
                apostrophe_mode: 2,
                ..pkey
            };
            let noquote_noun_pkey = if rattrs.contains(RootAttribute::NoQuote) {
                morph
                    .graph
                    .bridge
                    .resolve_entry_state(noun_abs_top, clean_phono)
                    .map(|nq_ms| ParadigmKey {
                        mat_entry_state: nq_ms,
                        root_attrs_masked: (eff_rattrs & !RootAttribute::NoQuote.bit())
                            & active_attr_mask,
                        primary_pos: PrimaryPos::Noun as u8,
                        secondary_pos: SecondaryPos::None as u8,
                        special_root_id: 0,
                        root_surface_id: 0,
                        apostrophe_mode: 0,
                    })
            } else {
                None
            };

            // Emit both circumflex (`Şehitkâmil`, `Kâğıthane`, `Hakkâri`) and modern circumflex-free (`Şehitkamil`, `Kağıthane`, `Hakkari`) proper-noun variants!
            let mut prop_variants = vec![(cap_stem.clone(), is_obsolete_circ_lemma && TurkishAlphabet::contains_circumflex(&cap_stem))];
            let plain_cap = TurkishAlphabet::normalize_circumflex(&cap_stem);
            if plain_cap != cap_stem {
                prop_variants.push((plain_cap, false));
            }
            for (pv, pv_obsolete_circ) in prop_variants {
                if pv_obsolete_circ {
                    obsolete_circ_stems.insert(pv.clone());
                } else {
                    suggestible_stems.insert(pv.clone());
                }
                let entry = stem_to_paradigms.entry(pv.clone()).or_default();
                if !entry.contains(&pkey) {
                    entry.push(pkey);
                    *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
                }
                if !entry.contains(&deriv_pkey) {
                    entry.push(deriv_pkey);
                    *paradigm_stems_count.entry(deriv_pkey).or_insert(0) += 1;
                }
                if let Some(nq_pk) = noquote_noun_pkey {
                    if !entry.contains(&nq_pk) {
                        entry.push(nq_pk);
                        *paradigm_stems_count.entry(nq_pk).or_insert(0) += 1;
                    }
                }
                if pv.starts_with('İ') {
                    let all_caps = TurkishAlphabet::to_upper_tr(&pv);
                    if all_caps != pv {
                        all_caps_nosuggest.insert(all_caps.clone());
                        let entry_uc = stem_to_paradigms.entry(all_caps).or_default();
                        if !entry_uc.contains(&pkey) {
                            entry_uc.push(pkey);
                            *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
                        }
                        if let Some(nq_pk) = noquote_noun_pkey {
                            if !entry_uc.contains(&nq_pk) {
                                entry_uc.push(nq_pk);
                                *paradigm_stems_count.entry(nq_pk).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
            continue;
        }

        // Common lexical stem: strictly reject `q/w/x` so lowercase English prose is never accepted!
        if has_foreign_chars(raw_surf) {
            continue;
        }
        // Note: reject free non-TDK `"standard"` & `"metod"`, while keeping `CannotTerminate` softened bound `"standard"`/`"metod"` of `"standart"`/`"metot"` (`standardı`, `metodu`)!
        let ms_meta_common = morph.graph.bridge.mat_state(mat_state);
        let is_bound_stem = (ms_meta_common.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
        if (matches!(raw_surf.as_str(), "standard" | "metod") && !is_bound_stem)
            || raw_surf == "birgün"
            || raw_surf.starts_with("hristiyan")
            || raw_surf.starts_with("hıristiyan")
            || lemma.starts_with("hristiyan")
            || lemma.starts_with("hıristiyan")
            || forbidden_stems.contains(raw_surf)
            || forbidden_stems.contains(lemma.as_ref())
            || zero_freq_ghost_ext_lemmas.contains(lemma.as_ref())
            || (rattrs.contains(RootAttribute::Ext)
                && lemma.ends_with("etmek")
                && lemma.as_ref() != "haletmek"
                && !allowed_ext_etmek_verbs.contains(lemma.as_ref()))
        {
            continue;
        }
        // Historical verb `haletmek` ("tahttan indirmek"): accept bare citation form with `NOSUGGEST`
        // while keeping inflections like `*haletmedi` rejected so they suggest `halletmedi`!
        if lemma.as_ref() == "haletmek" {
            all_caps_nosuggest.insert("haletmek".to_string());
            stem_to_paradigms.entry("haletmek".to_string()).or_default();
            continue;
        }
        // Lever 3: Archaic/rare collision lemmas (`geçek` vs `gerçek`, `buru` vs `burun`, `baç` vs `baş`/`ballı`, plus 0-in-1.61B-words lemmas):
        // keep bare citation form (and core noun cases for `baç`) marked `NOSUGGEST` so intentional uses pass `spell()`
        // while unattested derivations (`*geçekleştirmeyen`, `*baçlısı`) never mask real typos!
        if matches!(lemma.as_ref(), "geçek" | "buru" | "baç")
            || zero_freq_ghost_common_lemmas.contains(lemma.as_ref())
        {
            if !is_bound_stem && raw_surf == lemma.as_ref() {
                all_caps_nosuggest.insert(raw_surf.clone());
                stem_to_paradigms.entry(raw_surf.clone()).or_default();
                if raw_surf == "baç" {
                    for bf in ["bacı", "baca", "baçta", "baçtan", "bacın", "baçlar"] {
                        all_caps_nosuggest.insert(bf.to_string());
                        stem_to_paradigms.entry(bf.to_string()).or_default();
                    }
                }
            }
            continue;
        }
        // Allow 1-char `"o"` (pronoun/det) and `"i"` (`imek` bound stem -> `idi`, `imiş`, `ise`, `iken` guarded by `NEEDAFFIX`!)
        let char_len = raw_surf.chars().count();
        if char_len == 1 && raw_surf != "o" && !(raw_surf == "i" && ppos == PrimaryPos::Verb) {
            continue;
        }
        // Precision guard on 2-letter nouns: musical notes / letter names (`dü`, `re`, `mi`, `fa`, `la`, `si`) stay bare-only so `*dülerle` is rejected, while real 2-letter Turkish words (`ad`, `an`, `ev`, `iş`, `mı/mi/mu/mü`, `bu`, `şu`, `ne`, `ol`, `et`) inflect normally!
        if char_len == 2 && ppos == PrimaryPos::Noun && bare_only_2char_nouns.contains(raw_surf.as_str()) {
            let ms_meta = morph.graph.bridge.mat_state(mat_state);
            let cannot_term = (ms_meta.phono_bits & PhoneticAttribute::CannotTerminate.bit()) != 0;
            if !cannot_term && train_counts.get(raw_surf).copied().unwrap_or(0) >= 15 {
                stem_to_paradigms.entry(raw_surf.clone()).or_default();
            }
            continue;
        }
        // Precision guard on 3-letter `Ext` stems: skip unattested obscure 3-letter stems (`cel`), keeping genuine TDK `ari` & `dren`
        if char_len == 3
            && rattrs.contains(RootAttribute::Ext)
            && raw_surf != "ari"
            && train_counts.get(raw_surf).copied().unwrap_or(0) < 20
        {
            continue;
        }

        let pkey = ParadigmKey {
            mat_entry_state: mat_state,
            root_attrs_masked: rattrs.0 & active_attr_mask,
            primary_pos: ppos as u8,
            secondary_pos: spos as u8,
            special_root_id: item.special_root_id(),
            root_surface_id: target.root_surface_id(),
            apostrophe_mode: 0,
        };

        // Add normal stem surface (`hükümet`, `imkan`, `ciddi`, `reklam`, `hala`, `kar`).
        {
            if is_vulgar_item {
                vulgar_stems.insert(raw_surf.clone());
            } else if matches!(raw_surf.as_str(), "ari" | "gayriresmi" | "halet") {
                clean_stems.insert(raw_surf.clone());
                all_caps_nosuggest.insert(raw_surf.clone());
            } else {
                clean_stems.insert(raw_surf.clone());
                suggestible_stems.insert(raw_surf.clone());
            }
            let entry = stem_to_paradigms.entry(raw_surf.clone()).or_default();
            if !entry.contains(&pkey) {
                entry.push(pkey);
                *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
            }
        }

        // ALSO emit circumflex-preserving stem if `lemma` has circumflex (`hâlâ`, `kâr`, `resmî`, `dâhil`, `kâğıt`/`kâğıd`, `rüzgâr`, `hikâye`, `imkân`, `mekân`, `dükkân`, `mahkûm`, `hükûmet`, `millî`, `askerî`, `hâkim`, `hâl`)!
        if let Some(circ_surf) = reapply_circumflex(&lemma, raw_surf) {
            if !forbidden_stems.contains(&circ_surf) {
                if is_vulgar_item {
                    vulgar_stems.insert(circ_surf.clone());
                } else {
                    clean_stems.insert(circ_surf.clone());
                    if is_obsolete_circ_lemma {
                        obsolete_circ_stems.insert(circ_surf.clone());
                    } else {
                        suggestible_stems.insert(circ_surf.clone());
                    }
                }
                let entry = stem_to_paradigms.entry(circ_surf).or_default();
                if !entry.contains(&pkey) {
                    entry.push(pkey);
                    *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
                }
            }
        }
    }

    // Sync `RootAttribute::Vulgar` + explicit profanity stems to Hunspell `NOSUGGEST`:
    // exact forms remain valid in `spell()` (no false red underlines), while neither bare stems
    // nor any 1-level / 2-level suffixed or consonant-softened inflections are ever suggested!
    let mut vulgar_nosuggest_count = 0usize;
    for vs in &vulgar_stems {
        if !clean_stems.contains(vs) {
            all_caps_nosuggest.insert(vs.clone());
            vulgar_nosuggest_count += 1;
        }
    }
    let mut obsolete_circ_nosuggest_count = 0usize;
    for os in &obsolete_circ_stems {
        if !suggestible_stems.contains(os) {
            all_caps_nosuggest.insert(os.clone());
            obsolete_circ_nosuggest_count += 1;
        }
    }
    println!(
        "  [Vulgarity & Circumflex Guard] Marked {} vulgar stems and {} pre-2005 obsolete TDK circumflex stems with NOSUGGEST",
        vulgar_nosuggest_count,
        obsolete_circ_nosuggest_count
    );

    // Add Capitalized Institutional P3sg Proper Heads (`Üniversitesi'nde`, `Belediyesi'nin`, `Cumhuriyeti'nin`, `Bakanlığı'nın`, etc.),
    // known public acronyms (`TSİ`, `DMM`, `MAPEG`, `TÜSEB`, `HMK`), and Numeral stems (ordinals + distributives + zero-padded clock)!
    add_institutional_and_numeric_proper_stems(
        &morph,
        active_attr_mask,
        &known_short_abbrvs,
        &mut stem_to_paradigms,
        &mut paradigm_stems_count,
        &mut all_caps_nosuggest,
    );

    // Add clean modern 2010-2026 Turkish lemmas & 1.61B-word leak-free mined proper/OOV tables
    add_modern_turkish_lemmas(
        &morph,
        active_attr_mask,
        &train_counts,
        &forbidden_stems,
        &english_proper_blocklist,
        &vulgar_stems,
        &mut stem_to_paradigms,
        &mut paradigm_stems_count,
        &mut all_caps_nosuggest,
    );

    println!(
        "[3/5] Extracted {} unique stems across {} exact FST paradigms",
        stem_to_paradigms.len(),
        paradigm_stems_count.len()
    );

    // Collect empirical suffix frequencies per ParadigmKey by analyzing formal + conversational training types!
    let t_emp = Instant::now();
    let mut suffix_mining_counts = train_counts.clone();
    let conv_counts = scan_conversational_suffix_corpora();
    let conv_types = conv_counts.len();
    for (k, v) in conv_counts {
        let e = suffix_mining_counts.entry(k).or_insert(0);
        *e = e.saturating_add(v);
    }
    let empirical_paradigm_suffixes = mine_empirical_suffixes(
        &morph,
        &suffix_mining_counts,
        &stem_to_paradigms,
        &paradigm_stems_count,
    );
    drop(suffix_mining_counts);
    println!(
        "      Mined empirical suffixes from formal + {} conversational types in {:.2} s",
        conv_types,
        t_emp.elapsed().as_secs_f64()
    );

    // Step 1B: Register missing live-TDK (`sozluk.gov.tr`) official circumflex stems as suggestible Tier-2 stems
    // (`ismî`, `cismî`, `zatî`, `ilahî`, `tâbii`, `hâki`, `telkâri`, `halükârda`, `halaskâr`).
    {
        let mut added_official_circ = 0usize;
        for (circ_w, donor_w) in [
            ("ismî", "ilmî"),
            ("cismî", "ilmî"),
            ("zatî", "zati"),
            ("ilahî", "ilahi"),
            ("tâbii", "tabii"),
            ("hâki", "haki"),
            ("telkâri", "telkari"),
            ("halükârda", "halükarda"),
            ("halaskâr", "halaskar"),
            ("hâletiruhiye", "haletiruhiye"),
        ] {
            if let Some(donor_pkeys) = stem_to_paradigms.get(donor_w).cloned() {
                all_caps_nosuggest.remove(circ_w);
                clean_stems.insert(circ_w.to_string());
                suggestible_stems.insert(circ_w.to_string());
                let dst = stem_to_paradigms.entry(circ_w.to_string()).or_default();
                for pk in donor_pkeys {
                    if !dst.contains(&pk) {
                        dst.push(pk);
                    }
                }
                added_official_circ += 1;
            }
        }
        println!(
            "      Registered {} missing live-TDK official circumflex stems",
            added_official_circ
        );
    }

    // Step 2: Register traditional / pre-reform Arabic & Persian nispet `-î` adjectives, classical/legal
    // circumflex loanwords, restored `tdk-obsolete.dict` entries, and multi-morpheme partial circumflex subsets
    // with `FLAG_NOSUGGEST` ("Accept Traditional, Suggest Modern" at +0 B C++ private heap).
    {
        let mut added_trad_circ = 0usize;
        let mut register_nosuggest_clone = |circ_w: &str, donor_w: &str| {
            if forbidden_stems.contains(circ_w) {
                return;
            }
            if let Some(donor_pkeys) = stem_to_paradigms.get(donor_w).cloned() {
                clean_stems.insert(circ_w.to_string());
                if !suggestible_stems.contains(circ_w) {
                    all_caps_nosuggest.insert(circ_w.to_string());
                }
                let dst = stem_to_paradigms.entry(circ_w.to_string()).or_default();
                for pk in donor_pkeys {
                    if !dst.contains(&pk) {
                        dst.push(pk);
                    }
                }
                added_trad_circ += 1;
            }
            // Also clone consonant-softened Voicing bound stem (`takip/takib -> tâkip/tâkib`, `malullük/malullüğ -> malûllük/malûllüğ`)!
            let mut d_chars: Vec<char> = donor_w.chars().collect();
            let mut c_chars: Vec<char> = circ_w.chars().collect();
            if d_chars.len() == c_chars.len() && d_chars.len() >= 3 {
                let soft_pair = match (*d_chars.last().unwrap(), *c_chars.last().unwrap()) {
                    ('p', 'p') => Some('b'),
                    ('ç', 'ç') => Some('c'),
                    ('t', 't') => Some('d'),
                    ('k', 'k') => Some('ğ'),
                    _ => None,
                };
                if let Some(sc) = soft_pair {
                    *d_chars.last_mut().unwrap() = sc;
                    *c_chars.last_mut().unwrap() = sc;
                    let donor_soft: String = d_chars.into_iter().collect();
                    let circ_soft: String = c_chars.into_iter().collect();
                    if let Some(soft_pkeys) = stem_to_paradigms.get(&donor_soft).cloned() {
                        let bound_only: Vec<ParadigmKey> = soft_pkeys
                            .into_iter()
                            .filter(|pk| {
                                (morph.graph.bridge.mat_state(pk.mat_entry_state).phono_bits
                                    & PhoneticAttribute::CannotTerminate.bit())
                                    != 0
                            })
                            .collect();
                        if !bound_only.is_empty() && !forbidden_stems.contains(&circ_soft) {
                            clean_stems.insert(circ_soft.clone());
                            if !suggestible_stems.contains(&circ_soft) {
                                all_caps_nosuggest.insert(circ_soft.clone());
                            }
                            let dst_s = stem_to_paradigms.entry(circ_soft).or_default();
                            for pk in bound_only {
                                if !dst_s.contains(&pk) {
                                    dst_s.push(pk);
                                }
                            }
                            added_trad_circ += 1;
                        }
                    }
                }
            }
        };

        // 2a. Missing Arabic/Persian nispet `-î` adjectives (strictly excluding native Turkish `-i` stems)
        for plain_adj in [
            "ciddi", "adli", "ailevi", "altuni", "amudi", "ananevi", "ani", "armudi",
            "arzani", "arızi", "asabi", "asgari", "asri", "ayni", "azami", "bahri",
            "barudi", "behimi", "beledi", "billuri", "cenubi", "cerrahi", "cevabi", "cevvi",
            "cezai", "cinai", "coğrafi", "cüzi", "dairevi", "davudi", "demevi", "deruni",
            "destani", "dünyevi", "ecnebi", "eflatuni", "efsanevi", "erguvani", "felsefi",
            "fiziki", "ahlaki", "harabi", "harbi", "insani", "iradi", "lisani", "mecburi",
            "menfi", "menkıbevi", "mucizevi", "münzevi", "padişahi", "rebabi", "reyhani",
            "samimi", "semavi", "suni", "tahmini", "zaviyevi", "çividi", "şeni",
            "gayrisafi", "safi", "cari", "baki",
        ] {
            if let Some(stem_no_i) = plain_adj.strip_suffix('i') {
                let circ_adj = format!("{stem_no_i}î");
                register_nosuggest_clone(&circ_adj, plain_adj);
            }
        }

        // 2b. Classical/legal Arabic & Persian loanwords + restored `tdk-obsolete.dict` + multi-circumflex partial subsets
        for (circ_w, donor_w) in [
            // Compound/multi-vowel nispet & partial subsets (note: twin-`â` `hâla`/`halâ` intentionally omitted so Chrome suggests `hala, hâlâ`)
            ("ahlâkî", "ahlaki"),
            ("ahlâki", "ahlaki"),
            ("gayriahlakî", "gayriahlaki"),
            ("gayriahlâki", "gayriahlaki"),
            ("pekâla", "pekala"),
            ("ilâhi", "ilahi"),
            ("miladî", "miladi"),
            ("milâdi", "miladi"),
            ("dahilî", "dahili"),
            ("dâhili", "dahili"),
            ("billûri", "billuri"),
            ("alâ", "âlâ"),
            ("kâfî", "kâfi"),
            // Restored `tdk-obsolete.dict` entries deleted from `master-dictionary.dict`
            ("selâm", "selam"),
            ("selâmet", "selamet"),
            ("selâset", "selaset"),
            ("selâmünaleyküm", "selamünaleyküm"),
            // Corpus-attested classical/legal/Mevzuat circumflex loanwords
            ("usûl", "usul"),
            ("ahlâk", "ahlak"),
            ("lâkin", "lakin"),
            ("velâkin", "velakin"),
            ("malûl", "malul"),
            ("malûllük", "malullük"),
            ("malûm", "malum"),
            ("mâlum", "malum"),
            ("lâyık", "layık"),
            ("plân", "plan"),
            ("plânlama", "planlama"),
            ("plânla", "planla"),
            ("mânâ", "mana"),
            ("mâna", "mana"),
            ("âyet", "ayet"),
            ("hattâ", "hatta"),
            ("zâten", "zaten"),
            ("dâvâ", "dava"),
            ("dâva", "dava"),
            ("icrâ", "icra"),
            ("tâkip", "takip"),
            ("tâlep", "talep"),
            ("alâka", "alaka"),
            ("alâkalı", "alakalı"),
            ("alâkasız", "alakasız"),
            ("beyân", "beyan"),
            ("cezâ", "ceza"),
            ("yâni", "yani"),
            ("duâ", "dua"),
            ("kânun", "kanun"),
            ("lâzım", "lazım"),
            ("lâik", "laik"),
            ("lâiklik", "laiklik"),
            ("kâtil", "katil"),
            ("kâdir", "kadir"),
            ("îman", "iman"),
            ("îmân", "iman"),
            ("bâkire", "bakire"),
            ("ifâde", "ifade"),
            ("tâyin", "tayin"),
            ("kâle", "kale"),
            ("ân", "an"),
            ("mâl", "mal"),
            ("âli", "ali"),
            // Classical/historical ProperNouns & ethnonym/language adjectives (`NOSUGGEST`)
            ("Kemâl", "Kemal"),
            ("Kemâlizm", "Kemalizm"),
            ("Allâh", "Allah"),
            ("Attilâ", "Attila"),
            ("Mevlânâ", "Mevlana"),
            ("Âli", "Ali"),
            ("Âdil", "Adil"),
            ("Buhârî", "Buhari"),
            ("Resûl", "Resul"),
            ("Resûlullah", "Resulullah"),
            ("Teâlâ", "Teala"),
            ("Babıâli", "Babıali"),
            ("Celâlî", "Celali"),
            ("Eflâk", "Eflak"),
            ("Hamî", "Hami"),
            ("Mevlevîhane", "Mevlevihane"),
            ("Aramîce", "Aramice"),
            ("Azerîce", "Azerice"),
            ("Flâmanca", "Flamanca"),
            ("Guatemalâlı", "Guatemalalı"),
            ("Süryanîce", "Süryanice"),
            ("İbranîce", "İbranice"),
            ("İslâvca", "İslavca"),
            ("İslâmî", "İslami"),
            ("İslamî", "İslami"),
        ] {
            register_nosuggest_clone(circ_w, donor_w);
        }

        // 2c. Bare-only classical particles & fixed glottal-circumflex forms (`NOSUGGEST`, 0 affixes)
        for bare_circ in [
            "yâ", "Yâ", "lâ", "Lâ", "fî", "ûd", "Ûd", "Allahüâlem", "Resûlü",
            "Kur'ân", "Kur'ân'da", "Kur'ân'dan", "Kur'ân'ın", "Kur'ân'a", "Kur'ân'ı",
        ] {
            clean_stems.insert(bare_circ.to_string());
            if !suggestible_stems.contains(bare_circ) {
                all_caps_nosuggest.insert(bare_circ.to_string());
            }
            stem_to_paradigms.entry(bare_circ.to_string()).or_default();
            added_trad_circ += 1;
        }
        // Mark obscure pre-reform `salâm` as NOSUGGEST if present so `selâm` typo tests never surface it
        if stem_to_paradigms.contains_key("salâm") {
            suggestible_stems.remove("salâm");
            all_caps_nosuggest.insert("salâm".to_string());
        }

        println!(
            "      Registered {} traditional/nispet/classical circumflex stem surfaces with NOSUGGEST",
            added_trad_circ
        );
    }

    // Enumerate & factor suffixes for all paradigms in parallel!
    let t_fac = Instant::now();
    let layer2_defs = build_candidate_layer2_blocks();
    let num_l2 = layer2_defs.len();
    // Flag ID allocation:
    // 1..=num_l2 : Layer 2 continuation flags
    // 180..      : Paradigm Layer 1 flags
    let l2_flag_start: u16 = 1;
    let p_flag_start: u16 = 180;

    let mut sorted_paradigms: Vec<ParadigmKey> = paradigm_stems_count.keys().copied().collect();
    sorted_paradigms.sort();

    struct RawFactoredParadigm {
        key: ParadigmKey,
        needs_affix: bool,
        sfx_lines: Vec<String>,
        covered_suffixes: usize,
    }

    let mut raw_paradigms: Vec<RawFactoredParadigm> = sorted_paradigms
        .par_iter()
        .map(|&pkey| {
            let needs_affix = if matches!(pkey.apostrophe_mode, 1 | 2 | 3) {
                false
            } else if pkey.primary_pos == PrimaryPos::Verb as u8
                && morph.graph.bridge.mat_state(pkey.mat_entry_state).abstract_state_id
                    == morph
                        .graph
                        .bridge
                        .root_abstract_state(zemberek_pack::stem_trie::root_slot::IMEK_ROOT_S)
            {
                // `imek` root `"i"` MUST require affix (`idi`, `imiş`, `ise`, `iken` valid; bare `"i"` rejected!)
                true
            } else {
                !can_terminate_bare(&morph, pkey)
            };

            let ppos = PrimaryPos::from_u8(pkey.primary_pos).unwrap_or(PrimaryPos::Noun);
            // Uncapped 2-morpheme core BFS + bounded 3-morpheme BFS, paired with automatic 2-fold L1+L2 FST BFS (5-6 morpheme horizon!)
            let mut valid_set = if pkey.apostrophe_mode == 1 || pkey.apostrophe_mode == 3 {
                enumerate_fst_suffixes(&morph, pkey, 3, 2, 18, 520)
            } else if pkey.apostrophe_mode == 2 {
                FxHashSet::default()
            } else {
                let mut base = enumerate_fst_suffixes(&morph, pkey, 2, 2, 18, 5_000);
                let d3_cap = if ppos == PrimaryPos::Verb { 620 } else { 500 };
                for s in enumerate_fst_suffixes(&morph, pkey, 3, 2, 18, d3_cap) {
                    base.insert(s);
                }
                base.retain(|s| {
                    !s.contains("gil")
                        && !s.contains("cene")
                        && !s.contains("cana")
                        && !s.contains("mtırak")
                });
                base
            };

            // Precision guard on Verbs: reject archaic 3sg Optative on `-abil/-ebil` (`*atlatabile`, `*kopyalayabile` — masks `-abilme`/`-abilen` typos!)
            if ppos == PrimaryPos::Verb {
                valid_set.retain(|s| !s.ends_with("abile") && !s.ends_with("ebile"));
            }

            // TDK precision filter on `apostrophe_mode == 1` (word proper nouns): strip `'cağız`, `'cık`, `'lı`, `'lık`, `'sız`, `'ca`, and denominal verbs (`'laş`, `'lan`)!
            // (`apostrophe_mode == 3` for ALL-CAPS abbreviations & numbers KEEPS `'lı`/`'lık`/`'sız`/`'cı`/`'ca` for `SGK'lı`, `CHP'li`, `TL'lik`, `0'lık`, while stripping denominal verbs `*'leşmek` & diminutives!)
            if pkey.apostrophe_mode == 1 {
                valid_set.retain(|s| !is_disallowed_apostrophe_derivation(s));
            } else if pkey.apostrophe_mode == 3 {
                valid_set.retain(|s| !is_disallowed_acronym_apostrophe_derivation(s));
            }

            // Merge all corpus-attested suffixes for this paradigm (verified via `fst_accepts_suffix`)!
            if pkey.apostrophe_mode != 2 {
                if let Some(emp_list) = empirical_paradigm_suffixes.get(&pkey) {
                    for suf in emp_list {
                        if pkey.apostrophe_mode == 1 && is_disallowed_apostrophe_derivation(suf) {
                            continue;
                        }
                        if pkey.apostrophe_mode == 3 && is_disallowed_acronym_apostrophe_derivation(suf) {
                            continue;
                        }
                        if !valid_set.contains(suf) && fst_accepts_suffix(&morph, pkey, suf) {
                            valid_set.insert(suf.clone());
                        }
                    }
                }
            }

            let productive_l1_probes: &[&str] = if pkey.apostrophe_mode == 1 {
                &[
                    "'ı", "'i", "'u", "'ü", "'yı", "'yi", "'yu", "'yü", "'sı", "'si", "'su", "'sü",
                    "'lar", "'ler", "'ları", "'leri",
                    "'da", "'de", "'ta", "'te",
                    "'daki", "'deki", "'taki", "'teki", "'ndaki", "'ndeki",
                    "'ındaki", "'indeki", "'undaki", "'ündeki", "'sındaki", "'sindeki", "'sundaki", "'sündeki",
                    "'ım", "'im", "'um", "'üm", "'m",
                    "'ımız", "'imiz", "'umuz", "'ümüz", "'mız", "'miz", "'muz", "'müz",
                    "'ınız", "'iniz", "'unuz", "'ünüz", "'nız", "'niz", "'nuz", "'nüz",
                ]
            } else if pkey.apostrophe_mode == 3 {
                &[
                    "'ı", "'i", "'u", "'ü", "'yı", "'yi", "'yu", "'yü", "'sı", "'si", "'su", "'sü",
                    "'lar", "'ler", "'ları", "'leri",
                    "'da", "'de", "'ta", "'te",
                    "'daki", "'deki", "'taki", "'teki", "'ndaki", "'ndeki",
                    "'ındaki", "'indeki", "'undaki", "'ündeki", "'sındaki", "'sindeki", "'sundaki", "'sündeki",
                    "'lı", "'li", "'lu", "'lü", "'sız", "'siz", "'suz", "'süz",
                    "'cı", "'ci", "'cu", "'cü", "'çı", "'çi", "'çu", "'çü",
                    "'lık", "'lik", "'luk", "'lük", "'lığ", "'liğ", "'luğ", "'lüğ",
                ]
            } else if pkey.apostrophe_mode == 2 {
                // TDK unquoted derivations & plurals on ProperNouns (`Türkiyeli`, `İstanbullular`, `Yargıtayca`, `Lazlardan`, `Gölcüklüye`)
                &[
                    "lı", "li", "lu", "lü", "lık", "lik", "luk", "lük", "lığ", "liğ", "luğ", "lüğ",
                    "sız", "siz", "suz", "süz", "ca", "ce", "ça", "çe",
                    "lar", "ler", "ları", "leri",
                    "cı", "ci", "cu", "cü", "çı", "çi", "çu", "çü",
                ]
            } else if ppos == PrimaryPos::Verb {
                &[
                    "yor", "iyor", "ıyor", "uyor", "üyor",
                    "dı", "di", "du", "dü", "tı", "ti", "tu", "tü",
                    "mış", "miş", "muş", "müş",
                    "acak", "ecek", "yacak", "yecek", "acağ", "eceğ", "yacağ", "yeceğ",
                    "acaklar", "ecekler", "yacaklar", "yecekler", "mayacaklar", "meyecekler", "abilecekler", "ebilecekler",
                    "amayacaklar", "emeyecekler", "yamayacaklar", "yemeyecekler", "ılamayacaklar", "ilemeyecekler", "ılmayacaklar", "ilmeyecekler",
                    "ılacaklar", "ilecekler", "ulacaklar", "ülecekler", "ınacaklar", "inecekler", "tırılacaklar", "tirilecekler", "dırılacaklar", "dirilecekler",
                    "dık", "dik", "duk", "dük", "tık", "tik", "tuk", "tük",
                    "dıklar", "dikler", "duklar", "dükler", "tıklar", "tikler", "tuklar", "tükler",
                    "madıklar", "medikler", "amadıklar", "emedikler", "abildikler", "ebildikler",
                    "dığ", "diğ", "duğ", "düğ", "tığ", "tiğ", "tuğ", "tüğ",
                    "ır", "ir", "ur", "ür", "ar", "er", "r",
                    "malı", "meli", "sa", "se",
                    "ma", "me", "mak", "mek", "mama", "meme", "mamak", "memek",
                    "ış", "iş", "uş", "üş", "yış", "yiş", "yuş", "yüş",
                    "ış", "ılış", "iliş", "uluş", "ülüş",
                    "ıcı", "ici", "ucu", "ücü", "yıcı", "yici", "yucu", "yücü", "macı", "meci",
                    "an", "en", "yan", "yen", "ılan", "ilen", "ulan", "ülen", "ınan", "inen", "nan", "nen",
                    "abil", "ebil", "yabil", "yebil",
                    "abilme", "ebilme", "yabilme", "yebilme", "abilmak", "ebilmek", "abilmek", "yabilmek", "yebilmek",
                    "abiliyor", "ebiliyor", "yabiliyor", "yebiliyor",
                    "abildi", "ebildi", "yabildi", "yebildi",
                    "abilmiş", "ebilmiş", "yabilmiş", "yebilmiş",
                    "abilir", "ebilir", "yabilir", "yebilir", "abilirlik", "ebilirlik", "abilirliğ", "ebilirliğ",
                    "abilecek", "ebilecek", "yabilecek", "yebilecek",
                    "abileceğ", "ebileceğ", "yabileceğ", "yebileceğ",
                    "abildik", "ebildik", "yabildik", "yebildik",
                    "abildiğ", "ebildiğ", "yabildiğ", "yebildiğ",
                    "abilelim", "ebilelim", "yabilelim", "yebilelim", "alım", "elim", "yalım", "yelim", "mayalım", "meyelim",
                    "miyor", "mıyor", "muyor", "müyor", "amıyor", "emiyor", "yamıyor", "yemiyor",
                    "madı", "medi", "amadı", "emedi", "yamadı", "yemedi",
                    "mamış", "memiş", "amamış", "ememiş",
                    "mayacak", "meyecek", "mayacağ", "meyeceğ", "amayacak", "emeyecek", "amayacağ", "emeyeceğ",
                    "amama", "ememe", "yamama", "yememe", "amamak", "ememek",
                    "madık", "medik", "madığ", "mediğ", "amadığ", "emediğ",
                    "maz", "mez", "amaz", "emez", "yamaz", "yemez", "mamazlık", "memezlik",
                    "ıl", "il", "ul", "ül", "ın", "in", "un", "ün", "n",
                    "ılıyor", "iliyor", "uluyor", "ülüyor", "ınıyor", "iniyor", "unuyor", "ünüyor", "nıyor", "niyor", "nuyor", "nüyor",
                    "ılmıyor", "ilmiyor", "ulmuyor", "ülmüyor", "ınmıyor", "inmiyor", "unmuyor", "ünmüyor", "nmıyor", "nmiyor", "nmuyor", "nmüyor",
                    "ılamıyor", "ilemiyor", "ulamıyor", "ülemiyor", "ınamıyor", "inemiyor",
                    "ıldı", "ildi", "uldu", "üldü", "ındı", "indi", "undu", "ündü", "ndı", "ndi", "ndu", "ndü",
                    "ılmadı", "ilmedi", "ulmadı", "ülmedi", "ınmadı", "inmedi", "nmadı", "nmedi",
                    "ılmış", "ilmiş", "ulmuş", "ülmüş", "ınmış", "inmiş", "unmuş", "ünmüş", "nmış", "nmiş",
                    "ılır", "ilir", "ulur", "ülür", "ınır", "inir", "unur", "ünür", "nır", "nir",
                    "ılacak", "ilecek", "ulacak", "ülecek", "ınacak", "inecek", "unacak", "ünecek", "nacak", "necek",
                    "ılacağ", "ileceğ", "ulacağ", "üleceğ", "ınacağ", "ineceğ", "unacağ", "üneceğ", "nacağ", "neceğ",
                    "ılmayacak", "ilmeyecek", "ulmayacak", "ülmeyecek", "ılmayacağ", "ilmeyeceğ", "ulmayacağ", "ülmeyeceğ",
                    "ılamayacak", "ilemeyecek", "ılamayacağ", "ilemeyeceğ", "ulamayacağ", "ülemeyeceğ",
                    "ıldık", "ildik", "ulduk", "üldük", "ıldığ", "ildiğ", "ulduğ", "üldüğ", "ındığ", "indiğ", "unduğ", "ündüğ",
                    "ılmadığ", "ilmediğ", "ulmadığ", "ülmediğ", "ınmadığ", "inmediğ", "nmadığ", "nmediğ",
                    "ılma", "ilme", "ulma", "ülme", "ınma", "inme", "unma", "ünme", "nma", "nme",
                    "ılmama", "ilmeme", "ulmama", "ülmeme", "ınmama", "inmeme", "nmama", "nmeme",
                    "ılabilme", "ilebilme", "ulabilme", "ülebilme", "ınabilme", "inebilme",
                    "ılabilir", "ilebilir", "ulabilir", "ülebilir", "ınabilir", "inebilir", "nabilir", "nebilir",
                    "ılabilecek", "ilebilecek", "ulabilecek", "ülebilecek",
                    "ılabileceğ", "ilebileceğ", "ulabileceğ", "ülebileceğ",
                    "ılabiliyor", "ilebiliyor", "ulabiliyor", "ülebiliyor",
                    "ılamaz", "ilemez", "ulamaz", "ülemez", "ınamaz", "inemez", "namaz", "nemez",
                    "ılmalı", "ilmeli", "ulmalı", "ülmeli", "ınmalı", "inmeli", "nmalı", "nmeli",
                    "ılmamalı", "ilmemeli", "ulmamalı", "ülmemeli",
                    "dır", "dir", "dur", "dür", "tır", "tir", "tur", "tür", "t",
                    "dırıyor", "diriyor", "tırıyor", "tiriyor", "tıyor", "tiyor",
                    "dırdı", "dirdi", "tırdı", "tirdi", "ttı", "tti",
                    "dırmış", "dirmiş", "tırmış", "tirmiş", "tmış", "tmiş",
                    "dıracak", "direcek", "tıracak", "tirecek",
                    "dıracağ", "direceğ", "tıracağ", "tireceğ",
                    "dırdığ", "dirdiğ", "tırdığ", "tirdiğ", "ttığ", "ttiğ", "ttuğ", "ttüğ",
                    "dırdıysa", "dirdiyse", "tırdıysa", "tirdiyse", "dıysa", "diyse", "duysa", "düyse", "tıysa", "tiyse", "tuysa", "tüyse",
                    "tırıl", "tiril", "turul", "türül", "dırıl", "diril", "durul", "dürül",
                    "tırılacağ", "tirileceğ", "turulacağ", "türüleceğ", "dırılacağ", "dirileceğ", "durulacağ", "dürüleceğ",
                    "tırıldığ", "tirildiğ", "turulduğ", "türüldüğ", "dırıldığ", "dirildiğ", "durulduğ", "dürüldüğ",
                    "tırılmış", "tirilmiş", "turulmuş", "türülmüş", "dırılmış", "dirilmiş", "durulmuş", "dürülmüş",
                    "tırılma", "tirilme", "turulma", "türülme", "dırılma", "dirilme", "durulma", "dürülme",
                    "tırılıyor", "tiriliyor", "turuluyor", "türülüyor", "dırılıyor", "diriliyor",
                    "tırılır", "tirilir", "turulur", "türülür", "dırılır", "dirilir",
                    "durttuğ", "dürttüğ", "tırttığ", "tirttiğ",
                    "mayan", "meyen", "amayan", "emeyen", "yamayan", "yemeyen",
                    "ılmayan", "ilmeyen", "ulmayan", "ülmeyen", "ınmayan", "inmeyen",
                    "tırmayan", "tirmeyen", "dırmayan", "dirmeyen",
                    "madıkça", "medikçe", "dıkça", "dikçe", "dukça", "dükçe", "tıkça", "tikçe", "tukça", "tükçe",
                    "abilmeli", "ebilmeli", "yabilmeli", "yebilmeli",
                    "tırabilir", "tirebilir", "dırabilir", "direbilir", "turabilir", "türebilir", "tabiliyor", "tebiliyor",
                    "makta", "mekte", "mamakta", "memekte", "ılmakta", "ilmekte", "ulmakta", "ülmekte",
                    "ınmakta", "inmekte", "unmakta", "ünmekte", "nmakta", "nmekte",
                    "ılmamakta", "ilmemekte", "ulmamakta", "ülmemekte", "ınmamakta", "inmemekte", "nmamakta", "nmemekte",
                    "ılamamakta", "ilememekte", "ulamamakta", "ülememekte",
                    "masa", "mese", "amasa", "emese", "yamasa", "yemese",
                    "saydı", "seydi", "masaydı", "meseydi", "amasaydı", "emeseydi",
                    "tırmalı", "tirmeli", "turmalı", "türmeli", "dırmalı", "dirmeli", "durmalı", "dürmeli",
                    "tırmıyor", "tirmiyor", "turmuyor", "türmüyor", "dırmıyor", "dirmiyor", "durmuyor", "dürmüyor",
                    "dıran", "diren", "duran", "düren", "tıran", "tiren", "turan", "türen",
                    "ndığ", "ndiğ", "nduğ", "ndüğ", "landığ", "lendiğ", "laştığ", "leştiğ",
                    "dırmayacağ", "dirmeyeceğ", "tırmayacağ", "tirmeyeceğ", "turmayacağ", "türmeyeceğ",
                    "ılmaz", "ilmez", "ulmaz", "ülmez", "ınmaz", "inmez",
                    "ınca", "ince", "unca", "ünce", "yınca", "yince", "yunca", "yünce",
                    "mayınca", "meyince", "amayınca", "emeyince", "ılamayınca", "ilemeyince",
                    "madan", "meden", "ılmadan", "ilmeden", "ulmadan", "ülmeden", "tirilmeden", "tırılmadan",
                    "ıp", "ip", "up", "üp", "yıp", "yip", "yup", "yüp", "mayıp", "meyip",
                    "arak", "erek", "yarak", "yerek", "mayarak", "meyerek", "ılarak", "ilerek", "ularak", "ülerek",
                    "dıktan", "dikten", "duktan", "dükten", "tıktan", "tikten", "tuktan", "tükten",
                    "ıldıkça", "ildikçe", "ıldıktan", "ildikten", "ulduktan", "üldükten",
                    "rken", "irken", "ırken", "urken", "ürken", "arken", "erken", "ılırken", "ilirken", "ulurken", "ülürken",
                    "masın", "mesin", "masınlar", "mesinler", "tırmasın", "tirmesin", "dırmasın", "dirmesin",
                    "dırma", "dirme", "durma", "dürme", "tırma", "tirme", "turma", "türme",
                    "dırmama", "dirmeme", "tırmama", "tirmeme",
                    "tmak", "tmek", "tırmak", "tirmek", "turmak", "türmek", "dırmak", "dirmek", "durmak", "dürmek",
                    "tırılan", "tirilen", "turulan", "türülen", "dırılan", "dirilen", "durulan", "dürülen",
                    "tırılacak", "tirilecek", "turulacak", "türülecek", "dırılacak", "dirilecek", "durulacak", "dürülecek",
                    "tırılabil", "tirilebil", "dırılabil", "dirilebil",
                    "mayabil", "meyebil", "yamayabil", "yemeyebil",
                    "mayabilir", "meyebilir", "yamayabilir", "yemeyebilir",
                    "mayabileceğ", "meyebileceğ", "yamayabileceğ", "yemeyebileceğ",
                    "ıver", "iver", "uver", "üver", "yıver", "yiver", "yuver", "yüver",
                    "ıveriyor", "iveriyor", "uveriyor", "üveriyor", "ıverdi", "iverdi", "uverdi", "üverdi", "ıverir", "iverir",
                    "ıncaya", "inceye", "uncaya", "ünceye", "yıncaya", "yinceye", "yuncaya", "yünceye",
                    "ası", "esi", "yası", "yesi",
                    "mışlığ", "mişliğ", "muşluğ", "müşlüğ",
                    "abildiyse", "ebildiyse", "yabildiyse", "yebildiyse",
                    "tırır", "tirir", "turur", "türür", "dırır", "dirir", "durur", "dürür",
                    "ılamayan", "ilemeyen", "ulamayan", "ülemeyen", "ınamayan", "inemeyen", "namayan", "nemeyen",
                    "tırılamayan", "tirilemeyen", "dırılamayan", "dirilemeyen",
                    "tırılabilme", "tirilebilme", "dırılabilme", "dirilebilme", "ılabilmeli", "ilebilmeli", "tırılmalı", "tirilmeli", "dırılmalı", "dirilmeli",
                    "ılabilmak", "ilebilmek", "ılabilmek", "ulabilmek", "ülebilmek",
                    "ttır", "ttir", "ttur", "ttür", "ttırma", "ttirme", "ttırmak", "ttirmek",
                    "ttırıl", "ttiril", "tturul", "ttürül", "ttırılma", "ttirilme", "ttırılmalı", "ttirilmeli",
                    "ttırılacak", "ttirilecek", "ttırılacağ", "ttirileceğ", "ttırıldığ", "ttirildiğ",
                    "abilsin", "ebilsin", "yabilsin", "yebilsin", "abilsinler", "ebilsinler", "yabilsinler", "yebilsinler", "ılabilsin", "ilebilsin",
                    "anlar", "enler", "yanlar", "yenler", "mayanlar", "meyenler", "amayanlar", "emeyenler", "yamayanlar", "yemeyenler",
                    "ılınanlar", "ilinenler", "ılanlar", "ilenler", "ulanlar", "ülenler", "tırılanlar", "tirilenler", "dırılanlar", "dirilenler",
                    "mamdaki", "memdeki", "mandaki", "mendeki", "mamızdaki", "memizdeki", "manızdaki", "menizdeki",
                    "amam", "emem", "yamam", "yemem", "tıramam", "tiremem", "dıramam", "diremem", "turamam", "türemem", "duramam", "düremem",
                    "abilirlik", "ebilirlik", "abilirliğ", "ebilirliğ", "ılabilirlik", "ilebilirlik", "ılabilirliğ", "ilebilirliğ", "ulabilirliğ", "ülebilirliğ",
                    "ıcı", "ici", "ucu", "ücü", "yıcı", "yici", "yucu", "yücü", "tırıcı", "tirici", "turucu", "türücü", "dırıcı", "dirici", "durucu", "dürücü",
                ]
            } else {
                &[
                    "lar", "ler", "ları", "leri",
                    "da", "de", "ta", "te",
                    "lıklar", "likler", "luklar", "lükler", "cıklar", "cikler", "cuklar", "cükler",
                    "cılar", "ciler", "cular", "cüler", "çılar", "çiler", "çular", "çüler",
                    "lılar", "liler", "lular", "lüler", "sızlar", "sizler", "suzlar", "süzler",
                    "lık", "lik", "luk", "lük", "lığ", "liğ", "luğ", "lüğ",
                    "cı", "ci", "cu", "cü", "çı", "çi", "çu", "çü",
                    "cık", "cik", "cuk", "cük", "çık", "çik", "çuk", "çük",
                    "cığ", "ciğ", "cuğ", "cüğ", "çığ", "çiğ", "çuğ", "çüğ",
                    "cağız", "ceğiz", "çağız", "çeğiz",
                    "cılık", "cilik", "culuk", "cülük", "çılık", "çilik", "çuluk", "çülük",
                    "cılığ", "ciliğ", "culuğ", "cülüğ", "çılığ", "çiliğ", "çuluğ", "çülüğ",
                    "lı", "li", "lu", "lü", "sız", "siz", "suz", "süz",
                    "sızlık", "sizlik", "suzluk", "süzlük", "sızlığ", "sizliğ", "suzluğ", "süzlüğ",
                    "lılık", "lilik", "luluk", "lülük", "lılığ", "liliğ", "luluğ", "lülüğ",
                    "sal", "sel", "daş", "deş", "taş", "teş",
                    "sı", "si", "su", "sü", "ı", "i", "u", "ü",
                    "daki", "deki", "taki", "teki", "ki", "ndaki", "ndeki", "ındaki", "indeki", "undaki", "ündeki",
                    "lardaki", "lerdeki", "larındaki", "lerindeki", "inki", "ınki", "unki", "ünkü",
                    "sındaki", "sindeki", "sundaki", "sündeki", "mdaki", "mdeki", "ımdaki", "imdeki", "umdaki", "ümdeki",
                    "ımızdaki", "imizdeki", "umuzdaki", "ümüzdeki", "mızdaki", "mizdeki", "muzdaki", "müzdeki",
                    "ınızdaki", "inizdeki", "unuzdaki", "ünüzdeki", "nızdaki", "nizdeki", "nuzdaki", "nüzdeki",
                    "ımınki", "iminki", "umunki", "ümünkü", "mınki", "minki", "munki", "münkü",
                    "ınınki", "ininki", "ununki", "ününkü", "nınki", "ninki", "nunki", "nünkü",
                    "ımızınki", "imizinki", "umuzunki", "ümüzünkü", "mızınki", "mizinki", "muzunki", "müzünkü",
                    "larınki", "lerinki",
                    "ca", "ce", "ça", "çe", "casına", "cesine", "çasına", "çesine",
                    "ydı", "ydi", "ydu", "ydü", "dı", "di", "du", "dü", "tı", "ti", "tu", "tü",
                    "ymış", "ymiş", "ymuş", "ymüş", "mış", "miş", "muş", "müş",
                    "ysa", "yse", "sa", "se", "taysa", "teyse", "daysa", "deyse",
                    "daydı", "deydi", "taydı", "teydi", "daymış", "deymiş", "taymış", "teymiş",
                    "lardaydı", "lerdeydi", "ınızdaydı", "inizdeydi", "unuzdaydı", "ünüzdeydi", "nızdaydı", "nizdeydi", "nuzdaydı", "nüzdeydi",
                    "sındır", "sindir", "sundur", "sündür", "ımdır", "imdir", "umdur", "ümdür",
                    "laştırıcı", "leştirici", "landırıcı", "lendirici",
                    "laş", "leş", "laşma", "leşme", "laşıyor", "leşiyor", "laştı", "leşti", "laşmış", "leşmiş", "laşır", "leşir",
                    "laşan", "leşen", "laşmayan", "leşmeyen", "laşmakta", "leşmekte", "laşırsa", "leşirse",
                    "laşacak", "leşecek", "laşacağ", "leşeceğ", "laştığ", "leştiğ",
                    "laştır", "leştir", "laştırma", "leştirme", "laştırıyor", "leştiriyor", "laştırdı", "leştirdi", "laştırmış", "leştirmiş",
                    "laştırır", "leştirir", "laştıracak", "leştirecek", "laştıracağ", "leştireceğ", "laştırdığ", "leştirdiğ",
                    "laştıran", "leştiren", "laştırmayan", "leştirmeyen", "laştırabil", "leştirebil", "laştırabiliyor", "leştirebiliyor",
                    "laştırıl", "leştiril", "laştırılma", "leştirilme", "laştırılıyor", "leştiriliyor", "laştırıldı", "leştirildi", "laştırılmış", "leştirilmiş",
                    "laştırılacak", "leştirilecek", "laştırılacağ", "leştirileceğ", "laştırıldığ", "leştirildiğ", "laştırılmadan", "leştirilmeden",
                    "laştırılabilir", "leştirilebilir", "laştırılabiliyor", "leştirilebiliyor",
                    "lan", "len", "lanma", "lenme", "lanıyor", "leniyor", "landı", "lendi", "lanmış", "lenmiş", "lanır", "lenir",
                    "lanan", "lenen", "lanmayan", "lenmeyen", "lanmakta", "lenmekte", "lanırsa", "lenirse",
                    "lanacak", "lenecek", "lanacağ", "leneceğ", "landığ", "lendiğ",
                    "landır", "lendir", "landırma", "lendirme", "landırmak", "lendirmek", "landırıyor", "lendiriyor", "landırdı", "lendirdi", "landıracak", "lendirecek",
                    "landırıl", "lendiril", "landırılma", "lendirilme", "landırılıyor", "lendiriliyor", "landırıldı", "lendirildi", "landırılmış", "lendirilmiş",
                    "landırılan", "lendirilen", "landırılacak", "lendirilecek", "landırılacağ", "lendirileceğ", "landırıldığ", "lendirildiğ",
                    "landırılabilir", "lendirilebilir", "landırılır", "lendirilir", "landırılmaktadır", "lendirilmektedir",
                    "sızlan", "sizlen", "sızlandır", "sizlendir", "sızlandırmak", "sizlendirmek", "sızlaş", "sizleş", "sızlaştığ", "sizleştiğ",
                ]
            };

            let static_probes_set: FxHashSet<&str> =
                productive_l1_probes.iter().copied().filter(|u| !u.is_empty()).collect();
            let mut l1_candidates: Vec<String> =
                static_probes_set.iter().map(|&u| u.to_string()).collect();
            if pkey.apostrophe_mode == 0 {
                for dyn_u in enumerate_fst_l1_anchors(&morph, pkey) {
                    l1_candidates.push(dyn_u);
                }
            }
            l1_candidates.sort();
            l1_candidates.dedup();

            let mut sfx_lines = Vec::new();
            let mut covered: FxHashSet<String> = FxHashSet::default();

            for u in &l1_candidates {
                let mut matched_l2_flags: Vec<u16> = Vec::new();
                for (l2_idx, (_l2_name, l2_sufs)) in layer2_defs.iter().enumerate() {
                    let all_ok = l2_sufs.iter().all(|v| {
                        let combined = format!("{u}{v}");
                        valid_set.contains(&combined) || fst_accepts_suffix(&morph, pkey, &combined)
                    });
                    if all_ok {
                        matched_l2_flags.push(l2_flag_start + (l2_idx as u16));
                        for v in l2_sufs {
                            let combined = format!("{u}{v}");
                            valid_set.insert(combined.clone());
                            covered.insert(combined);
                        }
                    }
                }

                let u_standalone_valid =
                    valid_set.contains(u.as_str()) || fst_accepts_suffix(&morph, pkey, u);
                if !matched_l2_flags.is_empty() {
                    if u_standalone_valid {
                        valid_set.insert(u.clone());
                        covered.insert(u.clone());
                    } else {
                        matched_l2_flags.push(FLAG_NEEDAFFIX);
                    }
                    let cont_str = matched_l2_flags
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    sfx_lines.push(format!("0 {u}/{cont_str} ."));
                } else if u_standalone_valid && static_probes_set.contains(u.as_str()) {
                    valid_set.insert(u.clone());
                }
            }

            let mut remaining: Vec<&String> =
                valid_set.iter().filter(|s| !covered.contains(*s)).collect();
            remaining.sort();
            for s in remaining {
                sfx_lines.push(format!("0 {s} ."));
            }
            sfx_lines.sort();
            sfx_lines.dedup();

            RawFactoredParadigm {
                key: pkey,
                needs_affix,
                sfx_lines,
                covered_suffixes: valid_set.len(),
            }
        })
        .collect();

    // Build-time Layer-2 attachment audit: warn immediately if any Layer-2 block has 0 attachments (poison-suffix detector!)
    {
        let mut l2_hits = vec![0usize; layer2_defs.len()];
        for rp in &raw_paradigms {
            for line in &rp.sfx_lines {
                if let Some(sp) = line.find('/') {
                    let end = line[sp..].find(' ').map(|o| sp + o).unwrap_or(line.len());
                    for tok in line[sp + 1..end].split(',') {
                        if let Ok(fid) = tok.parse::<u16>() {
                            let idx = (fid.saturating_sub(l2_flag_start)) as usize;
                            if idx < l2_hits.len() {
                                l2_hits[idx] += 1;
                            }
                        }
                    }
                }
            }
        }
        let zero_l2: Vec<&str> = layer2_defs
            .iter()
            .enumerate()
            .filter_map(|(i, (name, _))| if l2_hits[i] == 0 { Some(*name) } else { None })
            .collect();
        if !zero_l2.is_empty() {
            println!("      [WARN] Layer-2 blocks with 0 attachments (check poison suffixes): {:?}", zero_l2);
        } else {
            println!("      All {} Layer-2 blocks verified active (>0 attachments, 0 poison suffixes)", layer2_defs.len());
        }
    }

    // Stage 4.0: Lossless Layer-2 Sub-Block Deduplication (factors shared plural/possessive-case
    // tails across Layer-2 blocks while preserving exact 2-fold `Stem -> L1 -> L2` semantics).
    let mut l2_sets: BTreeMap<u16, std::collections::BTreeSet<String>> = BTreeMap::new();
    let mut l2_repl: FxHashMap<u16, std::collections::BTreeSet<u16>> = FxHashMap::default();
    for (idx, (_name, sufs)) in layer2_defs.iter().enumerate() {
        let fid = l2_flag_start + (idx as u16);
        let rset: std::collections::BTreeSet<String> =
            sufs.iter().map(|s| format!("0 {s} .")).collect();
        l2_sets.insert(fid, rset);
        let mut init_set = std::collections::BTreeSet::new();
        init_set.insert(fid);
        l2_repl.insert(fid, init_set);
    }
    for next_l2_fid in (l2_flag_start + (num_l2 as u16)..p_flag_start).take(60) {
        let mut r2l: BTreeMap<String, Vec<u16>> = BTreeMap::new();
        for (&fid, rset) in &l2_sets {
            for r in rset {
                r2l.entry(r.clone()).or_default().push(fid);
            }
        }
        let mut sig2r: BTreeMap<Vec<u16>, Vec<String>> = BTreeMap::new();
        for (r, holders) in r2l {
            if holders.len() >= 2 {
                sig2r.entry(holders).or_default().push(r);
            }
        }
        let mut best_l2: Option<(usize, Vec<u16>, Vec<String>)> = None;
        for (h, rlist) in sig2r {
            let sav = (h.len() - 1) * rlist.len();
            if rlist.len() >= 3 && sav >= 6 && best_l2.as_ref().is_none_or(|b| sav > b.0) {
                best_l2 = Some((sav, h, rlist));
            }
        }
        let Some((_sav, holders, shared_r)) = best_l2 else {
            break;
        };
        let nfid = next_l2_fid;
        for &hid in &holders {
            if let Some(s) = l2_sets.get_mut(&hid) {
                for r in &shared_r {
                    s.remove(r);
                }
            }
            for cur_set in l2_repl.values_mut() {
                if cur_set.contains(&hid) {
                    cur_set.insert(nfid);
                }
            }
        }
        l2_sets.insert(nfid, shared_r.into_iter().collect());
    }
    let compiled_l2_blocks: Vec<(u16, Vec<String>)> = l2_sets
        .iter()
        .filter(|(_, rset)| !rset.is_empty())
        .map(|(&fid, rset)| (fid, rset.iter().cloned().collect()))
        .collect();
    for rp in &mut raw_paradigms {
        for line in &mut rp.sfx_lines {
            if let Some(slash_pos) = line.find('/') {
                let space_after = line[slash_pos..].find(' ').map(|o| slash_pos + o).unwrap_or(line.len());
                let before = &line[..slash_pos];
                let cont_part = &line[slash_pos + 1..space_after];
                let after = &line[space_after..];
                let mut new_cflags = std::collections::BTreeSet::new();
                for tok in cont_part.split(',') {
                    if let Ok(cf) = tok.parse::<u16>() {
                        if let Some(mapped) = l2_repl.get(&cf) {
                            for &mf in mapped {
                                if l2_sets.get(&mf).is_some_and(|s| !s.is_empty()) {
                                    new_cflags.insert(mf);
                                }
                            }
                        } else {
                            new_cflags.insert(cf);
                        }
                    }
                }
                let new_cont = new_cflags
                    .into_iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                *line = format!("{before}/{new_cont}{after}");
            }
        }
        rp.sfx_lines.sort();
        rp.sfx_lines.dedup();
    }

    // Stage 4A: Exact Deduplication — collapse any two ParadigmKeys whose `sfx_lines` are 100% identical!
    let mut unique_blocks_map: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    let mut unique_blocks: Vec<FxHashSet<String>> = Vec::new();
    let mut pkey_to_ublock: FxHashMap<ParadigmKey, (Option<usize>, bool)> = FxHashMap::default();
    let mut total_covered_sufs = 0usize;

    for rp in raw_paradigms {
        total_covered_sufs += rp.covered_suffixes;
        if rp.sfx_lines.is_empty() {
            pkey_to_ublock.insert(rp.key, (None, rp.needs_affix));
            continue;
        }
        let uidx = if let Some(&existing) = unique_blocks_map.get(&rp.sfx_lines) {
            existing
        } else {
            let idx = unique_blocks.len();
            let as_set: FxHashSet<String> = rp.sfx_lines.iter().cloned().collect();
            unique_blocks.push(as_set);
            unique_blocks_map.insert(rp.sfx_lines, idx);
            idx
        };
        pkey_to_ublock.insert(rp.key, (Some(uidx), rp.needs_affix));
    }

    println!(
        "      Collapsed {} ParadigmKeys -> {} distinct suffix-rule sets",
        sorted_paradigms.len(),
        unique_blocks.len()
    );

    // Map each ublock -> active stems up front so Stage 4B can enforce the EXACT per-stem BDict homonym limit
    // (`BDict::MAX_AFFIXES_PER_WORD = 32` chunks x 8 flags = 256 flags/stem; 32 x 6 = 192 for bound NOSUGGEST)
    // instead of starving single-POS paradigms at an arbitrary 56-flag cap!
    let mut ublock_stems: Vec<Vec<&String>> = vec![Vec::new(); unique_blocks.len()];
    let mut ublock_stem_ids: Vec<Vec<usize>> = vec![Vec::new(); unique_blocks.len()];
    let mut stem_used_flags: Vec<usize> = Vec::new();
    let mut stem_flag_budget: Vec<usize> = Vec::new();
    for (stem, pkeys) in &stem_to_paradigms {
        if stem.len() > 100 || forbidden_stems.contains(stem) {
            continue;
        }
        let mut seen_ub = FxHashSet::default();
        for pk in pkeys {
            if let Some(&(Some(u), _)) = pkey_to_ublock.get(pk) {
                seen_ub.insert(u);
            }
        }
        if seen_ub.is_empty() {
            continue;
        }
        let sid = stem_used_flags.len();
        // Reserve 1 flag slot per distinct ublock for its final residual block, keeping <= 30 homonyms (<= 32 max)
        let max_budget = if all_caps_nosuggest.contains(stem) { 180usize } else { 236usize };
        stem_used_flags.push(seen_ub.len());
        stem_flag_budget.push(max_budget);
        for u in seen_ub {
            ublock_stems[u].push(stem);
            ublock_stem_ids[u].push(sid);
        }
    }

    let can_add_flag = |bidx: usize, used: &[usize], budget: &[usize]| -> bool {
        ublock_stem_ids[bidx].iter().all(|&sid| used[sid] < budget[sid])
    };

    // Stage 4B: Multi-Round Greedy Biclique Shared Block Extraction (Per-Stem Homonym-Safe, Uncapped!)
    let mut assigned_shared_flags: Vec<Vec<u16>> = vec![Vec::new(); unique_blocks.len()];
    let mut compiled_paradigms: Vec<CompiledParadigm> = Vec::new();
    let mut next_flag_id = p_flag_start;

    for _round in 0..6000 {
        let mut rule_holders: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (bidx, bset) in unique_blocks.iter().enumerate() {
            if !can_add_flag(bidx, &stem_used_flags, &stem_flag_budget) || bset.len() < 2 {
                continue;
            }
            for r in bset {
                rule_holders.entry(r.clone()).or_default().push(bidx);
            }
        }
        let mut sig_to_rules: BTreeMap<Vec<usize>, Vec<String>> = BTreeMap::new();
        for (rule, holders) in &rule_holders {
            if holders.len() >= 2 {
                sig_to_rules.entry(holders.clone()).or_default().push(rule.clone());
            }
        }
        let mut best_cand: Option<(Vec<usize>, Vec<String>, usize)> = None;
        for (h, r) in sig_to_rules {
            let savings = (h.len() - 1) * r.len();
            if r.len() >= 2 && savings >= 4 && best_cand.as_ref().is_none_or(|b| savings > b.2) {
                best_cand = Some((h, r, savings));
            }
        }

        // Full pairwise intersection search using inverted `rule_holders` lists for O(1) rarest-rule filtering!
        if best_cand.as_ref().is_none_or(|b| b.2 < 40) {
            let mut active_idxs: Vec<usize> = (0..unique_blocks.len())
                .filter(|&i| can_add_flag(i, &stem_used_flags, &stem_flag_budget) && unique_blocks[i].len() >= 2)
                .collect();
            active_idxs.sort_by_key(|&i| (std::cmp::Reverse(unique_blocks[i].len()), i));

            let par_best: Option<(Vec<usize>, Vec<String>, usize)> = (0..active_idxs.len())
                .into_par_iter()
                .filter_map(|ii| {
                    let a = active_idxs[ii];
                    let mut local_best: Option<(Vec<usize>, Vec<String>, usize)> = None;
                    for &b in &active_idxs[(ii + 1)..] {
                        let inter: Vec<String> = unique_blocks[a]
                            .intersection(&unique_blocks[b])
                            .cloned()
                            .collect();
                        if inter.len() < 2 {
                            continue;
                        }
                        let Some(rarest) = inter
                            .iter()
                            .min_by_key(|r| rule_holders.get(*r).map_or(usize::MAX, Vec::len))
                        else {
                            continue;
                        };
                        let Some(cand_holders) = rule_holders.get(rarest) else {
                            continue;
                        };
                        let holders: Vec<usize> = cand_holders
                            .iter()
                            .copied()
                            .filter(|&k| {
                                unique_blocks[k].len() >= inter.len()
                                    && inter.iter().all(|r| unique_blocks[k].contains(r))
                            })
                            .collect();
                        if holders.len() >= 2 {
                            let savings = (holders.len() - 1) * inter.len();
                            if savings >= 4
                                && local_best.as_ref().is_none_or(|bc| savings > bc.2)
                            {
                                local_best = Some((holders, inter, savings));
                            }
                        }
                    }
                    local_best
                })
                .reduce_with(|a, b| {
                    if b.2 > a.2 || (b.2 == a.2 && b.0 < a.0) {
                        b
                    } else {
                        a
                    }
                });
            if let Some(pb) = par_best {
                if best_cand.as_ref().is_none_or(|bc| pb.2 > bc.2) {
                    best_cand = Some(pb);
                }
            }
        }

        let Some((holders, mut shared_rules, _sav)) = best_cand else {
            break;
        };
        shared_rules.sort();
        let fid = next_flag_id;
        next_flag_id += 1;

        let mut touched_sids = FxHashSet::default();
        for &bidx in &holders {
            for r in &shared_rules {
                unique_blocks[bidx].remove(r);
            }
            assigned_shared_flags[bidx].push(fid);
            for &sid in &ublock_stem_ids[bidx] {
                touched_sids.insert(sid);
            }
        }
        for sid in touched_sids {
            stem_used_flags[sid] += 1;
        }

        compiled_paradigms.push(CompiledParadigm {
            flag_id: fid,
            sfx_lines: shared_rules,
        });
    }

    // Stage 4B.2: Fast O(R) Exact-Signature Tail Cleanup (`savings >= 2`, including 1-rule shared across >= 3 blocks!)
    // Since `SFX` block headers cost 0 Bytes of C++ heap in `AffixMgr` while each body line costs 240 B,
    // sharing any exact holder group with `(holders.len() - 1) * rules.len() >= 2` is a pure net heap win!
    for _tail_round in 0..4000 {
        let mut rule_holders: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (bidx, bset) in unique_blocks.iter().enumerate() {
            if !can_add_flag(bidx, &stem_used_flags, &stem_flag_budget) || bset.is_empty() {
                continue;
            }
            for r in bset {
                rule_holders.entry(r.clone()).or_default().push(bidx);
            }
        }
        let mut sig_to_rules: BTreeMap<Vec<usize>, Vec<String>> = BTreeMap::new();
        for (rule, holders) in rule_holders {
            if holders.len() >= 2 {
                sig_to_rules.entry(holders).or_default().push(rule);
            }
        }
        let mut best_tail: Option<(Vec<usize>, Vec<String>, usize)> = None;
        for (h, r) in sig_to_rules {
            let savings = (h.len() - 1) * r.len();
            if savings >= 2 && best_tail.as_ref().is_none_or(|b| savings > b.2) {
                best_tail = Some((h, r, savings));
            }
        }
        let Some((holders, mut shared_rules, _sav)) = best_tail else {
            break;
        };
        shared_rules.sort();
        let fid = next_flag_id;
        next_flag_id += 1;

        let mut touched_sids = FxHashSet::default();
        for &bidx in &holders {
            for r in &shared_rules {
                unique_blocks[bidx].remove(r);
            }
            assigned_shared_flags[bidx].push(fid);
            for &sid in &ublock_stem_ids[bidx] {
                touched_sids.insert(sid);
            }
        }
        for sid in touched_sids {
            stem_used_flags[sid] += 1;
        }
        compiled_paradigms.push(CompiledParadigm {
            flag_id: fid,
            sfx_lines: shared_rules,
        });
    }

    // Emit residual SFX blocks for each remaining unique_block first
    let mut ublock_final_flags: Vec<Vec<u16>> = Vec::with_capacity(unique_blocks.len());
    for (bidx, bset) in unique_blocks.into_iter().enumerate() {
        let mut flags = assigned_shared_flags[bidx].clone();
        if !bset.is_empty() {
            let mut rem: Vec<String> = bset.into_iter().collect();
            rem.sort();
            let fid = next_flag_id;
            next_flag_id += 1;
            compiled_paradigms.push(CompiledParadigm {
                flag_id: fid,
                sfx_lines: rem,
            });
            flags.push(fid);
        }
        flags.sort_unstable();
        ublock_final_flags.push(flags);
    }

    // Stage 4C (Post-Biclique Universal Pass):
    // 1) Eliminate any dead 0-stem L1 blocks (`0` references in `.dic`), and
    // 2) Inline any L1 block (`compiled_paradigms`, shared OR residual!) referenced by `1..=12`
    //    non-ALL-CAPS, apostrophe-free stems directly into the zero-heap `.bdic` `mmap` stem trie!
    let mut fid_to_stems: FxHashMap<u16, Vec<String>> = FxHashMap::default();
    for (stem, pkeys) in &stem_to_paradigms {
        if stem.len() > 100 || forbidden_stems.contains(stem) {
            continue;
        }
        let mut seen_fid = FxHashSet::default();
        for pk in pkeys {
            if let Some(&(Some(u), _)) = pkey_to_ublock.get(pk) {
                for &fid in &ublock_final_flags[u] {
                    if seen_fid.insert(fid) {
                        fid_to_stems.entry(fid).or_default().push(stem.clone());
                    }
                }
            }
        }
    }

    let mut inlined_dic_entries: BTreeMap<String, InlinedDicEntry> = BTreeMap::new();
    let mut inlined_sfx_rules = 0usize;
    let mut inlined_blocks_cnt = 0usize;
    let mut removed_fids: FxHashSet<u16> = FxHashSet::default();
    let mut kept_paradigms: Vec<CompiledParadigm> = Vec::with_capacity(compiled_paradigms.len());

    for cp in compiled_paradigms {
        let stems = fid_to_stems.get(&cp.flag_id).map_or(&[][..], Vec::as_slice);
        if stems.is_empty() {
            // 0-stem orphaned block — drop completely!
            removed_fids.insert(cp.flag_id);
            inlined_blocks_cnt += 1;
            inlined_sfx_rules += cp.sfx_lines.len();
            continue;
        }
        let base_stem_count = if stems.len() <= 12 {
            stems.len()
        } else if stems.len() <= 28 {
            stems
                .iter()
                .map(|s| TurkishAlphabet::normalize_circumflex(s))
                .collect::<FxHashSet<String>>()
                .len()
        } else {
            stems.len()
        };
        let can_inline = base_stem_count <= 12
            && !cp.sfx_lines.iter().any(|r| r.contains('\''))
            && stems.iter().all(|s| {
                !s.contains('\'') && s.chars().skip(1).all(|c| !c.is_uppercase())
            });
        let max_add_len = if can_inline {
            cp.sfx_lines
                .iter()
                .filter_map(|r| r.split_whitespace().nth(1))
                .map(|p1| p1.split('/').next().unwrap_or(p1).len())
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        if !can_inline || stems.iter().any(|s| s.len() + max_add_len >= 100) {
            kept_paradigms.push(cp);
            continue;
        }

        removed_fids.insert(cp.flag_id);
        inlined_sfx_rules += cp.sfx_lines.len();
        inlined_blocks_cnt += 1;

        for st in stems {
            let st_is_nosug = all_caps_nosuggest.contains(st);
            for r in &cp.sfx_lines {
                let Some(p1) = r.split_whitespace().nth(1) else {
                    continue;
                };
                if let Some((app, cont)) = p1.split_once('/') {
                    let nw = format!("{st}{app}");
                    if forbidden_stems.contains(&nw) {
                        continue;
                    }
                    if st_is_nosug && !suggestible_stems.contains(&nw) {
                        all_caps_nosuggest.insert(nw.clone());
                    }
                    let mut cflags: Vec<u16> = cont
                        .split(',')
                        .filter_map(|t| t.parse::<u16>().ok())
                        .collect();
                    let ent = inlined_dic_entries.entry(nw).or_default();
                    if cflags.contains(&FLAG_NEEDAFFIX) {
                        cflags.retain(|&x| x != FLAG_NEEDAFFIX);
                        ent.bound_flags.extend(cflags);
                    } else {
                        ent.is_valid_bare = true;
                        ent.free_flags.extend(cflags);
                    }
                } else {
                    let nw = format!("{st}{p1}");
                    if forbidden_stems.contains(&nw) {
                        continue;
                    }
                    if st_is_nosug && !suggestible_stems.contains(&nw) {
                        all_caps_nosuggest.insert(nw.clone());
                    }
                    let ent = inlined_dic_entries.entry(nw).or_default();
                    ent.is_valid_bare = true;
                }
            }
        }
    }
    let compiled_paradigms = kept_paradigms;
    for fls in &mut ublock_final_flags {
        fls.retain(|f| !removed_fids.contains(f));
    }

    let l2_sfx_rules: usize = compiled_l2_blocks.iter().map(|(_, v)| v.len()).sum();
    let l1_sfx_rules: usize = compiled_paradigms.iter().map(|p| p.sfx_lines.len()).sum();
    let total_sfx_rules = l2_sfx_rules + l1_sfx_rules;
    println!(
        "[4/5] Factored & deduplicated into {} L2 + {} L1 SFX blocks ({} total SfxEntries; inlined {} low-fanout blocks / {} rules into .dic; covering {} paradigm-suffix pairs = {:.1}x compression!) in {:.2} s",
        compiled_l2_blocks.len(),
        compiled_paradigms.len(),
        total_sfx_rules,
        inlined_blocks_cnt,
        inlined_sfx_rules,
        total_covered_sufs,
        total_covered_sufs as f64 / (total_sfx_rules.max(1) as f64),
        t_fac.elapsed().as_secs_f64(),
    );

    let mut pkey_to_flags: FxHashMap<ParadigmKey, (Vec<u16>, bool)> = FxHashMap::default();
    for (&pk, &(opt_ub, needs_affix)) in &pkey_to_ublock {
        let fl = opt_ub
            .map(|u| ublock_final_flags[u].clone())
            .unwrap_or_default();
        pkey_to_flags.insert(pk, (fl, needs_affix));
    }

    // Write output files `tr-TR.aff` and `tr-TR.dic`
    let default_out_dir = manifest_dir.join("../dict");
    let out_dir_buf = std::env::var("HUNSPELL_OUT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or(default_out_dir);
    let out_dir = out_dir_buf.as_path();
    fs::create_dir_all(out_dir).expect("failed to create dict output dir");
    let aff_path = out_dir.join("tr-TR.aff");
    let dic_path = out_dir.join("tr-TR.dic");

    write_aff_file(&aff_path, &compiled_l2_blocks, &compiled_paradigms);
    let (dic_count, uniq_af_count, max_alen, max_homonyms) = write_dic_file(
        &dic_path,
        &stem_to_paradigms,
        &pkey_to_flags,
        &inlined_dic_entries,
        &forbidden_stems,
        &all_caps_nosuggest,
    );

    println!(
        "[5/5] Wrote tr-TR.aff & tr-TR.dic: {} dic lines, {} unique AF groups, max alen = {}, max homonyms = {} (<= 32 BDict limit) in {:.2} s",
        dic_count,
        uniq_af_count,
        max_alen,
        max_homonyms,
        t_start.elapsed().as_secs_f64()
    );
}

fn find_compound_p3sg_paradigms(
    morph: &TurkishMorphology<'_>,
    active_attr_mask: u32,
) -> [Option<ParadigmKey>; 4] {
    let mut back_unr_p3 = None;
    let mut front_unr_p3 = None;
    let mut back_rnd_p3 = None;
    let mut front_rnd_p3 = None;

    for id in 0..(morph.graph.item_count() as u32) {
        let item = morph.graph.item(id);
        if item.primary_pos() == PrimaryPos::Noun
            && item.root_attrs().contains(RootAttribute::CompoundP3sg)
        {
            let lemma = item.lemma();
            let mut scratch = AnalyzerScratch::default();
            morph
                .graph
                .find_prefix_matches(&lemma, false, None, &mut scratch.stem_matches);
            for sm in &scratch.stem_matches {
                if sm.canonical_surface == lemma.as_ref() {
                    let pkey = ParadigmKey {
                        mat_entry_state: sm.target.mat_entry_state(),
                        root_attrs_masked: item.root_attrs().0 & active_attr_mask,
                        primary_pos: PrimaryPos::Noun as u8,
                        secondary_pos: SecondaryPos::ProperNoun as u8,
                        special_root_id: 0,
                        root_surface_id: 0,
                        apostrophe_mode: 1,
                    };
                    if lemma.ends_with('ı')
                        && back_unr_p3.is_none()
                        && fst_accepts_suffix(morph, pkey, "'nda")
                    {
                        back_unr_p3 = Some(pkey);
                    } else if lemma.ends_with('i')
                        && front_unr_p3.is_none()
                        && fst_accepts_suffix(morph, pkey, "'nde")
                    {
                        front_unr_p3 = Some(pkey);
                    } else if lemma.ends_with('u')
                        && back_rnd_p3.is_none()
                        && fst_accepts_suffix(morph, pkey, "'nda")
                    {
                        back_rnd_p3 = Some(pkey);
                    } else if lemma.ends_with('ü')
                        && front_rnd_p3.is_none()
                        && fst_accepts_suffix(morph, pkey, "'nde")
                    {
                        front_rnd_p3 = Some(pkey);
                    }
                }
            }
        }
    }
    [back_unr_p3, front_unr_p3, back_rnd_p3, front_rnd_p3]
}

fn turkish_acronym_pronunciation(acro: &str) -> String {
    let Some(last) = acro.chars().last() else {
        return "a".to_string();
    };
    // Acronyms ending in a vowel (`TSİ`, `DSİ`, `TOKİ`, `İTÜ`, `ODTÜ`, `TÜFE`, `ÜFE`, `NATO`, `UNESCO`)
    // inflect according to their final vowel (`TSİ'de`, `TOKİ'nin`, `İTÜ'de`)!
    let low_all = TurkishAlphabet::to_lower_tr(acro);
    if let Some(lc) = low_all.chars().last() {
        if TurkishAlphabet::is_vowel(lc) {
            return low_all;
        }
    }
    match last {
        'B' => "be",
        'C' => "ce",
        'Ç' => "çe",
        'D' => "de",
        'F' => "fe",
        'G' => "ge",
        'Ğ' => "ğe",
        'H' => "he",
        'J' => "je",
        'K' => "ka",
        'L' => "le",
        'M' => "me",
        'N' => "ne",
        'P' => "pe",
        'Q' => "kü",
        'R' => "re",
        'S' => "se",
        'Ş' => "şe",
        'T' => "te",
        'V' => "ve",
        'W' => "dabılyu",
        'X' => "iks",
        'Y' => "ye",
        'Z' => "ze",
        _ => "e",
    }
    .to_string()
}

fn add_institutional_and_numeric_proper_stems(
    morph: &TurkishMorphology<'_>,
    active_attr_mask: u32,
    known_short_abbrvs: &FxHashSet<&'static str>,
    stem_to_paradigms: &mut BTreeMap<String, Vec<ParadigmKey>>,
    paradigm_stems_count: &mut FxHashMap<ParadigmKey, usize>,
    all_caps_nosuggest: &mut FxHashSet<String>,
) {
    let [back_unr_p3, front_unr_p3, back_rnd_p3, front_rnd_p3] =
        find_compound_p3sg_paradigms(morph, active_attr_mask);

    let inst_heads = [
        "Üniversitesi", "Belediyesi", "Cumhuriyeti", "Bakanlığı", "Mahallesi", "Hastanesi",
        "Valiliği", "Müdürlüğü", "Başkanlığı", "Kurumu", "Kurulu", "Enstitüsü", "Fakültesi",
        "Derneği", "Vakfı", "Ligi", "Şampiyonası", "Olimpiyatları", "Federasyonu", "Bankası",
        "Borsası", "Meclisi", "Mahkemesi", "Ajansı", "Örgütü", "Birliği", "Merkezi", "Komisyonu",
        "Konseyi", "İdaresi", "Teşkilatı", "Akademisi", "Lisesi", "Koleji", "Stadyumu",
        "Havalimanı", "Köprüsü", "Boğazı", "Denizi", "Gölü", "Dağı", "Ovası", "Adası",
        "Yarımadası", "Caddesi", "Sokağı", "Bulvarı", "Meydanı", "Parkı", "Sarayı", "Müzesi",
        "Kanunu", "Yönetmeliği", "Tebliği", "Kararnamesi", "Sözleşmesi", "Protokolü", "Raporu",
        "Endeksi", "Oranı", "Fonu", "Programı", "Projesi", "Sistemi", "Modeli", "Ödülü",
        "Festivali", "Fuarı", "Zirvesi", "Kongresi", "Sempozyumu", "Çalıştayı", "Devletleri",
        "Milletleri", "Krallığı", "Emirlikleri", "Prensliği", "Cumhuriyetleri", "Kulübü", "Mirası",
    ];

    for head in inst_heads {
        let opt_pk = if head.ends_with('ı') {
            back_unr_p3
        } else if head.ends_with('i') {
            front_unr_p3
        } else if head.ends_with('u') {
            back_rnd_p3
        } else if head.ends_with('ü') {
            front_rnd_p3
        } else {
            None
        };
        if let Some(pk) = opt_pk {
            let entry = stem_to_paradigms.entry(head.to_string()).or_default();
            if !entry.contains(&pk) {
                entry.push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
            }
        }
    }

    let proper_abs = morph
        .graph
        .bridge
        .root_abstract_state(zemberek_pack::stem_trie::root_slot::NOUN_PROPER_S);

    // Ensure every acronym in `known_short_abbrvs` (plus legal code acronyms `HMK`, `TMK`, `İİK`, `İYUK`, `VUK`) is explicitly registered!
    let extra_legal_acros = ["HMK", "TMK", "İİK", "İYUK", "VUK", "CMUK", "TBK", "TTK"];
    for acro in known_short_abbrvs.iter().copied().chain(extra_legal_acros) {
        if !acro.chars().all(|c| c.is_uppercase()) {
            continue;
        }
        if !stem_to_paradigms.contains_key(acro) {
            let exp = turkish_acronym_pronunciation(acro);
            let phono = zemberek_core::compute_morphemic_attributes(&exp, PhonoMask::EMPTY);
            let clean_phono = phono.0
                & !(PhoneticAttribute::ExpectsConsonant.bit()
                    | PhoneticAttribute::ExpectsVowel.bit()
                    | PhoneticAttribute::CannotTerminate.bit());
            if let Some(mat_st) = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono) {
                let pk = ParadigmKey {
                    mat_entry_state: mat_st,
                    root_attrs_masked: 0,
                    primary_pos: PrimaryPos::Noun as u8,
                    secondary_pos: SecondaryPos::Abbreviation as u8,
                    special_root_id: 0,
                    root_surface_id: 0,
                    apostrophe_mode: 3,
                };
                // For `K`-ending Turkish acronyms, both `'ka` (`SGK'ya`, `TCK'nın`) and `'ke` (`KHK'nin`, `TDK'ye`) occur in formal Turkish!
                stem_to_paradigms.entry(acro.to_string()).or_default().push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                if acro.ends_with('K') {
                    let phono_ke = zemberek_core::compute_morphemic_attributes("ke", PhonoMask::EMPTY);
                    let cp_ke = phono_ke.0
                        & !(PhoneticAttribute::ExpectsConsonant.bit()
                            | PhoneticAttribute::ExpectsVowel.bit()
                            | PhoneticAttribute::CannotTerminate.bit());
                    if let Some(ms_ke) = morph.graph.bridge.resolve_entry_state(proper_abs, cp_ke) {
                        let pk_ke = ParadigmKey { mat_entry_state: ms_ke, ..pk };
                        let ent = stem_to_paradigms.entry(acro.to_string()).or_default();
                        if !ent.contains(&pk_ke) {
                            ent.push(pk_ke);
                            *paradigm_stems_count.entry(pk_ke).or_insert(0) += 1;
                        }
                    }
                }
                if acro.starts_with('İ') {
                    all_caps_nosuggest.insert(acro.to_string());
                }
            }
        }
    }

    // 2. Numeric stems (`0..=2100`, plus zero-padded `01..=09` for clock/date tokens like `05'te`, `09'da`)
    // with exact Turkish numeral pronunciation apostrophe inflection, ordinals (`1'inci`), & distributives (`1'er`, `2'şer`)!
    let mut num_strings: Vec<String> = (0..=2100).map(|n| n.to_string()).collect();
    for z in 1..=9 {
        num_strings.push(format!("0{z}"));
    }

    for num_str in num_strings {
        let ending_word = TurkishNumeralEndingMachine::find(&num_str);
        if ending_word.is_empty() {
            continue;
        }
        let phono = zemberek_core::compute_morphemic_attributes(&ending_word, PhonoMask::EMPTY);
        let clean_phono = phono.0
            & !(PhoneticAttribute::ExpectsConsonant.bit()
                | PhoneticAttribute::ExpectsVowel.bit()
                | PhoneticAttribute::CannotTerminate.bit());
        if let Some(mat_st) = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono) {
            let pkey = ParadigmKey {
                mat_entry_state: mat_st,
                root_attrs_masked: 0,
                primary_pos: PrimaryPos::Noun as u8,
                secondary_pos: SecondaryPos::ProperNoun as u8,
                special_root_id: 0,
                root_surface_id: 0,
                apostrophe_mode: 3,
            };
            let entry = stem_to_paradigms.entry(num_str.clone()).or_default();
            if !entry.contains(&pkey) {
                entry.push(pkey);
                *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
            }
            if !num_str.starts_with('0') {
                let ord_suf = match ending_word {
                    "iki" | "yedi" | "yirmi" | "elli" => "nci",
                    "altı" => "ncı",
                    "bir" | "beş" | "sekiz" | "yetmiş" | "seksen" | "bin" => "inci",
                    "üç" | "dört" | "yüz" => "üncü",
                    "dokuz" | "on" | "otuz" => "uncu",
                    _ => "ıncı",
                };
                stem_to_paradigms.entry(format!("{num_str}'{ord_suf}")).or_default();

                let dist_suf = match ending_word {
                    "iki" | "yedi" | "yirmi" | "elli" => "şer",
                    "altı" => "şar",
                    "bir" | "üç" | "dört" | "beş" | "sekiz" | "yetmiş" | "seksen" | "yüz" | "bin" => "er",
                    _ => "ar",
                };
                stem_to_paradigms.entry(format!("{num_str}'{dist_suf}")).or_default();
            }
        }
    }
    // Also add 00 and 000 for split thousand tokens (`000'den`, `000'i`, `000'e`, `00'de`)
    for z in ["00", "000"] {
        for s in [
            "da", "de", "ta", "te", "dan", "den", "tan", "ten", "ün", "in", "ın", "un", "i", "e",
            "ü", "a", "lik", "lük", "lükte",
        ] {
            stem_to_paradigms.entry(format!("{z}'{s}")).or_default();
        }
    }
    // Inflecting lowercase Turkish unit abbreviations (`km'lik`, `km'ye`, `km'dir`, `cm'lik`, `kg'lık`, `dk'da`)
    for (unit_abbr, expansion) in [
        ("km", "kilometre"),
        ("cm", "santimetre"),
        ("mm", "milimetre"),
        ("mg", "miligram"),
        ("kg", "kilogram"),
        ("gr", "gram"),
        ("lt", "litre"),
        ("ml", "mililitre"),
        ("sn", "saniye"),
        ("dk", "dakika"),
        // Uppercase Turkish single-letter section/clause/group/grade stems (`A'nın`, `A'da`, `B'nin`, `B'li`, `C'ye`, `D'de`, `O'nun`)
        ("A", "a"), ("B", "be"), ("C", "ce"), ("Ç", "çe"), ("D", "de"), ("E", "e"),
        ("F", "fe"), ("G", "ge"), ("H", "he"), ("I", "ı"), ("İ", "i"), ("J", "je"),
        ("K", "ke"), ("L", "le"), ("M", "me"), ("N", "ne"), ("O", "o"), ("Ö", "ö"),
        ("P", "pe"), ("R", "re"), ("S", "se"), ("Ş", "şe"), ("T", "te"), ("U", "u"),
        ("Ü", "ü"), ("V", "ve"), ("Y", "ye"), ("Z", "ze"),
        ("X", "iks"), ("W", "dabılyu"), ("Q", "kü"),
        ("Euro", "euro"), ("No", "no"), ("NO", "no"), ("FETÖ", "fetö"),
        // Tier-3 standard alphanumeric codes (`SpellcheckWordIterator` includes `[0-9]` inside words!)
        ("5G", "beşge"), ("4G", "dörtge"), ("3G", "üçge"), ("2G", "ikige"),
        ("G20", "geyirmi"), ("G7", "geyedi"), ("G8", "gesekiz"),
        ("B12", "beoniki"), ("B6", "bealtı"), ("B1", "bebir"), ("B2", "beiki"), ("D3", "deüç"),
        ("F1", "efbir"), ("F16", "efonaltı"),
        ("U19", "uondokuz"), ("U21", "uyirmibir"), ("U17", "uonyedi"), ("U16", "uonaltı"),
        ("CO2", "ceiki"), ("H2O", "o"), ("H3N2", "neiki"), ("H1N1", "nebir"),
        ("A4", "adört"), ("A3", "aüç"), ("A5", "abeş"),
        ("D100", "deyüz"), ("E5", "ebeş"), ("TV8", "tevesekiz"), ("A101", "ayüzbir"),
        ("M1", "mebir"), ("M2", "meiki"), ("M3", "meüç"), ("M4", "medört"), ("M5", "mebeş"),
        ("3D", "üçde"), ("2D", "ikide"), ("4K", "dörtka"), ("8K", "sekizka"),
        ("MP3", "empeüç"), ("MP4", "empedört"),
    ] {
        let phono = zemberek_core::compute_morphemic_attributes(expansion, PhonoMask::EMPTY);
        let clean_phono = phono.0
            & !(PhoneticAttribute::ExpectsConsonant.bit()
                | PhoneticAttribute::ExpectsVowel.bit()
                | PhoneticAttribute::CannotTerminate.bit());
        if let Some(mat_st) = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono) {
            let pkey = ParadigmKey {
                mat_entry_state: mat_st,
                root_attrs_masked: 0,
                primary_pos: PrimaryPos::Noun as u8,
                secondary_pos: SecondaryPos::ProperNoun as u8,
                special_root_id: 0,
                root_surface_id: 0,
                apostrophe_mode: 3,
            };
            let entry = stem_to_paradigms.entry(unit_abbr.to_string()).or_default();
            if !entry.contains(&pkey) {
                entry.push(pkey);
                *paradigm_stems_count.entry(pkey).or_insert(0) += 1;
            }
        }
    }
    // Standard period-stripped Turkish title/legal/address abbreviations (Chrome's SpellcheckWordIterator strips trailing `.` from `Prof.`, `Dr.`, `Doç.`, etc.), Roman numerals (`I`..`XX`), glottal legal terms & fixed forms (`omuza`, `buruna`, `ağıza`, `adlî`, `re'sen`, `ti'ye`, `kadarki`)
    for fixed in [
        "md", "yy", "vb", "bkz", "vs", "vd", "kr", "min",
        "Dr", "Prof", "Doç", "Hz", "Av", "Uzm", "Op", "Alb", "Yrd", "Bşk",
        "Mah", "Cad", "Sk", "Sok", "Apt", "Tel", "Ltd", "Tic", "San",
        "İnş", "Müh", "Öğr", "Gör", "Arş", "İbn", "St", "Jr", "Cd",
        "No'lu", "NO'LU", "FETÖ'cü", "Euro'luk", "Sünni", "Sünniler", "Tüpraş",
        "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X",
        "XI", "XII", "XIII", "XIV", "XV", "XVI", "XVII", "XVIII", "XIX", "XX",
        "Kur'an", "Kur'an'da", "Kur'an'dan", "Kur'an'ın", "Kur'an'a", "Kur'an'ı",
        "mer'i", "mer'idir", "fer'i", "fer'idir", "nev'i", "nev'inden", "cüz'ü", "cüz'i",
        "re'sen", "Re'sen", "ti'ye",
        "omuza", "buruna", "kadarki", "mucibince", "rehni", "rehnin", "rehne",
        "müdafii", "müdafiin", "müdafiine", "müdafiinin", "müdafiinden",
    ] {
        stem_to_paradigms.entry(fixed.to_string()).or_default();
    }
}

// (removed unused helper)

fn resolve_proper_slot_pkey(
    morph: &TurkishMorphology<'_>,
    proper_abs: u16,
    p3sg_keys: &[Option<ParadigmKey>; 4],
    slot_name: &str,
    is_acronym: bool,
) -> Option<ParadigmKey> {
    let apos_mode = if is_acronym { 3 } else { 1 };
    let sec_pos = if is_acronym {
        SecondaryPos::Abbreviation as u8
    } else {
        SecondaryPos::ProperNoun as u8
    };
    match slot_name {
        "P3SG_a_ı" => return p3sg_keys[0],
        "P3SG_e_i" => return p3sg_keys[1],
        "P3SG_o_u" => return p3sg_keys[2],
        "P3SG_ö_ü" => return p3sg_keys[3],
        _ => {}
    }
    let exemplar = match slot_name {
        "VOW_a_ı" => "ankara",
        "VOW_e_i" => "türkiye",
        "VOW_o_u" => "baku",
        "VOW_ö_ü" => "inönü",
        "CONS_VOICED_a_ı" => "iran",
        "CONS_VLESS_a_ı" => "ırak",
        "CONS_VOICED_e_i" => "izmir",
        "CONS_VLESS_e_i" => "paris",
        "CONS_VOICED_o_u" => "samsun",
        "CONS_VLESS_o_u" => "sinop",
        "CONS_VOICED_ö_ü" => "eylül",
        "CONS_VLESS_ö_ü" => "türk",
        _ => return None,
    };
    let phono = zemberek_core::compute_morphemic_attributes(exemplar, PhonoMask::EMPTY);
    let clean_phono = phono.0
        & !(PhoneticAttribute::ExpectsConsonant.bit()
            | PhoneticAttribute::ExpectsVowel.bit()
            | PhoneticAttribute::CannotTerminate.bit());
    let ms = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono)?;
    Some(ParadigmKey {
        mat_entry_state: ms,
        root_attrs_masked: 0,
        primary_pos: PrimaryPos::Noun as u8,
        secondary_pos: sec_pos,
        special_root_id: 0,
        root_surface_id: 0,
        apostrophe_mode: apos_mode,
    })
}

fn add_modern_turkish_lemmas(
    morph: &TurkishMorphology<'_>,
    active_attr_mask: u32,
    train_counts: &FxHashMap<String, u32>,
    forbidden_stems: &FxHashSet<String>,
    english_proper_blocklist: &FxHashSet<&'static str>,
    vulgar_stems: &FxHashSet<String>,
    stem_to_paradigms: &mut BTreeMap<String, Vec<ParadigmKey>>,
    paradigm_stems_count: &mut FxHashMap<ParadigmKey, usize>,
    all_caps_nosuggest: &mut FxHashSet<String>,
) {
    let noun_abs = morph
        .graph
        .bridge
        .root_abstract_state(zemberek_pack::stem_trie::root_slot::NOUN_S);
    let proper_abs = morph
        .graph
        .bridge
        .root_abstract_state(zemberek_pack::stem_trie::root_slot::NOUN_PROPER_S);
    let p3sg_keys = find_compound_p3sg_paradigms(morph, active_attr_mask);

    fn register_noun_ex(
        morph: &TurkishMorphology<'_>,
        noun_abs: u16,
        active_attr_mask: u32,
        forbidden_stems: &FxHashSet<String>,
        stem_to_paradigms: &mut BTreeMap<String, Vec<ParadigmKey>>,
        paradigm_stems_count: &mut FxHashMap<ParadigmKey, usize>,
        lemma: &str,
        allow_voicing: bool,
        inv_harmony: bool,
    ) -> bool {
        if forbidden_stems.contains(lemma) || stem_to_paradigms.contains_key(lemma) {
            return false;
        }
        let ends_k_p_c_t = lemma.ends_with("lık")
            || lemma.ends_with("lik")
            || lemma.ends_with("luk")
            || lemma.ends_with("lük")
            || (allow_voicing
                && (lemma.ends_with('k')
                    || lemma.ends_with('p')
                    || lemma.ends_with('ç')
                    || lemma.ends_with('t')));

        let mut base_rattr = zemberek_core::RootAttrMask::EMPTY;
        if inv_harmony {
            base_rattr = base_rattr.with(RootAttribute::InverseHarmony);
        }

        if ends_k_p_c_t {
            let rattr = base_rattr.with(RootAttribute::Voicing);
            let mut phono_ec = zemberek_core::compute_morphemic_attributes(lemma, PhonoMask::EMPTY)
                .with(PhoneticAttribute::ExpectsConsonant);
            if inv_harmony {
                phono_ec.0 = (phono_ec.0 & !PhoneticAttribute::LastVowelBack.bit())
                    | PhoneticAttribute::LastVowelFrontal.bit();
            }
            if let Some(ms) = morph.graph.bridge.resolve_entry_state(noun_abs, phono_ec.0) {
                let pk = ParadigmKey {
                    mat_entry_state: ms,
                    root_attrs_masked: rattr.0 & active_attr_mask,
                    primary_pos: PrimaryPos::Noun as u8,
                    secondary_pos: SecondaryPos::None as u8,
                    special_root_id: 0,
                    root_surface_id: 0,
                    apostrophe_mode: 0,
                };
                stem_to_paradigms.entry(lemma.to_string()).or_default().push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
            }
            let mut chars: Vec<char> = lemma.chars().collect();
            if let Some(last) = chars.last_mut() {
                *last = match *last {
                    'k' => 'ğ',
                    'p' => 'b',
                    'ç' => 'c',
                    't' => 'd',
                    c => c,
                };
            }
            let soft: String = chars.into_iter().collect();
            let mut phono_ev = zemberek_core::compute_morphemic_attributes(&soft, PhonoMask::EMPTY)
                .with(PhoneticAttribute::ExpectsVowel)
                .with(PhoneticAttribute::CannotTerminate);
            if inv_harmony {
                phono_ev.0 = (phono_ev.0 & !PhoneticAttribute::LastVowelBack.bit())
                    | PhoneticAttribute::LastVowelFrontal.bit();
            }
            if let Some(ms_soft) = morph.graph.bridge.resolve_entry_state(noun_abs, phono_ev.0) {
                let pk_soft = ParadigmKey {
                    mat_entry_state: ms_soft,
                    root_attrs_masked: rattr.0 & active_attr_mask,
                    primary_pos: PrimaryPos::Noun as u8,
                    secondary_pos: SecondaryPos::None as u8,
                    special_root_id: 0,
                    root_surface_id: 0,
                    apostrophe_mode: 0,
                };
                stem_to_paradigms.entry(soft).or_default().push(pk_soft);
                *paradigm_stems_count.entry(pk_soft).or_insert(0) += 1;
            }
            true
        } else {
            let mut phono = zemberek_core::compute_morphemic_attributes(lemma, PhonoMask::EMPTY);
            if inv_harmony {
                phono.0 = (phono.0 & !PhoneticAttribute::LastVowelBack.bit())
                    | PhoneticAttribute::LastVowelFrontal.bit();
            }
            if let Some(ms) = morph.graph.bridge.resolve_entry_state(noun_abs, phono.0) {
                let pk = ParadigmKey {
                    mat_entry_state: ms,
                    root_attrs_masked: base_rattr.0 & active_attr_mask,
                    primary_pos: PrimaryPos::Noun as u8,
                    secondary_pos: SecondaryPos::None as u8,
                    special_root_id: 0,
                    root_surface_id: 0,
                    apostrophe_mode: 0,
                };
                stem_to_paradigms.entry(lemma.to_string()).or_default().push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                true
            } else {
                false
            }
        }
    }

    let register_noun = |morph: &TurkishMorphology<'_>,
                         noun_abs: u16,
                         active_attr_mask: u32,
                         forbidden_stems: &FxHashSet<String>,
                         stem_to_paradigms: &mut BTreeMap<String, Vec<ParadigmKey>>,
                         paradigm_stems_count: &mut FxHashMap<ParadigmKey, usize>,
                         lemma: &str,
                         allow_voicing: bool| {
        let _ = register_noun_ex(
            morph,
            noun_abs,
            active_attr_mask,
            forbidden_stems,
            stem_to_paradigms,
            paradigm_stems_count,
            lemma,
            allow_voicing,
            false,
        );
    };

    // High-value modern Turkish compounds/terms & international loans established in modern Turkish
    let modern_nouns = [
        ("farkındalık", true),
        ("sürdürülebilirlik", true),
        ("yazılımcılık", true),
        ("ekosistem", false),
        ("dijitalleşme", false),
        ("çevrimiçi", false),
        ("çevrimdışı", false),
        ("kapsayıcılık", true),
        ("karbonsuzlaşma", false),
        ("biyoçeşitlilik", true),
        ("dezenformasyon", false),
        ("inovasyon", false),
        ("otomasyon", false),
        ("optimizasyon", false),
        ("regülasyon", false),
        ("simülasyon", false),
        ("transformasyon", false),
        ("entegrasyon", false),
        ("koordinasyon", false),
        ("motivasyon", false),
        ("lokasyon", false),
        ("navigasyon", false),
        ("animasyon", false),
        ("manipülasyon", false),
        ("siber", false),
        ("ölçeklenebilirlik", true),
        ("erişilebilirlik", true),
        ("kullanılabilirlik", true),
        ("taşınabilirlik", true),
        ("izlenebilirlik", true),
        ("yenilenebilirlik", true),
        ("mikroişlemci", false),
        ("yarıiletken", false),
        ("nanoteknoloji", false),
        ("biyoteknoloji", false),
        ("kripto", false),
        ("blokzincir", false),
        ("fintek", false),
        ("podcast", false),
        ("selfie", false),
        ("influencer", false),
        ("pandemi", false),
        ("varyant", false),
        ("bilişsel", false),
        ("yönetişim", false),
        ("özyönetim", false),
        ("özgüven", false),
        ("özveri", false),
        ("empati", false),
        ("empatik", false),
        ("proaktif", false),
        ("interaktif", false),
        ("algoritmik", false),
        ("paydaş", false),
        ("kapsayıcı", false),
        ("internet", false),
        ("arabulucu", false),
        ("arabuluculuk", true),
        ("uzlaştırmacı", false),
        ("uzlaştırmacılık", true),
        ("uyuşmazlık", true),
        ("yüklenici", false),
        ("kemalist", false),
        ("marksist", false),
        ("olimpiyat", false),
        ("yargıtay", false),
        ("danıştay", false),
        ("müdafi", false),
        ("mükerrir", false),
        ("muvafakat", false),
        ("tevhid", false),
        ("mutad", false),
        ("inşai", false),
        ("nolu", false),
        ("rapçi", false),
        ("metamfetamin", false),
        ("alpin", false),
        ("elebaşılık", true),
        // July 2023 TDK 12th Edition Güncel Türkçe Sözlük updates:
        ("ünvan", false),
        ("çibörek", true),
        ("yakantop", false),
        ("akçaarmut", true),
        ("yörük", true),
        ("sultanefendi", false),
    ];
    for (w, v) in modern_nouns {
        register_noun(
            morph,
            noun_abs,
            active_attr_mask,
            forbidden_stems,
            stem_to_paradigms,
            paradigm_stems_count,
            w,
            v,
        );
    }

    // Canonical global tech/media platforms & proper nouns frequently inflected with Turkish apostrophes (`WhatsApp'ta`, `YouTube'da`, `Netflix'in`, `Windows'ta`, `Linux'ta`)
    for (prop_name, pron) in [
        ("WhatsApp", "vatsap"),
        ("Whatsapp", "vatsap"),
        ("YouTube", "yutup"),
        ("Instagram", "instagram"),
        ("Facebook", "feysbuk"),
        ("TikTok", "tiktok"),
        ("LinkedIn", "linkdin"),
        ("Telegram", "telegram"),
        ("Spotify", "spotifay"),
        ("Wikipedia", "vikipediya"),
        ("Netflix", "netfliks"),
        ("Twitter", "tivitır"),
        ("Google", "gugıl"),
        ("Android", "android"),
        ("Microsoft", "maykrosoft"),
        ("Windows", "vindovs"),
        ("Linux", "linuks"),
        ("Apple", "epıl"),
        ("Samsung", "samsung"),
        ("Huawei", "huavey"),
        ("Xiaomi", "şaomi"),
        ("OpenAI", "opıneyay"),
        ("ChatGPT", "çetcipti"),
        ("DeepSeek", "dipsik"),
        ("Ofis", "ofis"),
    ] {
        let phono = zemberek_core::compute_morphemic_attributes(pron, PhonoMask::EMPTY);
        let clean_phono = phono.0
            & !(PhoneticAttribute::ExpectsConsonant.bit()
                | PhoneticAttribute::ExpectsVowel.bit()
                | PhoneticAttribute::CannotTerminate.bit());
        if let Some(ms) = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono) {
            let pk = ParadigmKey {
                mat_entry_state: ms,
                root_attrs_masked: 0,
                primary_pos: PrimaryPos::Noun as u8,
                secondary_pos: SecondaryPos::ProperNoun as u8,
                special_root_id: 0,
                root_surface_id: 0,
                apostrophe_mode: 1,
            };
            let entry = stem_to_paradigms.entry(prop_name.to_string()).or_default();
            if !entry.contains(&pk) {
                entry.push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
            }
        }
    }

    let lex_dir = resolve_corpus_root().join("lexicon_mining");
    let pr_tsv = lex_dir.join("1_existing_proper_pr_fixes.tsv");
    let new_prop_tsv = lex_dir.join("4_new_proper_and_acronyms_with_apos.tsv");
    let oov_tsv = lex_dir.join("3_common_oov_paradigm_candidates.tsv");

    // Non-proper function words / numerals whose sentence-initial capitalization must NOT become ProperNouns
    let closed_class_block: FxHashSet<&'static str> = [
        "bu", "şu", "ne", "kim", "ve", "ile", "ama", "fakat", "ancak", "çünkü", "daha", "çok",
        "en", "her", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz", "on",
        "yirmi", "otuz", "kırk", "elli", "yüz", "bin", "milyon", "milyar", "ben", "sen", "biz",
        "siz", "onlar", "kendi", "tüm", "bütün", "bazı", "hiç", "hiçbir", "aynı", "diğer", "başka",
        "gibi", "için", "göre", "kadar", "sonra", "önce", "üzere", "karşı", "doğru", "rağmen",
        "istanbul", "izmir", "islam", "ığdır", "ısparta",
    ]
    .into_iter()
    .collect();

    let mut added_pr_slots = 0usize;
    let mut added_proper = 0usize;
    let mut added_common = 0usize;

    if pr_tsv.is_file() && new_prop_tsv.is_file() {
        let pr_txt = fs::read_to_string(&pr_tsv).unwrap_or_default();
        let np_txt = fs::read_to_string(&new_prop_tsv).unwrap_or_default();

        // Collect all bases that have a `P3SG_*` institutional/compound head slot so we suppress spurious `VOW_*` duplicates (`*Belediyesi'ye`, `*Kanunu'ya`)!
        let mut p3sg_bases: FxHashSet<String> = FxHashSet::default();
        for line in pr_txt.lines() {
            let mut cols = line.split('\t');
            let Some(base) = cols.next() else { continue };
            let Some(slot) = cols.next() else { continue };
            if slot.starts_with("P3SG_") {
                p3sg_bases.insert(base.to_string());
            }
        }
        for line in np_txt.lines() {
            let mut cols = line.split('\t');
            let Some(base) = cols.next() else { continue };
            let _ = cols.next();
            let Some(slot) = cols.next() else { continue };
            if slot.starts_with("P3SG_") {
                p3sg_bases.insert(base.to_string());
            }
        }

        // 1. Apply empirical `Pr:` / bimodal foreign & acronym harmony fixes (`1_existing_proper_pr_fixes.tsv`)
        for line in pr_txt.lines() {
            let mut cols = line.split('\t');
            let Some(base) = cols.next() else { continue };
            let Some(slot) = cols.next() else { continue };
            let apos_tot: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let _votes: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let fcnt: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let has_digit = base.chars().any(|c| c.is_ascii_digit()) && base.chars().any(char::is_alphabetic);
            let min_apos = if has_digit { 25 } else { 45 };
            if apos_tot < min_apos || fcnt < 3 {
                continue;
            }
            if slot.starts_with("VOW_") && p3sg_bases.contains(base) {
                continue;
            }
            let low = TurkishAlphabet::to_lower_tr(base);
            if english_proper_blocklist.contains(low.as_str())
                || closed_class_block.contains(low.as_str())
                || forbidden_stems.contains(&low)
                || vulgar_stems.contains(&low)
            {
                continue;
            }
            if !has_digit && !stem_to_paradigms.contains_key(base) {
                continue;
            }
            let is_acro = base.chars().count() >= 2 && base.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
            let mut slots_to_add = vec![slot];
            if base.ends_with('X') && slot == "CONS_VOICED_e_i" {
                slots_to_add.push("CONS_VLESS_e_i");
            }
            for s in slots_to_add {
                if let Some(pk) = resolve_proper_slot_pkey(morph, proper_abs, &p3sg_keys, s, is_acro) {
                    let ent = stem_to_paradigms.entry(base.to_string()).or_default();
                    if !ent.contains(&pk) {
                        ent.push(pk);
                        *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                        added_pr_slots += 1;
                    }
                    if base.starts_with('İ') {
                        let all_caps = TurkishAlphabet::to_upper_tr(base);
                        if all_caps != base {
                            all_caps_nosuggest.insert(all_caps.clone());
                            let ent_uc = stem_to_paradigms.entry(all_caps).or_default();
                            if !ent_uc.contains(&pk) {
                                ent_uc.push(pk);
                                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
        }

        // 2. Add leak-free 1.61B-word attested ProperNouns, Capitalized Surname/Place Homographs & Acronyms (`4_new_proper_and_acronyms_with_apos.tsv`)
        for line in np_txt.lines() {
            let mut cols = line.split('\t');
            let Some(base) = cols.next() else { continue };
            let is_acro = cols.next() == Some("true");
            let Some(slot) = cols.next() else { continue };
            let apos_tot: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let bare_mid: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let fcnt: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let has_digit = base.chars().any(|c| c.is_ascii_digit()) && base.chars().any(char::is_alphabetic);
            let passes_threshold = (apos_tot >= 30 && fcnt >= 3 && (bare_mid >= 8 || apos_tot >= 70 || has_digit))
                || (bare_mid >= 40 && apos_tot >= 10 && fcnt >= 4);
            if !passes_threshold {
                continue;
            }
            if slot.starts_with("VOW_") && p3sg_bases.contains(base) {
                continue;
            }
            if matches!(
                base,
                "Istanbul" | "Islam" | "Islamic" | "Izmir" | "Iğdir" | "İzmır" | "TÜrkiye"
                    | "Türkİye" | "Türkıye" | "Turkiye" | "TURKIYE" | "TURKİYE" | "Beşıktaş"
                    | "Dışışleri" | "Benım" | "Kadiköy"
                    | "Yenikapi" | "Hrıstiyan" | "Hırıstiyan" | "Hiristiyan" | "Cebıt" | "Emıtt"
                    | "Insıder" | "Internatıonal" | "Lınkedın" | "Mcıntyre" | "Reıdın" | "Shıeld"
                    | "Unıversıade" | "Tıkrit" | "Tıkriti" | "İşid" | "Işid" | "ISTANBUL"
                    | "TÜRKIYE" | "IZMIR" | "İZMIR" | "ISLAM" | "IĞDIR" | "IŞID" | "İŞID"
                    | "AIHM" | "BIST" | "GSYIH" | "IMKB" | "IKSV" | "ITSO" | "IDEF" | "IKDP"
                    | "IHA" | "BEŞIKTAŞ" | "DIŞIŞLERI"
            ) || base.starts_with("Hıristiyan")
                || base.starts_with("Hrıstiyan")
                || base.starts_with("Hırıstiyan")
                || base.starts_with("Hiristiyan")
            {
                continue;
            }
            let low = TurkishAlphabet::to_lower_tr(base);
            if english_proper_blocklist.contains(low.as_str())
                || closed_class_block.contains(low.as_str())
                || forbidden_stems.contains(&low)
                || vulgar_stems.contains(&low)
            {
                continue;
            }
            if !is_acro && !has_digit && !base.chars().any(TurkishAlphabet::is_vowel) {
                continue;
            }
            let mut slots_to_add = vec![slot];
            if base.ends_with('X') && slot == "CONS_VOICED_e_i" {
                slots_to_add.push("CONS_VLESS_e_i");
            }
            for s in slots_to_add {
                if let Some(pk) = resolve_proper_slot_pkey(morph, proper_abs, &p3sg_keys, s, is_acro) {
                    let ent = stem_to_paradigms.entry(base.to_string()).or_default();
                    if !ent.contains(&pk) {
                        ent.push(pk);
                        *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                        added_proper += 1;
                    }
                    if base.starts_with('İ') {
                        let all_caps = TurkishAlphabet::to_upper_tr(base);
                        if all_caps != base {
                            all_caps_nosuggest.insert(all_caps.clone());
                            let ent_uc = stem_to_paradigms.entry(all_caps).or_default();
                            if !ent_uc.contains(&pk) {
                                ent_uc.push(pk);
                                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    // Bare lowercase domain / URL segments (`NOSUGGEST`, 0 affixes) so Chrome's `SpellcheckLanguage::IsValidContraction`
    // accepts dot-separated domain tokens (`Enpara.com`, `Google.com`, `Türkiye.gov.tr`, `odtu.edu.tr`) without suggesting them for typos.
    for dom in ["com", "gov", "edu", "www", "http", "https", "tr", "io", "ai", "dev", "app"] {
        if !stem_to_paradigms.contains_key(dom) {
            stem_to_paradigms.insert(dom.to_string(), Vec::new());
            all_caps_nosuggest.insert(dom.to_string());
        }
    }

    // 3. Add leak-free 1.61B-word validated OOV common nouns/adjectives (`3_common_oov_paradigm_candidates.tsv`)
    if oov_tsv.is_file() {
        let ascii_skel = |s: &str| -> String {
            TurkishAlphabet::to_lower_tr(s)
                .chars()
                .map(|c| match c {
                    'ç' => 'c',
                    'ğ' => 'g',
                    'ı' => 'i',
                    'ö' => 'o',
                    'ş' => 's',
                    'ü' => 'u',
                    'â' => 'a',
                    'î' => 'i',
                    'û' => 'u',
                    x => x,
                })
                .collect()
        };
        let mut existing_prop_skels: FxHashSet<String> = FxHashSet::default();
        let mut existing_common_skel_max_freq: FxHashMap<String, u32> = FxHashMap::default();
        for id in 0..(morph.graph.item_count() as u32) {
            let it = morph.graph.item(id);
            let lem = it.lemma();
            let sk = ascii_skel(&lem);
            if it.secondary_pos() == SecondaryPos::ProperNoun {
                existing_prop_skels.insert(sk);
            } else {
                let f = train_counts.get(lem.as_ref()).copied().unwrap_or(0);
                let cur = existing_common_skel_max_freq.entry(sk).or_insert(0);
                if f > *cur {
                    *cur = f;
                }
            }
        }

        let mut scratch = AnalyzerScratch::default();
        if let Ok(oov_txt) = fs::read_to_string(&oov_tsv) {
            for line in oov_txt.lines() {
                let mut cols = line.split('\t');
                let Some(lemma) = cols.next() else { continue };
                let voic = cols.next() == Some("true");
                let inv_h = cols.next() == Some("true");
                let bare_f: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let _inf_f: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let slots: usize = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let fcnt: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                if bare_f < 80 || slots < 4 || fcnt < 4 || stem_to_paradigms.contains_key(lemma) {
                    continue;
                }
                // Block asciified/diacritic-swapped degradations of existing ProperNouns (`turkiye` vs `Türkiye`, `istanbul` vs `İstanbul`)
                // and common words (`nufüs` vs `nüfus`, `ogrenci` vs `öğrenci`)!
                let sk = ascii_skel(lemma);
                let cap = TurkishAlphabet::capitalize_tr(lemma);
                let cap_f = train_counts.get(&cap).copied().unwrap_or(0);
                if (stem_to_paradigms.contains_key(&cap) && cap_f > bare_f)
                    || (existing_prop_skels.contains(&sk) && bare_f < 25_000)
                {
                    continue;
                }
                if let Some(&canon_f) = existing_common_skel_max_freq.get(&sk) {
                    if canon_f >= bare_f.saturating_mul(3) {
                        continue;
                    }
                }
                // Reject genitive `-ın/-in/-un/-ün` inflections of existing stems (`bloğun`, `santralların`)
                if let Some(stem_cand) = lemma
                    .strip_suffix("ın")
                    .or_else(|| lemma.strip_suffix("in"))
                    .or_else(|| lemma.strip_suffix("un"))
                    .or_else(|| lemma.strip_suffix("ün"))
                {
                    let mut unsoft = stem_cand.to_string();
                    if unsoft.ends_with('ğ') {
                        unsoft.pop();
                        unsoft.push('k');
                    }
                    if !morph.analyze_word(&unsoft, None, &mut scratch).analyses.is_empty()
                        || !morph.analyze_word(stem_cand, None, &mut scratch).analyses.is_empty()
                    {
                        continue;
                    }
                }
                if register_noun_ex(
                    morph,
                    noun_abs,
                    active_attr_mask,
                    forbidden_stems,
                    stem_to_paradigms,
                    paradigm_stems_count,
                    lemma,
                    voic,
                    inv_h,
                ) {
                    added_common += 1;
                }
            }
        }
    } else {
        // Fallback when pre-mined `lexicon_mining/` TSVs are absent (e.g. CI without local 41 GiB corpus)
        let mut scratch = AnalyzerScratch::default();
        let mut proper_appos_counts: FxHashMap<String, u32> = FxHashMap::default();
        let mut oov_lower_candidates: Vec<(&String, u32)> = Vec::new();

        for (tok, &cnt) in train_counts {
            if let Some(apos_idx) = tok.find('\'') {
                if apos_idx >= 2 && tok.chars().next().is_some_and(char::is_uppercase) {
                    let base = &tok[..apos_idx];
                    if is_valid_tr_stem_chars(base) {
                        *proper_appos_counts.entry(base.to_string()).or_insert(0) += cnt;
                    }
                }
            } else if cnt >= 40
                && tok.chars().all(char::is_lowercase)
                && tok.chars().count() >= 4
                && is_valid_tr_stem_chars(tok)
                && !has_foreign_chars(tok)
                && !forbidden_stems.contains(tok)
            {
                oov_lower_candidates.push((tok, cnt));
            }
        }

        for (pbase, tot_cnt) in proper_appos_counts {
            if tot_cnt < 20 || stem_to_paradigms.contains_key(&pbase) {
                continue;
            }
            if !pbase.chars().any(TurkishAlphabet::is_vowel) {
                continue;
            }
            let phono = zemberek_core::compute_morphemic_attributes(
                &TurkishAlphabet::to_lower_tr(&pbase),
                PhonoMask::EMPTY,
            );
            let clean_phono = phono.0
                & !(PhoneticAttribute::ExpectsConsonant.bit()
                    | PhoneticAttribute::ExpectsVowel.bit()
                    | PhoneticAttribute::CannotTerminate.bit());
            if let Some(ms) = morph.graph.bridge.resolve_entry_state(proper_abs, clean_phono) {
                let pk = ParadigmKey {
                    mat_entry_state: ms,
                    root_attrs_masked: 0,
                    primary_pos: PrimaryPos::Noun as u8,
                    secondary_pos: SecondaryPos::ProperNoun as u8,
                    special_root_id: 0,
                    root_surface_id: 0,
                    apostrophe_mode: 1,
                };
                stem_to_paradigms.entry(pbase).or_default().push(pk);
                *paradigm_stems_count.entry(pk).or_insert(0) += 1;
                added_proper += 1;
            }
        }

        for (w, _cnt) in oov_lower_candidates {
            if !w.chars().any(TurkishAlphabet::is_vowel) || stem_to_paradigms.contains_key(w) {
                continue;
            }
            let ana = morph.analyze_word(w, None, &mut scratch);
            let covered_by_lower = ana.analyses.iter().any(|a| {
                a.item.secondary_pos(&morph.graph) != SecondaryPos::ProperNoun
                    && stem_to_paradigms.contains_key(a.stem())
            });
            if covered_by_lower {
                continue;
            }
            let inflections = [
                format!("{w}lar"),
                format!("{w}ler"),
                format!("{w}da"),
                format!("{w}de"),
                format!("{w}ta"),
                format!("{w}te"),
                format!("{w}dan"),
                format!("{w}den"),
                format!("{w}tan"),
                format!("{w}ten"),
                format!("{w}ın"),
                format!("{w}in"),
                format!("{w}un"),
                format!("{w}ün"),
                format!("{w}nın"),
                format!("{w}nin"),
            ];
            let inf_hits = inflections
                .iter()
                .filter(|inf| train_counts.get(*inf).copied().unwrap_or(0) >= 5)
                .count();
            if inf_hits >= 2 {
                let voicing = w.ends_with("lık")
                    || w.ends_with("lik")
                    || w.ends_with("luk")
                    || w.ends_with("lük");
                register_noun(
                    morph,
                    noun_abs,
                    active_attr_mask,
                    forbidden_stems,
                    stem_to_paradigms,
                    paradigm_stems_count,
                    w,
                    voicing,
                );
                added_common += 1;
            }
        }
    }
    println!(
        "      Added {} Pr:/bimodal slots, {} new proper/acronym stems, and {} common OOV lemmas from train corpora",
        added_pr_slots, added_proper, added_common
    );
}

/// Analyzes frequent surface types in `train_counts` against `stem_to_paradigms` to ensure
/// every empirically attested suffix in 2019-2024 Turkish prose is included in its paradigm!
/// In TDK orthography, derivational suffixes (`-lı`, `-lık`, `-sız`, `-cık`, `-cağız`, `-ca`, `-daş`, `-cı`)
/// NEVER take an apostrophe on proper nouns (`*Kemal'cık` and `*Türk'çe` are invalid; `Türkçe` and `İstanbullu` are unquoted!).
fn is_disallowed_apostrophe_derivation(suf: &str) -> bool {
    let Some(rest) = suf.strip_prefix('\'') else {
        return false;
    };
    const BAD_PREFIXES: &[&str] = &[
        "cağız", "ceğiz", "çağız", "çeğiz",
        "cık", "cik", "cuk", "cük", "çık", "çik", "çuk", "çük",
        "cığ", "ciğ", "cuğ", "cüğ", "çığ", "çiğ", "çuğ", "çüğ",
        "lık", "lik", "luk", "lük", "lığ", "liğ", "luğ", "lüğ",
        "lı", "li", "lu", "lü",
        "sız", "siz", "suz", "süz",
        "cı", "ci", "cu", "cü", "çı", "çi", "çu", "çü",
        "ca", "ce", "ça", "çe",
        "daş", "deş", "taş", "teş",
        "sal", "sel", "gil", "msı", "msi",
        "laş", "leş", "lan", "len",
    ];
    BAD_PREFIXES.iter().any(|p| rest.starts_with(p))
        || rest.contains("laş")
        || rest.contains("leş")
        || rest.contains("lan")
        || rest.contains("len")
}

fn is_disallowed_acronym_apostrophe_derivation(suf: &str) -> bool {
    let Some(rest) = suf.strip_prefix('\'') else {
        return false;
    };
    const BAD_ACRO_PREFIXES: &[&str] = &[
        "cağız", "ceğiz", "çağız", "çeğiz",
        "cık", "cik", "cuk", "cük", "çık", "çik", "çuk", "çük",
        "cığ", "ciğ", "cuğ", "cüğ", "çığ", "çiğ", "çuğ", "çüğ",
        "daş", "deş", "taş", "teş",
        "sal", "sel", "gil", "msı", "msi",
        "laş", "leş", "lan", "len",
    ];
    BAD_ACRO_PREFIXES.iter().any(|p| rest.starts_with(p))
        || rest.contains("laş")
        || rest.contains("leş")
        || rest.contains("lan")
        || rest.contains("len")
}

fn mine_empirical_suffixes(
    morph: &TurkishMorphology<'_>,
    train_counts: &FxHashMap<String, u32>,
    stem_to_paradigms: &BTreeMap<String, Vec<ParadigmKey>>,
    paradigm_stems_count: &FxHashMap<ParadigmKey, usize>,
) -> FxHashMap<ParadigmKey, Vec<String>> {
    let is_billion_scale = train_counts.len() > 1_500_000;
    let min_word_cnt = if is_billion_scale { 6u32 } else { 2u32 };

    let frequent_words: Vec<(&String, u32)> = train_counts
        .iter()
        .filter_map(|(w, &c)| {
            if c >= min_word_cnt && !has_foreign_chars(w) {
                Some((w, c))
            } else {
                None
            }
        })
        .collect();

    let per_chunk: Vec<FxHashMap<ParadigmKey, FxHashMap<String, (u32, u64)>>> = frequent_words
        .par_chunks(4096)
        .map(|chunk| {
            let mut local: FxHashMap<ParadigmKey, FxHashMap<String, (u32, u64)>> =
                FxHashMap::default();
            for &(word, wcnt) in chunk {
                for (byte_idx, _) in word.char_indices().skip(1) {
                    let pref = &word[..byte_idx];
                    let suf = &word[byte_idx..];
                    if suf.is_empty() || suf.len() > 34 {
                        continue;
                    }
                    if let Some(pkeys) = stem_to_paradigms.get(pref) {
                        for &pk in pkeys {
                            if pk.apostrophe_mode == 2 {
                                continue;
                            }
                            if matches!(pk.apostrophe_mode, 1 | 3) != suf.starts_with('\'') {
                                continue;
                            }
                            if fst_accepts_suffix(morph, pk, suf) {
                                let ent = local
                                    .entry(pk)
                                    .or_default()
                                    .entry(suf.to_string())
                                    .or_insert((0, 0));
                                ent.0 += 1;
                                ent.1 += wcnt as u64;
                            }
                        }
                    }
                }
            }
            local
        })
        .collect();

    let mut merged: FxHashMap<ParadigmKey, FxHashMap<String, (u32, u64)>> = FxHashMap::default();
    for map in per_chunk {
        for (pk, smap) in map {
            let dst = merged.entry(pk).or_default();
            for (s, (stems, occs)) in smap {
                let e = dst.entry(s).or_insert((0, 0));
                e.0 += stems;
                e.1 += occs;
            }
        }
    }
    merged
        .into_iter()
        .map(|(pk, smap)| {
            let p_stems = paradigm_stems_count.get(&pk).copied().unwrap_or(1);
            let mut v: Vec<String> = smap
                .into_iter()
                .filter_map(|(s, (stems, occs))| {
                    let keep = if !is_billion_scale {
                        stems >= 1
                    } else if p_stems >= 15 {
                        stems >= 2 || occs >= 25
                    } else if p_stems >= 3 {
                        stems >= 2 || occs >= 15
                    } else {
                        occs >= 8
                    };
                    if keep { Some(s) } else { None }
                })
                .collect();
            v.sort();
            (pk, v)
        })
        .collect()
}

#[derive(Default)]
struct InlinedDicEntry {
    is_valid_bare: bool,
    free_flags: Vec<u16>,
    bound_flags: Vec<u16>,
}

struct CompiledParadigm {
    flag_id: u16,
    sfx_lines: Vec<String>, // body lines: `0 add .` or `0 add/cont .`
}

fn write_aff_file(
    aff_path: &Path,
    compiled_l2_blocks: &[(u16, Vec<String>)],
    compiled_paradigms: &[CompiledParadigm],
) {
    let file = File::create(aff_path).expect("failed to create .aff");
    let mut w = BufWriter::with_capacity(1 << 20, file);

    writeln!(w, "# Modern Turkish Hunspell Dictionary (zemberek-hunspell-tr v2.0.1)").unwrap();
    writeln!(w, "# Generated from Zemberek-NLP 2026 Lexicon & Materialized FST").unwrap();
    writeln!(w, "# License: Apache-2.0").unwrap();
    writeln!(w, "LANG tr_TR").unwrap();
    writeln!(w, "SET UTF-8").unwrap();
    writeln!(w, "TRY aeınrlkdtmsuyboüiöşçğzgvcphfj'İI").unwrap();
    writeln!(
        w,
        "KEY qwertyuıopğü|asdfghjklşi|zxcvbnmöç|qaz|wsx|edc|rfv|tgb|yhn|ujm|ıkö|olç|pşğ|sdx"
    )
    .unwrap();
    writeln!(w, "WORDCHARS '’‘ʼ0123456789.").unwrap();
    writeln!(w, "ICONV 3").unwrap();
    writeln!(w, "ICONV ’ '").unwrap();
    writeln!(w, "ICONV ‘ '").unwrap();
    writeln!(w, "ICONV ʼ '").unwrap();
    writeln!(w, "FLAG num").unwrap();
    writeln!(w, "NEEDAFFIX {FLAG_NEEDAFFIX}").unwrap();
    writeln!(w, "FORBIDDENWORD {FLAG_FORBIDDEN}").unwrap();
    writeln!(w, "NOSUGGEST {FLAG_NOSUGGEST}").unwrap();
    writeln!(w, "MAXCPDSUGS 0").unwrap();
    writeln!(w, "NOSPLITSUGS").unwrap();
    writeln!(w).unwrap();

    writeln!(w, "MAP 7").unwrap();
    writeln!(w, "MAP iıİIîÎ").unwrap();
    writeln!(w, "MAP sşSŞ").unwrap();
    writeln!(w, "MAP gğGĞ").unwrap();
    writeln!(w, "MAP cçCÇ").unwrap();
    writeln!(w, "MAP oöOÖ").unwrap();
    writeln!(w, "MAP uüUÜûÛ").unwrap();
    writeln!(w, "MAP aâAÂ").unwrap();
    writeln!(w).unwrap();

    let reps = build_turkish_rep_table();
    let mut seen_rep: FxHashSet<(String, String)> = FxHashSet::default();
    let mut clean_reps: Vec<(String, String)> = Vec::new();
    for (pat, rep) in reps {
        if pat != rep && seen_rep.insert((pat.to_string(), rep.to_string())) {
            clean_reps.push((pat.to_string(), rep.to_string()));
        }
    }
    // Auto-expand back<->front inflected REP pairs for `a<->e` forbidden stems so 3-vowel harmony shifts (`meyvasına -> meyvesine`, `acentasında -> acentesinde`) rank #1!
    let back_sufs = [
        "sı", "sına", "sını", "sında", "sından", "sının", "sıyla",
        "lar", "ları", "ların", "lara", "larda", "lardan",
        "ya", "yı", "da", "dan", "nın", "yla",
    ];
    let front_sufs = [
        "si", "sine", "sini", "sinde", "sinden", "sinin", "siyle",
        "ler", "leri", "lerin", "lere", "lerde", "lerden",
        "ye", "yi", "de", "den", "nin", "yle",
    ];
    for (wrong_back, right_front) in [("meyva", "meyve"), ("acenta", "acente"), ("kurdela", "kurdele")] {
        for (bs, fs) in back_sufs.iter().zip(front_sufs.iter()) {
            let p = format!("{wrong_back}{bs}");
            let r = format!("{right_front}{fs}");
            if seen_rep.insert((p.clone(), r.clone())) {
                clean_reps.push((p, r));
            }
        }
    }
    for (wrong_front, right_back) in [("adele", "adale")] {
        for (fs, bs) in front_sufs.iter().zip(back_sufs.iter()) {
            let p = format!("{wrong_front}{fs}");
            let r = format!("{right_back}{bs}");
            if seen_rep.insert((p.clone(), r.clone())) {
                clean_reps.push((p, r));
            }
        }
    }
    // Lever 4: Append data-driven train-only `REP` confusion pairs (`8_mined_rep_pairs.tsv`)
    let mined_rep_tsv = resolve_corpus_root().join("lexicon_mining/8_mined_rep_pairs.tsv");
    if mined_rep_tsv.is_file() {
        if let Ok(txt) = fs::read_to_string(&mined_rep_tsv) {
            for line in txt.lines() {
                if clean_reps.len() >= 1250 {
                    break;
                }
                let mut cols = line.split('\t');
                let Some(pat) = cols.next() else { continue };
                let Some(rep) = cols.next() else { continue };
                let sup: u32 = cols.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let kind = cols.next().unwrap_or("");
                let min_sup = if kind == "suffix" { 25 } else { 8 };
                if sup >= min_sup
                    && pat != rep
                    && !pat.starts_with("makina")
                    && pat.chars().count() >= 3
                    && seen_rep.insert((pat.to_string(), rep.to_string()))
                {
                    clean_reps.push((pat.to_string(), rep.to_string()));
                }
            }
        }
    }
    writeln!(w, "REP {}", clean_reps.len()).unwrap();
    for (pat, rep) in &clean_reps {
        writeln!(w, "REP {pat} {rep}").unwrap();
    }
    writeln!(w).unwrap();

    // Emit deduplicated Layer 2 continuation SFX blocks
    for (fid, lines) in compiled_l2_blocks {
        if lines.is_empty() {
            continue;
        }
        writeln!(w, "SFX {fid} Y {}", lines.len()).unwrap();
        for l in lines {
            writeln!(w, "SFX {fid} {l}").unwrap();
        }
        writeln!(w).unwrap();
    }

    // Emit Layer 1 & shared paradigm SFX blocks
    for cp in compiled_paradigms {
        let fid = cp.flag_id;
        let lines = &cp.sfx_lines;
        if lines.is_empty() {
            continue;
        }
        writeln!(w, "SFX {fid} Y {}", lines.len()).unwrap();
        for l in lines {
            writeln!(w, "SFX {fid} {l}").unwrap();
        }
        writeln!(w).unwrap();
    }
}

fn write_dic_file(
    dic_path: &Path,
    stem_to_paradigms: &BTreeMap<String, Vec<ParadigmKey>>,
    pkey_to_flags: &FxHashMap<ParadigmKey, (Vec<u16>, bool)>,
    inlined_dic_entries: &BTreeMap<String, InlinedDicEntry>,
    forbidden_stems: &FxHashSet<String>,
    all_caps_nosuggest: &FxHashSet<String>,
) -> (usize, usize, usize, usize) {
    let mut merged_words: BTreeMap<String, InlinedDicEntry> = BTreeMap::new();

    let is_lowercase_only_blocked = |s: &str| {
        s == "birgün" || s.starts_with("hristiyan") || s.starts_with("hıristiyan")
    };

    for (stem, pkeys) in stem_to_paradigms {
        if stem.len() > 100 || forbidden_stems.contains(stem) || is_lowercase_only_blocked(stem) {
            continue;
        }
        let dst = merged_words.entry(stem.clone()).or_default();
        if pkeys.is_empty() {
            dst.is_valid_bare = true;
        }
        for pk in pkeys {
            if let Some((fls, needs_affix)) = pkey_to_flags.get(pk) {
                if *needs_affix {
                    dst.bound_flags.extend(fls.iter().copied());
                } else {
                    dst.is_valid_bare = true;
                    dst.free_flags.extend(fls.iter().copied());
                }
            }
        }
    }

    for (w, inl) in inlined_dic_entries {
        if w.len() > 100 || forbidden_stems.contains(w) || is_lowercase_only_blocked(w) {
            continue;
        }
        let dst = merged_words.entry(w.clone()).or_default();
        if inl.is_valid_bare {
            dst.is_valid_bare = true;
        }
        dst.free_flags.extend(inl.free_flags.iter().copied());
        dst.bound_flags.extend(inl.bound_flags.iter().copied());
    }

    let mut lines: Vec<String> = Vec::with_capacity(merged_words.len() + forbidden_stems.len());
    let mut uniq_af: FxHashSet<String> = FxHashSet::default();
    let mut max_alen = 0usize;
    let mut max_homonyms = 0usize;

    for (stem, mut entry) in merged_words {
        let is_nosug = all_caps_nosuggest.contains(&stem);
        let mut word_homonyms = 0usize;

        if entry.is_valid_bare {
            entry.free_flags.extend(entry.bound_flags.iter().copied());
            entry.free_flags.sort_unstable();
            entry.free_flags.dedup();
            // Split across homonym lines if > 8 flags so EVERY line satisfies `alen <= 8` (`ScopedHashEntryFactory::kMaxAffixLen = 8`)!
            if entry.free_flags.is_empty() {
                word_homonyms = 1;
                if is_nosug {
                    let fl_str = FLAG_NOSUGGEST.to_string();
                    uniq_af.insert(fl_str.clone());
                    lines.push(format!("{stem}/{fl_str}"));
                } else {
                    lines.push(stem.clone());
                }
            } else if is_nosug {
                for chunk in entry.free_flags.chunks(7) {
                    let mut row: Vec<u16> = chunk.to_vec();
                    row.push(FLAG_NOSUGGEST);
                    max_alen = max_alen.max(row.len());
                    word_homonyms += 1;
                    let fl_str = row.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
                    uniq_af.insert(fl_str.clone());
                    lines.push(format!("{stem}/{fl_str}"));
                }
            } else {
                for chunk in entry.free_flags.chunks(8) {
                    max_alen = max_alen.max(chunk.len());
                    word_homonyms += 1;
                    let fl_str = chunk.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
                    uniq_af.insert(fl_str.clone());
                    lines.push(format!("{stem}/{fl_str}"));
                }
            }
        } else if !entry.bound_flags.is_empty() {
            entry.bound_flags.sort_unstable();
            entry.bound_flags.dedup();
            if is_nosug {
                for chunk in entry.bound_flags.chunks(6) {
                    let mut row: Vec<u16> = chunk.to_vec();
                    row.push(FLAG_NEEDAFFIX);
                    row.push(FLAG_NOSUGGEST);
                    max_alen = max_alen.max(row.len());
                    word_homonyms += 1;
                    let fl_str = row.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
                    uniq_af.insert(fl_str.clone());
                    lines.push(format!("{stem}/{fl_str}"));
                }
            } else {
                for chunk in entry.bound_flags.chunks(7) {
                    let mut row: Vec<u16> = chunk.to_vec();
                    row.push(FLAG_NEEDAFFIX);
                    max_alen = max_alen.max(row.len());
                    word_homonyms += 1;
                    let fl_str = row.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
                    uniq_af.insert(fl_str.clone());
                    lines.push(format!("{stem}/{fl_str}"));
                }
            }
        }
        assert!(
            word_homonyms <= 32,
            "stem `{stem}` exceeded BDict::MAX_AFFIXES_PER_WORD = 32 ({word_homonyms} homonyms)"
        );
        max_homonyms = max_homonyms.max(word_homonyms);
    }

    // Explicitly mark high-frequency Turkish misspellings with FORBIDDENWORD so they are never accepted or suggested
    let mut sorted_forb: Vec<&String> = forbidden_stems.iter().collect();
    sorted_forb.sort();
    for fw in sorted_forb {
        let fl_str = FLAG_FORBIDDEN.to_string();
        uniq_af.insert(fl_str.clone());
        lines.push(format!("{fw}/{fl_str}"));
    }

    let file = File::create(dic_path).expect("failed to create .dic");
    let mut w = BufWriter::with_capacity(1 << 20, file);
    writeln!(w, "{}", lines.len()).unwrap();
    for l in &lines {
        writeln!(w, "{l}").unwrap();
    }
    (lines.len(), uniq_af.len(), max_alen, max_homonyms)
}
