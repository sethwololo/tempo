# Static TLS

## The TLS directory gives the template, the index slot and the callbacks

In PE32+ the TLS directory holds `StartAddressOfRawData`, `EndAddressOfRawData`, `AddressOfIndex`,
`AddressOfCallBacks` (all VAs, so covered by base relocations), then `SizeOfZeroFill` and
`Characteristics` (u32 each): 40 bytes. Each thread's block is a copy of the raw data followed by
`SizeOfZeroFill` zero bytes. The callbacks array ends with a null entry; each callback has the
signature of a DLL entry point, `(module, reason, reserved)`, reason 1 for process attach, 2 for
thread attach, 3 for thread detach.

Source: public — https://learn.microsoft.com/en-us/windows/win32/debug/pe-format ("The .tls Section",
"TLS Callback Functions").
Used by: `tempo_loader::tls`, the test titles.

## On x64, gs:[0x58] holds the thread's TLS array, indexed by the module's TLS index

Compiled code reads the array pointer with `mov r64, gs:[0x58]`, then the block with
`mov r64, [array + index*8]`.

Source: observed — the title's `.text` has 53,246 instructions `65 (48|4C) 8B /r 25 58 00 00 00`
(`mov r64, gs:[0x58]`); see the next fact for what follows them. Also our probe below, which reads
its own block that way.
Used by: `tempo_loader::tls`.

## The title's code assumes its TLS index is 0 at 16,736 sites

Of the 53,246 loads above, 36,510 have a RIP-relative load of the title's `_tls_index` (the
directory's `AddressOfIndex`) within 24 bytes; the other 16,736 dereference the array directly, as
`mov rax, gs:[0x58]` / `mov rax, [rax]` / `mov rcx, [rax+disp]`: they read slot 0. So the title's
block must be in slot 0 of every thread that runs title code, and its `_tls_index` must be 0.

Source: observed — a scan of the title's `.text` for the load pattern, classifying each site by
whether a `8B /r` with mod=00 rm=101 (RIP-relative) whose target is `AddressOfIndex` occurs in the
24 bytes around it (method kept in `local/`).
Used by: `tempo_loader::tls`, the launcher (`apps/tempo/src/main.rs`).

## Slot 0 belongs to the executable, and the system copies its template from live memory

An executable's static TLS gets index 0. When the system creates a thread it copies the
executable's template from the image as it is in memory at that moment, not as it was at process
start, and at each thread attach it calls the callbacks the array holds at that moment.

Source: measured — Windows 11 Pro build 26300. A no_std, CRT-free probe executable defines its own
TLS directory (`_tls_used`) over a 64 KiB template in writable data and a writable 4-entry callback
array. At start the directory's index slot read 0. The probe then wrote `0x1122334455667788` to the
template's first qword and one callback into the array, and created two threads: each read
`0x1122334455667788` through `gs:[0x58]` slot 0 (the main thread still read the template's original
bytes), and the callback ran with reason 2 twice.
Used by: the launcher (`apps/tempo/src/main.rs`), `tempo_loader::SlotZero`.

## A DLL with static TLS loaded at run time gets a slot in every thread, and later threads copy its template from live memory; one without imports gets none

When `LoadLibrary` loads a DLL whose TLS directory is non-empty, the system gives it the next free
TLS index, writes it to the directory's `AddressOfIndex`, and gives every thread a block for it.
The threads that exist at that moment get a copy of the template as it is then; a thread created
later gets a copy of the template as it is in memory when it starts, as for the executable.

But a DLL built without the C runtime and with no imports at all got nothing: no index written
(the variable stayed 0), no new slot in the threads' arrays. The same DLL with one import from
`kernel32` got its slot.

Source: measured — Windows 11 Pro build 26300. A no_std, CRT-free DLL (`apps/tempo/src/bin/tempo-tls.rs`)
with a TLS directory over a 4 KiB template in writable data, loaded with `LoadLibraryExW` by a test
process whose own executable has static TLS: with no imports, `AddressOfIndex` read 0 and the
thread's TLS array had the same entries before and after; with an import of
`DisableThreadLibraryCalls`, the index was 2, the array gained entry 2, and after the process
wrote `0x1122334455667788` to the template's first qword a new thread read it through
`gs:[0x58]` entry 2, while the loading thread read 0. A DLL with `__declspec(thread)` built by MSVC
14.44 also gained an entry when loaded. The test
`the_carriers_slot_gives_later_threads_its_template_as_it_is_in_memory` (`apps/tempo/tests/run.rs`)
repeats the import case.
Used by: `tempo-tls` (the carrier), `tempo_loader::tls::{carrier, install_dll}`.

## The title's builder DLL has 8 bytes of TLS and no callbacks

`XboxBvhBuilder.dll`, which ships with the title, has a TLS directory: 8 bytes of raw data, no
zero fill, no callbacks, its `_tls_index` at +0xd76b4.

Source: observed — the DLL's TLS directory read from the file.
Used by: `tempo_loader::tls::install_dll` (a DLL with callbacks is refused, loudly).
