//! What a draw of a pipeline gives the host's list once its tables are found: a short run of steps,
//! worked out once a pipeline and set of layouts.
//!
//! The layer's own bind goes through a pipeline's stages, and in each through what its program
//! reads: some forty cache lines, found one through another, each time a pipeline comes round. The
//! same work is a few dozen steps of six bytes, which lie one behind the other here with the two
//! objects the list is given ([`Plan`]).

use windows::core::Interface;

use super::{Recipe, TABLES};
use crate::pipeline::host::{HostPipeline, Stage};
use tempo_shader::RootType;
use tempo_shader::emit;

/// The most steps of a plan, and the most dwords of a stage's constants.
const STEPS: usize = 96;
pub(crate) const DWORDS: usize = 64;

/// One thing a draw gives the host's list. The first group writes dwords (at `to`) of the constants
/// that the next [`Step::Constants`] sets; those that none writes are noughts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// `count` dwords of the title's root constants at parameter `slot`, from `dword` on.
    Title {
        to: u8,
        slot: u8,
        dword: u8,
        count: u8,
    },
    /// Where the list of table `table` begins.
    List {
        to: u8,
        table: u8,
    },
    /// The rows that bound view `at` begins early by, `shift` bits up.
    Early {
        to: u8,
        at: u8,
        shift: u8,
    },
    /// The bytes that the root view at parameter `slot` begins past 16.
    Past {
        to: u8,
        slot: u8,
    },
    /// The heap slot of entry `entry` of table `table`.
    Slot {
        to: u8,
        table: u8,
        entry: u16,
    },

    /// The constants written since the last of these, `count` dwords at parameter `param`.
    Constants {
        param: u8,
        count: u8,
    },
    /// The one view that all tables' lists are read through.
    Lists {
        param: u8,
    },
    /// The bytes each slot's view begins past 16, and the elements' sizes, by heap slot.
    Shifts {
        param: u8,
    },
    Strides {
        param: u8,
    },
    /// Bound view `at` (`super::Promoted`).
    Bound {
        param: u8,
        at: u8,
    },
    /// Entry `entry` of table `table`, as a table of one view.
    View {
        param: u8,
        table: u8,
        entry: u16,
    },
    /// The title's root views at parameter `slot`: read (`early`: from 16 bytes on, the program adds
    /// the rest), constants, written (`stores`: the program stores).
    Read {
        param: u8,
        slot: u8,
        early: bool,
    },
    Uniform {
        param: u8,
        slot: u8,
    },
    Written {
        param: u8,
        slot: u8,
        stores: bool,
    },
}

/// A pipeline's plan, in one piece.
#[derive(Debug)]
#[repr(C, align(64))]
pub(crate) struct Plan {
    /// The two objects, by their addresses: they live with the pipeline.
    pub(crate) pipeline: usize,
    pub(crate) root: usize,
    pub(crate) depth_bias: Option<[f32; 3]>,
    /// The vertex buffers it reads, a bit a slot.
    pub(crate) vertex: u32,
    /// A step takes something of the tables' lists.
    pub(crate) lists: bool,
    count: u8,
    steps: [Step; STEPS],
}

/// Why a pipeline has no plan: the layer's own bind goes through its stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unplanned {
    /// Its programs read title memory by address, trace rays, or are looked after by the layer.
    Program,
    /// A root argument of the layer's that no step gives.
    Argument,
    /// More steps or constants than there is room for.
    Room,
}

/// The steps as they are gathered.
struct Steps {
    steps: [Step; STEPS],
    count: usize,
}

impl Steps {
    fn push(&mut self, step: Step) -> Result<(), Unplanned> {
        // (The title's constants come dword after dword: a run is one step.)
        if let (
            Step::Title {
                to, slot, dword, ..
            },
            Some(Step::Title {
                to: t,
                slot: s,
                dword: d,
                count,
            }),
        ) = (step, self.steps[..self.count].last_mut())
            && (to, slot, dword) == (*t + *count, *s, *d + *count)
        {
            *count += 1;
            return Ok(());
        }
        *self.steps.get_mut(self.count).ok_or(Unplanned::Room)? = step;
        self.count += 1;
        Ok(())
    }
}

fn byte(n: u32) -> Result<u8, Unplanned> {
    u8::try_from(n).map_err(|_| Unplanned::Room)
}

impl Plan {
    /// The plan of `p`, whose tables are found by `recipe`.
    pub(super) fn new(p: &HostPipeline, recipe: &Recipe) -> Result<Plan, Unplanned> {
        let mut steps = Steps {
            steps: [Step::Constants { param: 0, count: 0 }; STEPS],
            count: 0,
        };
        let mut bound = 0;
        for stage in &p.stages {
            of_stage(stage, recipe, bound, &mut steps)?;
            bound += stage.translated().host.promoted_cbvs.len();
        }
        Ok(Plan {
            pipeline: p.pso.as_raw() as usize,
            root: p.root.as_raw() as usize,
            depth_bias: p.depth_bias,
            vertex: p.slots,
            lists: steps.steps[..steps.count].iter().any(|s| {
                matches!(
                    s,
                    Step::List { .. } | Step::Lists { .. } | Step::Slot { .. } | Step::View { .. }
                )
            }),
            count: steps.count as u8,
            steps: steps.steps,
        })
    }

    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps[..usize::from(self.count)]
    }

    /// The cache lines a draw reads of it.
    pub(super) fn lines(&self) -> usize {
        let steps = std::mem::offset_of!(Plan, steps);
        (steps + size_of_val(self.steps())).div_ceil(64)
    }
}

/// The steps of one stage, whose first bound view is `bound` of the pipeline's.
fn of_stage(
    stage: &Stage,
    recipe: &Recipe,
    bound: usize,
    steps: &mut Steps,
) -> Result<(), Unplanned> {
    let (t, plan) = (stage.translated(), &stage.plan);
    if plan.memory || plan.structures || stage.walks_listed || stage.heap_structures {
        return Err(Unplanned::Program);
    }
    let table_of = |slot: u8| -> Result<u8, Unplanned> {
        let i = (0..TABLES).find(|&i| recipe.tables[i].len != 0 && recipe.tables[i].param == slot);
        i.map(|i| i as u8).ok_or(Unplanned::Argument)
    };
    let entry = |entry: u32| u16::try_from(entry).map_err(|_| Unplanned::Room);
    if let Some((param, count)) = stage.user_data {
        if count as usize > DWORDS {
            return Err(Unplanned::Room);
        }
        for u in &t.host.user_data {
            let to = byte(u.index)?;
            let step = match u.root {
                RootType::Constants => Step::Title {
                    to,
                    slot: u.slot,
                    dword: byte(u.dword)?,
                    count: 1,
                },
                // (Without a list the dword is the table's place in the heap, which no table has.)
                RootType::Table if plan.lists => Step::List {
                    to,
                    table: table_of(u.slot)?,
                },
                RootType::Other(emit::USER_VIEW_BIAS) => Step::Past { to, slot: u.slot },
                RootType::Other(emit::USER_PROMOTED_SLOT) => Step::Slot {
                    to,
                    table: table_of(u.slot)?,
                    entry: entry(u.dword)?,
                },
                RootType::Other(emit::USER_PROMOTED_SHIFTS) => {
                    for (i, place) in t.host.promoted_cbvs.iter().enumerate() {
                        let k = u32::from(place.register - emit::PROMOTED_CBV_BASE);
                        if place.early && k / 8 == u.dword {
                            steps.push(Step::Early {
                                to,
                                at: byte((bound + i) as u32)?,
                                shift: 4 * (k % 8) as u8,
                            })?;
                        }
                    }
                    continue;
                }
                // (Noughts here: the quad's pixels are all on, or the draw is the engine's.)
                RootType::Other(emit::USER_ZERO | emit::USER_GROUP_BASE) => continue,
                _ => return Err(Unplanned::Argument),
            };
            steps.push(step)?;
        }
        steps.push(Step::Constants {
            param: byte(param)?,
            count: count as u8,
        })?;
    }
    for &(slot, param) in &stage.root_cbvs {
        let places = &t.host.promoted_cbvs;
        let param = byte(param)?;
        steps.push(match places.iter().position(|p| p.register == slot) {
            Some(i) => Step::Bound {
                param,
                at: byte((bound + i) as u32)?,
            },
            None => Step::Uniform { param, slot },
        })?;
    }
    for &(slot, param) in &stage.root_srvs {
        let param = byte(param)?;
        let step = if emit::is_promoted_image(slot) {
            let mut places = t.host.promoted_images.iter();
            let place = places.find(|p| p.register == slot);
            let place = place.ok_or(Unplanned::Argument)?;
            Step::View {
                param,
                table: table_of(place.slot)?,
                entry: entry(place.entry)?,
            }
        } else if slot == emit::SLOT_TABLES {
            if !plan.lists {
                continue;
            }
            Step::Lists { param }
        } else if slot == emit::SLOT_SHIFTS {
            Step::Shifts { param }
        } else if slot == emit::SLOT_STRIDES {
            Step::Strides { param }
        } else if slot == emit::SLOT_MEMORY || emit::sites::is_rtas_slot(slot) {
            return Err(Unplanned::Argument);
        } else {
            Step::Read {
                param,
                slot,
                early: plan.biased(slot),
            }
        };
        steps.push(step)?;
    }
    for &(slot, param) in &stage.root_uavs {
        let param = byte(param)?;
        let step = if emit::is_promoted_uav(slot) {
            let mut places = t.host.promoted_uavs.iter();
            let place = places.find(|p| p.register == slot);
            let place = place.ok_or(Unplanned::Argument)?;
            Step::View {
                param,
                table: table_of(place.slot)?,
                entry: entry(place.entry)?,
            }
        } else if crate::rt::is_positions_slot(slot)
            || slot == emit::sites::SLOT_STRUCTURE
            || slot == emit::sites::SLOT_RT_COUNTS
            || slot == emit::SLOT_FAULTS
        {
            return Err(Unplanned::Argument);
        } else {
            Step::Written {
                param,
                slot,
                stores: t.stores,
            }
        };
        steps.push(step)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_six_bytes_and_a_plan_begins_on_a_cache_line() {
        assert_eq!(size_of::<Step>(), 6);
        assert_eq!(align_of::<Plan>(), 64);
        assert_eq!(std::mem::offset_of!(Plan, steps), 38);
    }

    #[test]
    fn the_titles_constants_in_a_row_are_one_step() {
        let mut steps = Steps {
            steps: [Step::Constants { param: 0, count: 0 }; STEPS],
            count: 0,
        };
        let title = |to, slot, dword| Step::Title {
            to,
            slot,
            dword,
            count: 1,
        };
        for step in [title(2, 1, 0), title(3, 1, 1), title(4, 1, 2)] {
            steps.push(step).unwrap();
        }
        // Another place, another parameter, a dword left out.
        for step in [title(6, 1, 3), title(7, 2, 4), title(8, 2, 6)] {
            steps.push(step).unwrap();
        }
        let long = Step::Title {
            to: 2,
            slot: 1,
            dword: 0,
            count: 3,
        };
        let all = [long, title(6, 1, 3), title(7, 2, 4), title(8, 2, 6)];
        assert_eq!(steps.steps[..steps.count], all);
    }

    #[test]
    fn a_plan_with_more_steps_than_there_is_room_for_is_refused() {
        let mut steps = Steps {
            steps: [Step::Constants { param: 0, count: 0 }; STEPS],
            count: 0,
        };
        for _ in 0..STEPS {
            steps.push(Step::Lists { param: 1 }).unwrap();
        }
        assert_eq!(steps.push(Step::Lists { param: 1 }), Err(Unplanned::Room));
    }
}
