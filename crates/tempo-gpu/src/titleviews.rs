//! The title's views of its physical pages, as the runtime maps them
//! (`tempo_hle` xmem: each allocation of physical pages a section, each
//! mapping a view of consecutive pages of it): which title memory views
//! show now ([`shown`], what makes it readable in place), and which other
//! addresses show the same bytes ([`aliases_of_block`], for the write
//! guards).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

struct Views {
    /// By address: bytes, the section's handle, the offset in it.
    views: BTreeMap<usize, (usize, usize, u64)>,
    /// By section bytes, one 64 KiB block at a time (section, offset): the
    /// addresses of the views' blocks that show them. The title maps the
    /// same physical pages at more than one address (Bink's video planes:
    /// once for the GPU, once 0x600000000 lower for its decoder), and the
    /// write guards must guard every address a block shows at
    /// ([`aliases_of_block`]).
    by_bytes: BTreeMap<(usize, u64), BTreeSet<usize>>,
}

static VIEWS: Mutex<Views> = Mutex::new(Views {
    views: BTreeMap::new(),
    by_bytes: BTreeMap::new(),
});

/// The changes of what the views show ([`title_memory_view`],
/// [`views_gone`]), each counted under the views' lock before it is made:
/// what [`run_holding`] answered stands while the count read before it was
/// asked is still the count ([`changes`]; `crate::inplace` keeps answers so).
/// On lines of memory of its own: it is read at every such ask, and the
/// statics beside it are written all the time (the views' lock).
static CHANGES: Apart = Apart(AtomicU64::new(0));

#[repr(align(128))]
struct Apart(AtomicU64);

/// [`CHANGES`], now.
pub(crate) fn changes() -> u64 {
    CHANGES.0.load(Ordering::Acquire)
}

/// The unit of [`Views::by_bytes`]: the write guards' block.
const ALIAS_BLOCK: usize = 64 << 10;

impl Views {
    /// Adds (or, with `add` false, removes) the blocks of the view at `at`
    /// to [`Views::by_bytes`]. Views not aligned to blocks are left out.
    fn index(&mut self, at: usize, (len, section, offset): (usize, usize, u64), add: bool) {
        if !at.is_multiple_of(ALIAS_BLOCK) || offset % ALIAS_BLOCK as u64 != 0 {
            return;
        }
        for i in 0..len / ALIAS_BLOCK {
            let key = (section, offset + (i * ALIAS_BLOCK) as u64);
            let address = at + i * ALIAS_BLOCK;
            if add {
                self.by_bytes.entry(key).or_default().insert(address);
            } else if let Some(set) = self.by_bytes.get_mut(&key) {
                set.remove(&address);
                if set.is_empty() {
                    self.by_bytes.remove(&key);
                }
            }
        }
    }
}

/// The other addresses (block starts) whose views show the same section
/// bytes as the block at `block` (a block start), if a view holds it.
pub(crate) fn aliases_of_block(block: usize) -> Vec<usize> {
    let v = views();
    let Some((&base, &(_, section, offset))) = v
        .views
        .range(..=block)
        .next_back()
        .filter(|(b, w)| **b + w.0 > block)
    else {
        return Vec::new();
    };
    let key = (section, offset + (block - base) as u64);
    v.by_bytes
        .get(&key)
        .map(|set| set.iter().copied().filter(|&a| a != block).collect())
        .unwrap_or_default()
}

fn views() -> std::sync::MutexGuard<'static, Views> {
    VIEWS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runtime mapped `[at, at + len)` as a view of `section` from
/// `offset` on. Call after [`crate::title_memory_remapped`] of the range.
pub fn title_memory_view(at: usize, len: usize, section: usize, offset: u64) {
    {
        let mut v = views();
        CHANGES.0.fetch_add(1, Ordering::AcqRel);
        if let Some(old) = v.views.insert(at, (len, section, offset)) {
            v.index(at, old, false);
        }
        v.index(at, (len, section, offset), true);
    }
    // Writable from now on: guarded blocks at other addresses of these
    // bytes are noted written (`crate::watch`; not under our lock, which
    // the guards take after their own).
    crate::watch::views_mapped(at, len);
}

/// What `[at, at + len)` showed is gone ([`crate::title_memory_remapped`]):
/// the views that touch it are forgotten (the runtime tells again those it
/// maps anew).
pub(crate) fn views_gone(at: usize, len: usize) {
    let mut v = views();
    if v.views.is_empty() {
        return;
    }
    let end = at.saturating_add(len);
    let first = v
        .views
        .range(..=at)
        .next_back()
        .filter(|(base, view)| *base + view.0 > at)
        .map(|(base, _)| *base);
    let gone: Vec<usize> = first
        .into_iter()
        .chain(
            v.views
                .range(at.saturating_add(1)..end)
                .map(|(base, _)| *base),
        )
        .collect();
    if !gone.is_empty() {
        CHANGES.0.fetch_add(1, Ordering::AcqRel);
    }
    for base in gone {
        if let Some(view) = v.views.remove(&base) {
            v.index(base, view, false);
        }
    }
}

/// Whether views the runtime mapped show every byte of `[at, at + len)`
/// now (`crate::safecopy::read`: what makes a step's source readable
/// in place). Holds only while the caller excludes changes of the mapping
/// over the range (`crate::watch::title_memory_reading_now`).
pub(crate) fn shown(at: usize, len: usize) -> bool {
    let v = views();
    let end = at + len.max(1);
    let Some((&base, &(bytes, ..))) = v
        .views
        .range(..=at)
        .next_back()
        .filter(|(base, view)| *base + view.0 > at)
    else {
        return false;
    };
    let mut reached = base + bytes;
    while reached < end {
        let Some(&(bytes, ..)) = v.views.get(&reached) else {
            return false;
        };
        reached += bytes;
    }
    true
}

/// bandaid (`TEMPO_INPLACE`, `crate::inplace`): the views that show `[at, at + len)` now, as runs
/// of (section handle, offset in the section, title address, bytes) in address order, runs of one section
/// whose bytes follow on joined; false (and `out` as far as it got) if some byte of the range is no view's.
pub(crate) fn runs(at: usize, len: usize, out: &mut Vec<(usize, u64, usize, usize)>) -> bool {
    out.clear();
    let v = views();
    let end = at.saturating_add(len);
    let mut a = at;
    while a < end {
        let Some((&base, &(bytes, section, offset))) = v
            .views
            .range(..=a)
            .next_back()
            .filter(|(base, view)| *base + view.0 > a)
        else {
            return false;
        };
        let b = end.min(base + bytes);
        let off = offset + (a - base) as u64;
        match out.last_mut() {
            Some(last) if last.0 == section && last.1 + last.3 as u64 == off => last.3 += b - a,
            _ => out.push((section, off, a, b - a)),
        }
        a = b;
    }
    true
}

/// The run of views that holds `at`, as [`runs`] joins them: the view there
/// with those before and after it that show, of the same section, the bytes
/// before and after its own. (First address, bytes, section handle, the
/// offset in the section of the first address.)
pub(crate) fn run_holding(at: usize) -> Option<(usize, usize, usize, u64)> {
    let v = views();
    let (&base, &(bytes, section, offset)) = v
        .views
        .range(..=at)
        .next_back()
        .filter(|(base, view)| *base + view.0 > at)?;
    let (mut start, mut end, mut first) = (base, base + bytes, offset);
    while let Some((&b, &(n, s, o))) = v.views.range(..start).next_back() {
        if b + n != start || s != section || o + n as u64 != first {
            break;
        }
        (start, first) = (b, o);
    }
    while let Some(&(n, s, o)) = v.views.get(&end) {
        if s != section || o != first + (end - start) as u64 {
            break;
        }
        end += n;
    }
    Some((start, end - start, section, first))
}
