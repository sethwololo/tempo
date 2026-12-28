//! What a list uses: the targets, buffers and textures it reads and writes, their layouts, and their twins.

use super::*;

/// [`HostList::structures`]' states.
const STRUCTURES_OPEN: u8 = 1;
const STRUCTURES_CLOSED: u8 = 2;
/// The part before the builds, open for what readies their inputs.
const STRUCTURES_INPUTS: u8 = 3;

impl HostList {
    /// Makes this list the part of a title's list that takes its builds of structures (`builds`),
    /// or the part before it, which takes the work that readies what they read: open until
    /// [`HostList::end_structures`].
    pub(crate) fn begin_structures(&self, builds: bool) {
        let state = if builds {
            STRUCTURES_OPEN
        } else {
            STRUCTURES_INPUTS
        };
        self.structures.store(state, Ordering::Relaxed);
    }

    /// Whether this list holds builds of structures alone, for the compute queue.
    pub(crate) fn structures(&self) -> bool {
        matches!(
            self.structures.load(Ordering::Relaxed),
            STRUCTURES_OPEN | STRUCTURES_CLOSED
        )
    }

    /// Whether the title's list may still add builds to it.
    pub(crate) fn structures_open(&self) -> bool {
        self.structures.load(Ordering::Relaxed) == STRUCTURES_OPEN
    }

    /// Closes the list if it takes builds, or what readies their inputs, and is still open.
    pub(crate) fn end_structures(&self) {
        let next = match self.structures.load(Ordering::Relaxed) {
            STRUCTURES_OPEN => STRUCTURES_CLOSED,
            STRUCTURES_INPUTS => 0,
            _ => return,
        };
        self.structures.store(next, Ordering::Relaxed);
        self.close();
    }

    /// Whether this list reads or writes a structure or what the layer keeps of one.
    pub(crate) fn uses_structures(&self) -> bool {
        self.rt_read.load(Ordering::Relaxed) || self.rt_write.load(Ordering::Relaxed)
    }

    /// Notes that this list recorded a ray-tracing traversal read so cross-queue
    /// submissions carrying RT structure/positions writes are ordered against it.
    pub(crate) fn note_rt_read(&self) {
        self.rt_read.store(true, Ordering::Relaxed);
    }

    /// Notes that this list recorded a ray-tracing structure/positions write so
    /// cross-queue submissions carrying RT reads or writes are ordered against it.
    pub(crate) fn note_rt_write(&self) {
        self.rt_write.store(true, Ordering::Relaxed);
    }

    /// A command of the title's about to be recorded uses title texture
    /// `resource`, host copy `copy`, in a way that needs legacy state
    /// `wanted` (a target, a depth target read or written, a shader's read
    /// or unordered access, a copy's or resolve's side). The list records
    /// no layout change for it: the title's barriers have the texture in a
    /// layout that holds the use (`crate::barriers`; diagnostics count a
    /// use they do not, `crate::barriers::used`). Noted: that the list
    /// names the texture and whether it writes it ([`Touch`]), and a write
    /// for the copy back (`crate::copyback`). A texture of the layer's own
    /// (an object at a loaded handle) is moved for the use
    /// ([`HostList::own_use`]).
    ///
    /// Whether the use is another than the list's last of the texture: a
    /// write after a read or another write, a read after a write, or the
    /// first ([`Named::last`]).
    #[cfg_attr(feature = "diagnostics", track_caller)]
    pub(crate) fn uses(
        &self,
        resource: crate::object::This,
        copy: &std::sync::Arc<crate::resource::HostTexture>,
        wanted: u32,
    ) -> bool {
        let legal = legal_for(copy.flags(), wanted);
        if copy.rest().is_some() {
            self.own_use(copy, wanted);
        }
        if crate::copyback::writes(legal) {
            self.deferred()
                .wrote
                .entry(resource as usize)
                .or_insert_with(|| copy.clone());
            // Diagnostics: a GPU writer of a texture whose lock writes go
            // into its host copy (`crate::texevents` `lock_written`).
            #[cfg(feature = "diagnostics")]
            copy.note_list_write();
        }
        // (By what the title asks: unordered access to a depth texture,
        // which its host copy's flags do not allow, writes its twin.)
        let write = wanted & WRITE_STATES != 0;
        let class = use_class(wanted);
        let (before, _new) = {
            let mut named = self.named.lock();
            let n = named
                .entry(std::sync::Arc::as_ptr(copy) as usize)
                .or_insert_with(|| Named::of(copy));
            let before = std::mem::replace(&mut n.last, class);
            if before != class {
                n.seen = 0;
            }
            let new = n.seen & wanted != wanted || wanted == 0 && before != class;
            n.seen |= wanted;
            n.write |= write;
            (before, new)
        };
        // Diagnostics: what the title's barriers say of the texture where
        // the use stands. (Unordered access asked of a depth texture is
        // its twin's: the title has the texture in that layout all the
        // same.)
        #[cfg(feature = "diagnostics")]
        if _new && copy.rest().is_none() {
            const UNORDERED_ACCESS: u32 = 0x8;
            let needed = if wanted == UNORDERED_ACCESS {
                wanted
            } else {
                legal
            };
            crate::barriers::used(
                self,
                resource as usize,
                needed,
                std::panic::Location::caller(),
            );
        }
        if before == class {
            return false;
        }
        self.uses_changed.fetch_add(1, Ordering::Relaxed);
        // (A texture the list names first has no draw of the list that
        // made it readable.)
        if write && before != 0 {
            self.texture_writes.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    /// A shader of the list reads the texture that the view at staging slot `slot` shows, which asks
    /// no more than this of a graphics list (`crate::descriptor::stage`): noted for the order
    /// between the host queues ([`Touch`]), once a slot, by the caller. The view stands while the
    /// title's list is live, and it holds the texture.
    pub(crate) fn reads_slot(&self, slot: u32) {
        self.read_slots.lock().push(slot);
    }

    /// How often a texture the list names went from another use to one
    /// that writes it (a target, unordered access, a copy or resolve
    /// destination, a clear): while it and [`HostList::id`] stand, what a
    /// draw did to make a texture readable for its shaders still holds
    /// (`crate::draw`'s `Seen`).
    pub(crate) fn texture_writes(&self) -> u64 {
        self.texture_writes.load(Ordering::Relaxed)
    }

    /// The list's last use of `copy` ([`HostList::uses`]), if it has one:
    /// for the diagnostics that read a texture inside the list.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn last_use(
        &self,
        copy: &std::sync::Arc<crate::resource::HostTexture>,
    ) -> Option<u32> {
        let named = self.named.lock();
        named
            .get(&(std::sync::Arc::as_ptr(copy) as usize))
            .map(|n| n.last)
            .filter(|&last| last != 0)
    }

    /// The list's number and how often the last use of a texture it names
    /// changed since: while the key is the same, the last use noted of
    /// every texture is the one noted when the key was read.
    pub(crate) fn uses_key(&self) -> (u64, u64) {
        (self.id(), self.uses_changed.load(Ordering::Relaxed))
    }

    /// A barrier of the title's just read for this list leaves the
    /// subresources `sub` of host texture `copy` in host layout `layout`
    /// (`crate::barriers` `title_groups`); `written`: the title writes
    /// the texture in the layout the entry goes to. Kept for the list's
    /// submission ([`HostList::layouts_submitted`]); the list names the
    /// texture for the order between the host queues ([`Touch`]), as
    /// written where the entry says so.
    pub(crate) fn stated(
        &self,
        copy: &std::sync::Arc<crate::resource::HostTexture>,
        sub: [u32; 6],
        layout: u32,
        written: bool,
    ) {
        {
            let mut named = self.named.lock();
            named
                .entry(std::sync::Arc::as_ptr(copy) as usize)
                .or_insert_with(|| Named::of(copy))
                .write |= written;
        }
        self.entries.lock().push((copy.clone(), sub, layout));
    }

    /// The list is submitted, in the title's order: its textures are in
    /// the layouts its barriers leave them in
    /// (`crate::resource::HostTexture::stated`).
    pub(super) fn layouts_submitted(&self) {
        for (copy, sub, layout) in self.entries.lock().iter() {
            copy.stated(*sub, *layout);
        }
    }

    /// The legacy states a barrier of the list may name: all, or on a
    /// compute list those a compute queue has (`D3D12_RESOURCE_STATES`:
    /// not the targets, the depth, the resolves, the index buffer or the
    /// pixel shader's reads).
    pub(super) fn states(&self) -> i32 {
        const COMPUTE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
            D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER.0
                | D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0
                | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0
                | D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT.0
                | D3D12_RESOURCE_STATE_COPY_DEST.0
                | D3D12_RESOURCE_STATE_COPY_SOURCE.0
                | D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE.0,
        );
        if self.compute { COMPUTE.0 } else { !0 }
    }

    /// The state of a buffer every read of the list takes
    /// (`D3D12_RESOURCE_STATE_GENERIC_READ`, as far as [`Self::states`]
    /// goes).
    pub(super) fn read_state(&self) -> D3D12_RESOURCE_STATES {
        D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_GENERIC_READ.0 & self.states())
    }

    /// The barrier that takes a texture of the layer's own from state
    /// `from` to `to`, where the list's queue sees two states in them.
    fn own_move(
        &self,
        texture: &ID3D12Resource,
        from: u32,
        to: u32,
    ) -> Option<D3D12_RESOURCE_BARRIER> {
        let [from, to] = [from, to].map(|s| s as i32 & self.states());
        (from != to).then(|| {
            transition(
                texture,
                D3D12_RESOURCE_STATES(from),
                D3D12_RESOURCE_STATES(to),
            )
        })
    }

    /// A texture of the layer's own (`crate::resource::HostTexture::rest`)
    /// is about to be used in this list in a way that needs legacy state
    /// `wanted`: moved there from the state the list has it in, its resting
    /// state where that holds the use. [`HostList::own_back`] brings it
    /// back before the list closes, so every list finds it resting.
    pub(super) fn own_use(&self, copy: &std::sync::Arc<crate::resource::HostTexture>, wanted: u32) {
        let Some(rest) = copy.rest() else { return };
        let wanted = legal_for(copy.flags(), wanted);
        let to = if wanted & !rest == 0 { rest } else { wanted };
        let from = {
            let mut away = self.away.lock().unwrap_or_else(|e| e.into_inner());
            let at = away
                .iter()
                .position(|(c, _)| std::sync::Arc::ptr_eq(c, copy));
            let from = at.map_or(rest, |at| away[at].1);
            match at {
                _ if from == to => return,
                Some(at) if to == rest => drop(away.swap_remove(at)),
                Some(at) => away[at].1 = to,
                None => away.push((copy.clone(), to)),
            }
            from
        };
        if let Some(barrier) = self.own_move(&copy.texture, from, to) {
            // SAFETY: an open list and a live texture.
            unsafe { self.list.ResourceBarrier(&[barrier]) };
        }
    }

    /// Before the close: every texture of the layer's own the list has out
    /// of its resting state goes back to it ([`HostList::own_use`]).
    pub(super) fn own_back(&self) {
        let away = std::mem::take(&mut *self.away.lock().unwrap_or_else(|e| e.into_inner()));
        let barriers: Vec<D3D12_RESOURCE_BARRIER> = away
            .iter()
            .filter_map(|(copy, state)| self.own_move(&copy.texture, *state, copy.rest()?))
            .collect();
        if !barriers.is_empty() {
            // SAFETY: an open list and live textures (`away`).
            unsafe { self.list.ResourceBarrier(&barriers) };
        }
    }

    /// The list's commands name the twin of a depth texture (a view of it,
    /// a copy): held until the list is reset, whatever the title releases.
    pub(crate) fn holds_twin(&self, twin: &std::sync::Arc<crate::resource::Twin>) {
        self.twins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(std::sync::Arc::as_ptr(twin) as usize)
            .or_insert_with(|| twin.clone());
    }

    /// Records the copy of the subresources `sub` of depth texture `depth`
    /// into its colour twin (`colour`) or of the twin's into the depth
    /// texture, the depth texture in the common layout
    /// (`crate::barriers`); the twin from its resting state and back.
    /// False, counted and said once, for a range of a depth texture with a
    /// stencil plane: its planes' twins are copied whole.
    pub(super) fn twin_copy(
        &self,
        depth: &std::sync::Arc<crate::resource::HostTexture>,
        twin: &std::sync::Arc<crate::resource::Twin>,
        sub: [u32; 6],
        colour: bool,
    ) -> bool {
        const UNORDERED_ACCESS: u32 = 0x8;
        const COPY_DEST: u32 = 0x400;
        const COPY_SOURCE: u32 = 0x800;
        if twin.through.is_some() && sub != crate::barriers::WHOLE {
            #[cfg(feature = "diagnostics")]
            crate::barriers::stats::add(crate::barriers::stats::TWINS_NOT, 1);
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(
                    ?sub,
                    "title barriers: one takes a range of a depth texture with a stencil plane into or out of \
                     unordered access; the planes' twins are copied whole, and this one is not (said once; counted)"
                );
            });
            return false;
        }
        self.holds_twin(twin);
        if !colour {
            let mut named = self.named.lock();
            named
                .entry(std::sync::Arc::as_ptr(depth) as usize)
                .or_insert_with(|| Named::of(depth))
                .write = true;
        }
        crate::cardzones::own(self, "layer: depth textures and their twins");
        self.own_use(&twin.colour, if colour { COPY_DEST } else { COPY_SOURCE });
        record_twin_copy(&self.list, depth, twin, sub, colour);
        self.own_use(&twin.colour, UNORDERED_ACCESS);
        true
    }

    /// Behind a barrier of the title's that takes the subresources `sub`
    /// of depth texture `depth` into UNORDERED_ACCESS: its twin, which the
    /// shaders write and read from here, is given what the texture holds.
    pub(crate) fn twin_in(
        &self,
        depth: &std::sync::Arc<crate::resource::HostTexture>,
        twin: &std::sync::Arc<crate::resource::Twin>,
        sub: [u32; 6],
    ) {
        if self.twin_copy(depth, twin, sub, true) {
            #[cfg(feature = "diagnostics")]
            crate::barriers::stats::add(crate::barriers::stats::TWINS_IN, 1);
        }
    }

    /// Ahead of a barrier of the title's that takes the subresources `sub`
    /// of depth texture `depth` out of UNORDERED_ACCESS: the texture is
    /// given what the shaders wrote to its twin. A depth plane's twin is
    /// drawn into the plane by a pass ([`record_plane_pass`]), outside the
    /// title's occlusion queries, the whole texture taken to
    /// DEPTH_STENCIL_WRITE for it and back; the pass leaves the list with
    /// its own state, which the next draw or dispatch replaces with the
    /// title's before it sets anything ([`HostList::pass_state_left`]).
    pub(crate) fn twin_out(
        &self,
        depth: &std::sync::Arc<crate::resource::HostTexture>,
        twin: &std::sync::Arc<crate::resource::Twin>,
        sub: [u32; 6],
    ) {
        const UNORDERED_ACCESS: u32 = 0x8;
        const PIXEL_SHADER_RESOURCE: u32 = 0x80;
        if !self.twin_copy(depth, twin, sub, false) {
            return;
        }
        #[cfg(feature = "diagnostics")]
        crate::barriers::stats::add(crate::barriers::stats::TWINS_OUT, 1);
        let Some(plane) = &twin.plane else { return };
        if self.compute {
            // (A pass that draws: a compute list has none. The plane keeps
            // what it had.)
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    "depth twins: a compute list gives a depth texture what shaders wrote to its twin, which takes a \
                     draw: left out (said once)"
                )
            });
            return;
        }
        crate::query::outside(self, || {
            let [write, back] = crate::barriers::depth_written(depth);
            crate::barriers::record_textures(&self.list, &[write]);
            self.own_use(plane, PIXEL_SHADER_RESOURCE);
            record_plane_pass(self, &depth.texture, &plane.texture);
            self.own_use(plane, UNORDERED_ACCESS);
            crate::barriers::record_textures(&self.list, &[back]);
        });
        self.pass_state.store(true, Ordering::Relaxed);
    }

    /// Before a draw or dispatch sets anything on the list: whether the
    /// list holds the state of the pass that draws a depth plane's twin
    /// into the plane ([`HostList::twin_out`]), which the caller replaces
    /// with the title's.
    pub(crate) fn pass_state_left(&self) -> bool {
        self.pass_state.load(Ordering::Relaxed) && self.pass_state.swap(false, Ordering::Relaxed)
    }
}
