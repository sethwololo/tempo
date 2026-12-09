# The title's imports

## The title's main executable imports 587 functions from 68 DLLs

Most are Windows API sets and the C/C++ runtime (`api-ms-win-core-*`, `api-ms-win-crt-*`,
`MSVCP140`, `VCRUNTIME140`). The console-specific DLLs and how many functions it takes from each:
`d3d12_xs` 3, `xmem` 12, `xg_xs` 2, `AcpHal` 9, `xapu` 5, `chad` 5, `GameInput` 1 (by ordinal),
`XCRDAPI` 1, and `XboxBvhBuilder` 7 (C++ methods; this DLL ships with the title).

Among the names: `xmem!XMemAlloc`, `d3d12_xs!D3D12XboxCreateDevice`, `xapu!XApuConnect`,
`chad!XDspSubmitCommand`. The test title (`apps/tempo/src/bin/test-title.rs`) imports these four and
nothing else, without relying on their parameters or behaviour.

Source: observed — `tempo imports <title executable>` (reads the import directory, see
[pe-loading.md](pe-loading.md)) prints one `dll!function` per line; the full list stays in
`local/imports/`.
Used by: the test title; the phase 0 exit check.

## The title imports network APIs: sockets, HTTP and an HTTP client library

`WS2_32` (25 functions), `WINHTTP` (15) and `libHttpClient.GDK` (38, ships with the title). These are
never passed through to the host: tempo makes no network request on the title's behalf (see
[architecture.md](../architecture.md), principle 6).

Source: observed — same `tempo imports` run.
Used by: the rule that network imports are implemented as offline.

## The title ships its own C/C++ runtime and a few libraries next to its executable

Its folder holds `msvcp140*.dll`, `vcruntime140*.dll`, `concrt140.dll`, `vccorlib140.dll`,
`vcomp140.dll`, `Bink2Scarlett.dll`, `XboxBvhBuilder.dll`, `amd_fidelityfx_loader_xbox.dll`,
`amd_fidelityfx_upscaler_xbox.dll`, `libHttpClient.GDK.dll` and `XCurl.dll`. Their imports are API sets
(`api-ms-win-core-*`, `api-ms-win-crt-*`), each other, and a few console DLLs (`d3d12_xs`, `xmem`,
`XAudio2_9`); `libHttpClient.GDK` and `XCurl` import `WINHTTP` and `CRYPT32`. Three have a TLS
directory: `XboxBvhBuilder`, `libHttpClient.GDK` and `amd_fidelityfx_upscaler_xbox`.

Source: observed — the folder's listing, `tempo imports` on each DLL, and the TLS data directory
(index 9) of each.
Used by: `tempo_loader::process` (which DLLs it maps), `tempo_hle::replaced_dll`.

## Up to the first screen the executable calls 223 of its 587 imports

Counted by where `tempo` resolves them (decision 8):

| from | called | imported |
|---|---|---|
| hle | 57 | 133 |
| hle, standing in for the HTTP client library (offline) | 3 | 38 |
| the host's API sets | 122 | 245 |
| the title's own DLLs (its C/C++ runtime) | 41 | 171 |

The hle ones by DLL (called / imported): ADVAPI32 3/3, AcpHal 4/9, GameInput 1/1, MFPlat 0/6,
MFReadWrite 0/1, WINHTTP 0/15, WS2_32 5/25, XCRDAPI 1/1, api-ms-win-core-file-l1-1-0 12/22,
api-ms-win-core-file-l2-1-0 0/1, api-ms-win-core-libraryloader-l1-2-0 5/8,
api-ms-win-core-libraryloader-l1-2-1 1/1, api-ms-win-core-memory-l1-1-0 1/3, bcrypt 3/3, chad 1/5,
d3d12_xs 3/3, the four ext-ms-win-rtcore-ntuser-* sets 7/7, xapu 2/5, xg_xs 2/2, xmem 6/12;
libHttpClient.GDK 3/38. Functions the title looks up with GetProcAddress (10 calls) are not counted.

Source: observed — Darner v2026.12.03.02-9 ran the title to the first screen (no input, 30 s, 1440p;
the window's capture was byte-identical to the reference screenshot) with a DLL of ours loaded into
its process: once every import slot of the executable held an address, before the title's entry
point ran, each slot was pointed at a thunk that counts the call and jumps on to what the slot held.
A call is counted when made through the slot; the first boot call `tempo` traps on
(`GetModuleHandleW`) was among them, so the patch came before the title's code ran.
Used by: the phase 1 exit (the list of imports called up to the first screen); planning phase 2.
