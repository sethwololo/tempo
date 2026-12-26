//! The tables of a draw or a dispatch as the title's thread found them (`crate::native`), put before
//! the host: the words its programs read copied into the host list's scratch memory, the views they
//! name made readable, and the few entries that were left to be found from their records.
//!
//! A bind takes them in place of [`State::table_lists`] and [`State::promoted`]; the rest of it is
//! the same.

use super::*;
use crate::fillwords;
use crate::native::plan::{DWORDS, Plan, Step};
use crate::native::{self, Asked, Late, Span, TABLES, Tables};

/// The tables written down last for draws, or for dispatches, and what the host list has of them.
#[derive(Default)]
pub(super) struct Given {
    /// The host pipeline they are for, by its address; 0: the title's own tables are bound.
    host: usize,
    /// The notes' tables they are among, by their address: they stand while `host` is not 0, for
    /// the notes' run ends them ([`State::tables_end`]).
    from: usize,
    at: usize,
    lists: [List; TABLES],
    /// The bound views of the work that goes on: each one's card address and the rows it begins
    /// early by.
    bound: Vec<(u64, u8)>,
    /// Of the bind that goes on: whether it takes its tables from here, and the next of the bound
    /// views for its stages.
    pub(super) on: bool,
    next: usize,
}

/// A table's list.
#[derive(Default)]
struct List {
    /// Its number among those written down (`crate::native::Found::id`), 0 for none, and whether
    /// the draw's programs read it.
    id: u32,
    used: bool,
    param: u8,
    /// Its words among the notes'; `own`, if some are found here (`asked`).
    words: Span,
    reads: Span,
    own: Vec<u32>,
    asked: Vec<Ask>,
    /// The part and the host list it was made ready in, and the counts it was then; `restless`:
    /// some of it is to be made ready at every draw.
    on: (u64, u64),
    counts: Counts,
    restless: bool,
    /// The scratch chunk and the offset it lies at there.
    at: Option<(usize, u64)>,
}

struct Ask {
    of: Asked,
    /// As [`Entry`]: what was found, once it was.
    found: Option<(Own, Lasts, bool)>,
}

impl List {
    fn words<'a>(&'a self, from: &'a Tables) -> &'a [u32] {
        if self.asked.is_empty() {
            self.words.of(&from.words)
        } else {
            &self.own
        }
    }
}

impl Given {
    /// The title's own tables are bound from here on.
    pub(super) fn end(&mut self) {
        self.host = 0;
    }

    pub(super) fn clear(&mut self) {
        self.host = 0;
        for l in &mut self.lists {
            (l.id, l.used, l.at) = (0, false, None);
        }
    }

    /// Whether a bind of `p`, which begins, takes its tables from those the title's thread found.
    #[inline]
    pub(super) fn takes(&mut self, p: &HostPipeline) -> bool {
        self.on = self.host == std::ptr::from_ref(p) as usize;
        self.next = 0;
        self.on
    }

    /// The notes' tables, for the length of a call: a bind takes its tables from here
    /// ([`Given::takes`]).
    fn from<'a>(&self) -> &'a Tables {
        debug_assert!(self.host != 0);
        // SAFETY: set at a note of the notes that run now, and ended when they have run.
        unsafe { &*(self.from as *const Tables) }
    }

    /// The word of entry `k` of the table at root parameter `slot`, which the draw's programs read.
    pub(super) fn word(&self, slot: u8, k: usize) -> Option<u32> {
        let mut lists = self.lists.iter().filter(|l| l.used);
        let list = lists.find(|l| l.param == slot)?;
        list.words(self.from()).get(k).copied()
    }

    /// Where each list lies in the chunk they are in, in bytes times 8, by root parameter
    /// ([`State::table_lists`]).
    pub(super) fn made(&self, made: &mut Vec<(u8, u32)>) {
        let used = self.lists.iter().filter(|l| l.used);
        made.extend(used.filter_map(|l| Some((l.param, (l.at?.1 * 8) as u32))));
    }

    /// The plan of the pipeline the tables are for.
    pub(super) fn plan<'a>(&self) -> Option<&'a Plan> {
        // SAFETY: the notes run, and hold their pipelines.
        unsafe { self.from().all[self.at].plan() }
    }
}

impl State {
    /// The tables written down at `at` of `from` are the next draws' or dispatches'.
    ///
    /// # Safety
    /// `from` stands, and is not written, until [`State::tables_end`].
    pub(crate) unsafe fn set_tables(&mut self, from: &Tables, at: u32) {
        let at = at as usize;
        let Some(resolved) = from.all.get(at) else {
            return;
        };
        // (Two on: one is not far enough for the memory's answer.)
        if let Some(coming) = from.all.get(at + 2) {
            coming.ask();
        }
        self.bind_dirty = [true; 2];
        let given = &mut self.given[usize::from(resolved.compute)];
        given.host = resolved.host;
        given.from = std::ptr::from_ref(from) as usize;
        given.at = at;
        for (l, found) in given.lists.iter_mut().zip(&resolved.tables) {
            l.used = found.id != 0;
            if !l.used || l.id == found.id {
                continue;
            }
            (l.id, l.param, l.on, l.at) = (found.id, found.param, (0, 0), None);
            (l.words, l.reads) = (found.words, found.reads);
            l.asked.clear();
            let asked = found.asked.of(&from.asked).iter();
            l.asked.extend(asked.map(|&of| Ask { of, found: None }));
            if !l.asked.is_empty() {
                l.own.clear();
                l.own.extend_from_slice(found.words.of(&from.words));
            }
        }
    }

    /// The notes whose tables are the next work's have run.
    pub(crate) fn tables_end(&mut self) {
        self.given.iter_mut().for_each(Given::clear);
    }

    /// The lists of the next work's tables in `list`'s scratch memory, with all they name ready to be
    /// read: the view heap, and the view of the chunk they lie in there. None: the work is dropped.
    pub(super) fn given_lists<'h>(
        &mut self,
        list: &HostList,
        compute: bool,
    ) -> Option<(
        &'h crate::descriptor::host::HostHeap,
        D3D12_GPU_DESCRIPTOR_HANDLE,
    )> {
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        }?;
        let host = heap.host()?;
        let heap_key = std::ptr::from_ref(heap) as usize;
        let live = self.live.begin();
        // (The words name slots that stand while the notes' place in the order of lists does, which
        // this state took over.)
        if self.given_live != live
            || !crate::descriptor::stage::region_in(&host.heap)
            || !host.heap_view_made()
        {
            native::LOST.fetch_add(1, Ordering::Relaxed);
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    "draw: dropped, its tables were found for another heap or by a list that ended"
                );
            });
            return None;
        }
        self.seen.begin(list, live);
        self.seen.refreshes_now(list);
        self.seen.textures_now(list);
        self.seen.objects_now();
        let now = Counts {
            moved: 0,
            buffers: self.seen.buffers_emptied,
            textures: self.seen.textures_emptied,
            objects: self.seen.objects_emptied,
        };
        let on = (self.part, list.id());
        let c = usize::from(compute);
        for i in 0..TABLES {
            let l = &self.given[c].lists[i];
            if !l.used || (l.on == on && l.counts == now && !l.restless) {
                continue;
            }
            let from = self.given[c].from();
            let mut l = std::mem::take(&mut self.given[c].lists[i]);
            let ready = self.list_ready(list, from, (host, heap_key), &mut l, now, on);
            self.given[c].lists[i] = l;
            ready?;
        }
        let chunk = self.lists_placed(list, c, heap_key, host)?;
        let view = *self.list_views.get(&(heap_key, chunk))?;
        Some((host, host.gpu_handle(view)))
    }

    /// Work with the pipeline of `plan`, whose tables are the last written down: all the host's list
    /// needs of it but what the draw call itself reads. In place of the stages' loop of
    /// [`State::bind`]. False: the work is dropped.
    pub(super) fn bind_by(&mut self, list: &HostList, plan: &Plan, compute: bool) -> bool {
        let c = usize::from(compute);
        let lists = if plan.lists {
            let lists = self.given_lists(list, compute);
            if lists.is_none() {
                return false;
            }
            lists
        } else {
            hold_fed(list);
            None
        };
        if !self.views_bound(list, c) {
            return false;
        }
        let entry = |given: &Given, table: u8, k: u16| {
            let host = lists?.0;
            let words = given.lists[usize::from(table)].words(given.from());
            let word = words.get(usize::from(k)).copied();
            let word = word.filter(|&w| w < host.slots());
            Some((host, word.unwrap_or_else(|| host.title_null())))
        };
        let mut values = [0u32; DWORDS];
        for step in plan.steps() {
            match *step {
                Step::Title {
                    to,
                    slot,
                    dword,
                    count,
                } => {
                    let Some(Root::Constants(c)) = self.roots_ref(compute).get(usize::from(slot))
                    else {
                        continue;
                    };
                    let (to, dword) = (usize::from(to), usize::from(dword));
                    let count = usize::from(count).min(c.len().saturating_sub(dword));
                    if count != 0 {
                        values[to..to + count].copy_from_slice(&c[dword..dword + count]);
                    }
                }
                Step::List { to, table } => {
                    let at = self.given[c].lists[usize::from(table)].at;
                    values[usize::from(to)] = at.map_or(0, |at| (at.1 * 8) as u32);
                }
                Step::Early { to, at, shift } => {
                    let early = self.given[c].bound.get(usize::from(at)).map_or(0, |b| b.1);
                    values[usize::from(to)] |= u32::from(early) << shift;
                }
                Step::Past { to, slot } => {
                    let roots = if compute {
                        &self.compute
                    } else {
                        &self.graphics
                    };
                    values[usize::from(to)] = view_bias(roots, &self.upload_blocks, slot, |a| {
                        self.memo.find(a, 1, Asker::ViewBias)
                    });
                }
                Step::Slot {
                    to,
                    table,
                    entry: k,
                } => {
                    values[usize::from(to)] =
                        entry(&self.given[c], table, k).map_or(0, |(_, index)| index);
                }
                Step::Constants { param, count } => {
                    let values = &mut values[..usize::from(count)];
                    // SAFETY: an open list; the values cover the parameter.
                    unsafe { self.sent.constants(list, compute, param.into(), values) };
                    values.fill(0);
                }
                Step::Lists { param } => {
                    if let Some((_, view)) = lists {
                        // SAFETY: an open list; the slot is in the bound view heap and the list
                        // holds the chunk.
                        unsafe {
                            self.sent
                                .set(list, compute, param.into(), Arg::Table, view.ptr)
                        };
                    }
                }
                Step::Shifts { param } | Step::Strides { param } => {
                    let shifts = matches!(step, Step::Shifts { .. });
                    let by_slot = if shifts {
                        self.view_shifts(list)
                    } else {
                        self.heap_buffers(list)
                    };
                    if let Some(gpu) = by_slot {
                        // SAFETY: an open list, which holds the heap whose table this is.
                        unsafe { self.sent.set(list, compute, param.into(), Arg::Srv, gpu) };
                    }
                }
                Step::Bound { param, at } => {
                    let Some(&(gpu, _)) = self.given[c].bound.get(usize::from(at)) else {
                        return false;
                    };
                    // SAFETY: an open list; the address is in a buffer the list holds, or in the
                    // buffer of zeros, which lives as long as the process.
                    unsafe { self.sent.set(list, compute, param.into(), Arg::Cbv, gpu) };
                }
                Step::View {
                    param,
                    table,
                    entry: k,
                } => {
                    let Some((host, index)) = entry(&self.given[c], table, k) else {
                        return false;
                    };
                    let view = host.gpu_handle(index).ptr;
                    // SAFETY: an open list; the slot is in the bound view heap.
                    unsafe { self.sent.set(list, compute, param.into(), Arg::Table, view) };
                }
                Step::Read { param, slot, early } => {
                    let gpu = match self.roots_ref(compute).get(usize::from(slot)) {
                        Some(&Root::View(address, size)) => {
                            self.root_srv(list, address, size, early)
                        }
                        // (Left unset it is undefined: zeros.)
                        _ => None,
                    };
                    if !root_srv_at(&mut self.sent, list, gpu, param.into(), compute) {
                        return false;
                    }
                }
                Step::Uniform { param, slot } => {
                    let Some(&Root::View(address, size)) =
                        self.roots_ref(compute).get(usize::from(slot))
                    else {
                        continue;
                    };
                    self.root_cbv(list, address, size, param.into(), compute);
                }
                Step::Written {
                    param,
                    slot,
                    stores,
                } => {
                    let address = match self.roots_ref(compute).get(usize::from(slot)) {
                        Some(&Root::View(address, _)) => Some(address),
                        _ => None,
                    };
                    if !self.root_uav(list, address, param.into(), compute, stores) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Where the pipeline's bound views lie for this work, into [`Given::bound`]. False: it is
    /// dropped.
    fn views_bound(&mut self, list: &HostList, c: usize) -> bool {
        self.given[c].bound.clear();
        for bound in self.given[c].from().bound(self.given[c].at) {
            let at = match bound {
                Ok(at) => Some(at),
                Err(late) => self.bound_late(list, late),
            };
            let Some(at) = at.or_else(|| crate::shadow::zeros().map(|gpu| (gpu, 0))) else {
                return false;
            };
            self.given[c].bound.push(at);
        }
        if native::check::on() {
            self.bound_checked(list, c);
        }
        true
    }

    /// `TEMPO_NATIVE_CHECK=1`: each bound view against where the layer finds it from its record.
    #[cold]
    fn bound_checked(&mut self, list: &HostList, c: usize) {
        let records = self.given[c].from().bound_records(self.given[c].at);
        for (i, late) in records.enumerate() {
            let Some(ours) = self.given[c].bound.get(i).copied() else {
                return;
            };
            let layers = self
                .bound_late(list, late)
                .or_else(|| crate::shadow::zeros().map(|gpu| (gpu, 0)));
            native::check::compared(native::check::What::Bound, layers == Some(ours), || {
                format!(
                    "bound view {i} is at {layers:x?} by the layer, {ours:x?} by ours; its record {:x?}",
                    late.record
                )
            });
        }
    }

    fn bound_late(&mut self, list: &HostList, late: &Late) -> Option<(u64, u8)> {
        self.promoted_of(list, late.record.as_ptr() as u64, &late.place)
    }

    /// What `l`, of the tables of `from`, names made ready to be read in `list`, and the entries it
    /// was left with found.
    fn list_ready(
        &mut self,
        list: &HostList,
        from: &Tables,
        (host, heap_key): (&crate::descriptor::host::HostHeap, usize),
        l: &mut List,
        now: Counts,
        on: (u64, u64),
    ) -> Option<()> {
        let fresh = l.on != on;
        if fresh {
            hold_fed(list);
            l.at = None;
            l.asked.iter_mut().for_each(|a| a.found = None);
        }
        l.restless = false;
        for &word in l.reads.of(&from.words) {
            let (index, kind, texture) = by_words::shown(word);
            let Some(n) = crate::descriptor::stage::numbered(index) else {
                continue;
            };
            if word & fillwords::NOTED != 0 {
                if self.seen.noted.first(n) {
                    if texture {
                        list.reads_slot(n as u32);
                    } else if let Some(object) = crate::descriptor::stage::noted_object(n as u32) {
                        list.note_open_use(object);
                    }
                }
                continue;
            }
            if !self.seen.named.test(n) {
                self.names_slot(index);
            }
            if self.seen.ready(list, n, kind, texture).is_none() {
                l.restless |= !self.ready_by_slot(list, index, n, kind);
            }
        }
        for a in &mut l.asked {
            let k = usize::from(a.of.entry);
            let owes = match a.found {
                None => true,
                Some((_, lasts, owed)) => {
                    owed || match lasts {
                        Lasts::List => false,
                        Lasts::Counts => {
                            (l.counts.buffers, l.counts.textures) != (now.buffers, now.textures)
                        }
                        Lasts::Opening => l.counts.objects != now.objects,
                    }
                }
            };
            if !owes {
                continue;
            }
            let handle = a.of.record.as_ptr() as u64;
            let kind = entry_kind(u32::from(a.of.class) << crate::tablefill::CLASS_SHIFT);
            let word = if a.of.view {
                a.found = Some((Own::View, Lasts::List, false));
                self.view_entry(list, host, heap_key, handle, kind)?
            } else {
                let kept = a.found.map(|f| f.0).filter(|&own| own != Own::None);
                let entry = self.list_entry(
                    list,
                    Some(0),
                    host,
                    heap_key,
                    true,
                    handle,
                    kind,
                    true,
                    kept.map(|own| (own, l.own[k])),
                )?;
                a.found = Some((entry.own, entry.lasts, entry.owed));
                l.restless |= entry.owed;
                entry.word
            };
            if l.own[k] != word {
                l.own[k] = word;
                l.at = None;
            }
        }
        (l.on, l.counts) = (on, now);
        Some(())
    }

    /// The work's lists put into one chunk of `list`'s scratch memory, where they are not there
    /// already: the chunk.
    fn lists_placed(
        &mut self,
        list: &HostList,
        c: usize,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
    ) -> Option<usize> {
        fn lies(l: &List) -> Option<usize> {
            l.at.map(|at| at.0)
        }
        let from = self.given[c].from();
        let mut used = self.given[c].lists.iter().filter(|l| l.used);
        let mut chunk = used.next().and_then(lies).filter(|_| {
            let mut lists = self.given[c].lists.iter();
            lists.all(|l| !l.used || l.at.is_some())
        });
        // (Those that lie nowhere yet; then, if that was in the list's next chunk, the others.)
        for _ in 0..3 {
            let lists = &self.given[c].lists;
            let which: [bool; TABLES] = std::array::from_fn(|i| {
                lists[i].used
                    && match chunk {
                        None => lists[i].at.is_none(),
                        Some(_) => lies(&lists[i]) != chunk,
                    }
            });
            if chunk.is_some() && !which.contains(&true) {
                return chunk;
            }
            let of_them = || (0..TABLES).filter(|&i| which[i]);
            let all: usize = of_them().map(|i| lists[i].words(from).len()).sum();
            // (A program that reads no table still has its view.)
            let (into, offset, to) = self.place(list, heap_key, host, all.max(1))?;
            if all == 0 {
                // SAFETY: room for one word.
                unsafe { to.write(host.title_null()) };
            }
            let mut at = 0;
            for i in of_them() {
                let l = &mut self.given[c].lists[i];
                let words = l.words(from);
                // SAFETY: room for `all` words at `to`, of the list's scratch memory, which nothing
                // else writes; `at` and this list's length are within it.
                unsafe {
                    std::ptr::copy_nonoverlapping(words.as_ptr(), to.add(at), words.len());
                }
                let len = words.len();
                l.at = Some((into, offset + at as u64 * 4));
                at += len;
            }
            chunk = Some(into);
        }
        let mut used = self.given[c].lists.iter().filter(|l| l.used);
        chunk.filter(|_| used.all(|l| lies(l) == chunk))
    }

    /// Where the next constant buffer that a program reads through a root view of its own is bound
    /// ([`State::promoted`]).
    pub(super) fn promoted_next(&mut self, list: &HostList, compute: bool) -> Option<(u64, u8)> {
        let given = &mut self.given[usize::from(compute)];
        let next = given.from().bound(given.at).nth(given.next)?;
        given.next += 1;
        next.or_else(|late| self.bound_late(list, late).ok_or(()))
            .ok()
    }
}
