# Audio

## The title makes its audio processor's heap once, at start, and stops if it fails

Code at +0x43ad924..+0x43ad94e asks a function of its own for a size in MiB (+0x25a8750), shifts it
left by 20, and calls the import `AcpHal!ApuCreateHeap` with that size in `ecx` and 0x226e00 in
`edx`. A negative HRESULT hits an `int3`; on success it goes on to two functions of its own
(+0x43aec40, +0x43aee50), and an `int3` again if either returns false.

In our run the size asked was 455 MiB cached and 0x226e00 bytes (about 2.2 MiB) non-cached.

The function makes the heap of the console's audio processor: a cached part (`ecx`, for wave data
and command and message queues) and a non-cached part (`edx`, for the processor's contexts and
notifications), made once for the life of the process. A cached size of 0 is `E_INVALIDARG`; a
second call fails with the processor's facility error 1 (0x8ACA0001, the heap already allocated);
a failed allocation is `E_OUTOFMEMORY`. A non-cached size of 0 asks for a default size.

`hle` commits one host region for both parts, the cached part first, each rounded up to whole
64 KiB pages (see below). A non-cached size of 0 panics: the title gives one.

Source: observed: the title disassembled at +0x43ad924..+0x43ad957, its trap at the import under
`tempo run`. Public: https://docs.xbox.com/reference/audio/apu/functions/apucreateheap (read
2026-12-07): the parameters, the parts' uses, the single heap, the ~1 MB default and the error codes
by name. The value of `APU_E_HEAP_ALREADY_ALLOCATED` (0x8ACA0001): pending; the title calls once and
never meets it.
Used by: `tempo_hle::acphal::ApuCreateHeap`.

## The title asks for 350 XMA contexts of the audio processor, 64 bytes each

Right after the heap, code at +0x43aec40..+0x43aec94 zeroes a request of its own (+0x9ae98d0, 0x60
bytes), sets the u32 at +0x10 to 0x15e (350) and calls the import
`AcpHal!AcpHalAllocateShapeContexts` with its address; a negative HRESULT goes to its failure
path. It then zeroes `count << 6` bytes at the pointer at +0x38 of the request.

The request holds six counts (u32 at +0, one per kind of the processor's contexts: rate
conversion, equalizer and compressor, filter and volume, DMA, XMA, PCM), then the six arrays'
addresses (+0x18), then their addresses for the processor (u32 at +0x48). The contexts are 32, 160,
32, 16, 64 and 32 bytes, at most 4096, 4096, 4096, 4096, 512 and 3584 of them; rate conversion
contexts, when there are any or any PCM ones, are one for each XMA and PCM context. They come from
the heap's non-cached part, once: a second request fails with the processor's facility error 1
(0x8AC80001), counts out of bounds with `E_INVALIDARG`, no room with `E_OUTOFMEMORY`.

`hle` takes each array from the non-cached part, in order, at a multiple of 64 bytes (our choice);
the processor's address of a byte of the heap is its offset in the heap plus 0x10000, so that 0 is
never one.

Source: observed: the title disassembled at +0x43aec40..+0x43aecb5, its run past the call under
`tempo run` (350 XMA contexts). Public (read 2026-12-07):
https://docs.xbox.com/reference/audio/acphal/functions/acphalallocateshapecontexts (the call, one
rate conversion context per XMA and PCM context, the error codes by name),
https://docs.xbox.com/reference/audio/acphal/structs/shape_contexts (the request's fields, in this
order), and the contexts' definitions, whose bit fields add up to 32, 160, 32, 16, 64 and 32 bytes:
https://docs.xbox.com/reference/audio/shapesrccontext/structs/shape_src_context,
.../shapeeqcompcontext/structs/shape_eqcomp_context,
.../shapefiltvolcontext/structs/shape_filtvol_context,
.../shapedmacontext/structs/shape_dma_context, .../shapexmacontext/structs/shape_xma_context,
.../shapepcmcontext/structs/shape_pcm_context (all under https://docs.xbox.com/reference/audio/).
The bounds on the counts and the value of the error for a second request (0x8AC80001): pending.
Used by: `tempo_hle::acphal::{AcpHalAllocateShapeContexts, ShapeContexts, Heap::take}`.

## The title takes its own buffers from the heap and does not check the result

A function at +0x43a6110 calls the import `AcpHal!ApuAlloc` with the address it is given, 0 (no
processor address wanted), the size, an alignment of 0x800 and the flags it is given. Its caller
at +0x43aecf2..+0x43aed18, right after the contexts, asks for 0x222e00 bytes with flags 2 and
reads the address at once, without looking at the HRESULT, then cuts it into pieces of 0x1700 and
0x200 bytes.

The function gives `size` bytes of the cached part (flags 1) or the non-cached part (flags 2) at a
multiple of the alignment (a power of two, 4 or more), their address, and the processor's address
when asked. Other arguments are `E_INVALIDARG`, with a null address and 0 written back; no room is
`E_OUTOFMEMORY`.

The title asked for a non-cached part of 0x226e00 bytes: its own 0x222e00 plus 0x4000. Its 350 XMA
contexts take 22,400 bytes (0x5780), more than that 0x4000, so the console gives the part more
room than asked or keeps the contexts apart. `hle` rounds each part up to whole 64 KiB pages, the
size of a physical page (docs/notes/hle-memory.md): 0x230000 bytes, room for both. That the
rounding is the console's is our choice, not observed. Since the title does not check the result,
an allocation without room panics, naming the part and what is given out; so does one before the
heap is made. Allocations are taken in order and never reused: freeing is not implemented yet.

That flags 2 is the non-cached part is seen in the title: the non-cached part it asks for is
exactly its flags-2 allocation plus 0x4000.

Source: observed: the title disassembled at +0x43a6110..+0x43a6130 and +0x43aecf2..+0x43aed7f,
its run past the call under `tempo run`. Public:
https://docs.xbox.com/reference/audio/apu/functions/apualloc (read 2026-12-07): the parameters, the
two flags by name, the alignment (a power of 2, 4 or more) and the arguments refused. That the
cached flag's value is 1: pending.
Used by: `tempo_hle::acphal::{ApuAlloc, ApuCreateHeap}`.

## The title connects to the audio processor and registers for its messages

After its buffers, code at +0x43aed91..+0x43aee33 calls the import `AcpHal!AcpHalCreate` with the
address of a global (+0x9ae98b8), then calls the object's table entry 0 with 0x1000 and 0x1000,
then entry 2 with 2, 0xf0f0f0f0, 0xffffffff, the address of a u32 of 0xc0 and 0; a negative
HRESULT from either goes to its failure path.

The object is not IUnknown: its six entries are Connect, Disconnect, SubmitCommand, PopMessage,
GetNumMessages and Release. `Connect(commands, messages)` must come first; no commands is
`E_INVALIDARG`, a second connection the processor's facility error 9 (0x8AC80009). `SubmitCommand(
type, id, audio frame, data, notification)` sends a command (types 1 to 27; 2 registers for the
messages in the data's mask; the frame is the audio frame it runs at, and the title passes
0xffffffff, which `hle`, doing every command at once, does not read) whose notification, a
processor address of a u32, is set non-zero when it is done; before `Connect` it fails with error 10 (0x8AC8000A), a type
out of range with `E_INVALIDARG`.

Audio is not played (architecture decision 7). `hle` keeps the connection's sizes but makes no
queue; a command is done at once, doing nothing, and its notification set to 1. No message is ever
sent. The other entries trap by name until the title calls them.

Source: observed: the title disassembled at +0x43aed91..+0x43aee47, its run past both calls under
`tempo run` (4096 commands, 4096 messages). Public (read 2026-12-07):
https://docs.xbox.com/reference/audio/acphal/functions/acphalcreate,
https://docs.xbox.com/reference/audio/acphal/interfaces/IAcpHal/iacphal (the object's methods, listed
alphabetically), .../IAcpHal/methods/iacphal_connect, .../IAcpHal/methods/iacphal_submitcommand (the
arguments, the notification, the error codes by name) and
https://docs.xbox.com/reference/audio/acphal/enums/acp_command_type (27 types from 1, the second
registering for messages). Observed: entries 0 and 2 take Connect's and SubmitCommand's arguments.
Pending: the order of the other entries, and the values of the errors for a second connection and
for a command before it (0x8AC80009, 0x8AC8000A).
Used by: `tempo_hle::acphal::{AcpHalCreate, Connect, SubmitCommand}`.

## The title connects a stream decoder for 256 streams

Then the function at +0x43aee50 calls the import `xapu!XApuConnect` with the addresses of three
globals: its parameters (+0x9ae9890), where the results go (+0x9ae98a8) and where the client's
handle goes (+0x9ae8960); it returns whether the HRESULT is not negative. In our run the parameters
were process 1, 256 streams, 2 commands for each, 0x104000 bytes and options 0x1.

A client of the processor's stream decoder connects for one kind of processing (1 decodes Opus
streams; 2 decodes and converts their rate; 3 converts PCM) with at most 500 streams, 1 to 16
commands queued for each, the length of the memory its streams' data needs, an output length in
frames (0 for process 1; 256, 480, 512, 960 or 1024 otherwise) and options (1 no FIFO ordering of
results, 2 and 4 deinterleaved input and output, 8 an event set when results are ready). The
parameters are six u32 and the results a data address (16-byte aligned) and the event, both packed
to 1 byte. Bounds refused are `E_INVALIDARG`.

`hle` commits the data's length of host memory and makes the event when asked; the client's
commands are below.

Source: observed: the title disassembled at +0x43aee50..+0x43aee77, the parameters logged under
`tempo run`. Public (read 2026-12-07): https://docs.xbox.com/reference/audio/xapu/functions/xapuconnect,
https://docs.xbox.com/reference/audio/xapu/structs/xapuconnectinputparameters,
.../structs/xapuconnectoutputparameters, .../enums/xapuprocesstype, .../enums/xapuconnectoptions
(all under https://docs.xbox.com/reference/audio/xapu/): the fields, their bounds and the options.
Both structures lay out the same packed or not.
Used by: `tempo_hle::xapu::{XApuConnect, ConnectInput, ConnectOutput}`.

## The title polls the stream decoder client for results

The function at +0x4eaa840 calls the import `xapu!XApuGetResultCount` with the client's handle (the
global at +0x9ae8960) and null, and goes on only when the u32 it returns is not 0: then it calls
the import at +0x5f40120 with the handle and a local of 0x40 bytes once for each, reading the u32 at
offsets 0 and 4 of the local.

A client's results answer the commands enqueued on it; the call returns how many are ready and,
through its second argument when given, how many the client has had since it connected.

Source: observed: the title disassembled at +0x4eaa840..+0x4eaa8ce, the trap in the run's log
(`xapu!XApuGetResultCount, called from <exe>+0x4eaa870`). Public:
https://docs.xbox.com/reference/audio/xapu/functions/xapugetresultcount (read 2026-12-07).
Used by: `tempo_hle::xapu::XApuGetResultCount`.

## The title connects a signal processor client with memory from XMemAlloc

The function at +0x5b52600 calls the import `chad!XDspConnectWithMaximumStreamLimit` with six
arguments: the 0x60000 bytes the title took with `xmem!XMemAlloc` (docs/notes/hle-memory.md; the
address at `[rcx+0x490]`, the length at `[rcx+0x498]`), the u32 at +0x9aea50c, 0x80, 1 and the
address `rcx+0x488` for the client's handle; it returns whether the HRESULT is 0. In our run the u32
was 30.

A client of the processor's signal processor connects with memory of the title's that its streams'
commands read and write (16-byte aligned, at least 64 KiB, its length in bytes), the overall
length in seconds of the impulse responses its convolution streams will use at once, the most
streams active at once and the most channels in a stream (1 or 2). Arguments refused are
`E_INVALIDARG`; `hle` then writes a null handle.

`hle` keeps what the client connected with; activating streams traps by name until the title does.

Source: observed: the title disassembled at +0x5b52600..+0x5b5263c, the trap in the run's log
(`chad!XDspConnectWithMaximumStreamLimit, called from <exe>+0x5b52633`). Public:
https://docs.xbox.com/reference/audio/xdspaudio/functions/xdspconnectwithmaximumstreamlimit (read
2026-12-07).
Used by: `tempo_hle::xdsp::XDspConnectWithMaximumStreamLimit`.

## After A the title enqueues commands on its stream decoder and dequeues their results

Right after A on the first screen the title calls the import `xapu!XApuEnqueueCommand` from
+0x4ee997d. The client is the handle above. The first command was type 1 (activate) on stream 0,
sequence 0, options 0, logged by a local stub. In the oracle the title makes about 440 enqueues and
as many dequeues from A on (the import counts of `local/observe-imports`).

The polling loop of the section above passes a local of 80 bytes, zeroed, to the import at
+0x5f40120 (`XApuDequeueResult`) once for each ready result. A negative HRESULT skips the result.
Otherwise it reads the command's type (+0) and stream (+4), keeps a state per stream (u32 at
+0x330 of a 12-byte entry), and on a process result (type 3) stores the u32 at +0x34 (the output's
length) in the entry.

A command begins with its id (24 bytes, packed: type, stream index, sequence, options, a 64-bit
context of the caller's). The types are:
- 1, activate: 56 bytes, with the channel count (1 or 2) at +24;
- 2, deactivate;
- 3, process: 64 bytes. At +24 the pitch ramp and target, at +32 the first output frame, at +36
  a frame count (0xffffffff: all), at +40 the input's length, at +44 the input's address, at +52
  the most output bytes, at +56 the output's address. Input and output are inside the client's
  memory;
- 5, reset.

Enqueueing gives back the client's total of commands taken (when asked) and fails with the
decoder's errors (facility 0xAC8):
- 0x8AC81000, the stream's queue is full (the client's queue length of commands whose results are
  not dequeued);
- 0x8AC81002, a type out of range;
- 0x8AC81003, a stream index past the client's streams;
- 0x8AC81005, activating an active stream.

A result is 80 bytes, packed:
- the command's id;
- the engine's state (+24) and state data (+28);
- the execution time (+36);
- the command's HRESULT (+44);
- the output's frames (+48), length (+52) and address (+56);
- the pitch (+64);
- the input's length (+68) and address (+72).

Dequeueing takes the oldest result, or fails with 0x8AC81001 when none is ready. With the option
1 a command sets the client's event when its result is ready. A process command of an Opus decoding
client decodes one packet, and its output is 32-bit floats per channel.

Audio is not played (architecture decision 7). `hle` does each command as it is enqueued, and its
result is ready at once with S_OK. A process command gives silence the length of its packet: the
packet's frames past the first frame asked for, at most the count asked for, as zeros, and their
frames and bytes in the result. A packet's frames come from its first byte: the configuration
(bits 3 to 7) gives the duration of a frame, and the last two bits give one frame, two, or the
count in the low six bits of the second byte. At 48 kHz the durations are:
- SILK, configurations 0 to 11: 10, 20, 40 or 60 ms;
- hybrid, 12 to 15: 10 or 20 ms;
- CELT, 16 to 31: 2.5, 5, 10 or 20 ms.

Processing other than Opus decoding, a process command on a stream not active, and a packet whose
silence does not fit the output all panic.

Source: observed — the trap at +0x4ee997d, the first command logged by a local stub
(`local/phase6/survey-hacks.patch`), the loop at +0x4eaa840..+0x4eaa92f disassembled, the import
counts of `local/observe-imports` in the oracle (2026-12-06). Public — the commands, results,
types, options and error codes (read 2026-12-07), under https://docs.xbox.com/reference/audio/xapu/:
functions/xapuenqueuecommand, functions/xapudequeueresult, structs/xapucommandid,
enums/xapucommandtype, enums/xapucommandoptions, structs/xapudecodeconvertactivatecommand,
structs/xapudecodeconvertcommand, structs/xapuresult, enums/xapuerrors; enums/xapuprocesstype for
the Opus packet durations. That the structures are packed to 1 byte, which leaves the 64-bit fields of
the result and the process command's addresses unaligned: observed — the title's result local is 80
bytes and its output length is read at +0x34, and the input and output of every process command
the title enqueued under `tempo run`, read at +44 and +56, lay inside the client's memory (which
`hle` checks). The Opus packet's first byte, RFC 6716 section 3.1,
https://www.rfc-editor.org/rfc/rfc6716#section-3.1.
Used by: `tempo_hle::xapu::{XApuEnqueueCommand, XApuDequeueResult, XApuGetResultCount, opus_frames}`.

## Later the title activates and deactivates six signal processor streams

In the oracle the title calls `chad!XDspActivate` and `chad!XDspDeactivate` six times each, at
about 37 s (around the loading screen), and never `XDspSubmitCommand` before it (the import counts of
`local/observe-imports`).

A stream is activated on a client with a 28-byte description, packed: processing type (1
convolution, 2 forward and 3 inverse Fourier transform), options, frames per block, channels,
impulse response length in floats, and the impulse response's address. The call gives the stream's
status and handle. The status is 16 bytes: the last command sequence submitted and processed, the
first one that failed, and its HRESULT. More streams than the client's most active ones is
0x8AC810A2 (no device resources). Deactivating gives the stream's place back.

`hle` checks the type and the channels (up to the client's), counts the active streams, and gives a
status of zeros (nothing submitted). The handle and the status are freed on deactivation. A
stream's commands trap by name until the title sends them.

Source: observed — the import counts of `local/observe-imports` in the oracle, 2026-12-06. Public
(read 2026-12-07), under https://docs.xbox.com/reference/audio/xdspaudio/: functions/xdspactivate,
functions/xdspdeactivate, structs/xdspactivationparameters, enums/xdspprocesstype,
structs/xdspstatus, enums/xdsperrors, and functions/xdspconnectwithmaximumstreamlimit for the
error past the most streams. That the description is packed to 28 bytes (not 32): pending, until
the title activates a stream under `tempo run`.
Used by: `tempo_hle::xdsp::{XDspActivate, XDspDeactivate}`.
