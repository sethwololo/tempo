//! The title's programs as pipelines take them: what a translated program
//! (`tempo_shader::emit::HostShader`, in the renderer form) is given, by which registers, and how
//! that comes out of what the engine set.

use windows::Win32::Graphics::Direct3D12::*;

use super::{ObjectHandle, Recorder};
use crate::core::{Argument, CardAddress, HeapPlan, SkipReason, ViewSlot};
use crate::d3d12::{Bindings, Param, ParamKind, Stage, Work};
use tempo_shader::RootType;
use tempo_shader::emit::renderer::{ENGINE_VIEWS, HEAP_VIEWS, WORD_PLACE};
use tempo_shader::emit::{
    self, HostShader, PROMOTED_CBV_BASE, PROMOTED_CBV_MOST, PromotedCbv, ROOT_CBV_SPACE,
    SAMPLER_SPACE, SLOT_TABLES, StaticSampler, USER_DATA_SPACE, USER_GROUP_BASE,
    USER_PROMOTED_SHIFTS, USER_VIEW_ADDRESS, USER_VIEW_BIAS, USER_ZERO, UserData,
};

/// How the title's programs find the view heap: the numbers they are translated with.
pub const TITLE_PLAN: HeapPlan = HeapPlan {
    engine: ENGINE_VIEWS,
    fixed: 16,
    all: HEAP_VIEWS,
};

/// The word of a list in the frames' memory is found by its byte's offset times this.
const LIST_SCALE: u64 = 8;

/// Why a program cannot be given what it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unsupported {
    /// A buffer the renderer does not make yet, by its register among the root views.
    #[error("it reads what the renderer keeps at register {0}, which is not made yet")]
    Kept(u8),
    #[error("it reads what the renderer computes as {0:#x}, which is not made yet")]
    Computed(u32),
}

/// What the engine set at one of its root parameters.
#[derive(Clone, Copy, Debug, Default)]
pub enum Root<'a> {
    #[default]
    None,
    Constants(&'a [u32]),
    Address(CardAddress),
    Table(&'a [Entry]),
}

/// One view of a table of the engine's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// What the program's list says of it (`tempo_shader::emit::renderer::list_word_of_view`, and
    /// `list_word_of_arena`).
    pub word: u32,
    /// Of a buffer or of constants: where its bytes are for the card, and how many.
    pub at: CardAddress,
    pub bytes: u64,
    /// The buffer they are in; none for the frames' memory.
    pub of: Option<ObjectHandle>,
}

/// Where a stage's program finds what it is given: the parameter of each thing.
#[derive(Clone, Debug, Default)]
pub struct StagePlan {
    /// The dwords of the program's own, and the parameter they are in.
    user: Option<(u32, Vec<UserData>)>,
    /// The parameter of the view the lists of all tables are read through.
    lists: Option<u32>,
    /// The engine's own root views, by its root parameter, and ours.
    roots: Vec<(u8, u32)>,
    /// Views of tables that are read as constants.
    constants: Vec<(PromotedCbv, u32)>,
    /// Views of tables that are given by their slot: root parameter and entry, and ours.
    slots: Vec<(u8, u32, u32)>,
}

impl StagePlan {
    /// Adds what `shader` asks for to the arguments of a pipeline.
    pub fn new(
        shader: &HostShader,
        stage: Stage,
        bindings: &mut Bindings,
    ) -> Result<StagePlan, Unsupported> {
        let mut plan = StagePlan::default();
        let mut add = |kind, register: u32, space| {
            bindings.params.push(Param {
                stage,
                kind,
                register,
                space,
            });
            bindings.params.len() as u32 - 1
        };
        for u in &shader.user_data {
            if let RootType::Other(code) = u.root
                && !matches!(
                    code,
                    USER_ZERO
                        | USER_GROUP_BASE
                        | USER_VIEW_BIAS
                        | USER_VIEW_ADDRESS
                        | USER_PROMOTED_SHIFTS
                )
                && code != USER_VIEW_ADDRESS + 1
            {
                return Err(Unsupported::Computed(code));
            }
        }
        let dwords = shader.user_data_dwords();
        if dwords > 0 {
            // (More than 64 do not fit in any signature, which is said when it is made.)
            let kind = ParamKind::Constants(dwords.min(255) as u8);
            plan.user = Some((add(kind, 0, USER_DATA_SPACE), shader.user_data.clone()));
        }
        for &register in &shader.root_cbvs {
            let param = add(ParamKind::ConstantView, register.into(), ROOT_CBV_SPACE);
            let view = shader.promoted_cbvs.iter().find(|p| p.register == register);
            match view {
                Some(&view) => plan.constants.push((view, param)),
                None => plan.roots.push((register, param)),
            }
        }
        for &register in &shader.root_srvs {
            let image = shader
                .promoted_images
                .iter()
                .find(|p| p.register == register);
            let kind = if image.is_some() || register == SLOT_TABLES {
                ParamKind::ReadTable
            } else {
                ParamKind::ReadView
            };
            let param = add(kind, register.into(), ROOT_CBV_SPACE);
            if let Some(image) = image {
                plan.slots.push((image.slot, image.entry, param));
            } else if register == SLOT_TABLES {
                plan.lists = Some(param);
            } else if register >= emit::PROMOTED_CBV_BASE {
                return Err(Unsupported::Kept(register));
            } else {
                plan.roots.push((register, param));
            }
        }
        for &register in &shader.root_uavs {
            let image = shader.promoted_uavs.iter().find(|p| p.register == register);
            if let Some(image) = image {
                let param = add(ParamKind::WrittenTable, register.into(), ROOT_CBV_SPACE);
                plan.slots.push((image.slot, image.entry, param));
            } else if register >= emit::PROMOTED_UAV_BASE {
                return Err(Unsupported::Kept(register));
            } else {
                let param = add(ParamKind::WrittenView, register.into(), ROOT_CBV_SPACE);
                plan.roots.push((register, param));
            }
        }
        for (n, sampler) in shader.static_samplers.iter().enumerate() {
            bindings.sampler(stage, sampler_of(sampler, n as u32));
        }
        Ok(plan)
    }
}

fn sampler_of(s: &StaticSampler, register: u32) -> D3D12_STATIC_SAMPLER_DESC {
    let [u, v, w] = s.address.map(|a| D3D12_TEXTURE_ADDRESS_MODE(a as i32));
    D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER(s.filter as i32),
        AddressU: u,
        AddressV: v,
        AddressW: w,
        MipLODBias: s.mip_lod_bias,
        MaxAnisotropy: s.max_anisotropy,
        ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
        BorderColor: D3D12_STATIC_BORDER_COLOR(s.border as i32),
        MinLOD: s.min_lod,
        MaxLOD: s.max_lod,
        ShaderRegister: register,
        RegisterSpace: SAMPLER_SPACE,
        ..Default::default()
    }
}

/// The entry of a table of the engine's; `None` where it set no such table, or a shorter one.
fn entry(roots: &[Root<'_>], root: u8, entry: u32) -> Option<Entry> {
    match roots.get(usize::from(root))? {
        Root::Table(entries) => entries.get(entry as usize).copied(),
        _ => None,
    }
}

impl Recorder<'_> {
    /// Gives a stage's program what the engine set, for the next draw or dispatch, whose first
    /// group in x is `first_group`. The pipeline is set before. False, counted, where something
    /// is missing: the draw is to be left out.
    pub fn give(
        &mut self,
        work: Work,
        plan: &StagePlan,
        roots: &[Root<'_>],
        first_group: u32,
    ) -> bool {
        // The lists first: the program's own dwords say where they are.
        let mut lists = [None; 64];
        if let Some(param) = plan.lists {
            let slot = self.renderer().heap.plan.frame_memory();
            self.set_argument(work, param, Argument::Table(slot));
            for (list, root) in lists.iter_mut().zip(roots) {
                let Root::Table(entries) = root else { continue };
                let mut words = [0; 256];
                let count = entries.len().min(words.len());
                for (word, entry) in words.iter_mut().zip(*entries) {
                    *word = entry.word;
                }
                let Some(put) = self.put(bytes_of(&words[..count]), 4) else {
                    return false;
                };
                *list = Some((put.offset * LIST_SCALE) as u32);
            }
        }
        // The rows each of them is bound before its view, four bits a view.
        let mut shifts = [0u32; (PROMOTED_CBV_MOST as usize).div_ceil(8)];
        for (view, param) in &plan.constants {
            let Some(entry) = entry(roots, view.slot, view.entry) else {
                self.skip(SkipReason::NoArgument);
                return false;
            };
            let Some((at, rows)) = self.whole(&entry, view.reach.into(), view.early) else {
                return false;
            };
            self.set_argument(work, *param, Argument::Address(at));
            let k = usize::from(view.register - PROMOTED_CBV_BASE);
            shifts[k / 8] |= rows << (4 * (k % 8));
        }
        if let Some((param, dwords)) = &plan.user {
            for u in dwords {
                let root = roots.get(usize::from(u.slot)).copied().unwrap_or_default();
                let value = match (u.root, root) {
                    (RootType::Table, _) => lists.get(usize::from(u.slot)).copied().flatten(),
                    (RootType::Other(USER_ZERO), _) => Some(0),
                    (RootType::Other(USER_GROUP_BASE), _) => Some(first_group),
                    // (Root views are bound where their bytes begin, on any dword.)
                    (RootType::Other(USER_VIEW_BIAS), _) => Some(0),
                    (RootType::Other(USER_PROMOTED_SHIFTS), _) => {
                        shifts.get(u.dword as usize).copied()
                    }
                    (RootType::Other(code), Root::Table(_)) => {
                        let at = entry(roots, u.slot, u.dword / 8).map(|e| e.at.0);
                        let high = code == USER_VIEW_ADDRESS + 1;
                        at.map(|at| if high { (at >> 32) as u32 } else { at as u32 })
                    }
                    (_, Root::Constants(constants)) => constants.get(u.dword as usize).copied(),
                    _ => None,
                };
                let Some(value) = value else {
                    self.skip(SkipReason::NoArgument);
                    return false;
                };
                self.set_constant(work, *param, u.index, value);
            }
        }
        for &(root, param) in &plan.roots {
            let Some(Root::Address(at)) = roots.get(usize::from(root)) else {
                self.skip(SkipReason::NoArgument);
                return false;
            };
            self.set_argument(work, param, Argument::Address(*at));
        }
        for &(root, place, param) in &plan.slots {
            let Some(entry) = entry(roots, root, place) else {
                self.skip(SkipReason::NoArgument);
                return false;
            };
            let slot = ViewSlot(entry.word & WORD_PLACE);
            self.set_argument(work, param, Argument::Table(slot));
        }
        true
    }
}

/// Words as the bytes the card reads.
pub fn bytes_of(words: &[u32]) -> &[u8] {
    // SAFETY: a word is four bytes, all of which mean something.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempo_shader::emit::{as_renderer_form, heap_view_slot, view_heap_limit, view_title_limit};

    #[test]
    fn the_heap_is_laid_out_as_the_programs_look_for_it() {
        let looked_for =
            as_renderer_form(|| [view_title_limit(), heap_view_slot(), view_heap_limit()]);
        let there = [
            TITLE_PLAN.engine,
            TITLE_PLAN.frame_memory().0,
            TITLE_PLAN.null().0,
        ];
        assert_eq!(looked_for, there);
    }
}
