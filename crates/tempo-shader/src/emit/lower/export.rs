//! Exports, and the program's exit.

use super::super::handed;
use super::*;

/// An output element's component that holds two 16-bit values, and the exported dword and half
/// (the high one) each comes from.
type PairedStore = ((usize, u8), [Option<(Value, bool)>; 2]);

impl<'a> Lower<'a> {
    pub(super) fn export(&mut self, b: usize, i: usize) -> Result<(), Why> {
        let e = *self
            .exports
            .get(&(b, i))
            .ok_or("an export I/O raising did not see")?;
        if e.compressed {
            return Err("a compressed export");
        }
        let guard = self.guard(b, i)?;
        let mesh = self.s.mesh.is_some();
        let c = self.cur;
        if let Some(g) = guard
            && !mesh
        {
            // Also a pixel's export before its last one under the EXEC of the last one: the
            // lanes outside that EXEC are discarded, which the last one does as well (killed
            // lanes that went on with their quad, [`crate::structure::live_quad_sources`],
            // get to them).
            let before_done = || {
                (i + 1..self.x.p.blocks[b].insts.len()).any(|k| {
                    self.exports.get(&(b, k)).is_some_and(|d| d.done)
                        && self.x.st.guards[b][k] == self.x.st.guards[b][i]
                })
            };
            if !(self.s.pixel && (e.done || before_done())) {
                return Err("a conditional export");
            }
            let t = self.s.m.bool(true);
            let kill = self.s.m.bin(c, Bin::Xor, g, t);
            self.s
                .op(c, "discard", Attr::NoUnwind, self.s.t.void, 82, &[kill]);
        }
        if mesh && e.target == Target::Primitive {
            return self.emit_indices(e, guard);
        }
        let param_row = |usage: Usage, row: u8| match usage {
            // The 2020 compiler leaves a mesh program's first entry zeroed
            // (usage "position"): its row is the one no other entry names.
            Usage::Other(0) if mesh => self.unnamed_row(),
            _ => Some(row),
        };
        // (output element, channel) per exported channel; per-primitive
        // outputs are elements of `prims`.
        let mut stores = Vec::new();
        // 16-bit values handed on two to a component ([`handed::in_pairs`]): the output element,
        // the component, and where its two halves come from.
        let mut pairs: Vec<PairedStore> = Vec::new();
        let primitive = matches!(e.target, Target::PrimitiveParam { .. });
        let outputs = if primitive {
            &self.s.prims
        } else {
            &self.s.outputs
        };
        let by_kind = |kind: u8| outputs.iter().position(|o| o.kind == kind);
        // 16-bit vertex outputs: the halves each dword carries, as (output
        // element, channel, high half) per channel.
        let halves = match e.target {
            Target::Param { usage, row } => {
                param_row(usage, row).and_then(|r| self.half_outputs.get(&r).map(|&h| (r, h)))
            }
            _ => None,
        };
        if let Some((row, (pack2, _))) = halves {
            let packs: Vec<(u8, Option<u8>)> = self
                .half_outputs
                .iter()
                .filter(|(_, h)| h.0)
                .map(|(&r, h)| (r, h.1))
                .collect();
            for ch in 0..4u8 {
                let Some(value) = e.values[usize::from(ch)] else {
                    continue;
                };
                for high in [false, true] {
                    let h = 2 * ch + u8::from(high);
                    let src = if pack2 {
                        packed_half(outputs, &packs, row, h)
                    } else {
                        (!high).then_some((row, ch))
                    };
                    let found = src.and_then(|(r, c)| {
                        outputs.iter().position(|o| {
                            o.row == Some(u32::from(r)) && c >= o.col && c < o.col + o.cols
                        })
                    });
                    if let Some(id) = found {
                        let col = src.expect("found").1 - outputs[id].col;
                        if handed::is_paired(&outputs[id]) {
                            let of = (id, col / 2);
                            let k = pairs.iter().position(|p| p.0 == of).unwrap_or_else(|| {
                                pairs.push((of, [None; 2]));
                                pairs.len() - 1
                            });
                            pairs[k].1[usize::from(col % 2)] = Some((value, high));
                        } else {
                            stores.push((id, col, value, Some(high)));
                        }
                    }
                }
            }
        }
        for ch in 0..4u8 {
            let Some(value) = e.values[usize::from(ch)] else {
                continue;
            };
            if halves.is_some() {
                break;
            }
            let found = match e.target {
                Target::Color(n) => self
                    .color_outputs
                    .get(usize::from(n))
                    .and_then(|&id| id.map(|id| (id, ch))),
                Target::Position(0) => by_kind(3).map(|id| (id, ch)),
                Target::Depth => match ch {
                    0 => by_kind(17)
                        .or(by_kind(18))
                        .or(by_kind(19))
                        .map(|id| (id, 0)),
                    1 => by_kind(20).map(|id| (id, 0)),
                    2 => by_kind(14).map(|id| (id, 0)),
                    _ => None,
                },
                Target::Param { usage, row } | Target::PrimitiveParam { usage, row } => {
                    let row = param_row(usage, row);
                    outputs
                        .iter()
                        .position(|o| {
                            row.is_some_and(|r| o.row == Some(u32::from(r)))
                                && ch >= o.col
                                && ch < o.col + o.cols
                        })
                        .map(|id| (id, ch - outputs[id].col))
                }
                Target::Null | Target::Unread => None,
                Target::Position(n @ 1..=2) => {
                    // shortcut: without the misc vector (point size, render
                    // target or viewport index) pos1 and pos2 carry the clip
                    // then cull distances, in semantic order.
                    if outputs.iter().any(|o| matches!(o.kind, 4 | 5)) {
                        return Err("render-target or viewport index exports");
                    }
                    let mut dists: Vec<usize> = (0..outputs.len())
                        .filter(|&i| matches!(outputs[i].kind, 6 | 7))
                        .collect();
                    dists.sort_by_key(|&i| (outputs[i].kind, outputs[i].index));
                    let flat: Vec<(usize, u8)> = dists
                        .iter()
                        .flat_map(|&i| (0..outputs[i].cols).map(move |c| (i, c)))
                        .collect();
                    // Channels past the distances the signature declares are
                    // ones the clipper does not enable (`PA_CL_VS_OUT_CNTL`).
                    let k = usize::from(n - 1) * 4 + usize::from(ch);
                    flat.get(k).copied()
                }
                Target::Position(_) => return Err("clip, cull or point-size exports"),
                Target::Primitive => return Err("a primitive export"),
            };
            if let Some((id, col)) = found {
                stores.push((id, col, value, None));
            }
        }
        fn elements<'l>(l: &'l mut Lower, primitive: bool) -> &'l mut Vec<SigElement> {
            if primitive {
                &mut l.s.prims
            } else {
                &mut l.s.outputs
            }
        }
        if stores
            .iter()
            .any(|s| s.3.is_none() && elements(self, primitive)[s.0].half)
        {
            return Err("a 16-bit output the stage data does not mark");
        }
        // A mesh lane writes its own vertex or primitive, where it exports.
        let at = if mesh {
            let flat = self.mesh_thread();
            let limit = if let Some(m) = self.s.mesh {
                if primitive {
                    m.max_primitives
                } else {
                    m.max_vertices
                }
            } else {
                0
            };
            let threads = self.s.threads.map(|t| t[0]).unwrap_or(u32::MAX);
            let mesh_guard = if limit > 0 && threads > limit {
                let lim = self.s.m.i32(limit);
                let in_bounds = self.s.m.cmp(self.cur, pred::IULT, flat, lim);
                match guard {
                    Some(g) => Some(self.s.m.bin(self.cur, Bin::And, g, in_bounds)),
                    None => Some(in_bounds),
                }
            } else {
                guard
            };
            self.begin_guarded(mesh_guard)
        } else {
            None
        };
        let (name, opcode) = match (mesh, primitive) {
            (false, _) => ("storeOutput", 5),
            (true, false) => ("storeVertexOutput", 171),
            (true, true) => ("storePrimitiveOutput", 172),
        };
        for ((id, component), halves) in pairs {
            let x = self.two_halves(halves)?;
            let el = &mut self.s.outputs[id];
            el.usage |= 1 << component;
            let mut args = vec![
                self.s.m.i32(id as u32),
                self.s.m.i32(0),
                self.s.m.i8(component),
                x,
            ];
            if mesh {
                args.push(self.mesh_thread());
            }
            let (void, name) = (self.s.t.void, format!("{name}.i32"));
            self.s
                .op(self.cur, &name, Attr::NoUnwind, void, opcode, &args);
        }
        for (id, col, value, half) in stores {
            let mut x = self.i32_of(value)?;
            if let Some(high) = half {
                // An f16 half, declared a 32-bit float on the host.
                let c = self.cur;
                if high {
                    let k16 = self.s.m.i32(16);
                    x = self.s.m.bin(c, Bin::LShr, x, k16);
                }
                let f32t = self.s.t.f32;
                let f = self
                    .s
                    .op(c, "legacyF16ToF32", Attr::ReadNone, f32t, 131, &[x]);
                x = self.as_int(f);
            }
            let pixel = self.s.pixel;
            let el = &mut elements(self, primitive)[id];
            el.usage |= 1 << col;
            // A pixel program's float colour target (`TEMPO_COLOUR_GUARD`).
            let target = !mesh && pixel && el.kind == 16 && el.comp == 9;
            let (suffix, x) = match el.comp {
                9 if half.is_some() => (".f32", self.as_float(x)),
                9 => {
                    let f = match self.floats.get(&value) {
                        Some(&f) => f,
                        None => self.as_float(x),
                    };
                    (".f32", f)
                }
                _ => (".i32", x),
            };
            let x = if target { self.colour_guard(x) } else { x };
            let mut args = vec![
                self.s.m.i32(id as u32),
                self.s.m.i32(0),
                self.s.m.i8(col),
                x,
            ];
            if mesh {
                args.push(self.mesh_thread());
            }
            let void = self.s.t.void;
            self.s.op(
                self.cur,
                &format!("{name}{suffix}"),
                Attr::NoUnwind,
                void,
                opcode,
                &args,
            );
        }
        self.end_guarded(at, &[]);
        Ok(())
    }

    /// The dword of two 16-bit values, the low one first, each the low or the high half of a
    /// dword the program exports; zero for one it does not.
    fn two_halves(&mut self, halves: [Option<(Value, bool)>; 2]) -> Result<V, Why> {
        if let [Some((a, false)), Some((b, true))] = halves
            && a == b
        {
            return self.i32_of(a);
        }
        let mut both = self.s.m.i32(0);
        for (k, half) in halves.into_iter().enumerate() {
            let Some((value, high)) = half else { continue };
            let mut x = self.i32_of(value)?;
            let (c, k16, low) = (self.cur, self.s.m.i32(16), self.s.m.i32(0xFFFF));
            if high {
                x = self.s.m.bin(c, Bin::LShr, x, k16);
            }
            x = match k {
                0 => self.s.m.bin(c, Bin::And, x, low),
                _ => self.s.m.bin(c, Bin::Shl, x, k16),
            };
            both = self.s.m.bin(c, Bin::Or, both, x);
        }
        Ok(both)
    }

    /// Mesh: `exp prim` as the lane's primitive. Bit 31 culls it (all
    /// indices 0: no area).
    pub(super) fn emit_indices(&mut self, e: &Export, guard: Option<V>) -> Result<(), Why> {
        let v = e.values[0].ok_or("a primitive export without its indices")?;
        let x = self.i32_of(v)?;
        let flat = self.mesh_thread();
        let guard = if let Some(mesh) = self.s.mesh {
            let threads = self.s.threads.map(|t| t[0]).unwrap_or(u32::MAX);
            if threads > mesh.max_primitives {
                let p = self.s.m.i32(mesh.max_primitives);
                let in_bounds = self.s.m.cmp(self.cur, pred::IULT, flat, p);
                match guard {
                    Some(g) => Some(self.s.m.bin(self.cur, Bin::And, g, in_bounds)),
                    None => Some(in_bounds),
                }
            } else {
                guard
            }
        } else {
            guard
        };
        let at = self.begin_guarded(guard);
        let c = self.cur;
        let z = self.s.m.i32(0);
        let mut culled = self.s.m.cmp(c, pred::SLT, x, z);
        // A primitive that names a vertex past the declared count, or one
        // no lane writes (lane n writes vertex n alone), is culled too: the
        // host would read a vertex nothing set, at any position.
        let written = self.s.mesh.map(|m| {
            m.max_vertices
                .min(self.s.threads.map_or(u32::MAX, |t| t[0]))
        });
        let mut indices = [z; 3];
        for (k, slot) in indices.iter_mut().enumerate() {
            let (shift, mask) = (
                self.s.m.i32(10 * k as u32),
                self.s.m.i32(super::super::corner_index_mask()),
            );
            let i = self.s.m.bin(c, Bin::LShr, x, shift);
            let i = self.s.m.bin(c, Bin::And, i, mask);
            if let Some(n) = written {
                let n = self.s.m.i32(n);
                let past = self.s.m.cmp(c, pred::IUGE, i, n);
                culled = self.s.m.bin(c, Bin::Or, culled, past);
            }
            *slot = i;
        }
        let mut args = vec![flat];
        for i in indices {
            args.push(self.s.m.select(c, culled, z, i));
        }
        let void = self.s.t.void;
        self.s
            .op(c, "emitIndices", Attr::NoUnwind, void, 169, &args);
        self.end_guarded(at, &[]);
        Ok(())
    }

    /// The per-vertex arbitrary row no mesh output entry names but one
    /// (the 2020 compiler's zeroed entry).
    pub(super) fn unnamed_row(&self) -> Option<u8> {
        let StageIo::Ms(ms) = &self.x.native.io else {
            return None;
        };
        let named = |r: u32| {
            ms.outputs
                .iter()
                .any(|o| o.param & 0x80 == 0 && o.usage != Usage::Other(0) && u32::from(o.row) == r)
        };
        let free: std::collections::BTreeSet<u32> = self
            .s
            .outputs
            .iter()
            .filter(|o| o.kind == 0)
            .filter_map(|o| o.row)
            .filter(|&r| !named(r))
            .collect();
        match free.into_iter().collect::<Vec<_>>()[..] {
            [r] => u8::try_from(r).ok(),
            _ => None,
        }
    }

    pub(super) fn exit(&mut self, b: usize) -> Result<(), Stop> {
        let offset = self.x.p.blocks[b]
            .insts
            .last()
            .map_or(self.x.p.blocks[b].offset, |i| i.machine.offset);
        let term = match self.x.st.exits[b] {
            LaneExit::Jump(t) if self.counters.contains_key(&t) && self.rpo[t] <= self.rpo[b] => {
                if let Some(next) = self.latch_counts.remove(&b) {
                    // (the branch into this block tested the count)
                    let c = self.cur;
                    self.counters.get_mut(&t).expect("header").1.push((next, c));
                    Term::Br(self.block[t].expect("reachable"))
                } else {
                    let ok = self.count_iteration(t, pred::IULT);
                    let abort = self.abort_block();
                    Term::CondBr(ok, self.block[t].expect("reachable"), abort)
                }
            }
            LaneExit::Jump(t) => {
                self.enter_loop(b, t, self.cur);
                Term::Br(self.block[t].expect("reachable"))
            }
            LaneExit::Branch {
                when,
                taken,
                not_taken,
            } => {
                // A negated condition branches the other way round.
                let (cond, taken, not_taken) = match self.x.st.bools.node(when) {
                    _ if self.x.st.wide.contains(&b) => {
                        let c = self
                            .wave_wide(b, when)
                            .map_err(|w| unsupported(offset, w))?;
                        (c, taken, not_taken)
                    }
                    Some((atom, Bool::TRUE, Bool::FALSE)) => {
                        let a = self
                            .atom(atom, self.cur)
                            .map_err(|w| unsupported(offset, w))?;
                        (a, not_taken, taken)
                    }
                    _ => {
                        let c = self
                            .boolean(when, self.cur)
                            .map_err(|w| unsupported(offset, w))?;
                        (c, taken, not_taken)
                    }
                };
                // Behind a branch a stripped form left out, a wave with no lane left takes
                // the way out of the loop (`ir::ways`), whatever the branch tests. Only in
                // the loops of the region: one around the branch itself goes on.
                // (The branch whose region holds the loop, the innermost such around `b`: a
                // branch nested in the loop's body may hold the loop's test but not its
                // header, and a wave gone at the outer one is gone there too.)
                let way = self.ways.get(b).copied().flatten();
                let site = way.and_then(|w| {
                    (0..self.left.len())
                        .filter(|&k| self.left[k].region[b] && self.left[k].region[w.header])
                        .filter(|&k| self.rpo[self.left[k].block] != usize::MAX)
                        .max_by_key(|&k| self.rpo[self.left[k].block])
                });
                let g = match site {
                    Some(k) => self.gone_site(k).map_err(|w| unsupported(offset, w))?,
                    None => None,
                };
                // (a wave gone at an early-out ended there)
                let g = g.filter(|g| !g.ended || site.is_some_and(|k| self.alone(k)));
                let cond = match (way, site, g) {
                    (Some(way), Some(k), Some(g)) => {
                        // Each lane that was out of EXEC at the branch goes that way on
                        // its own where no one can tell (`alone`): a loop kept going by a
                        // mask ("no lane has found its end yet") has no end for a lane in
                        // no mask. Else the wave goes when it is gone.
                        let alone = self.alone(k);
                        // A way against the lane's own mask bit takes it into code whose
                        // masks count it in from then on: only where nothing reads masks
                        // but guards, and nothing follows the region.
                        if way.against && !(alone && self.left[k].ends) {
                            return Err(unsupported(
                                offset,
                                "a loop a lane outside its masks cannot leave by them",
                            ));
                        }
                        let out = if alone { g.leaves } else { g.gone };
                        // A scalar test: its SCC is then what sends the lane that way, for
                        // whatever else reads it (the path conditions of the blocks behind
                        // the branch say so of every lane that comes that way).
                        if let Some((Atom::Uniform(scc), lo, hi)) = self.x.st.bools.node(when)
                            && matches!(
                                (lo, hi),
                                (Bool::FALSE, Bool::TRUE) | (Bool::TRUE, Bool::FALSE)
                            )
                            && self.def_block.get(&scc) == Some(&b)
                            && !self.phi_at.contains_key(&scc)
                            && let Some(&Val::Bit(x)) = self.vals.get(&scc)
                        {
                            // (`when` is the atom, or its opposite; `taken` here is where
                            // the lane goes when the lowered condition holds)
                            let set = (hi == Bool::TRUE)
                                == (way.to
                                    == match self.x.st.exits[b] {
                                        LaneExit::Branch { taken, .. } => taken,
                                        _ => way.to,
                                    });
                            let forced = self.s.m.bool(set);
                            let v = self.s.m.select(self.cur, out, forced, x);
                            self.vals.insert(scc, Val::Bit(v));
                        }
                        if way.to == taken {
                            self.s.m.bin(self.cur, Bin::Or, cond, out)
                        } else {
                            let t = self.s.m.bool(true);
                            let stay = self.s.m.bin(self.cur, Bin::Xor, out, t);
                            self.s.m.bin(self.cur, Bin::And, cond, stay)
                        }
                    }
                    _ => cond,
                };
                // A back edge is taken only below the iteration limit.
                let back =
                    |l: &Self, to: usize| l.counters.contains_key(&to) && l.rpo[to] <= l.rpo[b];
                // (No `xor` of a compare: a loop exit testing one hung the
                // AMD driver.)
                // So is the way into a latch that only jumps back (`jump_latch`), its count
                // handed to the latch: a lane at the limit leaves by the loop's way out.
                let cond = if back(self, taken) {
                    let ok = self.count_iteration(taken, pred::IULT);
                    self.s.m.bin(self.cur, Bin::And, cond, ok)
                } else if back(self, not_taken) {
                    let stop = self.count_iteration(not_taken, pred::IUGE);
                    self.s.m.bin(self.cur, Bin::Or, cond, stop)
                } else if let Some(h) = self.jump_latch(b, taken, not_taken) {
                    let (ok, next) = self.count_pass(h, pred::IULT);
                    self.latch_counts.insert(taken, next);
                    self.s.m.bin(self.cur, Bin::And, cond, ok)
                } else if let Some(h) = self.jump_latch(b, not_taken, taken) {
                    let (stop, next) = self.count_pass(h, pred::IUGE);
                    self.latch_counts.insert(not_taken, next);
                    self.s.m.bin(self.cur, Bin::Or, cond, stop)
                } else {
                    cond
                };
                // Critical edges get a block of their own, so loops have
                // dedicated exits and preheaders as DXC emits them.
                let (t, f) = (self.edge(b, taken), self.edge(b, not_taken));
                for (to, via) in [(taken, t), (not_taken, f)] {
                    if !back(self, to) {
                        // From an edge block, or from here.
                        let from = if Some(via) == self.block[to] {
                            self.cur
                        } else {
                            via
                        };
                        self.enter_loop(b, to, from);
                    }
                }
                Term::CondBr(cond, t, f)
            }
            LaneExit::End => {
                if self.s.pixel && !self.exported[b] && !self.has_done_export(b) {
                    // A lane leaving without its final export was killed.
                    let t = self.s.m.bool(true);
                    self.s
                        .op(self.cur, "discard", Attr::NoUnwind, self.s.t.void, 82, &[t]);
                }
                Term::Ret
            }
            LaneExit::Indirect => return Err(unsupported(offset, "an indirect jump")),
        };
        let _ = Exit::End;
        if super::super::loop_report() {
            // (a back edge with the loop report ends in a later block: `count_iteration`)
            self.tail[b] = Some(self.cur);
        }
        self.s.m.terminate(self.cur, term);
        Ok(())
    }
}
