# Command line

How hle gives the title its command line and arguments.

## The title keeps argv[0] as a path and asks a file's attributes there

The function at +0x2216230 takes `argc` and `argv` and keeps `argv[0]` (or a default string when
`argc` is 0) in the global at +0x6845e28. While its frame loop runs, the title passes that global
to +0x28c8530, which converts it from UTF-8 and calls `GetFileAttributesExW` on it
(+0x28c8556). The executable imports `GetCommandLineA` from
`api-ms-win-core-processenvironment-l1-1-0` and `_configure_narrow_argv`, `__p___argc` and
`__p___argv` from `api-ms-win-crt-runtime-l1-1-0`; up to the first screen it calls the first
three times and the others once each (docs/notes/console-imports.md).

Served by the host, those describe our launcher: `argv[0]` was `tempo.exe`'s own path, on a drive
the title does not have, and the arguments after it were ours.

`GetCommandLineA` returns the process's command line. In a program with `main`, `__argc` and
`__argv` are set at startup by parsing the command line; `int* __p___argc(void)` and
`char*** __p___argv(void)` give their addresses and `errno_t _configure_narrow_argv(_crt_argv_mode)`
makes them (`corecrt_startup.h`, `stdlib.h`).

`hle` gives the title the command line of a title started with no arguments: its executable's path
as the title sees it, `G:\<file>` (docs/notes/hle-libraryloader.md), and that path as its only
argument.

Source: observed: the title disassembled at +0x2216230..+0x221625c, +0x5c8ed40..+0x5c8ed75 and
+0x28c8530..+0x28c856f, a `tempo run` panicking on `GetFileAttributesExW` of `tempo.exe`'s path
(the stack taken with cdb), the import census; public:
https://learn.microsoft.com/en-us/windows/win32/api/processenv/nf-processenv-getcommandlinea,
https://learn.microsoft.com/en-us/cpp/c-runtime-library/argc-argv-wargv,
https://learn.microsoft.com/en-us/cpp/c-runtime-library/internal-crt-globals-and-functions,
`ucrt/corecrt_startup.h` and `ucrt/stdlib.h` in the Windows SDK 10.0.26100.0.
Used by: `tempo_hle::commandline`.
