# Loading PE32+ images

## A PE32+ image is laid out by its optional header and section table

The fields the loader uses: `ImageBase` (preferred address), `SizeOfImage`, `SizeOfHeaders`,
`SectionAlignment`, `AddressOfEntryPoint` (an RVA) and `SizeOfStackReserve`. Each section header
gives its RVA, `VirtualSize`, `PointerToRawData`, `SizeOfRawData` and characteristics, where
`0x20000000` is execute, `0x40000000` read and `0x80000000` write. `VirtualSize` may be zero in
object-style output; the raw size is then the size in memory.

Source: public — https://learn.microsoft.com/en-us/windows/win32/debug/pe-format ("Optional Header
Windows-Specific Fields", "Section Table", "Section Flags").
Used by: `tempo_loader::Pe::parse`, `tempo_loader::load` (copy and protection per section).

## Imports are bound by writing each function's address into the import address table

Each import directory entry names a DLL and points at a lookup table and at the import address
table (IAT); in PE32+ both hold 8-byte entries, one per imported function, ending with a zero
entry. Bit 63 set means import by ordinal (low 16 bits); otherwise the low 31 bits are the RVA of a
hint/name entry. The loader writes the function's address into the matching IAT entry.

Source: public — https://learn.microsoft.com/en-us/windows/win32/debug/pe-format ("The .idata
Section").
Used by: `tempo_loader::Pe::parse` (through the `object` crate), `tempo_loader::load`.

## Base relocations of type DIR64 add the load delta to a 64-bit address

The `.reloc` data is a list of blocks, each a 4 KiB page RVA and a block size followed by 16-bit
entries: the high 4 bits are the type, the low 12 bits the offset in the page. Type 10 (`DIR64`)
means: add the difference between the actual and the preferred base to the 64-bit value there.
Type 0 (`ABSOLUTE`) is padding and is skipped.

Source: public — https://learn.microsoft.com/en-us/windows/win32/debug/pe-format ("The .reloc
Section", "Base Relocation Types").
Used by: `tempo_loader::Pe::parse`, `tempo_loader::load`.

## On entry to a called function, [rsp] holds the return address and the first two integer arguments are in rcx and rdx

Under the Windows x64 calling convention the caller passes the first integer arguments in RCX, RDX,
R8, R9, reserves 32 bytes of shadow space above the return address, and RSP is 16-byte aligned
before the `call`. A function reached by `jmp` from a thunk sees the same stack as if it had been
called directly.

Source: public — https://learn.microsoft.com/en-us/cpp/build/x64-calling-convention
Used by: `tempo_loader` trap thunks (`trap::encode`, `trap::trap`).

## Encodings used by the trap thunk

`48 8B 14 24` is `mov rdx, [rsp]`; `B9 imm32` is `mov ecx, imm32`; `48 B8 imm64` is
`mov rax, imm64`; `FF E0` is `jmp rax`; `CC` is `int3`; `0F 0B` is `ud2`.

Source: public — Intel 64 and IA-32 Architectures Software Developer's Manual, Volume 2 (MOV, JMP,
INT3, UD2); also checkable with any disassembler.
Used by: `tempo_loader` (`trap::encode`), the test title (`ud2`).

## Exports are found by name or ordinal, and may forward to another DLL

The export directory maps names to ordinals and ordinals to RVAs; an RVA that falls inside the
export directory itself is a forwarder string `dll.function` (or `dll.#ordinal`), resolved by
loading that DLL's export instead.

Source: public — https://learn.microsoft.com/en-us/windows/win32/debug/pe-format ("The .edata
Section", "Export Address Table").
Used by: `tempo_loader::Pe::parse` (through the `object` crate), `tempo_loader::process`.

## A DLL's entry point is called with reason 1 (process attach) before the executable's

`DllMain(module, reason, reserved)` receives `DLL_PROCESS_ATTACH` (1) once, after the DLL's own
imports are loaded and before the executable runs, `DLL_THREAD_ATTACH` (2) and `DLL_THREAD_DETACH`
(3) for each later thread, and returning FALSE from process attach fails the load.

Source: public — https://learn.microsoft.com/en-us/windows/win32/dlls/dllmain
Used by: `tempo_loader::run`.

## x64 code needs its .pdata registered to unwind

The exception directory (data directory 3, `.pdata`) is an array of 12-byte `RUNTIME_FUNCTION`
entries; for an image the system did not load, `RtlAddFunctionTable` registers it so exceptions
and stack walks unwind through its code.

Source: public — https://learn.microsoft.com/en-us/cpp/build/exception-handling-x64 and
https://learn.microsoft.com/en-us/windows/win32/api/winnt/nf-winnt-rtladdfunctiontable
Used by: `tempo_loader::map::finish`.

## API sets load from the system with LoadLibraryExW

An API set name (`api-ms-win-core-synch-l1-2-0.dll`) resolves to the host DLL that implements
it when loaded with `LoadLibraryExW`; `LOAD_LIBRARY_SEARCH_SYSTEM32` keeps the search to the system
directory, so nothing from the title's folder is picked up by the host.

Source: public — https://learn.microsoft.com/en-us/windows/win32/apiindex/windows-apisets and
https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw
Used by: `tempo_loader::process`.

## The title's window and message imports are seven user32 functions the host's API sets serve

The title imports from four `ext-ms-*` API sets, and only these functions:
`ext-ms-win-rtcore-ntuser-window-ansi-l1-1-0` RegisterClassExA, CreateWindowExA, DefWindowProcA;
`ext-ms-win-rtcore-ntuser-window-l1-1-0` ShowWindow; `ext-ms-win-rtcore-ntuser-message-ansi-l1-1-0`
PeekMessageA, DispatchMessageA; `ext-ms-win-rtcore-ntuser-message-l1-1-0` TranslateMessage. On the
host each set loads with `LoadLibraryExW(…, LOAD_LIBRARY_SEARCH_SYSTEM32)` as `user32.dll`, which
exports all seven.

Source: observed — the title's import table (`tempo imports`); the sets loaded on Windows 11
10.0.26300 and each function looked up with `GetProcAddress`.
Used by: `tempo_loader::process::host_dll`.
