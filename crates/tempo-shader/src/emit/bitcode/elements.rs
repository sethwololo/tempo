//! The signature elements a module's code names, left out or given new numbers
//! (`crate::emit::renderer`).

use super::{Const, Module, Op, V};

/// Which signature: what a stage reads of the one before it, or what it hands on
/// to the next per vertex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Inputs,
    /// A mesh program's vertex outputs.
    Outputs,
}

impl Side {
    /// Whether `name` is a `dx.op` that names an element of this side, as its
    /// first operand after its opcode.
    fn names(self, name: &str) -> bool {
        let name = name.strip_prefix("dx.op.").unwrap_or(name);
        let name = name.split('.').next().unwrap_or(name);
        match self {
            Side::Inputs => matches!(
                name,
                "loadInput"
                    | "attributeAtVertex"
                    | "evalSnapped"
                    | "evalSampleIndex"
                    | "evalCentroid"
            ),
            Side::Outputs => name == "storeVertexOutput",
        }
    }
}

impl Module {
    /// Renumbers the elements of `side`: element `n` of the code becomes
    /// `places[n]`, and a store to one without a place goes away. Whether it
    /// was done: not where the code reads an input without a place or picks an
    /// element at run time, and then nothing changed.
    pub(crate) fn place_elements(&mut self, side: Side, places: &[Option<u32>]) -> bool {
        let named: Vec<bool> = self.funcs.iter().map(|f| side.names(&f.name)).collect();
        // (each call that names an element, and where the element goes)
        let mut calls: Vec<(usize, Option<u32>)> = Vec::new();
        for (i, inst) in self.insts.iter().enumerate() {
            let Op::Call(f, args) = &inst.op else {
                continue;
            };
            if !named[*f as usize] {
                continue;
            }
            let V::Const(k) = args[1] else {
                return false;
            };
            let Const::Int(n) = self.consts[k as usize].1 else {
                return false;
            };
            let place = places.get(n as usize).copied().flatten();
            if place.is_none() && side == Side::Inputs {
                return false;
            }
            calls.push((i, place));
        }
        let mut gone = vec![false; self.insts.len()];
        for (i, place) in calls {
            let Some(place) = place else {
                gone[i] = true;
                continue;
            };
            let place = self.i32(place);
            if let Op::Call(_, args) = &mut self.insts[i].op {
                args[1] = place;
            }
        }
        for block in &mut self.blocks {
            block.body.retain(|&i| !gone[i as usize]);
        }
        true
    }
}
