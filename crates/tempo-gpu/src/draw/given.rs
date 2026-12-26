//! A draw's tables as the title's thread found them (`crate::native`), put before the host: the
//! words its programs read copied into the host list's scratch memory, the views they name made
//! readable, and the few entries that were left to be found from their records.
//!
//! A bind takes them in place of [`State::table_lists`] and [`State::promoted`]; the rest of it is
//! the same.

use super::*;
use crate::native::{self, Asked, Promoted, TABLES, Tables};

/// The tables written down last, and what the host list has of them.
#[derive(Default)]
pub(super) struct Given {
    /// The host pipeline they are for, by its address; 0: the title's own tables are bound.
    host: usize,
    lists: [List; TABLES],
    promoted: Vec<Promoted>,
    /// Of the bind that goes on: whether it takes its tables from here, and the next of `promoted`
    /// for its stages.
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
    words: Vec<u32>,
    reads: Vec<u32>,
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
    pub(super) fn takes(&mut self, p: &HostPipeline, compute: bool) -> bool {
        self.on = !compute && self.host == std::ptr::from_ref(p) as usize;
        self.next = 0;
        self.on
    }

    /// The word of entry `k` of the table at root parameter `slot`, which the draw's programs read.
    pub(super) fn word(&self, slot: u8, k: usize) -> Option<u32> {
        let mut lists = self.lists.iter().filter(|l| l.used);
        lists.find(|l| l.param == slot)?.words.get(k).copied()
    }
}

impl State {
    /// The tables written down at `at` of `from` are the next draws'.
    pub(crate) fn set_tables(&mut self, from: &Tables, at: u32) {
        let Some(resolved) = from.all.get(at as usize) else {
            return;
        };
        self.bind_dirty = [true; 2];
        let given = &mut self.given;
        given.host = resolved.host;
        for (l, found) in given.lists.iter_mut().zip(&resolved.tables) {
            l.used = found.id != 0;
            if !l.used || l.id == found.id {
                continue;
            }
            (l.id, l.param, l.on, l.at) = (found.id, found.param, (0, 0), None);
            l.words.clear();
            l.words.extend_from_slice(found.words.of(&from.words));
            l.reads.clear();
            l.reads.extend_from_slice(found.reads.of(&from.words));
            l.asked.clear();
            let asked = found.asked.of(&from.asked).iter();
            l.asked.extend(asked.map(|&of| Ask { of, found: None }));
        }
        given.promoted.clear();
        given
            .promoted
            .extend_from_slice(resolved.promoted.of(&from.promoted));
    }

    /// The lists of the draw's tables in `list`'s scratch memory, with all they name ready to be
    /// read: the view of the chunk they lie in, and into `made` each one's byte offset there times
    /// 8, by root parameter ([`State::table_lists`]). None: the draw is dropped.
    pub(super) fn given_lists(
        &mut self,
        list: &HostList,
        made: &mut Vec<(u8, u32)>,
    ) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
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
        for i in 0..TABLES {
            let l = &self.given.lists[i];
            if !l.used || (l.on == on && l.counts == now && !l.restless) {
                continue;
            }
            let mut l = std::mem::take(&mut self.given.lists[i]);
            let ready = self.list_ready(list, (host, heap_key), &mut l, now, on);
            self.given.lists[i] = l;
            ready?;
        }
        let chunk = self.lists_placed(list, heap_key, host)?;
        let used = self.given.lists.iter().filter(|l| l.used);
        made.extend(used.filter_map(|l| Some((l.param, (l.at?.1 * 8) as u32))));
        let view = *self.list_views.get(&(heap_key, chunk))?;
        Some(host.gpu_handle(view))
    }

    /// What `l` names made ready to be read in `list`, and the entries it was left with found.
    fn list_ready(
        &mut self,
        list: &HostList,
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
        for &word in &l.reads {
            let (index, kind, texture) = by_words::shown(word);
            let Some(n) = crate::descriptor::stage::numbered(index) else {
                continue;
            };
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
                    kept.map(|own| (own, l.words[k])),
                )?;
                a.found = Some((entry.own, entry.lasts, entry.owed));
                l.restless |= entry.owed;
                entry.word
            };
            if l.words[k] != word {
                l.words[k] = word;
                l.at = None;
            }
        }
        (l.on, l.counts) = (on, now);
        Some(())
    }

    /// The draw's lists put into one chunk of `list`'s scratch memory, where they are not there
    /// already: the chunk.
    fn lists_placed(
        &mut self,
        list: &HostList,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
    ) -> Option<usize> {
        fn lies(l: &List) -> Option<usize> {
            l.at.map(|at| at.0)
        }
        let mut used = self.given.lists.iter().filter(|l| l.used);
        let mut chunk = used.next().and_then(lies).filter(|_| {
            let mut lists = self.given.lists.iter();
            lists.all(|l| !l.used || l.at.is_some())
        });
        // (Those that lie nowhere yet; then, if that was in the list's next chunk, the others.)
        for _ in 0..3 {
            let lists = &self.given.lists;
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
            let all: usize = of_them().map(|i| lists[i].words.len()).sum();
            // (A program that reads no table still has its view.)
            let (into, offset, to) = self.place(list, heap_key, host, all.max(1))?;
            if all == 0 {
                // SAFETY: room for one word.
                unsafe { to.write(host.title_null()) };
            }
            let mut at = 0;
            for i in of_them() {
                let l = &mut self.given.lists[i];
                // SAFETY: room for `all` words at `to`, of the list's scratch memory, which nothing
                // else writes; `at` and this list's length are within it.
                unsafe {
                    std::ptr::copy_nonoverlapping(l.words.as_ptr(), to.add(at), l.words.len());
                }
                l.at = Some((into, offset + at as u64 * 4));
                at += l.words.len();
            }
            chunk = Some(into);
        }
        let mut used = self.given.lists.iter().filter(|l| l.used);
        chunk.filter(|_| used.all(|l| lies(l) == chunk))
    }

    /// Where the next constant buffer that a program reads through a root view of its own is bound
    /// ([`State::promoted`]).
    pub(super) fn promoted_next(
        &mut self,
        list: &HostList,
        place: &tempo_shader::emit::PromotedCbv,
    ) -> Option<(u64, u8)> {
        let promoted = *self.given.promoted.get(self.given.next)?;
        self.given.next += 1;
        if promoted.gpu != 0 {
            return Some((promoted.gpu, promoted.early));
        }
        self.promoted_of(list, promoted.record.as_ptr() as u64, place)
    }
}
