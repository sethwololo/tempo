//! The synthetic instructions of [`super::super::sites`](crate::emit::sites) as inline DXIL ray queries
//! (`AllocateRayQuery`, `TraceRayInline`, `Proceed`, `CommittedStatus`), and the counting
//! of the sites with a candidate body (diagnostics builds).
//!
//! The query of a site without a candidate body, under the instruction's lane guard:
//!
//! ```text
//! ray valid (no NaN among t min, t max, origin, direction; max(t min, 0) <= t max):
//!     q = AllocateRayQuery(flags); TraceRayInline(q, structure, flags, mask, ray)
//!     while Proceed(q) {}      (triangles only, all opaque: no candidate to look at)
//!     hit = CommittedStatus(q) == triangle
//!     t = CommittedRayT(q)    (when an output gives it)
//! else: a miss
//! ```
//!
//! A site without a candidate body whose outputs or field loads need more of the committed
//! hit ([`sites::Site::staged`]) is the E and X' steps below with the `Proceed` loop of the
//! query above between them.
//!
//! A site with a candidate body is a loop the program's own control flow makes
//! ([`sites`]' substitution); each synthetic instruction of it does one step, under its
//! lane guard:
//!
//! ```text
//! E (Trace):          q = AllocateRayQuery(flags); traced = guard and ray valid;
//!                     where traced: TraceRayInline(q, ...)
//! P (Proceed):        flag = traced and Proceed(q)        (in every lane)
//! P' (Candidate):     candidate registers and fields from q's candidate getters -> C
//! J (Commit):         where the decision register holds a commit value:
//!                     CommitNonOpaqueTriangleHit(q)        -> P
//! X' (Committed):     outputs and committed fields from q's committed getters, the
//!                     outputs' values at E where it missed -> X
//! ```

use super::super::sites::{
    self, Kind, Meaning, NO_COPY, RTAS_VIEWS, SAMPLE_DWORDS, SAMPLE_SITES, SAMPLES_AT,
    SAMPLES_KEPT, SITE_SAMPLES, SLOT_INSTANCES, SLOT_POOL, SLOT_RT_COUNTS, SLOT_RTAS, Synthetic,
    Tmin, USER_RTAS,
};
use super::{Attr, Bin, Cast, Inst, Lower, Reg, Term, V, Why, pred};
use crate::emit::shader::Shader;
use crate::native::RootType;

/// What [`Lower::ray_query`] gives.
struct Traced {
    /// Whether it hit (false in lanes it does not run).
    hit: V,
    /// The committed t (0 where it did not hit), when the site gives it.
    t: Option<V>,
}

/// A site's structure and ray ([`Lower::site_ray`]).
struct Ray {
    handle: V,
    tmax: V,
    origin: [V; 3],
    direction: [V; 3],
    tmin: V,
    clamp_tmin: bool,
    /// As dwords: origin, direction, t min, t max.
    ray: [V; 8],
}

/// The query of a site with a candidate body, from its trace at E to its committed hit at
/// X' ([`Kind::Trace`]).
pub(super) struct OpenQuery {
    rq: V,
    /// Whether the lane traced (in E's guard, with a valid ray).
    traced: V,
    /// The ray as traced, as dwords: origin, direction, t min, t max.
    ray: [V; 8],
}

impl<'a> Lower<'a> {
    /// A synthetic instruction of [`sites`].
    pub(super) fn synthetic(
        &mut self,
        inst: &Inst,
        b: usize,
        i: usize,
        s: Synthetic,
    ) -> Result<(), Why> {
        let site = sites::site(s.site).ok_or("a ray-query site not in the table")?;
        match s.kind {
            Kind::Init => {
                let zero = self.s.m.i32(0);
                let positions = s.position_regs();
                let plain = s.spares().len() - positions.len();
                for reg in s.spares().into_iter().take(plain) {
                    self.write_placed(inst, reg, zero, None);
                }
                // (no triangle, rows of 0)
                let none = self.s.m.i32(NO_COPY);
                for (k, reg) in positions.into_iter().enumerate() {
                    self.write_placed(inst, reg, if k == 0 { none } else { zero }, None);
                }
                Ok(())
            }
            Kind::Query => {
                let guard = self.guard(b, i)?;
                let q = self.ray_query(inst, s, site, guard)?;
                for &(reg, meaning) in site.outputs {
                    let v = self.output(inst, reg, meaning, q.hit, q.t)?;
                    self.write_placed(inst, Reg::V(reg), v, guard);
                }
                Ok(())
            }
            Kind::Trace => self.ray_trace(inst, b, i, s, site),
            Kind::Proceed => self.ray_proceed(inst, s),
            Kind::Candidate => self.ray_candidate(inst, b, i, s, site),
            Kind::Commit => self.ray_commit(inst, b, i, s, site),
            Kind::Committed => self.ray_committed(inst, b, i, s, site),
            Kind::Fetch => self.ray_fetch(inst, b, i, s),
        }
    }

    /// The value of output `reg` with this meaning after the query: `hit` and the committed
    /// t (when the site gives it), the register's value at E read from `inst`.
    fn output(
        &mut self,
        inst: &Inst,
        reg: u8,
        meaning: Meaning,
        hit: V,
        t: Option<V>,
    ) -> Result<V, Why> {
        let (one, zero) = (self.s.m.i32(1), self.s.m.i32(0));
        Ok(match meaning {
            Meaning::Hit => self.s.m.select(self.cur, hit, one, zero),
            Meaning::Zero => zero,
            Meaning::CommittedTOrEntry => {
                let entry = inst
                    .read(Reg::V(reg))
                    .ok_or("an unread committed-t output")?;
                let entry = self.i32_of(entry)?;
                let t = t.ok_or("a committed-t output without the query's t")?;
                let t = self.as_int(t);
                self.s.m.select(self.cur, hit, t, entry)
            }
            _ => return Err("an output a query without a candidate body cannot give"),
        })
    }

    /// The query of site `s` in the lanes `guard` lets through ([`Traced`]). Ends in a block
    /// of its own (`self.cur`).
    fn ray_query(
        &mut self,
        inst: &Inst,
        s: Synthetic,
        site: &sites::Site,
        guard: Option<V>,
    ) -> Result<Traced, Why> {
        let Ray {
            handle,
            tmax,
            origin,
            direction,
            tmin,
            clamp_tmin,
            ray: _,
        } = self.site_ray(inst, s, site)?;
        let (i1, i32t, f32t) = (self.s.t.i1, self.s.t.i32, self.s.t.f32);
        let fls = self.s.m.bool(false);
        let no_t = self.s.m.f32(0);
        let gate = self.begin_guarded(guard);
        let c = self.cur;
        let (valid, tmin) = self.ray_valid(tmin, clamp_tmin, tmax, origin, direction);
        let (trace, walk, done, join) = (
            self.s.m.new_block(),
            self.s.m.new_block(),
            self.s.m.new_block(),
            self.s.m.new_block(),
        );
        self.s.m.terminate(c, Term::CondBr(valid, trace, join));
        let flags = self.s.m.i32(site.flags);
        let rq = self.s.op(
            trace,
            "allocateRayQuery",
            Attr::NoUnwind,
            i32t,
            178,
            &[flags],
        );
        let mask = self.site_mask(inst, site, trace)?;
        let flags = self.site_flags(inst, site, trace, flags)?;
        emit_trace_ray_inline(
            &mut self.s,
            trace,
            rq,
            handle,
            flags,
            mask,
            origin,
            tmin,
            direction,
            tmax,
        );
        self.s.m.terminate(trace, Term::Br(walk));
        // Every candidate is an opaque triangle: nothing to decide between the steps.
        let more = self
            .s
            .op(walk, "rayQuery_Proceed.i1", Attr::NoUnwind, i1, 180, &[rq]);
        self.s.m.terminate(walk, Term::CondBr(more, walk, done));
        let status = self.s.op(
            done,
            "rayQuery_StateScalar.i32",
            Attr::ReadOnly,
            i32t,
            184,
            &[rq],
        );
        // (COMMITTED_TRIANGLE_HIT)
        let one = self.s.m.i32(1);
        let hit = self.s.m.cmp(done, pred::EQ, status, one);
        // (CommittedRayT)
        let t = site.needs_t().then(|| {
            self.s.op(
                done,
                "rayQuery_StateScalar.f32",
                Attr::ReadOnly,
                f32t,
                200,
                &[rq],
            )
        });
        self.s.m.terminate(done, Term::Br(join));
        self.cur = join;
        let phi = self.s.m.phi(join, i1);
        self.s.m.set_phi(phi, vec![(hit, done), (fls, c)]);
        let mut values = vec![(phi, fls)];
        if let Some(t) = t {
            let phi_t = self.s.m.phi(join, f32t);
            self.s.m.set_phi(phi_t, vec![(t, done), (no_t, c)]);
            values.push((phi_t, no_t));
        }
        let out = self.end_guarded(gate, &values);
        Ok(Traced {
            hit: out[0],
            t: t.map(|_| out[1]),
        })
    }

    /// The structure site `s` traces against and its ray, as `inst` (at E) reads them.
    /// The site's instance mask (in `block`): its constant, or the low byte of the scalar
    /// the walk takes it from ([`sites::Site::mask_from`]).
    fn site_mask(&mut self, inst: &Inst, site: &sites::Site, block: usize) -> Result<V, Why> {
        let Some(m) = site.mask_from else {
            return Ok(self.s.m.i32(site.mask));
        };
        let v = inst.read(Reg::S(m)).ok_or("an unread mask register")?;
        let v = self.i32_of(v)?;
        let byte = self.s.m.i32(0xff);
        Ok(self.s.m.bin(block, Bin::And, v, byte))
    }

    /// The flags site's trace passes (in `block`): the constant ones `flags` the query was
    /// made with, and with them the bits a lane chooses ([`sites::Site::flags_from`]).
    fn site_flags(
        &mut self,
        inst: &Inst,
        site: &sites::Site,
        block: usize,
        flags: V,
    ) -> Result<V, Why> {
        let Some(r) = site.flags_from else {
            return Ok(flags);
        };
        let v = inst.read(Reg::V(r)).ok_or("an unread flags register")?;
        let v = self.i32_of(v)?;
        let bits = self.s.m.i32(sites::LANE_FLAGS);
        let v = self.s.m.bin(block, Bin::And, v, bits);
        let v = self.s.m.bin(block, Bin::Or, v, flags);
        if site.body.is_some() {
            return Ok(v);
        }
        // No candidate body: the walk takes the non-opaque triangles its lane does not
        // cull, as a lane that forces opacity does.
        let (zero, one) = (self.s.m.i32(0), self.s.m.i32(1));
        let other = self
            .s
            .m
            .i32(sites::FORCE_NON_OPAQUE | sites::CULL_NON_OPAQUE);
        let chosen = self.s.m.bin(block, Bin::And, v, other);
        let free = self.s.m.cmp(block, pred::EQ, chosen, zero);
        let force = self.s.m.select(block, free, one, zero);
        Ok(self.s.m.bin(block, Bin::Or, v, force))
    }

    fn site_ray(&mut self, inst: &Inst, s: Synthetic, site: &sites::Site) -> Result<Ray, Why> {
        let handle = if site.heap {
            // The structure in the view heap's slot the program's load names: the host
            // shows its top level in that slot of its own heap.
            let load = self.inst_at(site.view)?;
            let src = crate::resource::Source::Loaded { load, first: 0 };
            let h = self.handle(load, &src, false, (16, 0))?;
            self.s.flags |= super::super::shader::flags::RAYTRACING_TIER_1_1;
            h
        } else {
            let k = sites::view_slot(s.site).ok_or("a ray-query site not in the table")?;
            if k >= u32::from(RTAS_VIEWS) {
                return Err("more structure views in a program than structure slots");
            }
            // The structure the site's view names: the host's, bound at `t<SLOT_RTAS + k>`;
            // the user-data dword tells the host which view that is.
            let (slot, dword) = self.rtas_view(site.view)?;
            if let Some(o) = site.view_as
                && self.rtas_view(o)? != (slot, dword)
            {
                return Err("a site's view is not the one it shares a slot with");
            }
            self.host_word(RootType::Other(USER_RTAS + k), slot, dword);
            self.s.rtas_handle(SLOT_RTAS + k as u8)
        };
        let mut bits = Vec::with_capacity(8);
        for &r in &site.ray {
            let v = inst.read(site.ray_reg(r)).ok_or("an unread ray register")?;
            bits.push(self.i32_of(v)?);
        }
        let tmin_bits = match site.tmin {
            Tmin::Const(f) => self.s.m.i32(f.to_bits()),
            Tmin::Reg { reg, .. } => {
                let v = inst.read(Reg::V(reg)).ok_or("an unread t min register")?;
                self.i32_of(v)?
            }
        };
        let clamp_tmin = !matches!(site.tmin, Tmin::Const(f) if !f.is_nan() && f >= 0.0 && !f.is_sign_negative());
        bits.push(tmin_bits);
        let x: Vec<V> = bits.iter().map(|&b| self.as_float(b)).collect();
        Ok(Ray {
            handle,
            tmax: x[0],
            origin: [x[1], x[2], x[3]],
            direction: [x[4], x[5], x[6]],
            tmin: x[7],
            clamp_tmin,
            // (as samples keep it: origin, direction, t min, t max)
            ray: [
                bits[1], bits[2], bits[3], bits[4], bits[5], bits[6], bits[7], bits[0],
            ],
        })
    }

    /// Whether the ray is valid (every input ordered, `max(tmin, 0.0) <= tmax`), along with
    /// non-negative `tmin` so `0.0 <= TMin <= TMax` holds unconditionally (in `self.cur`).
    ///
    /// From LarpCity 67f33f4 (GPL-3.0-or-later).
    fn ray_valid(
        &mut self,
        tmin: V,
        clamp_tmin: bool,
        tmax: V,
        origin: [V; 3],
        direction: [V; 3],
    ) -> (V, V) {
        emit_ray_valid(
            &mut self.s,
            self.cur,
            tmin,
            clamp_tmin,
            tmax,
            origin,
            direction,
        )
    }

    /// The view load of a site, at `offset`: its block and index.
    fn inst_at(&self, offset: usize) -> Result<(usize, usize), Why> {
        self.x
            .p
            .blocks
            .iter()
            .enumerate()
            .find_map(|(b, block)| {
                block
                    .insts
                    .iter()
                    .position(|i| i.machine.offset == offset)
                    .map(|i| (b, i))
            })
            .ok_or("a ray-query site's structure view load is gone")
    }

    /// The root parameter slot and table dword of the structure view the scalar load at
    /// `offset` reads (as `Self::view_address` takes it).
    fn rtas_view(&mut self, offset: usize) -> Result<(u8, u32), Why> {
        let at = self.inst_at(offset)?;
        let a = self
            .scalar
            .get(&at)
            .copied()
            .ok_or("an untracked structure view load")?;
        let rp = *self
            .x
            .native
            .layout
            .get(a.param)
            .ok_or("a structure view not in a table")?;
        if rp.root != RootType::Table || a.dynamic.is_some() || a.offset % 32 != 0 {
            return Err("a structure view not at a fixed place of a table");
        }
        Ok((rp.slot, a.offset / 4))
    }

    /// A site with a candidate body, at E: allocates its query and traces the ray in the
    /// lanes of the guard whose ray is valid; diagnostics builds count them.
    fn ray_trace(
        &mut self,
        inst: &Inst,
        b: usize,
        i: usize,
        s: Synthetic,
        site: &sites::Site,
    ) -> Result<(), Why> {
        let guard = self.guard(b, i)?;
        let Ray {
            handle,
            tmax,
            origin,
            direction,
            tmin,
            clamp_tmin,
            mut ray,
        } = self.site_ray(inst, s, site)?;
        let i32t = self.s.t.i32;
        let c = self.cur;
        let flags = self.s.m.i32(site.flags);
        let rq = self
            .s
            .op(c, "allocateRayQuery", Attr::NoUnwind, i32t, 178, &[flags]);
        let (valid, tmin) = self.ray_valid(tmin, clamp_tmin, tmax, origin, direction);
        ray[6] = self.as_int(tmin);
        let traced = match guard {
            Some(g) => self.s.m.bin(c, Bin::And, g, valid),
            None => valid,
        };
        let (trace, join) = (self.s.m.new_block(), self.s.m.new_block());
        self.s.m.terminate(c, Term::CondBr(traced, trace, join));
        let mask = self.site_mask(inst, site, c)?;
        let flags = self.site_flags(inst, site, c, flags)?;
        emit_trace_ray_inline(
            &mut self.s,
            trace,
            rq,
            handle,
            flags,
            mask,
            origin,
            tmin,
            direction,
            tmax,
        );
        if sites::counted() && site.body.is_some() {
            self.body_count(trace, s, 0);
        }
        self.s.m.terminate(trace, Term::Br(join));
        self.cur = join;
        self.ray_queries
            .insert(s.site, OpenQuery { rq, traced, ray });
        Ok(())
    }

    /// The query of a site with a candidate body (its [`Kind::Trace`] came first: E
    /// dominates the loop).
    fn open_query(&self, s: Synthetic) -> Result<(V, V, [V; 8]), Why> {
        let q = self
            .ray_queries
            .get(&s.site)
            .ok_or("a ray query used before its trace")?;
        Ok((q.rq, q.traced, q.ray))
    }

    /// At the loop head: the proceed flag, 1 where the query has a candidate (in the lanes
    /// that traced), else 0, in every lane; diagnostics builds count the candidates.
    fn ray_proceed(&mut self, inst: &Inst, s: Synthetic) -> Result<(), Why> {
        let (rq, traced, _) = self.open_query(s)?;
        let (i1, i32t) = (self.s.t.i1, self.s.t.i32);
        let c = self.cur;
        let (step, join) = (self.s.m.new_block(), self.s.m.new_block());
        self.s.m.terminate(c, Term::CondBr(traced, step, join));
        let more = self
            .s
            .op(step, "rayQuery_Proceed.i1", Attr::NoUnwind, i1, 180, &[rq]);
        let fls = self.s.m.bool(false);
        let mut into = vec![(fls, c), (more, step)];
        if sites::counted() {
            let count = self.s.m.new_block();
            self.s.m.terminate(step, Term::CondBr(more, count, join));
            self.body_count(count, s, 1);
            self.s.m.terminate(count, Term::Br(join));
            into.push((more, count));
        } else {
            self.s.m.terminate(step, Term::Br(join));
        }
        self.cur = join;
        let phi = self.s.m.phi(join, i1);
        self.s.m.set_phi(phi, into);
        let flag = self.s.m.cast(join, Cast::ZExt, phi, i32t);
        self.write_placed(inst, s.proceed(), flag, None);
        Ok(())
    }

    /// The position registers' values for the committed hit, from the current block (where
    /// the lane traced) on: the pool offset of the hit triangle in the copy of its
    /// instance's bottom level ([`NO_COPY`] on a miss, without a copy, or where the copy
    /// does not hold the hit's geometry and primitive), then the rows of the hit's
    /// ObjectToWorld3x4 as bits (0 where there is no triangle). Where the structure gives
    /// the positions ([`sites::structure_positions`]): 0 on a hit ([`NO_COPY`] on a miss),
    /// the rows, and the hit triangle's nine coordinates as the structure holds them
    /// ([`structure_corners`]).
    fn query_positions(
        &mut self,
        s: Synthetic,
        rq: V,
        hit: V,
        instance: V,
        geometry: V,
        primitive: V,
    ) -> Result<Vec<V>, Why> {
        let k = sites::view_slot(s.site).ok_or("a ray-query site not in the table")?;
        let f32t = self.s.t.f32;
        let (none, zero) = (self.s.m.i32(NO_COPY), self.s.m.i32(0));
        if sites::structure_positions() {
            let on_hit = self.begin_guarded(Some(hit));
            let c = self.cur;
            let mut values = vec![(zero, none)];
            for row in 0..3 {
                for column in 0..4 {
                    let (r, col) = (self.s.m.i32(row), self.s.m.i8(column));
                    // (CommittedObjectToWorld3x4)
                    let v = self.s.op(
                        c,
                        "rayQuery_StateMatrix.f32",
                        Attr::ReadOnly,
                        f32t,
                        188,
                        &[rq, r, col],
                    );
                    values.push((self.as_int(v), zero));
                }
            }
            let corners = structure_corners(&mut self.s, c, rq);
            values.extend(corners.into_iter().map(|v| (v, zero)));
            return Ok(self.end_guarded(on_hit, &values));
        }
        let (two, four) = (self.s.m.i32(2), self.s.m.i32(4));
        let array = self.s.root_uav_handle(SLOT_INSTANCES + k as u8);
        let pool = self.s.root_uav_handle(SLOT_POOL);
        let on_hit = self.begin_guarded(Some(hit));
        let c = self.cur;
        let at = self.s.m.bin(c, Bin::Shl, instance, two);
        let copy = self.pool_words(array, at, 1)[0];
        let has = self.s.m.cmp(c, pred::NE, copy, none);
        let with_copy = self.begin_guarded(Some(has));
        let c = self.cur;
        let geometries = self.pool_words(pool, copy, 1)[0];
        let holds = self.s.m.cmp(c, pred::IULT, geometry, geometries);
        let with_geometry = self.begin_guarded(Some(holds));
        let c = self.cur;
        // (dwords 1 + g and 2 + g: the geometry's first triangle and the next one's)
        let at = self.s.m.bin(c, Bin::Shl, geometry, two);
        let at = self.s.m.bin(c, Bin::Add, at, four);
        let at = self.s.m.bin(c, Bin::Add, at, copy);
        let first = self.pool_words(pool, at, 2);
        let count = self.s.m.bin(c, Bin::Sub, first[1], first[0]);
        let holds = self.s.m.cmp(c, pred::IULT, primitive, count);
        // copy + 4 (G + 2) + 36 (first + primitive)
        let head = self.s.m.bin(c, Bin::Add, geometries, two);
        let head = self.s.m.bin(c, Bin::Shl, head, two);
        let n = self.s.m.bin(c, Bin::Add, first[0], primitive);
        let k36 = self.s.m.i32(36);
        let n = self.s.m.bin(c, Bin::Mul, n, k36);
        let triangle = self.s.m.bin(c, Bin::Add, copy, head);
        let triangle = self.s.m.bin(c, Bin::Add, triangle, n);
        let triangle = self.s.m.select(c, holds, triangle, none);
        let triangle = self.end_guarded(with_geometry, &[(triangle, none)])[0];
        let triangle = self.end_guarded(with_copy, &[(triangle, none)])[0];
        let c = self.cur;
        let has = self.s.m.cmp(c, pred::NE, triangle, none);
        let mut values = vec![(triangle, none)];
        for row in 0..3 {
            for column in 0..4 {
                let (r, col) = (self.s.m.i32(row), self.s.m.i8(column));
                // (CommittedObjectToWorld3x4)
                let v = self.s.op(
                    c,
                    "rayQuery_StateMatrix.f32",
                    Attr::ReadOnly,
                    f32t,
                    188,
                    &[rq, r, col],
                );
                let v = self.as_int(v);
                values.push((self.s.m.select(c, has, v, zero), zero));
            }
        }
        Ok(self.end_guarded(on_hit, &values))
    }

    /// `count` (at most 4) dwords of the raw buffer `handle` from byte `at`, in the current
    /// block.
    fn pool_words(&mut self, handle: V, at: V, count: u32) -> Vec<V> {
        let c = self.cur;
        let (undef, align) = (self.s.m.undef(self.s.t.i32), self.s.m.i32(4));
        let mask = self.s.m.i8((1u8 << count) - 1);
        let r = self.s.op(
            c,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            self.s.t.res_ret,
            139,
            &[handle, at, undef, mask, align],
        );
        (0..count)
            .map(|k| {
                let f = self.s.m.extract(c, r, k);
                self.as_int(f)
            })
            .collect()
    }

    /// In place of a listed load of several dwords after X ([`sites::Field::wide`]): a
    /// vertex of the hit triangle from the pool (where the hit has none, of the triangle
    /// (0, 0, 0), (1, 0, 0), (0, 1, 0), whose normal the zero rows then take to 0), or a
    /// row of the hit's transform from its registers.
    fn ray_fetch(&mut self, inst: &Inst, b: usize, i: usize, s: Synthetic) -> Result<(), Why> {
        let guard = self.guard(b, i)?;
        let (writes, reads) = s.fetch();
        let mut from = Vec::with_capacity(reads.len());
        for r in reads {
            let v = inst.read(r).ok_or("an unread position register")?;
            from.push(self.i32_of(v)?);
        }
        let fixed: [f32; 3] =
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]][usize::from(s.what.min(2))];
        let values = if s.what < 3 && sites::structure_positions() {
            // (the registers the committed hit wrote, or the fixed triangle's)
            let c = self.cur;
            let none = self.s.m.i32(NO_COPY);
            let has = self.s.m.cmp(c, pred::NE, from[0], none);
            from[1..]
                .iter()
                .zip(fixed)
                .map(|(&w, f)| {
                    let f = self.s.m.i32(f.to_bits());
                    self.s.m.select(c, has, w, f)
                })
                .collect()
        } else if s.what < 3 {
            let c = self.cur;
            let none = self.s.m.i32(NO_COPY);
            let has = self.s.m.cmp(c, pred::NE, from[0], none);
            let run = match guard {
                Some(g) => self.s.m.bin(c, Bin::And, g, has),
                None => has,
            };
            let gate = self.begin_guarded(Some(run));
            let k = self.s.m.i32(12 * u32::from(s.what));
            let at = self.s.m.bin(self.cur, Bin::Add, from[0], k);
            let pool = self.s.root_uav_handle(SLOT_POOL);
            let words = self.pool_words(pool, at, 3);
            let pairs: Vec<(V, V)> = words
                .into_iter()
                .zip(fixed)
                .map(|(w, f)| (w, self.s.m.i32(f.to_bits())))
                .collect();
            self.end_guarded(gate, &pairs)
        } else {
            from
        };
        for (reg, v) in writes.into_iter().zip(values) {
            self.write_placed(inst, reg, v, guard);
        }
        Ok(())
    }

    /// The hit kind of a triangle hit: 0xFE front face, 0xFF back face.
    fn hit_kind(&mut self, c: usize, front: V) -> V {
        let (f, k) = (self.s.m.i32(0xFE), self.s.m.i32(0xFF));
        self.s.m.select(c, front, f, k)
    }

    /// At P', under the guard: the candidate registers and the candidate's field registers.
    fn ray_candidate(
        &mut self,
        inst: &Inst,
        b: usize,
        i: usize,
        s: Synthetic,
        site: &sites::Site,
    ) -> Result<(), Why> {
        let body = site
            .body
            .as_ref()
            .ok_or("a candidate at a site without a body")?;
        let (rq, _, _) = self.open_query(s)?;
        let (i1, f32t) = (self.s.t.i1, self.s.t.f32);
        let guard = self.guard(b, i)?;
        let gate = self.begin_guarded(guard);
        let c = self.cur;
        let zero = self.s.m.i32(0);
        let t = self.s.op(
            c,
            "rayQuery_StateScalar.f32",
            Attr::ReadOnly,
            f32t,
            199,
            &[rq],
        );
        let front = self
            .s
            .op(c, "rayQuery_StateScalar.i1", Attr::ReadOnly, i1, 191, &[rq]);
        let bary = body
            .candidates
            .iter()
            .any(|o| matches!(o.1, Meaning::BaryI | Meaning::BaryJ))
            .then(|| query_barycentrics(&mut self.s, c, rq, false));
        let mut regs = Vec::new();
        let mut values = Vec::new();
        for &(reg, meaning) in body.candidates {
            let v = match meaning {
                Meaning::T => self.as_int(t),
                Meaning::HitKind => self.hit_kind(c, front),
                Meaning::FrontSign => {
                    let (f, k) = (
                        self.s.m.i32(1f32.to_bits()),
                        self.s.m.i32((-1f32).to_bits()),
                    );
                    self.s.m.select(c, front, f, k)
                }
                Meaning::Hit | Meaning::Instance => self.s.m.i32(1),
                Meaning::BaryI | Meaning::BaryJ => {
                    let [bi, bj] = bary.ok_or("barycentrics not read")?;
                    self.as_int(if meaning == Meaning::BaryI { bi } else { bj })
                }
                Meaning::Zero => zero,
                Meaning::CommittedTOrEntry => {
                    return Err("a candidate register the query cannot give");
                }
            };
            regs.push(Reg::V(reg));
            values.push((v, zero));
        }
        // (32-bit form: what the top level found, which the console keeps in SGPRs; each
        // lane's own here, [`sites::own_lane_bodies`])
        for &(reg, meaning) in body.scalars {
            let v = match meaning {
                Meaning::Hit | Meaning::Instance => self.s.m.i32(1),
                Meaning::Zero => zero,
                _ => return Err("a scalar candidate register the query cannot give"),
            };
            regs.push(Reg::S(reg));
            values.push((v, zero));
        }
        for (reg, v) in
            s.candidate_fields()
                .into_iter()
                .zip(query_fields(&mut self.s, c, rq, false))
        {
            regs.push(reg);
            values.push((v, zero));
        }
        let out = self.end_guarded(gate, &values);
        for (reg, v) in regs.into_iter().zip(out) {
            self.write_placed(inst, reg, v, guard);
        }
        Ok(())
    }

    /// At J: `CommitNonOpaqueTriangleHit` where the decision register holds the commit
    /// value, under J's guard; diagnostics builds count the commits.
    fn ray_commit(
        &mut self,
        inst: &Inst,
        b: usize,
        i: usize,
        s: Synthetic,
        site: &sites::Site,
    ) -> Result<(), Why> {
        let body = site
            .body
            .as_ref()
            .ok_or("a commit at a site without a body")?;
        let (rq, _, _) = self.open_query(s)?;
        let void = self.s.t.void;
        let guard = self.guard(b, i)?;
        let d = inst
            .read(Reg::V(body.decision))
            .ok_or("an unread decision register")?;
        let d = self.i32_of(d)?;
        let c = self.cur;
        let (p, value) = match body.commit {
            sites::Commit::Eq(k) => (pred::EQ, k),
            sites::Commit::Ne(k) => (pred::NE, k),
        };
        let want = self.s.m.i32(value);
        let yes = self.s.m.cmp(c, p, d, want);
        let yes = match guard {
            Some(g) => self.s.m.bin(c, Bin::And, g, yes),
            None => yes,
        };
        let (commit, join) = (self.s.m.new_block(), self.s.m.new_block());
        self.s.m.terminate(c, Term::CondBr(yes, commit, join));
        self.s.op(
            commit,
            "rayQuery_CommitNonOpaqueTriangleHit",
            Attr::NoUnwind,
            void,
            182,
            &[rq],
        );
        if sites::counted() {
            self.body_count(commit, s, 2);
        }
        self.s.m.terminate(commit, Term::Br(join));
        self.cur = join;
        Ok(())
    }

    /// At X', under the guard: the outputs and the committed field registers from the
    /// committed hit, in lanes that traced; a miss elsewhere. Diagnostics builds count the
    /// hits and keep samples of them.
    fn ray_committed(
        &mut self,
        inst: &Inst,
        b: usize,
        i: usize,
        s: Synthetic,
        site: &sites::Site,
    ) -> Result<(), Why> {
        let (rq, traced, ray) = self.open_query(s)?;
        let (i1, i32t, f32t) = (self.s.t.i1, self.s.t.i32, self.s.t.f32);
        let guard = self.guard(b, i)?;
        let c = self.cur;
        let run = match guard {
            Some(g) => self.s.m.bin(c, Bin::And, g, traced),
            None => traced,
        };
        let gate = self.begin_guarded(Some(run));
        let mut d = self.cur;
        if site.body.is_none() {
            // No candidate body: no candidate is looked at between the steps.
            let (walk, done) = (self.s.m.new_block(), self.s.m.new_block());
            self.s.m.terminate(d, Term::Br(walk));
            let more = self
                .s
                .op(walk, "rayQuery_Proceed.i1", Attr::NoUnwind, i1, 180, &[rq]);
            self.s.m.terminate(walk, Term::CondBr(more, walk, done));
            d = done;
            self.cur = done;
        }
        let status = self.s.op(
            d,
            "rayQuery_StateScalar.i32",
            Attr::ReadOnly,
            i32t,
            184,
            &[rq],
        );
        // (COMMITTED_TRIANGLE_HIT)
        let one = self.s.m.i32(1);
        let hit = self.s.m.cmp(d, pred::EQ, status, one);
        let t = self.s.op(
            d,
            "rayQuery_StateScalar.f32",
            Attr::ReadOnly,
            f32t,
            200,
            &[rq],
        );
        let needs_bary = site
            .outputs
            .iter()
            .any(|o| matches!(o.1, Meaning::BaryI | Meaning::BaryJ));
        let (after, read) =
            committed_hit_reads(&mut self.s, d, rq, hit, needs_bary, hit_reads_guarded());
        self.cur = after;
        let HitReads {
            front,
            bary,
            fields,
            geometry,
        } = read;
        let (fls, zero, no_t) = (self.s.m.bool(false), self.s.m.i32(0), self.s.m.f32(0));
        let mut values = vec![(hit, fls), (t, no_t), (front, fls), (geometry, zero)];
        values.extend(bary.iter().flatten().map(|&v| (v, no_t)));
        values.extend(fields.iter().map(|&v| (v, zero)));
        if s.positions != 0 {
            let none = self.s.m.i32(NO_COPY);
            let positions = self.query_positions(s, rq, hit, fields[2], geometry, fields[4])?;
            values.extend(
                positions
                    .into_iter()
                    .enumerate()
                    .map(|(k, v)| (v, if k == 0 { none } else { zero })),
            );
        }
        let out = self.end_guarded(gate, &values);
        let j = self.cur;
        let (hit, t, front, geometry) = (out[0], self.as_int(out[1]), out[2], out[3]);
        let bary: Vec<V> = out[4..4 + 2 * usize::from(needs_bary)]
            .iter()
            .map(|&v| self.as_int(v))
            .collect();
        let after = 4 + 2 * usize::from(needs_bary);
        let positions = out[after + fields.len()..].to_vec();
        let fields: Vec<V> = out[after..after + fields.len()]
            .iter()
            .map(|&v| self.s.m.select(j, hit, v, zero))
            .collect();
        let kind = self.hit_kind(j, front);
        let (mut regs, mut vals) = (Vec::new(), Vec::new());
        for &(reg, meaning) in site.outputs {
            let at_e = |l: &mut Self| -> Result<V, Why> {
                let v = inst.read(Reg::V(reg)).ok_or("an unread output register")?;
                l.i32_of(v)
            };
            let v = match meaning {
                Meaning::Hit | Meaning::Instance => self.s.m.select(j, hit, one, zero),
                Meaning::Zero => zero,
                Meaning::CommittedTOrEntry => {
                    let e = at_e(self)?;
                    self.s.m.select(j, hit, t, e)
                }
                Meaning::HitKind => {
                    let e = at_e(self)?;
                    self.s.m.select(j, hit, kind, e)
                }
                Meaning::BaryI | Meaning::BaryJ => {
                    let e = at_e(self)?;
                    let v = bary[usize::from(meaning == Meaning::BaryJ)];
                    self.s.m.select(j, hit, v, e)
                }
                Meaning::T | Meaning::FrontSign => {
                    return Err("an output the committed hit cannot give");
                }
            };
            regs.push(Reg::V(reg));
            vals.push(v);
        }
        regs.extend(s.committed_fields());
        vals.extend(fields.iter().copied());
        regs.extend(s.position_regs());
        vals.extend(positions);
        if sites::counted() && site.body.is_some() {
            let (count, after) = (self.s.m.new_block(), self.s.m.new_block());
            self.s.m.terminate(j, Term::CondBr(hit, count, after));
            self.body_count(count, s, 3);
            self.s.m.terminate(count, Term::Br(after));
            self.cur = after;
            if s.site < SAMPLE_SITES {
                let front = self.s.m.cast(after, Cast::ZExt, front, i32t);
                let [index, id, primitive] = [fields[2], fields[0], fields[4]];
                let geometry = self.s.m.select(after, hit, geometry, zero);
                let none = self.s.m.i32(0);
                let record: Vec<V> = ray
                    .iter()
                    .copied()
                    .chain([t, index, id, geometry, primitive, front, none, none])
                    .collect();
                self.body_sample(s, hit, &record);
            }
        }
        for (reg, v) in regs.into_iter().zip(vals) {
            self.write_placed(inst, reg, v, guard);
        }
        Ok(())
    }

    /// Adds 1 to cell `cell` of site `s`'s counts, in block `block`.
    fn body_count(&mut self, block: usize, s: Synthetic, cell: u32) {
        let i32t = self.s.t.i32;
        let h = self.s.root_uav_handle(SLOT_RT_COUNTS);
        let (zero, one) = (self.s.m.i32(0), self.s.m.i32(1));
        let byte = self.s.m.i32((s.site * 4 + cell) * 4);
        let iu = self.s.m.undef(i32t);
        self.s.op(
            block,
            "atomicBinOp.i32",
            Attr::NoUnwind,
            i32t,
            78,
            &[h, zero, byte, iu, iu, one],
        );
    }

    /// A site with a candidate body, at X': where it hit, the lane's sample ([`SAMPLES_AT`])
    /// if it is among the first: `record` (the ray, the committed hit's t, instance index,
    /// instance ID, geometry, primitive and front face, two dwords 0).
    fn body_sample(&mut self, s: Synthetic, hit: V, record: &[V]) {
        let (i32t, void) = (self.s.t.i32, self.s.t.void);
        let c = self.cur;
        let area = SAMPLES_AT + s.site * SITE_SAMPLES;
        let (take, store, join) = (
            self.s.m.new_block(),
            self.s.m.new_block(),
            self.s.m.new_block(),
        );
        self.s.m.terminate(c, Term::CondBr(hit, take, join));
        let h = self.s.root_uav_handle(SLOT_RT_COUNTS);
        let (iu, zero, one, four) = (
            self.s.m.undef(i32t),
            self.s.m.i32(0),
            self.s.m.i32(1),
            self.s.m.i32(4),
        );
        let counter = self.s.m.i32(area * 4);
        let n = self.s.op(
            take,
            "atomicBinOp.i32",
            Attr::NoUnwind,
            i32t,
            78,
            &[h, zero, counter, iu, iu, one],
        );
        let limit = self.s.m.i32(SAMPLES_KEPT);
        let room = self.s.m.cmp(take, pred::IULT, n, limit);
        self.s.m.terminate(take, Term::CondBr(room, store, join));
        let stride = self.s.m.i32(SAMPLE_DWORDS);
        let first = self.s.m.i32(area + 1);
        let at = self.s.m.bin(store, Bin::Mul, n, stride);
        let at = self.s.m.bin(store, Bin::Add, first, at);
        let at = self.s.m.bin(store, Bin::Mul, at, four);
        let (mask, align) = (self.s.m.i8(0xF), self.s.m.i32(4));
        for (q, quad) in record.chunks(4).enumerate() {
            let off = self.s.m.i32(16 * q as u32);
            let byte = self.s.m.bin(store, Bin::Add, at, off);
            let mut args = vec![h, byte, iu];
            args.extend(quad);
            args.extend([mask, align]);
            self.s.op(
                store,
                "rawBufferStore.i32",
                Attr::NoUnwind,
                void,
                140,
                &args,
            );
        }
        self.s.m.terminate(store, Term::Br(join));
        self.cur = join;
    }
}

/// The committed triangle's positions in its bottom level's space, as nine dwords of float
/// bits (a vertex after the other, in the order of the triangle's indices), read from the
/// structure in `block`, where the query `rq` committed a triangle: NVIDIA's
/// `NvRtCommittedTriangleObjectPositions` as DXC compiles it from the public
/// `nvHLSLExtnsInternal.h` (`__NvRtCommittedTriangleObjectPositions`). The counter's
/// increment gives the element of [`sites::SLOT_STRUCTURE`] the request is stored in (the
/// opcode 98 at byte 0, `NV_EXTN_OP_RT_COMMITTED_TRIANGLE_OBJECT_POSITIONS` of
/// `nvShaderExtnEnums.h`, and the query's ray flags at byte 76, `src0u.x`), and nine more
/// increments give the answer. The driver finds the sequence by its shape and puts the read
/// in its place: the index is stored through as the counter gave it, not bounded.
// Adapted from larp-more-better (GPL-3.0-or-later),
// crates/larp-shader/src/emit/rayquery.rs (`nvapi_op98_triangle_positions`).
pub(in crate::emit) fn structure_corners(
    s: &mut crate::emit::shader::Shader,
    block: usize,
    rq: V,
) -> Vec<V> {
    let (counter, stores) = s.structure_handles();
    let (i32t, void) = (s.t.i32, s.t.void);
    let inc = s.m.i8(1);
    // (RayFlags)
    let flags = s.op(
        block,
        "rayQuery_StateScalar.i32",
        Attr::ReadOnly,
        i32t,
        195,
        &[rq],
    );
    let index = s.op(
        block,
        "bufferUpdateCounter",
        Attr::NoUnwind,
        i32t,
        70,
        &[counter, inc],
    );
    let undef = s.m.undef(i32t);
    let (mask, align) = (s.m.i8(1), s.m.i32(4));
    let opcode = s.m.i32(98);
    for (offset, value) in [(0, opcode), (76, flags)] {
        let offset = s.m.i32(offset);
        s.op_as_given(
            block,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[
                stores, index, offset, value, undef, undef, undef, mask, align,
            ],
        );
    }
    (0..9)
        .map(|_| {
            s.op(
                block,
                "bufferUpdateCounter",
                Attr::NoUnwind,
                i32t,
                70,
                &[counter, inc],
            )
        })
        .collect()
}

/// A compute program of the layer's own, no translation: one thread traces the ray from
/// `origin` along `direction` to `reach` through the structure at `t<`[`sites::SLOT_RTAS`]`>`
/// and stores into `u0` (both in the root views' space) the query's committed status, then,
/// where it committed a triangle, the nine dwords [`structure_corners`] gives for it. The
/// host runs it once at the start over a structure of one triangle it knows, to see that the
/// driver answers the sequence with the triangle ([`STRUCTURE_CHECK_DWORDS`] dwords stored).
pub(in crate::emit) fn structure_check(
    origin: [f32; 3],
    direction: [f32; 3],
    reach: f32,
) -> Vec<u8> {
    let mut s = crate::emit::shader::Shader::new(false);
    s.threads = Some([1, 1, 1]);
    let b = s.entry;
    let (i1, i32t, void) = (s.t.i1, s.t.i32, s.t.void);
    let none = s.m.i32(0);
    let rq = s.op(b, "allocateRayQuery", Attr::NoUnwind, i32t, 178, &[none]);
    let structure = s.rtas_handle(sites::SLOT_RTAS);
    let out = s.root_uav_handle(0);
    // (RAY_FLAG_FORCE_OPAQUE: the first step commits the closest triangle)
    let (flags, mask) = (s.m.i32(1), s.m.i32(0xff));
    let from = origin.map(|x| s.m.f32(x.to_bits()));
    let along = direction.map(|x| s.m.f32(x.to_bits()));
    let (near, far) = (s.m.f32(0f32.to_bits()), s.m.f32(reach.to_bits()));
    emit_trace_ray_inline(
        &mut s, b, rq, structure, flags, mask, from, near, along, far,
    );
    s.op(b, "rayQuery_Proceed.i1", Attr::NoUnwind, i1, 180, &[rq]);
    // (CommittedStatus: 1 is a triangle)
    let status = s.op(
        b,
        "rayQuery_StateScalar.i32",
        Attr::ReadOnly,
        i32t,
        184,
        &[rq],
    );
    let undef = s.m.undef(i32t);
    let (one, align) = (s.m.i8(1), s.m.i32(4));
    let store = |s: &mut crate::emit::shader::Shader, block: usize, dword: u32, v: V| {
        let at = s.m.i32(4 * dword);
        s.op(
            block,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[out, at, undef, v, undef, undef, undef, one, align],
        );
    };
    store(&mut s, b, 0, status);
    let triangle = s.m.i32(1);
    let hit = s.m.cmp(b, pred::EQ, status, triangle);
    let (read, done) = (s.m.new_block(), s.m.new_block());
    s.m.terminate(b, Term::CondBr(hit, read, done));
    for (i, v) in structure_corners(&mut s, read, rq).into_iter().enumerate() {
        store(&mut s, read, 1 + i as u32, v);
    }
    s.m.terminate(read, Term::Br(done));
    s.m.terminate(done, Term::Ret);
    s.finish()
}

/// The dwords [`structure_check`] stores: the status and nine coordinates.
pub(in crate::emit) const STRUCTURE_CHECK_DWORDS: usize = 10;

/// Emits `dx.op.rayQuery_TraceRayInline` (op 179) in `block` with `(rq, handle, flags, mask,
/// origin, clamped_tmin, direction, tmax)`.
#[allow(clippy::too_many_arguments)]
fn emit_trace_ray_inline(
    s: &mut crate::emit::shader::Shader,
    block: usize,
    rq: V,
    handle: V,
    flags: V,
    mask: V,
    origin: [V; 3],
    clamped_tmin: V,
    direction: [V; 3],
    tmax: V,
) {
    let mut args = vec![rq, handle, flags, mask];
    args.extend(origin);
    args.push(clamped_tmin);
    args.extend(direction);
    args.push(tmax);
    s.op(
        block,
        "rayQuery_TraceRayInline",
        Attr::NoUnwind,
        s.t.void,
        179,
        &args,
    );
}

/// The farthest an origin's or direction's coordinate may be from 0 for its ray to be traced:
/// past what the structures' own positions and transforms hold.
const RAY_REACH: f32 = 1e10;
/// A direction with no coordinate past this from 0 is none.
const RAY_STILL: f32 = 1e-20;

/// Checks that the ray is ordered and its non-negative lower bound fits inside TMax.
/// Compares the endpoint bits so the guard agrees with the range passed to TraceRayInline
/// even when floating-point comparisons flush subnormals. Returns `(valid,
/// non_negative_tmin)`.
///
/// From LarpCity 67f33f4 and its open PR #4550 (GPL-3.0-or-later; without that PR's fast
/// path for a constant +0 t min, which needs a constant reader this tree has not).
///
/// An origin and a direction are valid within [`RAY_REACH`], which nothing that is no number
/// or infinite is, and where the direction goes somewhere (past [`RAY_STILL`]): a ray that
/// is infinite or goes nowhere divides by zero or infinity at every box, and can send a card
/// through a whole structure. From Clancy (ka1qux, clancy-larp 34c733f,
/// `crates/clancy-shader/src/emit/rayquery.rs`; GPL-3.0-or-later).
fn emit_ray_valid(
    s: &mut crate::emit::shader::Shader,
    c: usize,
    tmin: V,
    clamp_tmin: bool,
    tmax: V,
    origin: [V; 3],
    direction: [V; 3],
) -> (V, V) {
    let inf = s.m.i32(f32::INFINITY.to_bits());
    let max_bits = s.m.cast(c, Cast::Bitcast, tmax, s.t.i32);
    let neg_zero = s.m.i32((-0.0_f32).to_bits());
    let max_is_neg_zero = s.m.cmp(c, pred::EQ, max_bits, neg_zero);
    let zero = s.m.i32(0);
    let min_bits = s.m.cast(c, Cast::Bitcast, tmin, s.t.i32);
    let (bits, clamped_tmin) = if clamp_tmin {
        let non_negative = s.m.cmp(c, pred::IULE, min_bits, inf);
        let bits = s.m.select(c, non_negative, min_bits, zero);
        (bits, s.m.cast(c, Cast::Bitcast, bits, s.t.f32))
    } else {
        (min_bits, tmin)
    };
    // A signed comparison rejects negative TMax, except that -0 is the same endpoint as +0.
    let max_key = s.m.select(c, max_is_neg_zero, zero, max_bits);
    let in_order = s.m.cmp(c, pred::SLE, bits, max_key);
    let ordered = s.m.cmp(c, pred::ORD, tmin, tmax);
    let mut valid = s.m.bin(c, Bin::And, ordered, in_order);
    let (reach, back) = (
        s.m.f32(RAY_REACH.to_bits()),
        s.m.f32((-RAY_REACH).to_bits()),
    );
    for &v in origin.iter().chain(&direction) {
        // (false for what is no number)
        let under = s.m.cmp(c, pred::OLT, v, reach);
        let over = s.m.cmp(c, pred::OGT, v, back);
        valid = s.m.bin(c, Bin::And, valid, under);
        valid = s.m.bin(c, Bin::And, valid, over);
    }
    let (still, still_back) = (
        s.m.f32(RAY_STILL.to_bits()),
        s.m.f32((-RAY_STILL).to_bits()),
    );
    let mut goes = s.m.cmp(c, pred::OGT, direction[0], still);
    for (i, &v) in direction.iter().enumerate() {
        for (p, by) in [(pred::OGT, still), (pred::OLT, still_back)] {
            if i == 0 && p == pred::OGT {
                continue;
            }
            let moves = s.m.cmp(c, p, v, by);
            goes = s.m.bin(c, Bin::Or, goes, moves);
        }
    }
    valid = s.m.bin(c, Bin::And, valid, goes);
    (valid, clamped_tmin)
}

/// The field registers' values from the query's getters (`committed`: the committed
/// hit's, else the candidate's), in [`sites::Field::slot`] order, in block `c`.
fn query_fields(s: &mut Shader, c: usize, rq: V, committed: bool) -> Vec<V> {
    let i32t = s.t.i32;
    // (Candidate / Committed InstanceID, InstanceContributionToHitGroupIndex,
    // InstanceIndex, GeometryIndex, PrimitiveIndex)
    let ops: [(u32, u32); 5] = [(202, 208), (214, 215), (201, 207), (203, 209), (204, 210)];
    let mut out = Vec::with_capacity(ops.len());
    for (slot, &(candidate, commit)) in ops.iter().enumerate() {
        let op = if committed { commit } else { candidate };
        let mut v = s.op(
            c,
            "rayQuery_StateScalar.i32",
            Attr::ReadOnly,
            i32t,
            op,
            &[rq],
        );
        if slot == 3 {
            // (the geometry's word holds its index from bit 8)
            let eight = s.m.i32(8);
            v = s.m.bin(c, Bin::Shl, v, eight);
        }
        out.push(v);
    }
    out
}

/// The triangle's barycentrics (`committed`: the committed hit's), in block `c`.
fn query_barycentrics(s: &mut Shader, c: usize, rq: V, committed: bool) -> [V; 2] {
    let f32t = s.t.f32;
    let op = if committed { 194 } else { 193 };
    let (i, j) = (s.m.i8(0), s.m.i8(1));
    let bi = s.op(
        c,
        "rayQuery_StateVector.f32",
        Attr::ReadOnly,
        f32t,
        op,
        &[rq, i],
    );
    let bj = s.op(
        c,
        "rayQuery_StateVector.f32",
        Attr::ReadOnly,
        f32t,
        op,
        &[rq, j],
    );
    [bi, bj]
}

/// Whether the getters of a committed hit's own values (its face, barycentrics, instance,
/// geometry and primitive) are called only in the lanes whose query committed a triangle
/// ([`committed_hit_reads`]). D3D12 allows them for a committed hit alone and leaves what
/// they give after a miss undefined; the committed status and `CommittedRayT` are allowed
/// in every state (the DXR specification's "RayQuery intrinsics",
/// <https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-intrinsics>).
///
/// On every host but NVIDIA's, whose translations were checked in the form that reads them
/// in every traced lane and selects by the hit afterwards (the host's maker is in the
/// shader cache's key).
///
/// From funk-larp v1.8.0 (its 91adcd8, `committed_record` in
/// `crates/larp-shader/src/emit/rayquery.rs`), which has it for every host from VODKA
/// v0.8.0 (its 6a18028, by slashkeyvalue, from vodka-rdna 18c57226 and FrancescoGrazioso's
/// pull request #2060 to VODKA); VODKA reports that it prevents hangs and device losses in
/// ray queries on AMD's RDNA 4 cards. Not seen here: this PC's card is NVIDIA's.
fn hit_reads_guarded() -> bool {
    !super::host_nvidia()
}

/// What a committed triangle hit alone has ([`committed_hit_reads`]).
struct HitReads {
    /// Whether the triangle faces the ray.
    front: V,
    /// The barycentrics, where an output takes them.
    bary: Option<[V; 2]>,
    /// The field registers' values ([`query_fields`]).
    fields: Vec<V>,
    /// The geometry index itself (for the samples).
    geometry: V,
}

/// The committed hit's own values of query `rq`, from block `d`, where `hit` says whether
/// the query committed a triangle: read in `d` itself, or, `only_on_hit`, in a block the
/// lanes that hit enter, the others getting no face, zeros and 0.0. The block the code goes
/// on in, and the values there.
fn committed_hit_reads(
    s: &mut Shader,
    d: usize,
    rq: V,
    hit: V,
    needs_bary: bool,
    only_on_hit: bool,
) -> (usize, HitReads) {
    let (i1, i32t) = (s.t.i1, s.t.i32);
    let (read, join) = match only_on_hit {
        true => {
            let (read, join) = (s.m.new_block(), s.m.new_block());
            s.m.terminate(d, Term::CondBr(hit, read, join));
            (read, Some(join))
        }
        false => (d, None),
    };
    let front = s.op(
        read,
        "rayQuery_StateScalar.i1",
        Attr::ReadOnly,
        i1,
        192,
        &[rq],
    );
    let bary = needs_bary.then(|| query_barycentrics(s, read, rq, true));
    let fields = query_fields(s, read, rq, true);
    let geometry = s.op(
        read,
        "rayQuery_StateScalar.i32",
        Attr::ReadOnly,
        i32t,
        209,
        &[rq],
    );
    let Some(join) = join else {
        return (
            d,
            HitReads {
                front,
                bary,
                fields,
                geometry,
            },
        );
    };
    s.m.terminate(read, Term::Br(join));
    let (fls, zero, no_t) = (s.m.bool(false), s.m.i32(0), s.m.f32(0));
    let either = |s: &mut Shader, v: V, miss: V| {
        let phi = s.m.phi(join, s.m.type_of(v));
        s.m.set_phi(phi, vec![(v, read), (miss, d)]);
        phi
    };
    let reads = HitReads {
        front: either(s, front, fls),
        bary: bary.map(|b| b.map(|v| either(s, v, no_t))),
        fields: fields.into_iter().map(|v| either(s, v, zero)).collect(),
        geometry: either(s, geometry, zero),
    };
    (join, reads)
}

#[cfg(test)]
mod structure_tests {
    use super::*;

    /// A compute program that reads a query's committed hit as [`committed_hit_reads`]
    /// writes it and stores what it read; the blocks it added.
    fn reads_program(only_on_hit: bool) -> (Vec<u8>, usize) {
        let mut s = Shader::new(false);
        s.threads = Some([1, 1, 1]);
        let b = s.entry;
        let flags = s.m.i32(0);
        let (i32t, void) = (s.t.i32, s.t.void);
        let rq = s.op(b, "allocateRayQuery", Attr::NoUnwind, i32t, 178, &[flags]);
        s.flags |= crate::emit::shader::flags::RAYTRACING_TIER_1_1;
        // (CommittedStatus: 1 is a triangle)
        let status = s.op(
            b,
            "rayQuery_StateScalar.i32",
            Attr::ReadOnly,
            i32t,
            184,
            &[rq],
        );
        let one = s.m.i32(1);
        let hit = s.m.cmp(b, pred::EQ, status, one);
        let before = s.m.new_block();
        let (after, read) = committed_hit_reads(&mut s, b, rq, hit, true, only_on_hit);
        let added = s.m.new_block() - before - 1;
        let front = s.m.cast(after, Cast::ZExt, read.front, i32t);
        let mut stored = vec![front, read.geometry];
        for v in read.bary.expect("asked for") {
            stored.push(s.m.cast(after, Cast::Bitcast, v, i32t));
        }
        stored.extend(read.fields);
        assert_eq!(stored.len(), 9);
        let out = s.root_uav_handle(0);
        let undef = s.m.undef(i32t);
        let (mask, align) = (s.m.i8(1), s.m.i32(4));
        for (i, v) in stored.into_iter().enumerate() {
            let at = s.m.i32(4 * i as u32);
            s.op(
                after,
                "rawBufferStore.i32",
                Attr::NoUnwind,
                void,
                140,
                &[out, at, undef, v, undef, undef, undef, mask, align],
            );
        }
        s.m.terminate(after, Term::Ret);
        (s.finish(), added)
    }

    /// The committed hit's own getters in a block only the lanes that hit enter: two blocks
    /// more than the form that reads in every lane, and a container the DXIL validator
    /// takes either way (where the SDK has it).
    #[test]
    fn a_committed_hits_values_are_read_only_where_it_hit() {
        for (only_on_hit, blocks) in [(false, 0), (true, 2)] {
            let (mut blob, added) = reads_program(only_on_hit);
            assert_eq!(added, blocks, "only on a hit: {only_on_hit}");
            if let Some(path) = crate::emit::validator::Validator::default_path() {
                let mut v =
                    crate::emit::validator::Validator::load(Some(&path)).expect("load dxil.dll");
                v.validate(&mut blob)
                    .expect("DXIL validation of a program that reads a committed hit");
            }
        }
    }

    /// A compute program that asks the structure for a committed triangle's positions and
    /// stores them: the container is one the DXIL validator takes (where the SDK has it).
    /// `TEMPO_TEST_DUMP=<file>` writes it, to read its code with a disassembler.
    #[test]
    fn positions_asked_of_the_structure_keep_their_sequence() {
        let mut s = Shader::new(false);
        s.threads = Some([1, 1, 1]);
        let b = s.entry;
        let flags = s.m.i32(0);
        let rq = s.op(
            b,
            "allocateRayQuery",
            Attr::NoUnwind,
            s.t.i32,
            178,
            &[flags],
        );
        // (as a program with a structure bound declares: `Shader::rtas_handle`)
        s.flags |= crate::emit::shader::flags::RAYTRACING_TIER_1_1;
        let corners = structure_corners(&mut s, b, rq);
        assert_eq!(corners.len(), 9);
        let out = s.root_uav_handle(0);
        let undef = s.m.undef(s.t.i32);
        let (mask, align) = (s.m.i8(1), s.m.i32(4));
        for (i, v) in corners.into_iter().enumerate() {
            let at = s.m.i32(4 * i as u32);
            s.op(
                b,
                "rawBufferStore.i32",
                Attr::NoUnwind,
                s.t.void,
                140,
                &[out, at, undef, v, undef, undef, undef, mask, align],
            );
        }
        s.m.terminate(b, Term::Ret);
        let mut blob = s.finish();
        if let Some(to) = std::env::var_os("TEMPO_TEST_DUMP") {
            std::fs::write(to, &blob).expect("the dump");
        }
        if let Some(path) = crate::emit::validator::Validator::default_path() {
            let mut v =
                crate::emit::validator::Validator::load(Some(&path)).expect("load dxil.dll");
            v.validate(&mut blob)
                .expect("DXIL validation of a program that reads positions from the structure");
        }
    }

    /// The layer's check of the structure's answer is a container the DXIL validator takes.
    #[test]
    fn the_check_of_the_structures_answer_is_valid() {
        let mut blob = structure_check([12.0, 20.0, 0.0], [0.0, 0.0, 1.0], 100.0);
        if let Some(to) = std::env::var_os("TEMPO_TEST_DUMP") {
            std::fs::write(to, &blob).expect("the dump");
        }
        if let Some(path) = crate::emit::validator::Validator::default_path() {
            let mut v =
                crate::emit::validator::Validator::load(Some(&path)).expect("load dxil.dll");
            v.validate(&mut blob)
                .expect("DXIL validation of the check of the structure's answer");
        }
    }
}
