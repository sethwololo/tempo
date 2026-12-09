# HTTP

How hle stands in for the HTTP client library the title ships, `libHttpClient.GDK`, offline
(architecture principle 6).

## The title starts libHttpClient with no arguments, and asks its trace level

Up to the first screen the title calls three of the library's 38 imports, once each:
`HCInitialize`, `HCSettingsGetTraceLevel` and `HCTraceSetEtwEnabled` (docs/notes/console-imports.md).
It calls `HCInitialize` with null at +0x55f6445 and goes on when the result is not negative.

`HRESULT HCInitialize(HCInitArgs* args)` initializes the library; `args` is the JavaVM on Android
and null elsewhere; initialization is reference counted, each call balanced by `HCCleanup` or
`HCCleanupAsync`. `HRESULT HCSettingsGetTraceLevel(HCTraceLevel* traceLevel)` gives the trace level
(a `uint32_t` enum, `Off` 0), returning S_OK, E_INVALIDARG or E_FAIL. `void
HCTraceSetEtwEnabled(bool enabled)` turns tracing to ETW on or off.

Offline, `hle` initializes nothing and counts the calls, traces nothing (`Off`), and ignores ETW.

Source: observed — the import census of docs/notes/console-imports.md and the title disassembled at
+0x55f6434..+0x55f644c. Public — `httpClient/httpClient.h`, `httpClient/trace.h` and
`httpClient/types_generic.h` in the PC GDK (identical in the console's), and the library's MIT
sources, https://github.com/microsoft/libHttpClient.
Used by: `tempo_hle::httpclient`.
