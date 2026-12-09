# Frame pacing

## The title sets a 33,333 us interval with a period of 3 on its device, then schedules a frame origin at offset 0 and a flip event

A function at +0x247ab10 first learns the display's rate (+0x2481ca0, docs/notes/dxgi.md), then
picks a divisor (1 to 4) from the rate it wants and the display's, and reads the interval length
in microseconds from a table in `.rdata` (+0x61ece60) of two rows of five u32, one row per display
rate, indexed by the divisor:

| display | 0 | 1 | 2 | 3 | 4 |
|---|---|---|---|---|---|
| 60 Hz | 16667 | 16667 | 33333 | 50000 | 66667 |
| 120 Hz | 8333 | 8333 | 16667 | 25000 | 33333 |

It calls the device's table entry at +0x270 (slot 78) with `rdx` = 0, `r8d` = that length,
`r9d` = 3 (on another path, taken when two bytes of its settings say so, 2 or a count of at least
3 it computes) and a zero u32 on the stack; then, if the HRESULT is not negative, the entry at
+0x278 (slot 79) with `edx` = 0, `r8d` = an offset (0, or one that path computes),
`r9` = 0 and a zero u32 on the stack. Right after the function returns, its caller (+0x2478dc7)
calls the entry at +0x278 again with `edx` = 2 and zeros, and a negative HRESULT hits an `int3`.

In our run, with one 60 Hz display mode, the calls were (33333, 3) at +0x270, then (0, 0) and
(2, 0) at +0x278. Darner's notes on the title agree: the interval is the display's period times the
divisor, 33,333 us at 30 and at 60 frames per second in the menus, set through device +0x270 with
+0x278 after it.

Source: observed: the title disassembled at +0x247ab10..+0x247ac16 and +0x2478dc7..+0x2478df4, the
table read from the file, the values logged by `tempo run`; Darner's
`crates/darner-loader/src/frame_rate.rs` (its notes on the title, facts only).
Used by: `tempo_gpu::frame`, which keeps the interval and the origin's offset on the host's clock,
counting intervals from when the origin is scheduled.

## The title polls for the frame origin with a null token, and stops on a negative HRESULT

Code at +0x248241e..+0x248244e stores 0 in a global (+0x75e0e88), then calls the device's table
entry at +0x280 (slot 80) with `edx` = 0 (the origin, as scheduled above), `r8d` = 0, `r9` = 0,
a u32 2 and the global's address on the stack. A negative HRESULT hits an `int3`; any other goes
on. The global, zeroed before the call, is where the call leaves the frame's token.

`gpu` waits for the next origin no frame has taken, origin `n` being `n` intervals plus the offset
after the origin was scheduled; origins passed since the last one taken count once, and the frame
takes the latest. The time-out in `r8d` is in milliseconds; on a signal the call returns `S_OK`,
on the time-out `S_FALSE`. Flag 2 begins the frame on the time-out as well, taking the coming
origin. A frame that begins gets a token: its origin's number plus one, never 0. Darner's notes on
the title agree that it polls the origin with "token on time-out", starting its next frame at once,
and is paced by a blocking wait for the flip before each present.

Source: observed: the title disassembled at +0x2482410..+0x2482452, its run past the call under
`tempo run`; Darner's `crates/darner-gpu/src/frame.rs` (its notes on the title, facts only).
Used by: `tempo_gpu::frame::{WaitForFrameSignal, Clock::wait_origin}`.

## The title sets the interval and schedules the origin again, as they were, every frame it starts

After its first frame, the title calls the function at +0x247ab10 again from +0x2482275, in the
code that submits its frames: the display mode is asked again, then the device's entries at
+0x270 and +0x278 are called with the same values as the first time (33,333 us, period 3; the
origin at offset 0).

`gpu` takes an interval or a schedule that is the same as before as changing nothing. A new
interval once the origin is scheduled, or a new origin offset, would take effect when the next
presented frame reaches the display; until frames are presented they panic.

Source: observed: the title's calls logged by `tempo run` (`SetFramePacing(33333 us, period 3)`
and `ScheduleFrameSignal(0, 0 us)` after the first `ExecuteCommandListsForFrame`), the callers of
+0x247ab10 (+0x2478dc2, +0x2482275, +0x24845fb, +0x24900c1).
Used by: `tempo_gpu::frame::{SetFramePacing, ScheduleFrameSignal}`.

## Before a frame the title waits, with no time-out, for an earlier frame to reach the display

On another path into the code that polls the origin (+0x24823a4..+0x2482412), the title takes the
token of an earlier frame from a ring of its own at +0x75de4b0 (16 entries of 0x90 bytes, the
token at +8, indexed by its frame count less a 4-byte global at +0xa94390c) and, when that
token is not 0, calls the device's table entry at +0x280 (slot 80) with `edx` = 2 (the flip event
it scheduled), `r8d` = 0xffffffff, `r9` = 0, a zero u32 and the token's address on the stack. The
HRESULT goes to the error path at +0x4e9b660; the origin poll is skipped.

In our run, with frames 46 and 52 presented, the title waited for the flip of frame 46: the frame
presented before the last. Darner's notes on the title agree that it "is paced by a blocking wait
for the flip before each present", the token kept as the title passes it.

`gpu` notes each frame it presents with the value its host fence of presents reaches once the host
queue has passed that present (on a flip swap chain of two buffers presented with a sync interval
of 1). A wait for the flip of a frame waits, up to its time-out, for that value of the first frame
presented with the token or a later one: a frame never presented flips with the next one that is.
That a frame has reached the display is taken to be the host queue passing its present; the
display's own time would come from frame statistics. A wait for a frame later than any presented
panics, as do flags, events or a null token.

Source: observed: the title disassembled at +0x248239f..+0x2482412, the call's return address,
arguments and token under cdb, the tokens presented logged by `tempo run`; Darner's
`crates/darner-gpu/src/frame.rs` (its notes on the title, facts only); public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12fence-seteventoncompletion,
https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-getframestatistics.
Used by: `tempo_gpu::frame::{WaitForFrameSignal, wait_flip, presented, Clock::present,
Clock::flip_value}`, `tempo_gpu::present::Presenter::fence`.

## The title asks for an earlier frame's statistics and reports them to its profiler

A function at +0x24826a0 keeps the last four frame tokens it was given in a ring; with the one
given four calls before, when it is not 0, it calls the device's table entry at +0x288 (slot 81)
with that token, `r8d` = 0x11100, `r9` = the address of a u32 set to 6, and an array on its stack.
When the HRESULT is 0 and the u32 is not 0, it goes over that many entries 0x38 bytes apart: for
one whose first u32 is 0x10000 or 0x1000 and whose byte at +8 is 0, it hands the 8 bytes at +0x18
to a function of its profiler (+0xa1c290, with a marker of 10 or 9). A count of 0, or another
HRESULT, reports nothing; nothing else reads the entries.

`gpu` keeps no statistics yet: it writes a count of 0 and returns S_OK.

Source: observed: the title disassembled at +0x24826a0..+0x2482777, its run past the call under
`tempo run`; the slot's name is ours (docs/notes/console-method-tables.md).
Used by: `tempo_gpu::frame::GetFrameTimings`.
