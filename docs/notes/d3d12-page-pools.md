# Page pools

## The title registers its 6236 MiB of 64 KiB physical pages with the device as one pool

After allocating 99776 physical pages of 64 KiB and reserving 0x185c00000 bytes (99776 x 64 KiB)
of address space for them with `XMemVirtualAlloc` (docs/notes/hle-memory.md), the title, in a
function around +0x1e6c248, stores the reservation's address at +0x71bfaa8, maps the pages there
(`XMemMapPhysicalPages`, through its import at +0x6793a40), and calls the device's table entry at
+0x250 (slot 74) with (device, that address, the page count, a pointer to +0x71bfcc8). It reads the result's sign. In our run: address 0x2ab50a00000 (the
reservation), 99776 pages.

The handle written at +0x71bfcc8 is the pool's only name the title keeps; ours is the pool's
index plus one, never null.

Source: observed: the title disassembled at +0x1e6c248..+0x1e6c2c3, the call logged by
`tempo run`.
Used by: `tempo_gpu::pool::{RegisterPageRange, PAGE}`.
