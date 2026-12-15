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
//! planner, `crates/larp-shader/src/emit/abi.rs`: `stage_weight`, `plan`).

use super::*;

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
    /// (root parameter, entry): how many scalar loads read each and its reach
    /// (the end of the bytes read there). A constant view qualifies at the
    /// scalar buffer loads that read it at offsets the code fixes, within the
    /// 64 KiB a constant buffer reaches; its other reads keep the list. With
    /// bindings that may begin early ([`Self::promote_early`]) a buffer view
    /// qualifies too, and the reach is 240 bytes shorter.
    fn cbv_candidates(&self) -> BTreeMap<(u8, u32), (u32, u32)> {
        let mut found: BTreeMap<(u8, u32), (u32, u32)> = BTreeMap::new();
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
                if !self.used_kind(src).is_some_and(|u| {
                    u.kind == ResourceType::Cbv || self.promote_early && u.kind == ResourceType::Srv
                }) {
                    continue;
                }
                let Some(place) = self.promotable_place(src) else {
                    continue;
                };
                let end = *offset as u32 + 4 * count;
                if end > 0x1_0000 - if self.promote_early { 240 } else { 0 } {
                    continue;
                }
                let e = found.entry(place).or_insert((0, 0));
                e.0 += 1;
                e.1 = e.1.max(end);
            }
        }
        found
    }

    /// The tables' images a stage may read through one-view tables of their
    /// own, by table place: how many image instructions read each. An image
    /// qualifies where the code reads it (samples, loads, sizes) from a fixed
    /// place, as a view it only reads.
    fn image_candidates(&self) -> BTreeMap<(u8, u32), u32> {
        let mut found: BTreeMap<(u8, u32), u32> = BTreeMap::new();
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
                *found.entry(place).or_insert(0) += 1;
            }
        }
        found.retain(|place, _| !written.contains(place));
        found
    }

    /// The tables' views the stage reads through root CBVs of their own, by
    /// table place: register and reach; and the images it reads through
    /// one-view tables of their own: register. Chosen together, as vodka's
    /// planner does, by what a root signature dword spent on each buys: its
    /// uses times a weight (an image read by a pixel stage 6, any other use
    /// 4) over its dwords (a root CBV two, a one-view table one), the best
    /// first while they fit in [`Self::promote_allow`] dwords. A use whose
    /// view properties differ from an image's first use keeps the list
    /// ([`Self::promoted_image`]).
    pub(super) fn plan_promoted(
        &self,
    ) -> (BTreeMap<(u8, u32), (u8, u32)>, BTreeMap<(u8, u32), u8>) {
        let (mut cbvs, mut images) = (BTreeMap::new(), BTreeMap::new());
        if self.promote_allow == 0 {
            return (cbvs, images);
        }
        let image_weight = if self.s.pixel { 6 } else { 4 };
        // (place, image, uses times weight, dwords, reach)
        let mut ranked: Vec<((u8, u32), bool, u64, u64, u32)> = self
            .cbv_candidates()
            .into_iter()
            .map(|(place, (uses, reach))| (place, false, 4 * u64::from(uses), 2, reach))
            .chain(
                self.image_candidates()
                    .into_iter()
                    .map(|(place, uses)| (place, true, image_weight * u64::from(uses), 1, 0)),
            )
            .collect();
        // By weight per dword, the best first (w1 / c1 > w2 / c2), then
        // views before images, then by place.
        ranked.sort_by(|a, b| {
            (b.2 * a.3)
                .cmp(&(a.2 * b.3))
                .then(a.1.cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        let mut left = u64::from(self.promote_allow);
        for (place, image, _, dwords, reach) in ranked {
            if dwords > left {
                continue;
            }
            if image {
                if images.len() >= usize::from(PROMOTED_IMAGE_MOST) {
                    continue;
                }
                images.insert(place, PROMOTED_IMAGE_BASE + images.len() as u8);
            } else {
                if cbvs.len() >= usize::from(PROMOTED_CBV_MOST) {
                    continue;
                }
                cbvs.insert(place, (PROMOTED_CBV_BASE + cbvs.len() as u8, reach));
            }
            left -= dwords;
        }
        (cbvs, images)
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
