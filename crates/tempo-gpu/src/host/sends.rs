//! The layer's own submissions: small lists, copies, the heap feed, textures, mips and objects sent to the card.

use super::*;

/// The leases of the entries whose submission has finished (numbered `finished` or before), taken out
/// of them while their pool is locked. The caller lets them go once the lock is released: a lease's
/// end may reset its allocator and put it back among the free ones, and every thread that sends
/// stands at that lock meanwhile.
///
/// From vodka v0.7.6 `crates/larp-gpu/src/host.rs` (`completed_leases`, its commit 19c68e6, after
/// its pull requests #2329 and #2327; GPL-3.0-or-later).
fn completed_leases<'a, L: 'a>(
    entries: impl Iterator<Item = (u64, &'a mut Option<L>)>,
    finished: u64,
) -> Vec<L> {
    entries
        .filter_map(|(n, lease)| if n <= finished { lease.take() } else { None })
        .collect()
}

impl Host {
    /// A list for the sends ahead of a submission ([`Host::small_send`]
    /// and the others), open on one of this thread's allocators: one whose
    /// submission has finished, or a new one. [`keep_small`] keeps it once
    /// it is closed and sent.
    pub(super) fn small_list(&self) -> Option<Small> {
        self.small_list_for(false)
    }

    /// [`Host::small_list`] for the host queue of the title's compute
    /// queues (`compute`) or the graphics queue.
    fn small_list_for(&self, compute: bool) -> Option<Small> {
        let kind = crate::queues::list_kind(compute);
        let pool = &SMALL_LISTS[usize::from(kind == crate::allocators::COMPUTE)];
        let finished = FINISHED.load(Ordering::Acquire);
        let (leases, kept) = {
            let mut pool = pool.lock().unwrap_or_else(|e| e.into_inner());
            // Those whose submission has finished give their allocators back.
            let leases =
                completed_leases(pool.iter_mut().map(|(n, lease, ..)| (*n, lease)), finished);
            let kept = pool
                .iter()
                .position(|(n, ..)| *n <= finished)
                .map(|i| pool.swap_remove(i));
            (leases, kept)
        };
        // (Outside the pool's lock: a lease's end may reset its allocator, and the copies a
        // list named are let go.)
        drop(leases);
        let list = match kept {
            Some((_, _, list, held)) => {
                drop(held);
                list
            }
            None => self.closed_list(kind)?,
        };
        match crate::submitzones::host(|| crate::allocators::open(kind, &list)) {
            Ok(lease) => Some((lease, list)),
            Err(e) => {
                tracing::warn!(error = %e, "submissions: a list sent ahead of one did not open");
                None
            }
        }
    }

    /// A list of ours with the title's wait for earlier work as
    /// `crate::barriers::sync_wait` records it, for a title list submitted
    /// again with no reset since ([`Repeat`]): one of the small lists, kept
    /// until submission `number` has finished, so that no list is sent
    /// again while it may be on the card. `None` where no list could be
    /// had, the wait not be recorded or the list not be closed.
    /// Sent to host queue `queue`, with the submission's lists.
    pub(super) fn sync_list(&self, number: u64, queue: usize) -> Option<ID3D12CommandList> {
        let (lease, list) = self.small_list_for(queue == crate::queues::COMPUTE)?;
        crate::cardzones::layer(
            &list,
            false,
            "layer: title's waits for earlier work, recorded again",
        );
        let recorded = crate::barriers::sync_on(&list).is_ok();
        // (A list not sent is not closed for the card's times: they are
        // not read.)
        if recorded {
            crate::cardzones::layer_close(&list);
        }
        // SAFETY: an open list of ours; closed also where nothing was
        // recorded, as a list kept is.
        let closed = unsafe { list.Close() }.is_ok();
        let out = if recorded && closed {
            list.cast().ok()
        } else {
            None
        };
        keep_small(number, (lease, list), Vec::new());
        out
    }

    /// Ahead of submission `number`'s lists, and of the card's other copies
    /// ([`Host::card_before`]): the bytes of taken buffers of the
    /// write-combined heap and of buffer objects waiting to go up to their
    /// copies (`crate::shadow::owned_sends`, `crate::wcheap`,
    /// `crate::bufobj`).
    ///
    /// Buffer objects' and taken buffers' go to the copy queue
    /// ([`Host::copy_send`]), in the order they were taken, and order
    /// neither host queue: every host submission from this one on goes
    /// behind them ([`Host::behind_copies`]). Each was taken at the title's
    /// event for its bytes (a write lock's close, initial data, a use under
    /// an open lock), into a buffer of its own in the card's memory. On the
    /// console a CPU write there is seen by all GPU work that has not run, so
    /// the title itself keeps lists still to run from depending on those
    /// bytes as they were: a buffer object no shader writes (it leaves the
    /// class otherwise), and a taken ring member is written by the CPU again
    /// only once the lists of its last use are behind the title's latency
    /// limit, their async work joined to the graphics queue.
    /// Nothing the layer's own work in a list does reads or writes
    /// these copies (their shader writes are not declared, compared or
    /// copied back).
    ///
    /// A readback object's (`crate::copyback`) stays on the graphics queue
    /// behind every compute flight the card may still run: the layer copies
    /// it back behind its writers, and no rule of the title's read so far
    /// orders a CPU write into it against that.
    pub(super) fn small_send(&self, number: u64) {
        let _zone = tempo_tracy::zone!("small_send");
        // bandaid: the parts are timed (`crate::parwaits::part`, TEMPO_PAR_WAITS=1).
        let part = crate::parwaits::part_begin();
        let owned = if crate::shadow::owned_sends_waiting() {
            crate::shadow::owned_sends(number)
        } else {
            Vec::new()
        };
        crate::parwaits::part(crate::parwaits::P_SMALL_TAKE, part, owned.len() as u64);
        crate::parwaits::part_bytes(
            crate::parwaits::P_SMALL_TAKE,
            owned.iter().map(|send| send.len).sum(),
        );
        if owned.is_empty() {
            return;
        }
        let (owned, up): (Vec<_>, Vec<_>) = owned
            .into_iter()
            .partition(|send| send.copy.readback().is_some());
        if !up.is_empty() {
            // (a buffer object's close that sends only what was written: a
            // copy for each run, side by side in the upload)
            let mut copies: Vec<CopyUp> = Vec::with_capacity(up.len());
            for send in &up {
                let whole = [(0, send.len)];
                let parts = if send.parts.is_empty() {
                    &whole[..]
                } else {
                    &send.parts[..]
                };
                let mut offset = send.offset;
                for &(at, len) in parts {
                    copies.push(CopyUp {
                        class: if send.copy.uploaded() {
                            CopyClass::Object
                        } else {
                            CopyClass::Taken
                        },
                        to: send.copy.buffer.clone(),
                        from: send.upload.clone(),
                        offset,
                        at,
                        len,
                    });
                    offset += len;
                }
            }
            self.copy_send(number, &copies);
            // Until this submission has finished (it is counted started),
            // whose queue runs behind the copies: the copies they go into,
            // and the upload buffers of their own (an arena's piece is kept
            // by its arena until then).
            let part = crate::parwaits::part_begin();
            let n = up.len() as u64;
            for send in up {
                if send.own_buffer() {
                    retire(send.upload);
                }
                retire(send.copy);
            }
            drop(copies);
            crate::parwaits::part(crate::parwaits::P_SMALL_RETIRE, part, n);
        }
        if owned.is_empty() {
            return;
        }
        let part = crate::parwaits::part_begin();
        let readbacks = owned.len() as u64;
        self.graphics_send(crate::queues::SEND_READBACK, |t| {
            owned
                .iter()
                .any(|send| t.names(std::sync::Arc::as_ptr(&send.copy) as usize))
        });
        let Some((lease, list)) = self.small_list() else {
            fail(format_args!(
                "no host list to send readback objects' bytes up"
            ));
        };
        crate::cardzones::layer(&list, true, "layer: readback objects' bytes up");
        // SAFETY: the list's last submission finished; live buffers (held
        // with the list until this one has).
        let sent = unsafe {
            (|| -> windows::core::Result<()> {
                // What shaders of submissions before wrote, first.
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                    ..Default::default()
                }]);
                // In the order they were made: a later one holds later bytes.
                for send in &owned {
                    list.CopyBufferRegion(
                        &send.copy.buffer,
                        0,
                        &send.upload,
                        send.offset,
                        send.len,
                    );
                }
                crate::cardzones::layer_close(&list);
                crate::submitzones::host(|| -> windows::core::Result<()> {
                    list.Close()?;
                    self.queues[crate::queues::GRAPHICS].ExecuteCommandLists(&[Some(list.cast()?)]);
                    Ok(())
                })?;
                Ok(())
            })()
        };
        if let Err(e) = sent {
            fail(format_args!(
                "readback objects' bytes could not be sent up ({e})"
            ));
        }
        self.card_sent(crate::queues::GRAPHICS);
        let mut held: Vec<std::sync::Arc<crate::shadow::Shadow>> = Vec::new();
        for send in owned {
            // Until this submission has finished (it is counted started);
            // an arena's piece is kept by its arena until then.
            if send.own_buffer() {
                retire(send.upload);
            }
            held.push(send.copy);
        }
        keep_small(number, (lease, list), held);
        crate::parwaits::part(crate::parwaits::P_SMALL_READBACK, part, readbacks);
    }

    /// A list of the copy queue's for [`Host::copy_send`], open on one of
    /// this thread's copy allocators: one whose submission has finished, or
    /// a new one. [`keep_copy`] keeps it once it is closed and sent.
    pub(super) fn copy_list(&self) -> Option<Small> {
        let finished = FINISHED.load(Ordering::Acquire);
        let (leases, kept) = {
            let mut pool = COPY_LISTS.lock().unwrap_or_else(|e| e.into_inner());
            // Those whose submission has finished give their allocators back.
            let leases =
                completed_leases(pool.iter_mut().map(|(n, lease, _)| (*n, lease)), finished);
            let kept = pool
                .iter()
                .position(|(n, ..)| *n <= finished)
                .map(|i| pool.swap_remove(i).2);
            (leases, kept)
        };
        drop(leases);
        let list = match kept {
            Some(list) => list,
            None => self.closed_list(crate::allocators::COPY)?,
        };
        match crate::submitzones::host(|| crate::allocators::open(crate::allocators::COPY, &list)) {
            Ok(lease) => Some((lease, list)),
            Err(e) => {
                tracing::warn!(error = %e, "copy queue: no list");
                None
            }
        }
    }

    /// Ahead of submission `number`'s lists, under the submission lock:
    /// `copies` go to the copy queue in the order given, which is the order
    /// their bytes were taken ([`copy_runs`]: a copy all of whose bytes
    /// later ones write is left out; each run is a list of its own and an
    /// `ExecuteCommandLists` call of its own, in order, its copies writing no
    /// byte another copy of the run writes; a byte two runs write is written
    /// by the later run last, the calls finishing in order on the queue).
    /// The copy queue's fence is signalled behind them where the next host
    /// submission's queue goes behind them ([`Host::behind_copies`]), so
    /// that one submission's sends of every class take one signal. The lists
    /// are used again once submission `number` has finished; what they read
    /// and write (the upload buffers and the destinations) is the caller's
    /// to keep until then.
    pub(crate) fn copy_send(&self, number: u64, copies: &[CopyUp]) {
        let _zone = tempo_tracy::zone!("copy_send");
        if copies.is_empty() {
            return;
        }
        // bandaid: the parts are timed (`crate::parwaits::part`, TEMPO_PAR_WAITS=1).
        let part = crate::parwaits::part_begin();
        let places: Vec<(usize, u64, u64)> = copies
            .iter()
            .map(|c| (c.to.as_raw() as usize, c.at, c.len))
            .collect();
        let runs = copy_runs(&places);
        crate::parwaits::part(crate::parwaits::P_COPY_RUNS, part, copies.len() as u64);
        for run in runs {
            let part = crate::parwaits::part_begin();
            let Some((lease, list)) = self.copy_list() else {
                fail(format_args!("no list for the copy queue"));
            };
            crate::parwaits::part(crate::parwaits::P_COPY_OPEN, part, 1);
            // SAFETY: the list's last submission finished; live buffers (the
            // caller keeps them until this one has).
            let sent = unsafe {
                crate::submitzones::host(|| -> windows::core::Result<()> {
                    let part = crate::parwaits::part_begin();
                    if copy_fast() {
                        let place = |i: usize| {
                            let c = &copies[i];
                            (
                                c.to.as_raw() as usize,
                                c.at,
                                c.from.as_raw() as usize,
                                c.offset,
                                c.len,
                            )
                        };
                        for (i, len) in coalesced(&run, place) {
                            let copy = &copies[i];
                            list.CopyBufferRegion(&copy.to, copy.at, &copy.from, copy.offset, len);
                        }
                    } else {
                        for copy in run.iter().map(|&i| &copies[i]) {
                            list.CopyBufferRegion(
                                &copy.to,
                                copy.at,
                                &copy.from,
                                copy.offset,
                                copy.len,
                            );
                        }
                    }
                    crate::parwaits::part(crate::parwaits::P_COPY_RECORD, part, run.len() as u64);
                    crate::parwaits::part_bytes(
                        crate::parwaits::P_COPY_RECORD,
                        run.iter().map(|&i| copies[i].len).sum(),
                    );
                    let part = crate::parwaits::part_begin();
                    list.Close()?;
                    self.copy_queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                    crate::parwaits::part(crate::parwaits::P_COPY_EXEC, part, 1);
                    Ok(())
                })
            };
            if let Err(e) = sent {
                fail(format_args!(
                    "copies could not be sent on the copy queue ({e})"
                ));
            }
            keep_copy(number, (lease, list));
            for copy in run.iter().map(|&i| &copies[i]) {
                COPY_COUNTS[2 * copy.class as usize].fetch_add(1, Ordering::Relaxed);
                COPY_COUNTS[2 * copy.class as usize + 1].fetch_add(copy.len, Ordering::Relaxed);
            }
            COPY_COUNTS[COPY_LIST_COUNT].fetch_add(1, Ordering::Relaxed);
            COPIES_UNSIGNALLED.store(true, Ordering::Relaxed);
        }
    }

    /// bandaid, `TEMPO_FEED_SEND=lean` (`crate::heapfeed::send`): [`Host::copy_send`] for the fed
    /// heap's copies alone, all into the card buffer `to`, under the submission lock as that is.
    /// The same runs in the same order ([`copy_runs_one`]), each a list of its own; but the lists
    /// of the send go to the copy queue in one `ExecuteCommandLists` call, which runs them in the
    /// order given, as successive calls do. The lists are kept as [`Host::copy_send`] keeps them;
    /// the upload buffers and the card buffer are the caller's to keep until submission `number`
    /// has finished.
    ///
    /// `number` `None` (`TEMPO_FEED_SEND=ahead`, the feed's own thread, with no submission lock): the
    /// lists go out between submissions, and the number they are kept under, returned, is that of the
    /// first submission that begins after they are on the copy queue: the count of those begun, read
    /// after the lists were executed and marked unsignalled, plus those the title made that the host
    /// has not begun (`crate::behind`), plus one. Every submission from that one on puts its queue
    /// behind them ([`Host::behind_copies`], which every `Host::submit` calls), so when it has
    /// finished they have run. (Both the mark and the count are sequentially consistent: a submission
    /// that this count misses began before the mark could be missed by it.)
    pub(crate) fn feed_copy_send(
        &self,
        number: Option<u64>,
        to: &ID3D12Resource,
        copies: &[FeedCopy<'_>],
    ) -> u64 {
        let _zone = tempo_tracy::zone!("copy_send");
        if copies.is_empty() {
            return number
                .unwrap_or_else(|| STARTED.load(Ordering::SeqCst) + crate::behind::queued() + 1);
        }
        let part = crate::parwaits::part_begin();
        let mut compacted = None;
        let (copies, runs) = feed_runs(copies, &mut compacted);
        crate::parwaits::part(crate::parwaits::P_COPY_RUNS, part, copies.len() as u64);
        let mut lists: Vec<Option<ID3D12CommandList>> = Vec::with_capacity(runs.len());
        let mut kept: Vec<Small> = Vec::with_capacity(runs.len());
        let (mut sent, mut bytes) = (0u64, 0u64);
        for run in &runs {
            let part = crate::parwaits::part_begin();
            let Some((lease, list)) = self.copy_list() else {
                fail(format_args!("no list for the copy queue"));
            };
            crate::parwaits::part(crate::parwaits::P_COPY_OPEN, part, 1);
            let part = crate::parwaits::part_begin();
            // SAFETY: the list's last submission finished; live buffers (the
            // caller keeps them until this one has).
            let closed = unsafe {
                crate::submitzones::host(|| -> windows::core::Result<ID3D12CommandList> {
                    if copy_fast() {
                        let place = |i: usize| {
                            let c = &copies[i];
                            (0, c.at, c.from.as_raw() as usize, c.offset, c.len)
                        };
                        for (i, len) in coalesced(run, place) {
                            let copy = &copies[i];
                            list.CopyBufferRegion(to, copy.at, copy.from, copy.offset, len);
                        }
                    } else {
                        for copy in run.iter().map(|&i| &copies[i]) {
                            list.CopyBufferRegion(to, copy.at, copy.from, copy.offset, copy.len);
                        }
                    }
                    list.Close()?;
                    list.cast()
                })
            };
            match closed {
                Ok(closed) => lists.push(Some(closed)),
                Err(e) => fail(format_args!(
                    "copies could not be sent on the copy queue ({e})"
                )),
            }
            let run_bytes: u64 = run.iter().map(|&i| copies[i].len).sum();
            crate::parwaits::part(crate::parwaits::P_COPY_RECORD, part, run.len() as u64);
            crate::parwaits::part_bytes(crate::parwaits::P_COPY_RECORD, run_bytes);
            sent += run.len() as u64;
            bytes += run_bytes;
            kept.push((lease, list));
        }
        let part = crate::parwaits::part_begin();
        // SAFETY: closed lists of the copy queue's, in the runs' order.
        crate::submitzones::host(|| unsafe { self.copy_queue.ExecuteCommandLists(&lists) });
        crate::parwaits::part(crate::parwaits::P_COPY_EXEC, part, lists.len() as u64);
        COPIES_UNSIGNALLED.store(true, Ordering::SeqCst);
        let number =
            number.unwrap_or_else(|| STARTED.load(Ordering::SeqCst) + crate::behind::queued() + 1);
        let n = kept.len() as u64;
        for small in kept {
            keep_copy(number, small);
        }
        COPY_COUNTS[2 * CopyClass::Heap as usize].fetch_add(sent, Ordering::Relaxed);
        COPY_COUNTS[2 * CopyClass::Heap as usize + 1].fetch_add(bytes, Ordering::Relaxed);
        COPY_COUNTS[COPY_LIST_COUNT].fetch_add(n, Ordering::Relaxed);
        number
    }

    /// bandaid, `TEMPO_FEED_SEND=prepared` (`crate::heapfeed::prepare`, the feed's own thread, no
    /// submission lock): the first half of [`Host::feed_copy_send`]. The runs of `copies` are worked
    /// out and each is recorded into a list of its own, which is closed; nothing goes to the copy
    /// queue. The lists come back in the runs' order for [`Host::feed_copy_execute`]; the upload
    /// buffers and the card buffer are the caller's to keep until the submission that executes them
    /// has finished.
    pub(crate) fn feed_copy_prepare(
        &self,
        to: &ID3D12Resource,
        copies: &[FeedCopy<'_>],
    ) -> FeedLists {
        let _zone = tempo_tracy::zone!("copy_prepare");
        let part = crate::parwaits::part_begin();
        let mut compacted = None;
        let (copies, runs) = feed_runs(copies, &mut compacted);
        crate::parwaits::part(crate::parwaits::P_COPY_RUNS, part, copies.len() as u64);
        let mut lists = FeedLists {
            kept: Vec::with_capacity(runs.len()),
            copies: 0,
            bytes: 0,
        };
        for run in &runs {
            let part = crate::parwaits::part_begin();
            let Some((lease, list)) = self.copy_list() else {
                fail(format_args!("no list for the copy queue"));
            };
            crate::parwaits::part(crate::parwaits::P_COPY_OPEN, part, 1);
            let part = crate::parwaits::part_begin();
            // SAFETY: the list's last submission finished; live buffers (the
            // caller keeps them until the one that executes this has).
            let closed = unsafe {
                crate::submitzones::host(|| -> windows::core::Result<()> {
                    if copy_fast() {
                        let place = |i: usize| {
                            let c = &copies[i];
                            (0, c.at, c.from.as_raw() as usize, c.offset, c.len)
                        };
                        for (i, len) in coalesced(run, place) {
                            let copy = &copies[i];
                            list.CopyBufferRegion(to, copy.at, copy.from, copy.offset, len);
                        }
                    } else {
                        for copy in run.iter().map(|&i| &copies[i]) {
                            list.CopyBufferRegion(to, copy.at, copy.from, copy.offset, copy.len);
                        }
                    }
                    list.Close()
                })
            };
            if let Err(e) = closed {
                fail(format_args!(
                    "copies could not be recorded for the copy queue ({e})"
                ));
            }
            let run_bytes: u64 = run.iter().map(|&i| copies[i].len).sum();
            crate::parwaits::part(crate::parwaits::P_COPY_RECORD, part, run.len() as u64);
            crate::parwaits::part_bytes(crate::parwaits::P_COPY_RECORD, run_bytes);
            lists.copies += run.len() as u64;
            lists.bytes += run_bytes;
            lists.kept.push((lease, list));
        }
        lists
    }

    /// bandaid, `TEMPO_FEED_SEND=prepared` (`crate::heapfeed::prepared_send`, under the submission
    /// lock, ahead of submission `number`'s lists): the second half of [`Host::feed_copy_send`]. The
    /// lists of `batches` ([`Host::feed_copy_prepare`]), in the order given, go to the copy queue in
    /// one `ExecuteCommandLists` call, which runs them in that order, and are kept under `number` as
    /// [`Host::copy_send`] keeps its lists.
    pub(crate) fn feed_copy_execute(&self, number: u64, batches: Vec<FeedLists>) {
        let _zone = tempo_tracy::zone!("copy_send");
        let part = crate::parwaits::part_begin();
        let mut lists: Vec<Option<ID3D12CommandList>> = Vec::new();
        for (_, list) in batches.iter().flat_map(|batch| &batch.kept) {
            match list.cast() {
                Ok(list) => lists.push(Some(list)),
                Err(e) => fail(format_args!(
                    "copies could not be sent on the copy queue ({e})"
                )),
            }
        }
        if lists.is_empty() {
            return;
        }
        // SAFETY: closed lists of the copy queue's, in the order their copies were queued.
        crate::submitzones::host(|| unsafe { self.copy_queue.ExecuteCommandLists(&lists) });
        crate::parwaits::part(crate::parwaits::P_COPY_EXEC, part, lists.len() as u64);
        COPIES_UNSIGNALLED.store(true, Ordering::SeqCst);
        let (mut n, mut sent, mut bytes) = (0u64, 0u64, 0u64);
        for batch in batches {
            sent += batch.copies;
            bytes += batch.bytes;
            for small in batch.kept {
                n += 1;
                keep_copy(number, small);
            }
        }
        COPY_COUNTS[2 * CopyClass::Heap as usize].fetch_add(sent, Ordering::Relaxed);
        COPY_COUNTS[2 * CopyClass::Heap as usize + 1].fetch_add(bytes, Ordering::Relaxed);
        COPY_COUNTS[COPY_LIST_COUNT].fetch_add(n, Ordering::Relaxed);
    }

    /// Host queue `queue` runs nothing sent to it from here on before the
    /// copy queue has run everything sent to it so far ([`Host::copy_send`]):
    /// the copy queue's fence signalled behind what it was sent since its
    /// last signal, and a wait on the queue for that value, unless the
    /// queue was told to wait for that much before or the fence has reached
    /// it. Counted ([`COPY_WAITS`]) where the queue was not behind it yet.
    /// Called under the submission lock, as [`Host::copy_send`] is; taken
    /// under the lock of [`Host::copy_waited`], so that whatever any thread
    /// sends to the queue after it returns is behind the copies.
    pub(super) fn behind_copies(&self, queue: usize) {
        if COPIES_UNSIGNALLED.swap(false, Ordering::Relaxed) {
            let value = self.copy_sent.load(Ordering::Acquire) + 1;
            // SAFETY: our queue and its fence.
            if let Err(e) = unsafe { self.copy_queue.Signal(&self.copy_fence, value) } {
                fail(format_args!(
                    "the copy queue's fence could not be signalled ({e})"
                ));
            }
            self.copy_sent.store(value, Ordering::Release);
            COPY_COUNTS[COPY_SIGNAL_COUNT].fetch_add(1, Ordering::Relaxed);
        }
        let value = self.copy_sent.load(Ordering::Acquire);
        let mut waited = self.copy_waited.lock().unwrap_or_else(|e| e.into_inner());
        if value <= waited[queue] {
            return;
        }
        waited[queue] = value;
        COPY_WAITS[0].fetch_add(1, Ordering::Relaxed);
        // SAFETY: a plain query.
        if unsafe { self.copy_fence.GetCompletedValue() } >= value {
            return;
        }
        // SAFETY: our queue and the copy queue's fence, at a value whose
        // signal is on the copy queue.
        if let Err(e) = unsafe { self.queues[queue].Wait(&self.copy_fence, value) } {
            fail(format_args!(
                "a host queue could not be told to wait for the copy queue ({e})"
            ));
        }
        COPY_WAITS[1].fetch_add(1, Ordering::Relaxed);
        crate::cardzones::behind(queue, crate::cardzones::WAIT_COPY);
    }

    /// Ahead of submission `number`'s lists and of everything else of it:
    /// the pieces' bytes waiting to go up (`crate::pieces`), on the copy
    /// queue, as the title's pager puts its page mappings on a copy queue of
    /// its own that nothing orders against its other queues. Every host
    /// submission from this one on goes behind them
    /// ([`Host::behind_copies`]).
    ///
    /// A piece's memory is a chunk of a reserved buffer, mapped on the
    /// graphics queue (`crate::sparse`): the mappings of every chunk taken
    /// so far go out first here, which holds those of every copy taken (a
    /// piece takes its chunks before its bytes are queued), and the copy
    /// queue goes behind them ([`Host::copies_behind_tiles`]).
    pub(super) fn pieces_send(&self, number: u64) {
        let _zone = tempo_tracy::zone!("pieces_send");
        let copies = crate::pieces::take();
        if copies.is_empty() {
            return;
        }
        crate::sparse::send(self);
        self.copies_behind_tiles();
        self.copy_send(number, &copies);
        crate::pieces::sent(&copies);
        // Until this submission has finished (it is counted started), whose
        // queue runs behind the copies: the upload memory, and the buffer
        // written (a piece's own buffer is let go when its piece's release
        // has settled, which can be before the copy has run).
        for c in copies {
            retire(c.from);
            retire(c.to);
        }
    }

    /// Ahead of submission `number`'s lists, under the submission lock: the
    /// layer's compaction of prebuilt ray-tracing structures the card has
    /// built (`crate::rt::compactions`), a list of copies on the graphics
    /// queue. The names are mapped in their compacted ranges once the list is
    /// there: every list recorded from then on that names one is submitted
    /// behind it, on the graphics queue by its order and on the compute queue
    /// by the sends' signal ([`Host::sends_signal`]). The copies read ranges
    /// nothing in the air writes and write ranges nothing names yet, so the
    /// queue waits for no flight.
    ///
    /// After larp-more-better 0.7.0-experimental,
    /// `crates/larp-gpu/src/host.rs` (`record_submission_compaction`, which
    /// puts the list among a graphics submission's own; GPL-3.0-or-later).
    pub(super) fn structures_send(&self, number: u64) {
        let Some(pass) = crate::rt::compactions(number) else {
            return;
        };
        let _zone = tempo_tracy::zone!("structures_send");
        let Some((lease, list)) = self.small_list() else {
            return;
        };
        crate::cardzones::layer(
            &list,
            true,
            "layer: prebuilt ray-tracing structures compacted",
        );
        let recorded = pass.record(&list);
        if recorded.is_ok() {
            crate::cardzones::layer_close(&list);
        }
        // SAFETY: an open list of ours, closed also where nothing was
        // recorded, as a list kept is; sent only whole.
        let sent = unsafe {
            recorded.and(list.Close()).and_then(|()| {
                let list = list.cast()?;
                crate::submitzones::host(|| {
                    self.queues[crate::queues::GRAPHICS].ExecuteCommandLists(&[Some(list)])
                });
                Ok(())
            })
        };
        keep_small(number, (lease, list), Vec::new());
        match sent {
            Ok(()) => {
                self.sends_made.store(true, Ordering::Relaxed);
                self.card_sent(crate::queues::GRAPHICS);
                pass.sent(number);
            }
            Err(e) => {
                tracing::warn!(error = %e, "host ray tracing: a pass of compaction copies was not recorded; its structures stay whole")
            }
        }
    }

    /// Ahead of submission `number`'s lists: what waits in
    /// `crate::texevents`. The slots showing textures whose memory was
    /// released keep them for the lists that may still read them
    /// (`crate::texevents::linger`), and are made null last here, once
    /// those have finished; one list moves the textures filled again to
    /// the copy state, copies every upload, and moves every texture of the
    /// drain to the shader-read state, where they stay; then the slots the
    /// events wrote are made, but those held on what they showed
    /// (`crate::texevents::hold`); then the held slots whose texture's
    /// copy now runs before every list that may read them, or whose texture
    /// left the registry.
    pub(super) fn texture_send(&self, number: u64) {
        let _zone = tempo_tracy::zone!("texture_send");
        // The mip handles' first: a handle's slots are made again after its
        // texture's copies, under the same holds.
        // bandaid: the parts are timed (`crate::parwaits::part`, TEMPO_PAR_WAITS=1).
        let part = crate::parwaits::part_begin();
        self.mips_send(number);
        // (Its ops are in the per-frame marks: "mip handles' copies".)
        crate::parwaits::part(crate::parwaits::P_TEX_MIPS, part, 1);
        let part = crate::parwaits::part_begin();
        let mut uploads = 0;
        if let Some(drained) = crate::texevents::take() {
            uploads = drained.uploads.len();
            self.texture_drain(number, drained);
        }
        crate::parwaits::part(crate::parwaits::P_TEX_DRAIN, part, uploads as u64);
        let part = crate::parwaits::part_begin();
        let due = crate::texevents::due();
        let dues = due.len() as u64;
        if !due.is_empty() && mirror_ahead::on() {
            // bandaid (`TEMPO_MIRROR_AHEAD=1`): made by the helper, in order after the drain's.
            for handle in due {
                mirror_ahead::push(move || {
                    crate::descriptor::mirror_now(handle);
                    crate::texevents::tried(handle);
                });
            }
        } else if !due.is_empty() {
            let began = std::time::Instant::now();
            for handle in due {
                crate::descriptor::mirror_now(handle);
                crate::texevents::tried(handle);
            }
            crate::texevents::flips_took(began.elapsed().as_micros() as u64);
        }
        crate::parwaits::part(crate::parwaits::P_TEX_DUE, part, dues);
        let part = crate::parwaits::part_begin();
        let mut lingered = 0u64;
        // Last, so that a slot held on a released texture is flipped
        // first: the slots whose released texture no list reads any more.
        for (handle, hosted) in crate::texevents::lingered(finished()) {
            lingered += 1;
            let unmake = move || {
                // (A slot shows only a texture that was made.)
                if let Some(texture) = hosted.made()
                    && crate::descriptor::unmake_shown(handle, texture)
                {
                    crate::slotfree::nulled(
                        handle,
                        false,
                        || "a released texture of the registry".to_string(),
                        || "by the end of a linger".to_string(),
                    );
                    crate::texevents::nulled();
                }
            };
            if mirror_ahead::on() {
                mirror_ahead::push(unmake);
            } else {
                unmake();
            }
        }
        crate::parwaits::part(crate::parwaits::P_TEX_LINGER, part, lingered);
        // bandaid (`TEMPO_MIRROR_AHEAD=1`): the slots made on the helper while this thread goes on with the
        // submission's other sends; joined before anything of the submission reaches a queue (`mirror_ahead::join`).
        mirror_ahead::start();
    }

    /// [`Host::texture_send`]'s drain of what the events queued.
    pub(super) fn texture_drain(&self, number: u64, drained: crate::texevents::Drained) {
        // Slots showing a texture whose memory was released keep it for
        // the lists that may still read them (`crate::texevents::linger`).
        for (handle, hosted) in drained.unbind {
            crate::texevents::linger(handle, hosted, number);
        }
        if !drained.uploads.is_empty() {
            // (Its textures are the title's streamed ones, named by views
            // in heaps: not tracked per flight.)
            self.graphics_send(crate::queues::SEND_EVENT_TEXTURES, |_| false);
            let read = crate::texevents::shader_read();
            let Some((lease, list)) = self.small_list() else {
                fail(format_args!("no host list for the texture events' uploads"));
            };
            crate::cardzones::layer(&list, true, "layer: texture uploads");
            crate::parwaits::mark(crate::parwaits::M_TEX_UPLOADS, drained.uploads.len() as u64);
            // Each texture moves once to the copy state and once out of it,
            // however many uploads of it the drain has.
            let mut seen = std::collections::BTreeSet::new();
            // (Each with its texture, made here if neither the texture
            // thread nor a slot needed it yet; one the host had no memory
            // for has no copy and no state.)
            let textures: Vec<(&crate::texevents::Hosted, &ID3D12Resource)> = drained
                .uploads
                .iter()
                .map(|u| &*u.hosted)
                .filter(|h| seen.insert(std::ptr::from_ref(*h) as usize))
                .filter_map(|h| Some((h, h.texture(crate::texevents::Maker::Drain)?)))
                .collect();
            let to_copy: Vec<D3D12_RESOURCE_BARRIER> = textures
                .iter()
                .filter(|(h, _)| h.ready())
                .map(|(_, texture)| transition(texture, read, D3D12_RESOURCE_STATE_COPY_DEST))
                .collect();
            let to_read: Vec<D3D12_RESOURCE_BARRIER> = textures
                .iter()
                .map(|(_, texture)| transition(texture, D3D12_RESOURCE_STATE_COPY_DEST, read))
                .collect();
            // SAFETY: the list's last submission finished; live textures and
            // upload buffers (retired below, held by the drain until then),
            // footprints inside them.
            let sent = unsafe {
                (|| -> windows::core::Result<()> {
                    if !to_copy.is_empty() {
                        list.ResourceBarrier(&to_copy);
                    }
                    for upload in &drained.uploads {
                        let Some((buffer, copies)) = upload.copies() else {
                            continue;
                        };
                        let Some(texture) = upload.hosted.made() else {
                            continue;
                        };
                        for (subresource, footprint) in copies {
                            let to = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(texture),
                                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                    SubresourceIndex: subresource,
                                },
                            };
                            let from = D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(buffer),
                                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                    PlacedFootprint: footprint,
                                },
                            };
                            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                        }
                    }
                    if !to_read.is_empty() {
                        list.ResourceBarrier(&to_read);
                    }
                    crate::cardzones::layer_close(&list);
                    crate::submitzones::host(|| -> windows::core::Result<()> {
                        list.Close()?;
                        self.queues[crate::queues::GRAPHICS]
                            .ExecuteCommandLists(&[Some(list.cast()?)]);
                        Ok(())
                    })?;
                    Ok(())
                })()
            };
            if let Err(e) = sent {
                fail(format_args!(
                    "the texture events' uploads could not be sent ({e})"
                ));
            }
            for (h, _) in &textures {
                h.set_sent(number);
            }
            keep_small(number, (lease, list), Vec::new());
            self.card_sent(crate::queues::GRAPHICS);
        }
        // Until this submission has finished (it is counted started).
        for upload in drained.uploads {
            if let Some(buffer) = upload.buffer() {
                retire(buffer);
            }
        }
        for handle in drained.mirrors {
            if mirror_ahead::on() {
                mirror_ahead::push(move || crate::descriptor::mirror_now(handle));
            } else {
                crate::descriptor::mirror_now(handle);
            }
        }
    }

    /// [`Host::texture_send`]'s part for the mip handles (`crate::mips`):
    /// one list makes their queued uploads and card copies in the order
    /// they were queued, each texture moved to the copy state it needs
    /// (destination, or source for a card copy) from the state the last op
    /// left it in (one never drained is in the copy-destination state, one
    /// drained in its resting state, `crate::texevents::Hosted::rest`), and
    /// every texture of the list to its resting state at its end. A texture
    /// that became a handle's
    /// is recorded as copied ahead of this submission, becomes the handle's
    /// entry if it waited behind it (`crate::texevents::handle_shows`:
    /// exchanged while no drain had sent it), and the slots
    /// showing the handle are made again ([`crate::texevents::hold`] keeps
    /// each on its old texture until the new one's copies run before every
    /// list that can read it).
    pub(super) fn mips_send(&self, number: u64) {
        use crate::mips::Op;
        use crate::texevents::Hosted;
        // The kept textures' look at the card's memory, once a submission.
        crate::mips::submission();
        let ops = crate::mips::take();
        if ops.is_empty() {
            return;
        }
        let _zone = tempo_tracy::zone!("mips: the handles' copies");
        struct Seen {
            hosted: std::sync::Arc<Hosted>,
            texture: ID3D12Resource,
            state: D3D12_RESOURCE_STATES,
        }
        // (A texture the host had no memory for has no copy and no state.)
        fn find(seen: &mut Vec<Seen>, hosted: &std::sync::Arc<Hosted>) -> Option<usize> {
            if let Some(i) = seen
                .iter()
                .position(|s| std::sync::Arc::ptr_eq(&s.hosted, hosted))
            {
                return Some(i);
            }
            let texture = hosted.texture(crate::texevents::Maker::Drain)?.clone();
            let state = if hosted.ready() {
                hosted.rest()
            } else {
                D3D12_RESOURCE_STATE_COPY_DEST
            };
            seen.push(Seen {
                hosted: hosted.clone(),
                texture,
                state,
            });
            Some(seen.len() - 1)
        }
        fn move_to(
            seen: &mut [Seen],
            i: usize,
            state: D3D12_RESOURCE_STATES,
            barriers: &mut Vec<D3D12_RESOURCE_BARRIER>,
        ) {
            if seen[i].state != state {
                barriers.push(transition(&seen[i].texture, seen[i].state, state));
                seen[i].state = state;
            }
        }
        self.graphics_send(crate::queues::SEND_MIP_HANDLES, |_| false);
        let Some((lease, list)) = self.small_list() else {
            fail(format_args!("no host list for the mip handles' copies"));
        };
        crate::cardzones::layer(&list, true, "layer: mip handles' copies");
        crate::parwaits::mark(crate::parwaits::M_MIP_COPIES, ops.len() as u64);
        let mut seen: Vec<Seen> = Vec::new();
        let mut shows = Vec::new();
        let mut buffers = Vec::new();
        // SAFETY: the list's last submission finished; live textures and
        // upload buffers (retired below, held until then), footprints and
        // subresources inside them.
        let sent = unsafe {
            (|| -> windows::core::Result<()> {
                let mut barriers = Vec::new();
                for op in &ops {
                    match op {
                        Op::Upload {
                            into,
                            buffer,
                            copies,
                        } => {
                            buffers.push(buffer.clone());
                            let Some(i) = find(&mut seen, into) else {
                                continue;
                            };
                            move_to(&mut seen, i, D3D12_RESOURCE_STATE_COPY_DEST, &mut barriers);
                            if !barriers.is_empty() {
                                list.ResourceBarrier(&std::mem::take(&mut barriers));
                            }
                            for &(subresource, footprint) in copies {
                                let to = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[i].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                        SubresourceIndex: subresource,
                                    },
                                };
                                let from = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(buffer),
                                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                        PlacedFootprint: footprint,
                                    },
                                };
                                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                            }
                        }
                        Op::Copy {
                            from,
                            into,
                            subresources,
                        } => {
                            let (Some(f), Some(i)) = (find(&mut seen, from), find(&mut seen, into))
                            else {
                                continue;
                            };
                            move_to(
                                &mut seen,
                                f,
                                D3D12_RESOURCE_STATE_COPY_SOURCE,
                                &mut barriers,
                            );
                            move_to(&mut seen, i, D3D12_RESOURCE_STATE_COPY_DEST, &mut barriers);
                            if !barriers.is_empty() {
                                list.ResourceBarrier(&std::mem::take(&mut barriers));
                            }
                            for &(source, destination) in subresources {
                                let to = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[i].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                        SubresourceIndex: destination,
                                    },
                                };
                                let from = D3D12_TEXTURE_COPY_LOCATION {
                                    pResource: std::mem::transmute_copy(&seen[f].texture),
                                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                        SubresourceIndex: source,
                                    },
                                };
                                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                            }
                        }
                        Op::Shows { handle, hosted } => {
                            let _ = find(&mut seen, hosted);
                            shows.push((*handle, hosted.clone()));
                        }
                    }
                }
                for i in 0..seen.len() {
                    let rest = seen[i].hosted.rest();
                    move_to(&mut seen, i, rest, &mut barriers);
                }
                if !barriers.is_empty() {
                    list.ResourceBarrier(&barriers);
                }
                crate::cardzones::layer_close(&list);
                crate::submitzones::host(|| -> windows::core::Result<()> {
                    list.Close()?;
                    self.queues[crate::queues::GRAPHICS].ExecuteCommandLists(&[Some(list.cast()?)]);
                    Ok(())
                })?;
                Ok(())
            })()
        };
        if let Err(e) = sent {
            fail(format_args!(
                "the mip handles' copies could not be sent ({e})"
            ));
        }
        for s in &seen {
            s.hosted.drained();
        }
        for (handle, hosted) in &shows {
            hosted.set_sent(number);
            // One exchanged with no drain's copies behind it waited behind
            // the handle's entry: it is the entry from here on, before the
            // handle's slots are made again below.
            crate::texevents::handle_sent(*handle, hosted);
            // A loaded handle's upload is on the queue ahead of anything
            // sent from here on (`crate::mips::level_image`).
            crate::mips::sent(*handle);
        }
        keep_small(number, (lease, list), Vec::new());
        self.card_sent(crate::queues::GRAPHICS);
        // Until this submission has finished (it is counted started).
        for buffer in buffers {
            retire(buffer);
        }
        drop(seen);
        drop(ops);
        for (handle, _) in shows {
            let slots = crate::texevents::slots_showing(handle);
            crate::mips::remade(slots.len() as u64);
            for slot in slots {
                crate::descriptor::remake(slot, crate::descriptor::host::By::Drain);
            }
        }
    }

    /// Ahead of submission `number`'s lists: the uploads of
    /// `crate::texevents` into title texture objects' host copies (the
    /// video planes). One list takes each texture from the layouts the
    /// lists submitted so far left it in to the copy destination layout
    /// where those do not hold a copy's write (`crate::barriers::bracket`),
    /// copies every upload in event order, and takes it back.
    pub(super) fn object_send(&self, number: u64) {
        let _zone = tempo_tracy::zone!("object_send");
        let uploads = crate::texevents::take_objects();
        if uploads.is_empty() {
            return;
        }
        self.graphics_send(crate::queues::SEND_OBJECT_TEXTURES, |t| {
            uploads.iter().any(|u| {
                t.textures
                    .contains_key(&(std::sync::Arc::as_ptr(&u.host) as usize))
            })
        });
        // Each texture is taken once to the copy layout and once out of it.
        let mut seen = std::collections::BTreeSet::new();
        let mut to_copy = Vec::new();
        let mut back = Vec::new();
        for u in &uploads {
            if !seen.insert(std::sync::Arc::as_ptr(&u.host) as usize) {
                continue;
            }
            let (there, from) =
                crate::barriers::bracket(&u.host, crate::barriers::ACCESS_COPY_DEST);
            to_copy.extend(there);
            back.extend(from);
        }
        let Some((lease, list)) = self.small_list() else {
            fail(format_args!(
                "no host list for the texture events' uploads into texture objects"
            ));
        };
        crate::cardzones::layer(&list, true, "layer: uploads into texture objects");
        crate::parwaits::mark(crate::parwaits::M_OBJECT_UPLOADS, uploads.len() as u64);
        // SAFETY: the list's last submission finished; live textures and
        // upload buffers (retired below, held until then), footprints
        // inside them.
        let sent = unsafe {
            (|| -> windows::core::Result<()> {
                crate::barriers::record_textures(&list, &to_copy);
                for u in &uploads {
                    for &(subresource, footprint) in &u.copies {
                        let to = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&u.host.texture),
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                SubresourceIndex: subresource,
                            },
                        };
                        let from = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(&u.buffer),
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                                PlacedFootprint: footprint,
                            },
                        };
                        list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                    }
                }
                crate::barriers::record_textures(&list, &back);
                crate::cardzones::layer_close(&list);
                crate::submitzones::host(|| -> windows::core::Result<()> {
                    list.Close()?;
                    self.queues[crate::queues::GRAPHICS].ExecuteCommandLists(&[Some(list.cast()?)]);
                    Ok(())
                })?;
                Ok(())
            })()
        };
        if let Err(e) = sent {
            fail(format_args!(
                "the texture events' uploads into texture objects could not be sent ({e})"
            ));
        }
        keep_small(number, (lease, list), Vec::new());
        self.card_sent(crate::queues::GRAPHICS);
        // Until this submission has finished (it is counted started).
        for u in uploads {
            retire(u.buffer);
            retire(u.host);
        }
    }
}

#[cfg(test)]
mod lease_tests {
    use super::completed_leases;

    #[test]
    fn finished_entries_give_their_leases_once_and_the_others_keep_theirs() {
        let mut pool = vec![(3u64, Some("a")), (7, Some("b")), (5, None), (4, Some("c"))];
        let taken = completed_leases(pool.iter_mut().map(|(n, l)| (*n, l)), 5);
        assert_eq!(taken, ["a", "c"]);
        assert_eq!(pool, [(3, None), (7, Some("b")), (5, None), (4, None)]);
        assert!(completed_leases(pool.iter_mut().map(|(n, l)| (*n, l)), 5).is_empty());
    }
}
