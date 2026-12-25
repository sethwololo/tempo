//! The recorder of one context: the engine records on many threads at once, one context each,
//! and nothing here is shared between them while they do.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;

use super::Entry;
use super::renderer::{CONSTANTS_REACH, Finished, Object, ObjectHandle, Open, Renderer, Target};
use crate::core::{
    Argument, Arguments, CardAddress, Change, GRAIN, Indices, Parts, Scissor, SkipReason, Skips,
    State, Targets, Use, Uses, Viewport,
};
use crate::d3d12::{Asked, Put, QueueKind, Stands, Texture, Work};

/// What a draw does whose pipeline is still being made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unready {
    /// It is left out: something that is drawn in every frame comes a little later.
    LeaveOut,
    /// It waits so long at the most: something that is drawn once would be missing for good.
    Wait(Duration),
}

/// What one kind of work is done with.
#[derive(Default)]
struct Bound {
    pipeline: Option<Arc<Asked>>,
    arguments: Arguments,
}

/// Records the commands of one context. A list is opened by its first command.
pub struct Recorder<'r> {
    renderer: &'r Renderer,
    kind: QueueKind,
    pub unready: Unready,
    open: Option<Open>,
    state: State,
    draws: Bound,
    dispatches: Bound,
    /// What is drawn to.
    targets: Vec<(Target, Use)>,
    /// A list was begun, or something used, since it was last seen to that the targets can be
    /// drawn to.
    targets_due: bool,
    uses: Uses<ObjectHandle>,
    /// Changes that are due before the next thing is done.
    changes: Vec<Change<ObjectHandle>>,
    /// The objects this recorder has met, and how many had gone when it last looked: so an object
    /// is looked for among all of them once, not at each use.
    met: HashMap<ObjectHandle, Arc<Object>>,
    gone: u64,
    /// Views that were copied since memory was last written: by address and length, and the bytes
    /// that are read, where they lie whole.
    whole: HashMap<(CardAddress, u64, u64), CardAddress>,
    copied: u64,
    skips: Skips,
}

impl<'r> Recorder<'r> {
    pub fn new(renderer: &'r Renderer, kind: QueueKind) -> Recorder<'r> {
        Recorder {
            renderer,
            kind,
            unready: Unready::LeaveOut,
            open: None,
            state: State::default(),
            draws: Bound::default(),
            dispatches: Bound::default(),
            targets: Vec::new(),
            targets_due: false,
            uses: Uses::default(),
            changes: Vec::new(),
            met: HashMap::new(),
            gone: 0,
            whole: HashMap::new(),
            copied: 0,
            skips: Skips::default(),
        }
    }

    pub fn renderer(&self) -> &'r Renderer {
        self.renderer
    }

    /// Something was left out, for this reason.
    pub fn skip(&mut self, reason: SkipReason) {
        self.skips.count(reason);
    }

    /// Opens a list where none is open. False, counted, where the card gives none.
    fn begin(&mut self) -> bool {
        if self.open.is_some() {
            return true;
        }
        let Some(open) = self.renderer.begin(self.kind) else {
            self.skips.count(SkipReason::CardLost);
            return false;
        };
        self.open = Some(open);
        self.whole.clear();
        self.state.new_list();
        self.draws.arguments.new_list();
        self.dispatches.arguments.new_list();
        self.targets_due = true;
        // (Behind the beginning of the list: what goes from here on waits for it.)
        let gone = self.renderer.gone();
        if self.gone != gone {
            self.renderer.keep_living(&mut self.met);
            self.gone = gone;
        }
        true
    }

    fn meet(&mut self, handle: ObjectHandle) -> bool {
        if self.met.contains_key(&handle) {
            return true;
        }
        let Some(object) = self.renderer.object(handle) else {
            self.skips.count(SkipReason::ObjectGone);
            return false;
        };
        self.met.insert(handle, object);
        true
    }

    /// Parts of a texture are used as `to` by what is recorded next. False, counted, where the
    /// texture is gone.
    pub fn use_texture(&mut self, handle: ObjectHandle, parts: Parts, to: Use) -> bool {
        if !self.begin() || !self.meet(handle) {
            return false;
        }
        let Object::Texture(texture) = &*self.met[&handle] else {
            debug_assert!(false, "{handle:?} is no texture");
            return false;
        };
        let shape = texture.desc.shape();
        self.uses.next(handle, shape, parts, to, &mut self.changes);
        self.targets_due = true;
        true
    }

    /// Sees to it that what is drawn to can be: another use may have come between, or another
    /// list. False, counted, where a target is gone.
    fn use_targets(&mut self) -> bool {
        if !std::mem::take(&mut self.targets_due) {
            return true;
        }
        let targets = std::mem::take(&mut self.targets);
        let all = targets
            .iter()
            .all(|(target, to)| self.use_texture(target.texture, target.parts, *to));
        self.targets = targets;
        self.targets_due = !all;
        all
    }

    /// The engine says that memory written before is read next, without a word which.
    pub fn memory(&mut self) {
        self.whole.clear();
        if self.begin() {
            self.flush();
            if let Some(open) = &mut self.open {
                open.list.memory();
            }
        }
    }

    /// Records the changes that are due.
    fn flush(&mut self) {
        let Some(open) = &mut self.open else { return };
        if self.changes.is_empty() {
            return;
        }
        let met = &self.met;
        let changes = self.changes.drain(..);
        open.list
            .change(changes.filter_map(|c| match &**met.get(&c.texture)? {
                Object::Texture(texture) => Some((texture, c.which, c.from, c.to)),
                Object::Buffer(_) => None,
            }));
    }

    /// Puts bytes into the frames' memory for the open list, from a multiple of `align` on; the
    /// other lists of this frame may read them, too. `None`, counted, where there is no room.
    pub fn put(&mut self, bytes: &[u8], align: u64) -> Option<Put> {
        if !self.begin() {
            return None;
        }
        let list = &mut self.open.as_mut()?.memory;
        let put = self.renderer.memory.put(list, bytes, align);
        if put.is_none() {
            self.skips.count(SkipReason::NoFrameMemory);
        }
        put
    }

    /// Where a view's first `reach` bytes can be bound as constants, and how many rows of 16 bytes
    /// before them that is (none unless `early`): a binding begins on 256 bytes and has no end. On
    /// the console what lies behind a view's end reads as nought. So a view of nothing is bound to
    /// noughts, and one that is shorter than what is read of it, or does not begin on a row, is
    /// copied with noughts behind it. `None`, counted, where that cannot be done.
    pub(super) fn whole(
        &mut self,
        view: &Entry,
        reach: u64,
        early: bool,
    ) -> Option<(CardAddress, u32)> {
        if view.bytes == 0 {
            return Some((self.renderer.noughts.at, 0));
        }
        let before = view.at.0 % GRAIN;
        if view.bytes >= reach && before.is_multiple_of(if early { 16 } else { GRAIN }) {
            return Some((CardAddress(view.at.0 - before), (before / 16) as u32));
        }
        // (The list first: a copy is remembered in the list it was made in.)
        if !self.begin() {
            return None;
        }
        let bytes = view.bytes.min(reach);
        let key = (view.at, bytes, reach);
        if let Some(&at) = self.whole.get(&key) {
            return Some((at, 0));
        }
        if let Some(handle) = view.of
            && !self.meet(handle)
        {
            return None;
        }
        static NOUGHTS: [u8; CONSTANTS_REACH as usize] = [0; CONSTANTS_REACH as usize];
        let put = self.put(&NOUGHTS[..reach as usize], GRAIN)?;
        let memory = &self.renderer.memory.buffer;
        let from = match view.of.map(|handle| &*self.met[&handle]) {
            Some(Object::Buffer(buffer)) => Some(buffer),
            Some(Object::Texture(_)) => None,
            None => Some(memory),
        };
        let place = from.and_then(|from| {
            let first = view.at.0.checked_sub(from.at.0)?;
            (first + bytes <= from.bytes).then_some((from, first))
        });
        debug_assert!(place.is_some(), "{view:?} is not where it says");
        let (Some(place), Some(open)) = (place, &mut self.open) else {
            self.skips.count(SkipReason::NoArgument);
            return None;
        };
        open.list.copy_part(place, (memory, put.offset), bytes);
        open.list.memory();
        self.whole.insert(key, put.at);
        self.copied += 1;
        Some((put.at, 0))
    }

    // What the next draws and dispatches are done with.

    pub fn set_targets(&mut self, colours: &[Target], depth: Option<Target>) {
        let mut places = Targets::default();
        for (place, target) in places.colours.iter_mut().zip(colours) {
            *place = Some(target.place);
        }
        places.depth = depth.map(|d| d.place);
        self.state.set_targets(places);
        self.targets.clear();
        self.targets
            .extend(colours.iter().take(8).map(|&c| (c, Use::Target)));
        self.targets.extend(depth.map(|d| (d, Use::Depth)));
        self.targets_due = true;
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.state.set_viewport(viewport);
    }

    pub fn set_scissor(&mut self, scissor: Scissor) {
        self.state.set_scissor(scissor);
    }

    pub fn set_topology(&mut self, topology: D3D_PRIMITIVE_TOPOLOGY) {
        self.state.set_topology(topology);
    }

    pub fn set_indices(&mut self, indices: Indices) {
        self.state.set_indices(indices);
    }

    fn bound(&mut self, work: Work) -> &mut Bound {
        match work {
            Work::Draws => &mut self.draws,
            Work::Dispatches => &mut self.dispatches,
        }
    }

    /// The pipeline of the next draws or dispatches. Arguments are given behind it: where its
    /// signature is another, those before are forgotten.
    pub fn set_pipeline(&mut self, work: Work, pipeline: &Arc<Asked>) {
        let bound = self.bound(work);
        if let Some(before) = &bound.pipeline
            && Arc::ptr_eq(before, pipeline)
        {
            return;
        }
        let signature = &pipeline.signature;
        bound
            .arguments
            .set_signature(signature.id, &signature.constants);
        bound.pipeline = Some(pipeline.clone());
    }

    pub fn set_constant(&mut self, work: Work, param: u32, dword: u32, value: u32) {
        let arguments = &mut self.bound(work).arguments;
        arguments.set_constant(param as usize, dword as usize, value);
    }

    pub fn set_argument(&mut self, work: Work, param: u32, argument: Argument) {
        self.bound(work).arguments.set(param as usize, argument);
    }

    /// Tells the list all it needs for the next draw or dispatch. False, counted, where that
    /// cannot be done.
    fn ready(&mut self, work: Work) -> bool {
        let Some(pipeline) = self.bound(work).pipeline.clone() else {
            self.skips.count(SkipReason::NoProgram);
            return false;
        };
        let mut stands = pipeline.stands();
        if let (Stands::BeingMade, Unready::Wait(most)) = (&stands, self.unready) {
            stands = self.renderer.pipelines.wait(&pipeline, most);
        }
        let made = match stands {
            Stands::Ready(made) => made,
            Stands::Refused(_) => {
                self.skips.count(SkipReason::PipelineRefused);
                return false;
            }
            Stands::BeingMade => {
                self.skips.count(SkipReason::PipelineNotReady);
                return false;
            }
        };
        if self.bound(work).arguments.missing().is_some() {
            self.skips.count(SkipReason::NoArgument);
            return false;
        }
        if !self.begin() || work == Work::Draws && !self.use_targets() {
            return false;
        }
        self.flush();
        let Some(Open { list, .. }) = &mut self.open else {
            return false;
        };
        // (A list has one pipeline for draws and dispatches.)
        self.state.set_pipeline(made.id);
        match work {
            Work::Draws => self.state.due(|set| list.set(set, made)),
            Work::Dispatches => self.state.due_pipeline(|set| list.set(set, made)),
        }
        let (signature, heap) = (&*pipeline.signature, &self.renderer.heap);
        let arguments = match work {
            Work::Draws => &mut self.draws.arguments,
            Work::Dispatches => &mut self.dispatches.arguments,
        };
        arguments.due(
            list,
            |list, _| list.signature(work, signature),
            |list, run| list.constants(work, run),
            |list, param, argument| list.argument(work, signature, heap, param, argument),
        );
        true
    }

    // Commands.

    pub fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        if self.ready(Work::Draws)
            && let Some(open) = &mut self.open
        {
            open.list.draw(vertices, instances);
        }
    }

    pub fn draw_indexed(&mut self, indices: Range<u32>, base: i32, instances: Range<u32>) {
        if self.ready(Work::Draws)
            && let Some(open) = &mut self.open
        {
            open.list.draw_indexed(indices, base, instances);
        }
    }

    pub fn draw_mesh(&mut self, groups: [u32; 3]) {
        if self.ready(Work::Draws)
            && let Some(open) = &mut self.open
        {
            open.list.draw_mesh(groups);
        }
    }

    pub fn dispatch(&mut self, groups: [u32; 3]) {
        if self.ready(Work::Dispatches)
            && let Some(open) = &mut self.open
        {
            open.list.dispatch(groups);
        }
    }

    /// Fills a target with one colour.
    pub fn clear(&mut self, target: Target, to: [f32; 4]) {
        if self.use_texture(target.texture, target.parts, Use::Target) {
            self.flush();
            if let Some(open) = &mut self.open {
                open.list.clear(target.place, to);
            }
        }
    }

    /// Sets the depth of a target.
    pub fn clear_depth(&mut self, target: Target, to: f32) {
        if self.use_texture(target.texture, target.parts, Use::Depth) {
            self.flush();
            if let Some(open) = &mut self.open {
                open.list.clear_depth(target.place, to);
            }
        }
    }

    /// Copies a texture's first part into a buffer, or a buffer's rows into it. The rows are as
    /// [`Texture::row_pitch`] says.
    pub fn copy(&mut self, from: ObjectHandle, to: ObjectHandle) {
        if !self.begin() || !self.meet(from) || !self.meet(to) {
            return;
        }
        let (source, target) = (self.met[&from].clone(), self.met[&to].clone());
        let first = |texture: &Texture| Parts {
            levels: 1,
            slices: 1,
            planes: 1,
            ..Parts::all(texture.desc.shape())
        };
        match (&*source, &*target) {
            (Object::Texture(texture), Object::Buffer(_)) => {
                self.use_texture(from, first(texture), Use::Read);
            }
            (Object::Buffer(_), Object::Texture(texture)) => {
                self.use_texture(to, first(texture), Use::CopyTo);
            }
            _ => {}
        }
        self.flush();
        let Some(Open { list, .. }) = &mut self.open else {
            return;
        };
        match (&*source, &*target) {
            (Object::Texture(texture), Object::Buffer(rows)) => list.copy_rows(texture, rows),
            (Object::Buffer(rows), Object::Texture(texture)) => list.fill_rows(texture, rows),
            (Object::Buffer(from), Object::Buffer(to)) => {
                list.copy_bytes(from, to, from.bytes.min(to.bytes));
            }
            (Object::Texture(_), Object::Texture(_)) => {
                debug_assert!(false, "no copy from texture to texture yet");
            }
        }
    }

    /// Ends the list, if one is open, and hands in what was left out since the last end.
    pub fn end(&mut self, skips: &mut Skips) -> Option<Finished> {
        skips.take_in(&mut self.skips);
        self.open.as_ref()?;
        self.uses.end(&mut self.changes);
        self.flush();
        if self.copied > 0 {
            self.renderer.has_copied(std::mem::take(&mut self.copied));
        }
        self.renderer.finish(self.open.take()?)
    }
}

impl Drop for Recorder<'_> {
    /// What was recorded and not ended never runs.
    fn drop(&mut self) {
        let mut left = Skips::default();
        if let Some(finished) = self.end(&mut left) {
            self.renderer.give_up(finished);
        }
    }
}
