//! What all recorders of a run share: the card, its queues, the engine's objects and the view heap;
//! and the clock by which things go (docs/notes/native-renderer.md, rule 3).
//!
//! Nothing here is on the way of a draw. A recorder comes here when it begins a list, for an object
//! it has not met before, and for another page of the frames' memory.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_NONE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use crate::core::{
    CardHealth, Frame, Frames, Handle, HeapPlan, Leaving, ListId, ListMemory, OwnSlots, Parts,
    QueueId, Run, Slots, TargetPlace, Ticket, ViewSlot, Views,
};
use crate::d3d12::{
    Buffer, Card, CardError, Closed, FrameMemory, List, Pipelines, Queue, QueueKind, Recording,
    TargetKind, TargetViews, Texture, View, ViewHeap, Written,
};

/// The most a program reads of constants, in bytes: what D3D12 lets one binding show.
pub(super) const CONSTANTS_REACH: u64 = 64 << 10;

/// How a run's renderer is made.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub plan: HeapPlan,
    pub written: Written,
    /// Bytes of the frames' memory.
    pub frame_memory: u64,
    /// Threads that make pipelines.
    pub pipeline_threads: usize,
    /// Views of targets, of each kind.
    pub targets: u32,
}

/// Something of the engine's that lies in the card's memory.
pub enum Object {
    Texture(Texture),
    Buffer(Buffer),
}

/// The name of an [`Object`], which finds it or nothing.
pub type ObjectHandle = Handle<Arc<Object>>;

/// What a view shows of its object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shows {
    Texels {
        format: DXGI_FORMAT,
        parts: Parts,
        written: bool,
    },
    /// Bytes from `first` on, a multiple of 16.
    Bytes {
        first: u64,
        bytes: u64,
        written: bool,
    },
}

/// Part of a texture to draw to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub texture: ObjectHandle,
    pub parts: Parts,
    pub place: TargetPlace,
}

/// A list that was recorded and has to be submitted ([`Renderer::submit`]) or given up
/// ([`Renderer::give_up`]).
#[must_use = "what a list uses stays until it is submitted or given up"]
pub struct Finished {
    list: List<Closed>,
    id: ListId,
    memory: ListMemory,
}

/// A list that is being recorded.
pub(super) struct Open {
    pub(super) list: List<Recording>,
    pub(super) id: ListId,
    pub(super) memory: ListMemory,
}

/// What waits for all lists that could use it.
enum Gone {
    /// An object, whose views are emptied when nothing recorded before it went is left.
    Object(ObjectHandle, Arc<Object>),
    /// The same behind that: the card may have looked at its views until they were emptied.
    Emptied {
        _object: Arc<Object>,
    },
    Slot(ViewSlot),
    Memory(Run),
}

#[derive(Default)]
struct Time {
    frames: Frames,
    leaving: Leaving<Gone>,
    /// What runs on each queue, in the order it was handed over. A list is its own alone, and is
    /// used again as soon as the card is through with it, whatever others do.
    running: [VecDeque<(Ticket, List<Closed>)>; 2],
    /// Lists the card is through with, to be used again.
    spare: Vec<List<Closed>>,
    /// Lists that were handed over after they had been given up.
    refused: u64,
}

impl Time {
    /// Nothing is written for a list any more. What was may be read by others of this frame.
    fn give_up_memory(&mut self, memory: ListMemory) {
        let now = self.frames.now();
        for run in memory.give_back() {
            self.leaving.push(now, Gone::Memory(run));
        }
    }
}

/// What waits for the card, and for lists that do not end: for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Things given up that a list could still use.
    pub things: usize,
    /// Lists that are recorded, and the frame the oldest of them began in.
    pub open: usize,
    pub oldest: Option<Frame>,
    /// Lists that were open for so long that they keep nothing any more and may not run.
    pub given_up: usize,
    /// Of those, the ones that came to an end after all, and were not run.
    pub refused: u64,
}

/// Places for views of targets.
struct TargetPlaces {
    views: TargetViews,
    next: u32,
}

const QUEUES: [QueueKind; 2] = [QueueKind::Graphics, QueueKind::Compute];

fn queue_id(kind: QueueKind) -> usize {
    match kind {
        QueueKind::Graphics => 0,
        QueueKind::Compute => 1,
        QueueKind::Copy => panic!("the renderer has no queue for copies yet"),
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The native renderer of a run.
pub struct Renderer {
    pub card: Card,
    pub heap: ViewHeap,
    pub memory: FrameMemory,
    /// Noughts, as many as a program can read as constants: what it reads of a view of nothing.
    pub(super) noughts: Buffer,
    pub pipelines: Pipelines,
    pub health: CardHealth,
    /// Why the card went, once it did.
    loss: OnceLock<String>,
    objects: Mutex<Slots<Arc<Object>>>,
    /// When the run began.
    began: Instant,
    /// Views that were copied to be read as constants (`Recorder::whole`).
    copied: AtomicU64,
    /// How many objects have gone: a recorder that knows more than are left looks again.
    gone: AtomicU64,
    /// (Held while a slot is written, so that slots are written in the order they looked.)
    views: Mutex<Views<ObjectHandle, Shows>>,
    own_slots: Mutex<OwnSlots>,
    colours: Mutex<TargetPlaces>,
    depths: Mutex<TargetPlaces>,
    queues: [Mutex<Queue>; 2],
    time: Mutex<Time>,
}

impl Renderer {
    pub fn new(card: Card, settings: Settings) -> Result<Renderer, CardError> {
        let queue = |kind| Queue::new(&card, kind).map(Mutex::new);
        let targets = |kind| {
            TargetViews::new(&card, kind, settings.targets)
                .map(|views| Mutex::new(TargetPlaces { views, next: 0 }))
        };
        let heap = ViewHeap::new(&card, settings.plan)?;
        let memory = FrameMemory::new(&card, settings.written, settings.frame_memory)?;
        // The first of the fixed slots shows the frames' memory (docs/notes/native-renderer.md,
        // "The shaders' form"): the lists and the constants the programs find through it.
        let whole = View::Bytes {
            of: &memory.buffer,
            first: 0,
            bytes: memory.buffer.bytes,
            written: false,
        };
        heap.write(&card, settings.plan.frame_memory(), &whole);
        // (Windows gives out memory filled with noughts.)
        let noughts = Buffer::new(
            &card,
            D3D12_HEAP_TYPE_DEFAULT,
            CONSTANTS_REACH,
            D3D12_RESOURCE_FLAG_NONE,
        )?;
        Ok(Renderer {
            heap,
            memory,
            noughts,
            pipelines: Pipelines::new(&card, settings.pipeline_threads),
            health: CardHealth::default(),
            loss: OnceLock::new(),
            objects: Mutex::default(),
            began: Instant::now(),
            copied: AtomicU64::new(0),
            gone: AtomicU64::new(0),
            views: Mutex::new(Views::new(&settings.plan)),
            own_slots: Mutex::new(OwnSlots::new(&settings.plan)),
            colours: targets(TargetKind::Colour)?,
            depths: targets(TargetKind::Depth)?,
            queues: [queue(QUEUES[0])?, queue(QUEUES[1])?],
            time: Mutex::default(),
            card,
        })
    }

    // The engine's objects and views.

    pub fn add(&self, object: Object) -> ObjectHandle {
        held(&self.objects).insert(Arc::new(object))
    }

    pub fn object(&self, handle: ObjectHandle) -> Option<Arc<Object>> {
        held(&self.objects).get(handle).cloned()
    }

    /// The engine is through with an object. The card may not be: it goes when that is over.
    pub fn remove(&self, handle: ObjectHandle) {
        let Some(object) = held(&self.objects).remove(handle) else {
            return;
        };
        self.gone.fetch_add(1, Ordering::Release);
        let mut time = held(&self.time);
        let now = time.frames.now();
        time.leaving.push(now, Gone::Object(handle, object));
    }

    pub(super) fn gone(&self) -> u64 {
        self.gone.load(Ordering::Acquire)
    }

    /// Of what a recorder remembers, what is still there.
    pub(super) fn keep_living<T>(
        &self,
        remembered: &mut std::collections::HashMap<ObjectHandle, T>,
    ) {
        let objects = held(&self.objects);
        remembered.retain(|&handle, _| objects.get(handle).is_some());
    }

    /// The engine writes its view `n`. It is in slot `n`, whatever was there. `None` for a number
    /// that is none of the engine's.
    pub fn show(&self, n: u32, view: Option<(ObjectHandle, Shows)>) -> Option<ViewSlot> {
        let slot = self.heap.plan.engine_view(n)?;
        let mut views = held(&self.views);
        views.ask(slot, view);
        self.look_again(&views, slot);
        Some(slot)
    }

    /// Writes into `slot` what it is to show now.
    fn look_again(&self, views: &Views<ObjectHandle, Shows>, slot: ViewSlot) {
        let objects = held(&self.objects);
        let shown = views.look(slot, |handle| objects.get(handle).is_some());
        let object = shown.and_then(|&(handle, shows)| Some((objects.get(handle)?, shows)));
        let view = match object {
            Some((object, shows)) => view_of(object, shows),
            None => View::Null,
        };
        self.heap.write(&self.card, slot, &view);
    }

    /// A view of our own; it is given back with [`Self::hide`]. `None` where no slot is free, or
    /// the object is gone.
    pub fn show_own(&self, object: ObjectHandle, shows: Shows) -> Option<ViewSlot> {
        let object = self.object(object)?;
        let slot = held(&self.own_slots).take()?;
        self.heap.write(&self.card, slot, &view_of(&object, shows));
        Some(slot)
    }

    pub fn hide(&self, slot: ViewSlot) {
        let mut time = held(&self.time);
        let now = time.frames.now();
        time.leaving.push(now, Gone::Slot(slot));
    }

    /// A view to draw to one level of some slices of a texture; `None` where there is no place
    /// left, or no such texture.
    pub fn target(
        &self,
        kind: TargetKind,
        texture: ObjectHandle,
        format: DXGI_FORMAT,
        parts: Parts,
    ) -> Option<Target> {
        let object = self.object(texture)?;
        let Object::Texture(raw) = &*object else {
            return None;
        };
        let mut places = held(match kind {
            TargetKind::Colour => &self.colours,
            TargetKind::Depth => &self.depths,
        });
        let at = places.next;
        if at == places.views.count() {
            return None;
        }
        places.next += 1;
        Some(Target {
            texture,
            parts,
            place: places.views.write(&self.card, at, raw, format, parts),
        })
    }

    // Lists.

    /// Begins a list; `None`, and the card is known to be lost, where there is none to be had.
    pub(super) fn begin(&self, kind: QueueKind) -> Option<Open> {
        if !self.health.runs() {
            return None;
        }
        // (The list is known before anything is looked up for it: what goes from here on waits
        // for it.)
        let (id, spare) = {
            let mut time = held(&self.time);
            let n = time.spare.iter().position(|l| l.kind() == kind);
            let spare = n.map(|n| time.spare.swap_remove(n));
            (time.frames.begin(), spare)
        };
        let list = match spare {
            // SAFETY: a spare list is one the card is through with.
            Some(list) => unsafe { list.open_again() },
            None => List::new(&self.card, kind),
        };
        match list {
            Ok(mut list) => {
                list.views(&self.heap);
                let memory = ListMemory::default();
                Some(Open { list, id, memory })
            }
            Err(error) => {
                held(&self.time).frames.dropped(id);
                self.failed(&error.to_string());
                None
            }
        }
    }

    /// The end of a list's recording.
    pub(super) fn finish(&self, open: Open) -> Option<Finished> {
        let Open { list, id, memory } = open;
        match list.close() {
            Ok(list) => Some(Finished { list, id, memory }),
            Err(error) => {
                let mut time = held(&self.time);
                time.give_up_memory(memory);
                time.frames.dropped(id);
                drop(time);
                self.failed(&error.to_string());
                None
            }
        }
    }

    /// Runs lists of one kind, in their order, behind all submitted before. A list that was open for
    /// so long that it was given up (`core::PATIENCE`) is left out: what it uses may be gone.
    pub fn submit(&self, kind: QueueKind, mut lists: Vec<Finished>) -> Result<Ticket, CardError> {
        let n = queue_id(kind);
        let refused: Vec<_> = {
            let mut time = held(&self.time);
            let refused: Vec<_> = lists
                .extract_if(.., |f| !time.frames.may_run(&f.id))
                .collect();
            time.refused += refused.len() as u64;
            refused
        };
        for list in refused {
            self.give_up(list);
        }
        let (ticket, passed) = {
            let mut queue = held(&self.queues[n]);
            let ticket = queue.submit(lists.iter().map(|f| &f.list));
            (ticket, queue.passed())
        };
        let mut time = held(&self.time);
        for Finished { list, id, memory } in lists {
            time.give_up_memory(memory);
            match &ticket {
                Ok(ticket) => {
                    time.frames.handed_over(id, QueueId(n as u8), *ticket);
                    time.running[n].push_back((*ticket, list));
                }
                // (The card is gone, and the list with it.)
                Err(_) => time.frames.dropped(id),
            }
        }
        drop(time);
        // (A queue takes lists after the card is lost, too, and says nothing.)
        match &ticket {
            Err(error) => self.failed(&error.to_string()),
            Ok(_) if passed == Ticket::LOST => self.failed("at a submission"),
            Ok(_) => {}
        }
        ticket
    }

    /// A finished list is not to run after all.
    pub fn give_up(&self, finished: Finished) {
        let Finished { list, id, memory } = finished;
        let mut time = held(&self.time);
        time.give_up_memory(memory);
        time.frames.dropped(id);
        time.spare.push(list);
    }

    #[cfg(test)]
    pub(super) fn hold_back(&self, kind: QueueKind) -> crate::d3d12::HeldBack {
        held(&self.queues[queue_id(kind)]).hold_back(&self.card)
    }

    /// Sleeps until the card is through with `ticket`.
    pub fn wait(&self, kind: QueueKind, ticket: Ticket) -> Result<(), CardError> {
        let queue = held(&self.queues[queue_id(kind)]).waiter();
        queue
            .wait(ticket)
            .inspect_err(|error| self.failed(&error.to_string()))
    }

    // Time.

    /// The engine is through with a frame. What no list can use any more goes, or is used again.
    pub fn turn(&self) -> Frame {
        self.turn_at(self.began.elapsed())
    }

    /// [`Self::turn`] so long after the run began.
    pub(super) fn turn_at(&self, clock: Duration) -> Frame {
        // (Asked before the lock is taken, which who submits takes the other way round: a queue
        // that is further by now is none the worse.)
        let passed = [0, 1].map(|n: usize| held(&self.queues[n]).passed());
        if passed.contains(&Ticket::LOST) {
            self.failed("at a frame's end");
        }
        let (mut emptied, mut runs) = (Vec::new(), Vec::new());
        let hurry = self.memory.ran_out();
        let mut time = held(&self.time);
        let now = time.frames.turn(clock, hurry);
        let over = time.frames.over(|q| passed[usize::from(q.0)]);
        let Time { running, spare, .. } = &mut *time;
        for (running, passed) in running.iter_mut().zip(passed) {
            while running.front().is_some_and(|(ticket, _)| *ticket <= passed)
                && let Some((_, list)) = running.pop_front()
            {
                spare.push(list);
            }
        }
        while let Some(gone) = time.leaving.pop(over) {
            match gone {
                Gone::Object(handle, object) => emptied.push((handle, object)),
                Gone::Slot(slot) => {
                    self.heap.write(&self.card, slot, &View::Null);
                    held(&self.own_slots).give_back(slot);
                }
                Gone::Memory(run) => runs.push(run),
                Gone::Emptied { .. } => {}
            }
        }
        drop(time);
        self.memory.give_back(runs);
        for (handle, object) in emptied {
            // The engine's data may name its views still. They show nothing from here on; the
            // memory goes when the lists that may have read them before are over, too.
            let views = held(&self.views);
            for slot in views.of(handle) {
                self.look_again(&views, slot);
            }
            drop(views);
            let mut time = held(&self.time);
            let now = time.frames.now();
            time.leaving.push(now, Gone::Emptied { _object: object });
        }
        now
    }

    /// What still waits for the card, and the lists that keep it.
    pub fn waiting(&self) -> Waiting {
        let time = held(&self.time);
        let (open, oldest) = time.frames.open();
        Waiting {
            things: time.leaving.len(),
            open,
            oldest,
            given_up: time.frames.given_up(),
            refused: time.refused,
        }
    }

    /// Views that had to be copied to be read as constants so far: each costs the card a wait.
    pub fn copied(&self) -> u64 {
        self.copied.load(Ordering::Relaxed)
    }

    pub(super) fn has_copied(&self, views: u64) {
        self.copied.fetch_add(views, Ordering::Relaxed);
    }

    // The card's loss.

    /// Something failed. If that is because the card is gone, it is known from here on, and why.
    fn failed(&self, what: &str) {
        let Some(why) = self.card.lost() else { return };
        if self.health.lost() {
            let _ = self.loss.set(format!("{what}: {why}"));
            self.health.reported();
        }
    }

    /// Why the card went, if it did.
    pub fn loss(&self) -> Option<&str> {
        self.loss.get().map(String::as_str)
    }
}

impl Drop for Renderer {
    /// The card is through with all of it before any of it goes.
    fn drop(&mut self) {
        for queue in &self.queues {
            let queue = held(queue);
            // (An error is a lost card, which uses nothing.)
            let _ = queue.waiter().wait(queue.last());
        }
    }
}

fn view_of(object: &Object, shows: Shows) -> View<'_> {
    match (object, shows) {
        (
            Object::Texture(of),
            Shows::Texels {
                format,
                parts,
                written,
            },
        ) => View::Texels {
            of,
            format,
            parts,
            written,
        },
        (
            Object::Buffer(of),
            Shows::Bytes {
                first,
                bytes,
                written,
            },
        ) if first.checked_add(bytes).is_some_and(|end| end <= of.bytes) => View::Bytes {
            of,
            first,
            bytes,
            written,
        },
        // (Bytes of a texture, texels of a buffer, more than there is: the driver answers such a
        // view with the loss of the card.)
        _ => View::Null,
    }
}
