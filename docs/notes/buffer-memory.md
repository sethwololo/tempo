# The title's buffers: their two addresses, and who takes which

A buffer object of the title keeps its memory twice: at +0x18 as the processor uses it, at +0x38 as the
card does (for a buffer bound as constants, +0x38 holds a view's record made from the address). On the
console the two are one address. Here a buffer in the streaming arena is read by the card in a piece of
the layer's (`tempo_gpu::pieces`), so they are apart, and the title's own functions must each take the
right one. This note has the facts that rests on.

## One function writes both addresses, and can be asked for the memory to use

One function (+0x6dc20, `Pieces::create`) makes every buffer, those placed in a streamed resource
included. It may be given a small block with a source, its size, and the memory to
make the buffer over; without the last it allocates, and never from the arena. It reads nothing else of
that block. It writes the memory given to +0x18 and derives the rest from it: the resource object, the
constant view, +0x38. So a buffer made over the piece's address is right in all of it but +0x18, which
is put back once the function returns.

Source: observed — the title disassembled at the functions named in `crates/tempo-game/src/hooks.rs`
(`Pieces`), and the runs below.
Used by: `apps/tempo/src/pieces.rs` `create`.

## Some of the title's code takes the processor's address for the card's

Thirteen places give +0x18 to the setter of a root view and three to a ray-tracing geometry: the same
bytes on the console, not here. Each is one load, of the same length whichever of the two fields it
names. One place goes the other way: the lock of a buffer with no resource object gives the processor
+0x38.

The compute graph makes a buffer the card writes over the memory of another's; it reads three things of
what it is given: the buffer, its size, and the buffer's +0x18.

Source: observed — as above.
Used by: `tempo_game::hooks::Pieces::loads`, `apps/tempo/src/pieces.rs` `uav_alias`.

## The engine keeps the size of a root view beside its address

A root view is bound by its address alone. The engine's two setters store the size next to it, in the
context: addresses from +0xda40 for draws and +0xdac0 for dispatches, sizes from +0xda60 and +0xdae0,
eight bytes each. Only the first of each is ever set. Three functions read the addresses, to bind them,
and all three come to the layer first (native-renderer.md), so the size is read there.

Source: observed — as above: every place in the title's code that names one of those offsets.
Used by: `tempo_render::engine::bindings`, `tempo_gpu::rootsize`.

## The title's functions do what the versions of them did

Until 2026-12-28 the layer had its own version of six of these functions, written from the title's code.
Before they went, the title's functions ran for real, and what each left in the title's memory was
compared with what the old version would have left.

| What ran | Times | Different |
|---|---|---|
| a buffer made over memory of the arena | 458,161 | 0 |
| a buffer made over other memory, or its own | 29,996 | 0 |
| a constant view's record | 9,815 | 0 |
| a resource object's address | 20,673 | 0 |
| a buffer or a texture locked | 578,149 | 0 |
| a root view set | 31.2 million | 0 |
| a buffer made over another's memory | 15 | 0 |
| a ray-tracing geometry over pieces | 2,125,907 | 0 |

No buffer with a piece was locked in these scenes.

Source: measured 2026-12-28 — three of the benchmark's scenes in one run, 3840x2160 with the title's own
upscaler.
