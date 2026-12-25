//! Tables' constant views, and buffer views read as constants, read
//! through root CBVs of their own.
//!
//! Adapted from vodka (skuza-oss/vodka v0.7.3, GPL-3.0-or-later,
//! `crates/larp-shader/src/emit/lower.rs`: `plan_promoted_cbvs`,
//! `cbv_candidates`, `promoted_cbv_reg`; the promoted bindings it takes from
//! Whiskey v0.1.1). A table's constant view is otherwise read through the
//! stage's list (`t<SLOT_TABLES>`): its word, then a raw view the word names,
//! then the bytes, three dependent loads for each row. Promoted, its rows
//! are read from a root CBV (`b<PROMOTED_CBV_BASE + k>`) the host binds to
//! the constants' card address: the driver's constant path, no list word and
//! no raw view. Unlike vodka's, a view is promoted only where the code reads
//! it at offsets it fixes, so the bytes it reads (its reach) are known: a
//! root CBV has no bounds, and the host makes sure the memory it binds
//! covers them ([`super::super::HostShader::promoted_cbvs`]). A buffer view
//! the code reads only by scalar loads (`s_buffer_load_dword*`) is read the
//! same way: its bytes are constants to it (vodka promotes those as root
//! SRVs). A root CBV begins on 256 bytes, a view on 16: the host binds the
//! 256 bytes before it and says by how many rows of 16 bytes it begins early
//! ([`USER_PROMOTED_SHIFTS`]), which every row read adds.
//!
//! A table's image read at a fixed place is promoted too (vodka's promoted
//! table SRVs): its handle is made from a one-view table of its own
//! (`t<PROMOTED_IMAGE_BASE + k>`), which the host points at the heap slot
//! the image's word in the stage's list names. A sample then waits on no
//! list word: the slot comes with the root signature. The views and images
//! share the stage's root signature dwords by vodka's weights (its unified
//! planner, `crates/larp-shader/src/emit/abi.rs`: `stage_weight`, `plan`),
//! a use inside loops counting more for each loop around it (`use_weight`,
//! `loop_depths`).
//!
//! A table's texture UAV read and written at a fixed place is promoted the
//! same way (vodka's promoted table UAVs, `table_uav_candidates`): a
//! one-view table of its own (`u<PROMOTED_UAV_BASE + k>`) the host points at
//! the heap slot the UAV's word names. Unlike vodka's, which copies the
//! descriptors into a table of the stage's, the table points at the slot the
//! list names: the same view, so nothing new about when it is written.
//!
//! In the renderer form ([`super::super::renderer`]) constants begin on 256
//! bytes, so no binding begins early, and a buffer view read as constants is
//! read from a root SRV (`t<PROMOTED_BUFFER_BASE + k>`) bound to its bytes'
//! address, which may begin on any dword.

use super::*;

/// Promoted places by table place (root parameter, entry).
pub(super) type Places<T> = BTreeMap<(u8, u32), T>;

/// What [`Lower::plan_promoted`] chose.
#[derive(Default)]
pub(super) struct Plan {
    /// Views read through root CBVs: register and reach.
    pub(super) cbvs: Places<(u8, u32)>,
    /// Images read through one-view tables: register.
    pub(super) images: Places<u8>,
    /// Texture UAVs used through one-view tables: register and the view
    /// properties of their uses.
    pub(super) uavs: Places<(u8, (u32, u32))>,
    /// Buffer views read through root SRVs (the renderer form's): register
    /// and reach.
    pub(super) buffers: Places<(u8, u32)>,
}

/// What a table place would be read through ([`Lower::plan_promoted`]). At
/// equal worth the order here is the order they are taken in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Constants,
    Image,
    Uav,
    Buffer,
}

/// A table's view read as constants: what its uses weigh, the end of the bytes
/// read of it, and whether it is a buffer view.
#[derive(Clone, Copy, Default)]
struct AsConstants {
    weight: u64,
    reach: u32,
    buffer: bool,
}

/// Whether table constant views are promoted (`TEMPO_PROMOTE_CBVS`, on but
/// for `0`; never inside [`super::without_promotion`]).
pub(super) fn promote_cbvs() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !UNPROMOTED.get()
        && *ON.get_or_init(|| std::env::var("TEMPO_PROMOTE_CBVS").map_or(true, |v| v.trim() != "0"))
}

/// Whether tables' images are promoted (`TEMPO_PROMOTE_IMAGES`, on but for
/// `0`; never without [`promote_cbvs`]).
pub(super) fn promote_images() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    promote_cbvs()
        && *ON
            .get_or_init(|| std::env::var("TEMPO_PROMOTE_IMAGES").map_or(true, |v| v.trim() != "0"))
}

/// Whether tables' texture UAVs are promoted (`TEMPO_PROMOTE_UAVS`, on but
/// for `0`; never without [`promote_cbvs`]).
pub(super) fn promote_uavs() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    promote_cbvs()
        && *ON.get_or_init(|| std::env::var("TEMPO_PROMOTE_UAVS").map_or(true, |v| v.trim() != "0"))
}

/// Whether a use inside loops counts [`LOOP_BOOST`] times more for each loop
/// around it when views are chosen, and a mesh stage's use of a buffer view
/// as constants 6 instead of 4 (`TEMPO_PROMOTE_LOOPS`, on but for `0`).
fn promote_loops() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("TEMPO_PROMOTE_LOOPS").map_or(true, |v| v.trim() != "0"))
}

/// How many times a use counts for each loop around it, up to
/// [`LOOP_LEVELS`] loops ([`use_weight`]).
const LOOP_BOOST: u64 = 8;
const LOOP_LEVELS: u32 = 3;

/// What a use at loop depth `depth` counts for in [`Lower::plan_promoted`]:
/// a use inside a loop runs once a round. From vodka
/// `crates/larp-shader/src/emit/abi.rs` `use_weight`.
fn use_weight(depth: u32) -> u64 {
    LOOP_BOOST.pow(depth.min(LOOP_LEVELS))
}

/// Each block's loop depth: the natural loops (a back edge to a block that
/// dominates its source) it lies in, loops that share a header being one;
/// 0 for a block not reached. From vodka
/// `crates/larp-shader/src/emit/abi.rs` `loop_depths`.
fn loop_depths(blocks: &[crate::ir::Block]) -> Vec<u32> {
    let n = blocks.len();
    let mut depth = vec![0u32; n];
    if n == 0 {
        return depth;
    }
    let order = crate::ir::reverse_postorder(blocks);
    let mut index = vec![usize::MAX; n];
    for (i, &b) in order.iter().enumerate() {
        index[b] = i;
    }
    let idom = crate::ir::idoms(blocks, &order, &index);
    let dominates = |a: usize, mut b: usize| {
        loop {
            if a == b {
                return true;
            }
            let d = idom[b];
            if d == usize::MAX || d == b {
                return false;
            }
            b = d;
        }
    };
    // (one body per header)
    let mut bodies: BTreeMap<usize, Vec<bool>> = BTreeMap::new();
    for &b in &order {
        for s in blocks[b].exit.successors() {
            if index[s] == usize::MAX || !dominates(s, b) {
                continue;
            }
            let body = bodies.entry(s).or_insert_with(|| vec![false; n]);
            body[s] = true;
            let mut stack = vec![b];
            while let Some(x) = stack.pop() {
                if body[x] || index[x] == usize::MAX {
                    continue;
                }
                body[x] = true;
                stack.extend(blocks[x].preds.iter().copied());
            }
        }
    }
    for body in bodies.values() {
        for (b, &inside) in body.iter().enumerate() {
            depth[b] += u32::from(inside);
        }
    }
    depth
}

/// The root signature dwords the host spends on the stage `l` lowers
/// ([`super::super::root_dwords`]).
pub(super) fn root_dwords(l: &Lowered) -> u32 {
    super::super::root_dwords(&l.user_data, &l.root_cbvs, &l.root_srvs, &l.root_uavs)
}

impl<'a> Lower<'a> {
    /// The table place (root parameter, entry) a promoted read of `src`
    /// would name: a descriptor loaded at a fixed place of a table, at an
    /// entry's start, by a load that is not taken per lane.
    fn promotable_place(&self, src: &Source) -> Option<(u8, u32)> {
        let Source::Loaded { load, .. } = src else {
            return None;
        };
        if self.x.res.waterfall.loads.contains(load)
            || own_lane(self.x.p.blocks[load.0].insts[load.1].machine.offset)
        {
            return None;
        }
        let (slot, dword) = self.table_place(src)?;
        (dword % 8 == 0).then_some((slot, dword / 8))
    }

    /// The tables' views a stage may read through root CBVs, by table place
    /// (root parameter, entry): what the scalar loads that read each weigh
    /// (vodka's `stage_weight` times [`use_weight`] at the block's loop depth
    /// in `depth`: 4 a use, 6 for a buffer view's in a mesh stage) and its
    /// reach (the end of the bytes read there). A constant view qualifies at the
    /// scalar buffer loads that read it at offsets the code fixes, within the
    /// 64 KiB a constant buffer reaches; its other reads keep the list. With
    /// bindings that may begin early ([`Self::promote_early`]) a buffer view
    /// qualifies too, and the reach is 240 bytes shorter. In the renderer form
    /// a buffer view always does, by its address.
    fn cbv_candidates(&self, depth: &[u32]) -> Places<AsConstants> {
        let mut found: Places<AsConstants> = BTreeMap::new();
        let buffers = self.promote_early || renderer::on();
        if !promote_cbvs() {
            return found;
        }
        for (b, block) in self.x.p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                let site = (b, i);
                let Fields::Smem {
                    offset, soffset, ..
                } = &inst.fields
                else {
                    continue;
                };
                let count = match inst.name().strip_prefix("s_buffer_load_dword") {
                    Some("") => 1,
                    Some("x2") => 2,
                    Some("x4") => 4,
                    Some("x8") => 8,
                    Some("x16") => 16,
                    _ => continue,
                };
                if self
                    .scalar
                    .get(&site)
                    .is_some_and(|a| a.param == CODE || a.param == MEMORY)
                    || !matches!(soffset, Operand::Scalar { code: NULL, .. })
                    || *offset < 0
                {
                    continue;
                }
                let Some(&src) = self.descriptors.get(&(site, false)) else {
                    continue;
                };
                let Some(used) = self.used_kind(src).filter(|u| {
                    u.kind == ResourceType::Cbv || buffers && u.kind == ResourceType::Srv
                }) else {
                    continue;
                };
                let Some(place) = self.promotable_place(src) else {
                    continue;
                };
                let end = *offset as u32 + 4 * count;
                if end > 0x1_0000 - if self.promote_early { 240 } else { 0 } {
                    continue;
                }
                let weight = if promote_loops()
                    && self.x.native.stage == HwStage::Ms
                    && used.kind == ResourceType::Srv
                {
                    6
                } else {
                    4
                };
                let e = found.entry(place).or_default();
                e.weight += weight * use_weight(depth[b]);
                e.reach = e.reach.max(end);
                e.buffer = used.kind == ResourceType::Srv;
            }
        }
        found
    }

    /// The tables' images a stage may read through one-view tables of their
    /// own, by table place: what the image instructions that read each weigh
    /// (6 a use in a pixel stage, 4 elsewhere, times [`use_weight`] at the
    /// block's loop depth in `depth`). An image qualifies where the code reads
    /// it (samples, loads, sizes) from a fixed place, as a view it only reads.
    fn image_candidates(&self, depth: &[u32]) -> BTreeMap<(u8, u32), u64> {
        let mut found: BTreeMap<(u8, u32), u64> = BTreeMap::new();
        let weight = if self.s.pixel { 6 } else { 4 };
        if !promote_images() {
            return found;
        }
        let mut written = std::collections::BTreeSet::new();
        for (b, block) in self.x.p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                let Fields::Image { .. } = &inst.fields else {
                    continue;
                };
                let name = inst.name();
                let Some(&src) = self.descriptors.get(&((b, i), false)) else {
                    continue;
                };
                let Some(place) = self.promotable_place(src) else {
                    continue;
                };
                if name.starts_with("image_bvh")
                    || name.starts_with("image_store")
                    || name.starts_with("image_atomic")
                    || !self
                        .used_kind(src)
                        .is_some_and(|u| u.kind == ResourceType::Srv)
                {
                    written.insert(place);
                    continue;
                }
                *found.entry(place).or_insert(0) += weight * use_weight(depth[b]);
            }
        }
        found.retain(|place, _| !written.contains(place));
        found
    }

    /// The view properties a use of `inst` (an image instruction) takes of
    /// the texture UAV `src` names, as [`Self::image`] annotates its handle:
    /// a store of four float channels, a load of floats or of integers, the
    /// sizes. None for a use that is no such access of a UAV (an atomic, a
    /// store of some channels, a cube or MSAA shape, a read of an SRV).
    fn uav_props(&self, inst: &Inst, src: &Source) -> Option<(u32, u32)> {
        let Fields::Image {
            dim, d16, dmask, ..
        } = &inst.fields
        else {
            return None;
        };
        let name = inst.name();
        let store = name == "image_store";
        if !store
            && !self
                .used_kind(src)
                .is_some_and(|u| u.kind == ResourceType::Uav)
        {
            return None;
        }
        let shape = match dim {
            0 => 1,
            1 => 2,
            2 => 4,
            4 => 6,
            5 => 7,
            _ => return None,
        };
        let channels = if store {
            (*dmask == 0xF).then_some(0x409)?
        } else if matches!(name, "image_load" | "image_load_mip") {
            if !*d16 && self.image_load_read_as_int(inst) {
                0x405
            } else {
                0x409
            }
        } else if name == "image_get_resinfo" {
            0x409
        } else {
            return None;
        };
        Some((shape | 0x1000, channels))
    }

    /// The tables' texture UAVs a stage may read and write through one-view
    /// tables of their own, by table place: what the uses weigh (5 a use in
    /// a compute stage, 4 in a pixel stage, times [`use_weight`] at the
    /// block's loop depth in `depth`) and the view properties they take. A
    /// place qualifies where every use of it loads, stores or sizes one kind
    /// of texture through unordered access from a fixed place
    /// ([`Self::uav_props`]); a place any other use may reach (an atomic, a
    /// use through a phi, a waterfall or a lane's own load) keeps the list.
    /// Compute and pixel stages only (elsewhere a UAV needs a feature the
    /// code does not declare), and not a stage of ordered views. From
    /// vodka's `table_uav_candidates`.
    fn uav_candidates(&self, depth: &[u32]) -> BTreeMap<(u8, u32), (u64, (u32, u32))> {
        let mut found: BTreeMap<(u8, u32), (u64, (u32, u32))> = BTreeMap::new();
        let stage = self.x.native.stage;
        if !promote_uavs() || !matches!(stage, HwStage::Cs | HwStage::Ps) || self.s.ordered_views {
            return found;
        }
        let weight = if stage == HwStage::Cs { 5 } else { 4 };
        let mut banned = std::collections::BTreeSet::new();
        for (b, block) in self.x.p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                let Some(&src) = self.descriptors.get(&((b, i), false)) else {
                    continue;
                };
                let props = self.uav_props(inst, src);
                if let (Some(props), Some(place)) = (props, self.promotable_place(src)) {
                    let e = found.entry(place).or_insert((0, props));
                    if e.1 != props {
                        banned.insert(place);
                    }
                    e.0 += weight * use_weight(depth[b]);
                    continue;
                }
                for leaf in src.leaves() {
                    if let Some((slot, dword)) = self.table_place(leaf)
                        && dword % 8 == 0
                    {
                        banned.insert((slot, dword / 8));
                    }
                }
            }
        }
        found.retain(|place, _| !banned.contains(place));
        found
    }

    /// The tables' views the stage reads through root CBVs of their own, the
    /// images it reads through one-view tables of their own, the texture UAVs
    /// it reads and writes so and, in the renderer form, the buffer views it
    /// reads through root SRVs, by table place ([`Plan`]). Chosen together, as
    /// vodka's planner does, by what a root signature dword spent on each buys:
    /// its uses times a weight (an image read by a pixel stage 6, a buffer view
    /// read as constants by a mesh stage 6, a UAV used by a compute stage 5, any
    /// other use 4; 8 times that for each loop around the use, up to 3) over its
    /// dwords (a root CBV or SRV two, a one-view table one), the best first while
    /// they fit in
    /// [`Self::promote_allow`] dwords. UAVs stop where the title's root views
    /// and they would pass [`PROMOTED_UAV_MOST`] registers. A use whose view
    /// properties differ from an image's first use keeps the list
    /// ([`Self::promoted_image`]).
    pub(super) fn plan_promoted(&self) -> Plan {
        let mut plan = Plan::default();
        if self.promote_allow == 0 {
            return plan;
        }
        let blocks = &self.x.p.blocks;
        let depth = if promote_loops() {
            loop_depths(blocks)
        } else {
            vec![0; blocks.len()]
        };
        // (place, kind, weight, dwords, reach, UAV properties)
        let mut ranked: Vec<((u8, u32), Kind, u64, u64, u32, (u32, u32))> = self
            .cbv_candidates(&depth)
            .into_iter()
            .map(|(place, view)| {
                let kind = if view.buffer && renderer::on() {
                    Kind::Buffer
                } else {
                    Kind::Constants
                };
                (place, kind, view.weight, 2, view.reach, (0, 0))
            })
            .chain(
                self.image_candidates(&depth)
                    .into_iter()
                    .map(|(place, weight)| (place, Kind::Image, weight, 1, 0, (0, 0))),
            )
            .chain(
                self.uav_candidates(&depth)
                    .into_iter()
                    .map(|(place, (weight, props))| (place, Kind::Uav, weight, 1, 0, props)),
            )
            .collect();
        // By weight per dword, the best first (w1 / c1 > w2 / c2), then
        // views before images before UAVs before buffers, then by place.
        ranked.sort_by(|a, b| {
            (b.2 * a.3)
                .cmp(&(a.2 * b.3))
                .then(a.1.cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        // (the title's root views are UAV registers too, as vodka counts them)
        let root_views = self
            .x
            .native
            .layout
            .iter()
            .filter(|e| e.root == RootType::Descriptor)
            .count();
        let most_uavs = usize::from(PROMOTED_UAV_MOST).saturating_sub(root_views);
        let mut left = u64::from(self.promote_allow);
        for (place, kind, _, dwords, reach, props) in ranked {
            if dwords > left {
                continue;
            }
            let (taken, most, base) = match kind {
                Kind::Constants => (
                    plan.cbvs.len(),
                    usize::from(PROMOTED_CBV_MOST),
                    PROMOTED_CBV_BASE,
                ),
                Kind::Image => (
                    plan.images.len(),
                    usize::from(PROMOTED_IMAGE_MOST),
                    PROMOTED_IMAGE_BASE,
                ),
                Kind::Uav => (plan.uavs.len(), most_uavs, PROMOTED_UAV_BASE),
                Kind::Buffer => (
                    plan.buffers.len(),
                    usize::from(PROMOTED_BUFFER_MOST),
                    PROMOTED_BUFFER_BASE,
                ),
            };
            if taken >= most {
                continue;
            }
            let register = base + taken as u8;
            match kind {
                Kind::Constants => {
                    plan.cbvs.insert(place, (register, reach));
                }
                Kind::Image => {
                    plan.images.insert(place, register);
                }
                Kind::Uav => {
                    plan.uavs.insert(place, (register, props));
                }
                Kind::Buffer => {
                    plan.buffers.insert(place, (register, reach));
                }
            }
            left -= dwords;
        }
        plan
    }

    /// The root SRV a read of the table's buffer view `src` through bytes up to
    /// `end` takes in the renderer form ([`Self::plan_promoted`]), if the view
    /// is promoted.
    pub(super) fn promoted_buffer(&mut self, src: &Source, end: u32) -> Option<V> {
        let place = self.promotable_place(src)?;
        let &(register, reach) = self.promoted_buffers.get(&place)?;
        (end <= reach).then(|| self.s.root_srv_handle(register))
    }

    /// The handle of a use of the table's texture UAV `src` as a view of
    /// `props` through its one-view table, if it is promoted
    /// ([`Self::plan_promoted`]) with those properties.
    pub(super) fn promoted_uav(&mut self, src: &Source, props: (u32, u32)) -> Option<V> {
        let place = self.promotable_place(src)?;
        let &(register, planned) = self.promoted_uavs.get(&place)?;
        (planned == props).then(|| self.s.promoted_uav_handle(register, props))
    }

    /// The handle of a read of the table image `src` as a view of `props`
    /// through its one-view table, if it is promoted
    /// ([`Self::plan_promoted`]) and its first read took the same
    /// properties.
    pub(super) fn promoted_image(&mut self, src: &Source, props: (u32, u32)) -> Option<V> {
        // (images only: 1 to 9, not written)
        if !(1..=9).contains(&props.0) {
            return None;
        }
        let place = self.promotable_place(src)?;
        let &register = self.promoted_images.get(&place)?;
        if let Some(&(_, h, first)) = self.s.promoted_images.iter().find(|r| r.0 == register) {
            return (first == props).then_some(h);
        }
        Some(self.s.promoted_image_handle(register, props))
    }

    /// The rows of 16 bytes the host's binding of root CBV `register` begins
    /// before the view's bytes ([`USER_PROMOTED_SHIFTS`]), read in the entry
    /// block.
    pub(super) fn promoted_shift(&mut self, register: u8) -> V {
        if let Some(&x) = self.promoted_shifts.get(&register) {
            return x;
        }
        let k = u32::from(register - PROMOTED_CBV_BASE);
        let word = self.host_word(RootType::Other(USER_PROMOTED_SHIFTS), 0, k / 8);
        let entry = self.s.entry;
        let at = self.s.m.i32(4 * (k % 8));
        let x = self.s.m.bin(entry, Bin::LShr, word, at);
        let low = self.s.m.i32(15);
        let x = self.s.m.bin(entry, Bin::And, x, low);
        self.promoted_shifts.insert(register, x);
        x
    }

    /// The root CBV register a read of `src` through bytes up to `end` takes
    /// ([`Self::plan_promoted`]), if its view is promoted.
    pub(super) fn promoted_register(&self, src: &Source, end: u32) -> Option<u8> {
        let place = self.promotable_place(src)?;
        let &(register, reach) = self.promoted.get(&place)?;
        (end <= reach).then_some(register)
    }
}

/// The first estimate of the root signature dwords a stage spends on the
/// views it promotes, before its translation says what else it binds: what
/// is left of its [`super::super::root_budget`] after its user data and root
/// descriptors as the program lays them out, and three dwords of ours
/// (vodka's estimate).
pub(super) fn first_allow(native: &NativeProgram) -> u32 {
    let user = native
        .layout
        .iter()
        .map(|e| u32::from(e.user_data) + e.sgprs)
        .max()
        .unwrap_or(0)
        .next_multiple_of(4);
    let descriptors = 2 * native
        .layout
        .iter()
        .filter(|e| e.root == RootType::Descriptor)
        .count() as u32;
    let base = user + descriptors + 3;
    super::super::root_budget(native.stage).saturating_sub(base)
}

#[cfg(test)]
mod tests {
    use super::{LOOP_BOOST, LOOP_LEVELS, loop_depths, use_weight};
    use crate::ir::{Block, Exit};

    fn block(preds: &[usize], exit: Exit) -> Block {
        Block {
            offset: 0,
            preds: preds.to_vec(),
            phis: Vec::new(),
            insts: Vec::new(),
            exit,
        }
    }

    /// After vodka's `loop_depths_count_the_loops_around_a_block`.
    #[test]
    fn loop_depths_count_the_loops_around_a_block() {
        // 0 -> 1 (outer header) -> 2 (inner header) -> 3 -> 2, 3 -> 4 -> 1, 4 -> 5.
        let blocks = vec![
            block(&[], Exit::Jump(1)),
            block(&[0, 4], Exit::Jump(2)),
            block(&[1, 3], Exit::Jump(3)),
            block(
                &[2],
                Exit::Branch {
                    taken: 2,
                    not_taken: 4,
                },
            ),
            block(
                &[3],
                Exit::Branch {
                    taken: 1,
                    not_taken: 5,
                },
            ),
            block(&[4], Exit::End),
        ];
        assert_eq!(loop_depths(&blocks), vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(loop_depths(&[block(&[], Exit::End)]), vec![0]);
        assert_eq!(use_weight(0), 1);
        assert_eq!(use_weight(2), LOOP_BOOST * LOOP_BOOST);
        assert_eq!(use_weight(9), use_weight(LOOP_LEVELS));
    }
}
