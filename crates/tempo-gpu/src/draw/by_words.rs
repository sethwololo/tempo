//! A table's list built from the words of its slots (`crate::fillwords`), and what a stage reads
//! of it made readable by them.
//!
//! The words of a transient table are found where the title fills it, those of a persistent one
//! once for every list that reads it (`crate::tablefill::shared_words`), so a list is a pass over
//! numbers: no record of the title's is read, but for an entry whose word asks for it. A stage
//! then looks at the entries it reads and at no others: a staged view made readable in the host
//! list already is a bit ([`Seen`]), constants and bytes in the heap view need nothing.
//!
//! [`State::stand`] builds the same list from the table's records (`TEMPO_WORD_LISTS=0`).

use super::*;
use crate::fillwords::{self, ASK, BYTES, NULL, NULL_CONSTANTS, PLACE, SLOT, TEXTURE};
use crate::tablefill::{self, CLASS_SHIFT, INDEX, N};

/// Whether lists are built from words (read at each bind, so that `TEMPO_AB` can alternate it).
#[inline]
pub(super) fn on() -> bool {
    !cfg!(feature = "diagnostics") && tempo_switch::flag!("TEMPO_WORD_LISTS", on)
}

/// The table a list is of, in the bound view heap.
#[derive(Clone, Copy)]
pub(super) struct Table<'a> {
    pub(super) host: &'a crate::descriptor::host::HostHeap,
    pub(super) heap_key: usize,
    /// The heap is the one with the staged views.
    pub(super) staged_here: bool,
    /// Its address, its first descriptor's index in the heap, how many of its slots lie in the
    /// heap ([`entries_in`]), and what describes it.
    pub(super) at: u64,
    pub(super) first: u32,
    pub(super) in_heap: u32,
    pub(super) described: Described,
}

impl Table<'_> {
    fn handle(&self, k: u32) -> u64 {
        self.at + u64::from(k) * 32
    }

    fn title(&self, k: u32) -> Option<u32> {
        (k < self.in_heap).then_some(self.first + k)
    }
}

/// What a word shows, for [`Seen`]: its staged slot, the kind its entry is read as, whether it is
/// a texture.
#[inline(always)]
pub(super) fn shown(word: u32) -> (u32, ResourceType, bool) {
    let kind = if word & fillwords::UAV != 0 {
        ResourceType::Uav
    } else {
        ResourceType::Srv
    };
    (word & SLOT, kind, word & TEXTURE != 0)
}

impl State {
    /// [`State::stand`] by the words of the table's slots. `given`: the words the title's thread
    /// found for it, after the count they were found under ([`SlotTable::given`]).
    pub(super) fn stand_by_words(
        &mut self,
        list: &HostList,
        table: Table<'_>,
        now: Counts,
        reads: Reads<'_>,
        given: &[u32],
        built: &mut Built,
    ) -> Option<()> {
        let writes = match table.described {
            Described::Persistent(i) => tablefill::writes(i),
            _ => 0,
        };
        let stands = built.made
            && built.by_words
            && built.part == self.part
            && built.list == list.id()
            && built.live == self.live.serial()
            && built.heap == table.heap_key
            && built.writes == writes
            && built.counts.moved == now.moved;
        built.found.clear();
        if !stands {
            built.made = false;
            built.by_words = true;
            {
                let _part = crate::tparts::part(crate::tparts::BUILD);
                self.words_of(table, now, given, built)?;
                self.list_of_words(list, table, reads, built)?;
                if fillwords::check() {
                    self.words_checked(list, table, built, now.moved);
                }
            }
            (built.part, built.list, built.live, built.heap, built.writes) = (
                self.part,
                list.id(),
                self.live.serial(),
                table.heap_key,
                writes,
            );
            built.count = built.given.len() as u32;
            built.idle = 0;
            tablefill::add(
                if matches!(table.described, Described::Persistent(_)) {
                    N::BuiltPersistent
                } else {
                    N::BuiltTransient
                },
                1,
            );
            tablefill::add(N::Entries, u64::from(built.count));
        } else if built.counts != now {
            owe_again(&mut built.asks, built.counts, now);
        }
        built.counts = now;
        // What the stage reads, made readable.
        let mut changed = !stands;
        for (at, &bits) in reads.bits.iter().enumerate() {
            let mut bits = bits & !built.found.get(at).copied().unwrap_or(0);
            while bits != 0 {
                let k = at as u32 * 64 + bits.trailing_zeros();
                bits &= bits - 1;
                changed |= self.read_by_word(list, table, built, k)?;
            }
        }
        for &k in reads.picks {
            let done = built
                .found
                .get(k as usize / 64)
                .is_some_and(|w| w & 1 << (k % 64) != 0);
            if !reads.names(k) && !done {
                changed |= self.read_by_word(list, table, built, k)?;
            }
        }
        // (The draws recorded before read the list where it lies: a word that changed is written
        // with the rest anew.)
        if changed {
            built.made = false;
            let _put = crate::tparts::part(crate::tparts::PUT);
            (built.chunk, built.offset) =
                self.put(list, table.heap_key, table.host, &built.words)?;
            built.made = true;
        }
        Some(())
    }

    /// The words of the table's slots, put in `built.given`: those the title's thread gave if
    /// they stand, those found for every list of a persistent table, else found here from the
    /// records; every entry asked from its record where the bound heap is not the one with the
    /// staged views and the heap view. None if nothing lays the table out.
    fn words_of(
        &mut self,
        table: Table<'_>,
        now: Counts,
        given: &[u32],
        built: &mut Built,
    ) -> Option<()> {
        use crate::fillwords::{N, add};
        let words = &mut built.given;
        words.clear();
        if !table.staged_here || !table.host.heap_view_made() {
            let layout = tablefill::Layout::of(table.described)?;
            words.resize(layout.count as usize, NULL);
            for (class, entries) in layout.runs() {
                for &entry in entries {
                    if let Some(word) = words.get_mut(tablefill::index(entry) as usize) {
                        *word = ASK | class;
                    }
                }
            }
        } else if let Described::Persistent(i) = table.described {
            tablefill::shared_words(i, table.at, words)?;
        } else if let Some((&moved, given)) = given.split_first()
            && self.given_live != 0
            && self.given_live == self.live.serial()
            && moved == now.moved as u32
        {
            words.extend_from_slice(given);
        } else {
            add(N::Moved, u64::from(!given.is_empty()));
            let layout = tablefill::Layout::of(table.described)?;
            let fed = fillwords::fed();
            fillwords::put(words, table.at, &layout, |at, class| {
                fillwords::word(crate::descriptor::filled_record(at), fed, class).0
            });
        }
        // (No record lies past the heap's end.)
        for word in words.iter_mut().skip(table.in_heap as usize) {
            *word = NULL;
        }
        Some(())
    }

    /// The list `built.words` of the words `built.given`, the slots it names noted as named by
    /// the state's lists, and the entries whose word asks found from their records (their memory
    /// made readable for the entries of `reads`, whose bits `built.found` then has).
    fn list_of_words(
        &mut self,
        list: &HostList,
        table: Table<'_>,
        reads: Reads<'_>,
        built: &mut Built,
    ) -> Option<()> {
        let null = table.host.title_null();
        let mut fed = false;
        built.asks.clear();
        built.words.clear();
        for k in 0..built.given.len() {
            let word = built.given[k];
            let named = if word & PLACE != 0 {
                fed = true;
                tempo_shader::emit::CONSTANTS_IN_HEAP | word & (BYTES - 1)
            } else if fillwords::is_staged(word) && self.names_slot(word & SLOT) {
                word & SLOT
            } else if word == NULL {
                null
            } else if word == NULL_CONSTANTS {
                self.null_constants(table.heap_key, table.host)?
            } else {
                // (A slot no view stands at is asked too.)
                let class = if fillwords::asks(word) {
                    fillwords::class(word)
                } else if word & fillwords::UAV != 0 {
                    tablefill::UAV
                } else {
                    tablefill::SRV
                };
                built.given[k] = ASK | class;
                built.asks.push(k as u32 | class << CLASS_SHIFT);
                null
            };
            built.words.push(named);
        }
        if built.words.is_empty() {
            built.words.push(null);
        }
        if fed {
            hold_fed(list);
        }
        if crate::cardzones::times() {
            fillwords::add(fillwords::N::Tables, 1);
            fillwords::add(fillwords::N::Entries, built.given.len() as u64);
            fillwords::add(fillwords::N::Asked, built.asks.len() as u64);
        }
        if !built.asks.is_empty() {
            built.found.resize(built.words.len().div_ceil(64), 0);
            let mut i = 0;
            while i < built.asks.len() {
                let k = built.asks[i] & INDEX;
                let read = reads.has(k);
                if read {
                    built.found[k as usize / 64] |= 1 << (k % 64);
                }
                i += usize::from(self.ask(list, table, built, i, read)?.1);
            }
        }
        Some(())
    }

    /// Notes staged slot `index` as named by the state's lists: whether a view stands there. The
    /// view's use is noted at the list's first use of the slot (`stage::taken_at`).
    #[inline]
    pub(super) fn names_slot(&mut self, index: u32) -> bool {
        let Some(n) = crate::descriptor::stage::numbered(index) else {
            return false;
        };
        if self.seen.named.test(n) {
            return true;
        }
        let stands = crate::descriptor::stage::taken_at(index).is_some();
        if stands {
            self.seen.named.set(n);
        }
        stands
    }

    /// The memory of the entry at slot `k`, which the stage reads, made readable. Whether its
    /// word in the list changed (one asked from its record).
    #[inline]
    fn read_by_word(
        &mut self,
        list: &HostList,
        table: Table<'_>,
        built: &mut Built,
        k: u32,
    ) -> Option<bool> {
        let Some(&word) = built.given.get(k as usize) else {
            return Some(false);
        };
        if fillwords::is_staged(word) {
            let (index, kind, texture) = shown(word);
            if let Some(n) = crate::descriptor::stage::numbered(index)
                && self.seen.ready(list, n, kind, texture).is_none()
            {
                self.ready_by_slot(list, index, n, kind);
            }
            return Some(false);
        }
        if fillwords::asks(word)
            && let Some(i) = built
                .asks
                .iter()
                .position(|&e| e & INDEX == k && e & OWED != 0)
        {
            return self.ask(list, table, built, i, true).map(|a| a.0);
        }
        Some(false)
    }

    /// The memory of the view at staged slot `index`, number `n`, made readable for `kind`: whether
    /// that stands for the draws after this one (a slot with no view has nothing to stand).
    #[inline(never)]
    pub(super) fn ready_by_slot(
        &mut self,
        list: &HostList,
        index: u32,
        n: usize,
        kind: ResourceType,
    ) -> bool {
        let Some(taken) = crate::descriptor::stage::taken_at(index) else {
            return true;
        };
        let steady = readable(list, kind, taken.view(), Some(&taken));
        if let Some(steady) = steady {
            self.seen.made_ready(list, n, steady);
        }
        steady.is_some()
    }

    /// Finds the entry `built.asks[i]` from its record, with its memory made readable if `read`:
    /// its word in the list, and in `built.given` the word that tells it from now on, where one
    /// does. An entry a word tells, and one that owes nothing while the list stands, is asked no
    /// more. Whether its word in the list changed, and whether it is still asked. None if it
    /// needs a single slot and none is free.
    #[inline(never)]
    fn ask(
        &mut self,
        list: &HostList,
        table: Table<'_>,
        built: &mut Built,
        i: usize,
        read: bool,
    ) -> Option<(bool, bool)> {
        let e = built.asks[i];
        let k = e & INDEX;
        let class = e >> CLASS_SHIFT & 3;
        let (host, handle, was) = (table.host, table.handle(k), built.words[k as usize]);
        let bytes = table
            .title(k)
            .and_then(|_| bytes_word(list, host, handle))
            .filter(|_| class == tablefill::SRV);
        let (entry, word) = if let Some(word) = bytes {
            let units = word & (BYTES - 1);
            let entry = Entry {
                word,
                owed: false,
                lasts: Lasts::List,
                own: Own::Place,
            };
            (entry, PLACE | BYTES | units)
        } else {
            let own = Own::of(e);
            let entry = self.list_entry(
                list,
                table.title(k),
                host,
                table.heap_key,
                table.staged_here,
                handle,
                entry_kind(e),
                read,
                (own != Own::None).then_some((own, was)),
            )?;
            let word = match entry.own {
                Own::Place if entry.word & tempo_shader::emit::CONSTANTS_IN_HEAP != 0 => {
                    PLACE | entry.word & (BYTES - 1)
                }
                Own::None if entry.word == host.title_null() => NULL,
                Own::None => crate::descriptor::stage::taken_at(entry.word)
                    .filter(|_| table.staged_here)
                    .map_or(ASK | class, |taken| {
                        let texture = crate::descriptor::host::is_texture_view(taken.view());
                        fillwords::staged(entry.word, texture, class)
                    }),
                Own::Place | Own::View | Own::Refused => ASK | class,
            };
            (entry, word)
        };
        built.words[k as usize] = entry.word;
        built.given[k as usize] = word;
        let asked = fillwords::asks(word) && (entry.owed || entry.lasts != Lasts::List);
        if asked {
            built.asks[i] = walked(e, &entry);
        } else {
            built.asks.swap_remove(i);
        }
        Some((entry.word != was, asked))
    }

    /// `TEMPO_FILL_WORDS_CHECK=1`: each word of a list just built against the one its record
    /// gives now.
    #[cold]
    fn words_checked(&mut self, list: &HostList, table: Table<'_>, built: &Built, moved: u64) {
        let Some(layout) = tablefill::Layout::of(table.described) else {
            return;
        };
        for (class, entries) in layout.runs() {
            for &entry in entries {
                let k = tablefill::index(entry);
                let Some(&word) = built.given.get(k as usize) else {
                    continue;
                };
                // (An entry named twice is its last class's.)
                if fillwords::asks(word)
                    || word == NULL_CONSTANTS
                    || layout.class_at(k) != Some(class)
                {
                    continue;
                }
                self.given_checked(
                    list,
                    table.title(k),
                    table.host,
                    table.heap_key,
                    table.staged_here,
                    table.handle(k),
                    k | class << CLASS_SHIFT,
                    built.words[k as usize],
                    moved,
                );
            }
        }
    }
}

impl Built {
    /// The kind the entry at slot `k` of the table is read as, its class in the layout.
    pub(super) fn kind_at(&self, described: Described, k: u32) -> Option<ResourceType> {
        if self.by_words {
            return tablefill::Layout::of(described)?
                .class_at(k)
                .map(|class| entry_kind(class << CLASS_SHIFT));
        }
        self.entries
            .iter()
            .find(|&&e| e & INDEX == k)
            .map(|&e| entry_kind(e))
    }

    /// The kind the entry at slot `k` is read as, if its word names a buffer view's bytes by
    /// their place ([`bytes_word`]).
    pub(super) fn bytes_at(&self, k: u32) -> Option<ResourceType> {
        if self.by_words {
            let word = *self.given.get(k as usize)?;
            return fillwords::names_bytes(word).then_some(ResourceType::Srv);
        }
        let i = usize::from(*self.at.get(k as usize)?).checked_sub(1)?;
        let named = self.words.get(k as usize)? & tempo_shader::emit::BYTES_IN_HEAP != 0;
        (named && self.bytes.contains(&k)).then(|| entry_kind(self.entries[i]))
    }
}

/// What lasted until a count that moved from `before` to `now` is owed again by each of
/// `entries`: bits emptied, a write lock on a buffer object opened.
pub(super) fn owe_again(entries: &mut [u32], before: Counts, now: Counts) {
    let emptied = (before.buffers, before.textures) != (now.buffers, now.textures);
    let opened = before.objects != now.objects;
    for e in entries {
        match Lasts::of(*e) {
            Lasts::Counts if emptied => *e |= OWED,
            Lasts::Opening if opened => *e |= OWED,
            _ => {}
        }
    }
}
