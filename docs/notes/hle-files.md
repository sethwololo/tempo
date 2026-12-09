# Files and drives

## The console's drives: G: is the title's installed data, read only; T: is temporary; D: is scratch

On Xbox Series consoles the installed game data of the running title is mapped to drive G, read
only within the game's view in packaged builds. Temporary local storage is drive T (2 GB, kept
while the title runs, across suspend and resume; deleted some time after it ends). The developer
scratch partition is drive D, for development only. Persistent local storage and mounted
downloadable content have no fixed letter: their paths come from `XPersistentLocalStorageGetPath`
and `XPackageGetMountPath`.

Source: public — https://learn.microsoft.com/en-us/gaming/gdk/docs/features/console/storage/local-storage
(the table of storage types and the sections "Temporary local storage", "Installed game data" and
"Developer scratch partition").

The scratch partition "is local storage for use during development only". The title still looks
there: it lists `D:\decorations\presets\*`.

Source (the listing): observed — the panic of a `tempo run` of the title before drive D had a
folder.
Used by: `tempo_hle::files` (drive G; drive T, a writable host folder emptied when the run first
uses it; drive D, a writable host folder kept between runs, as a development console's scratch is,
empty unless someone puts files there), `tempo_hle::libraryloader` (module paths `G:\<file>`).

## A path under one of the title's own mount names is not a file: its attributes are ERROR_INVALID_NAME

Loading the story, after opening the archive of one of its packs (`G:\pack\<pack>\<pack>.<ext>`, a
pack with no loose `data` folder beside its archive, unlike others), the title asks
`GetFileAttributesW("<pack>:\<folder>\<file>")`: a path under the name it mounts the archive as,
with no drive letter. Windows answers `INVALID_FILE_ATTRIBUTES` with
`ERROR_INVALID_NAME` (123) for that path. larp (CNF) passes a path that is not on one of its
drives to the host unchanged, so under it the title gets that answer.

`hle` answers the same for `GetFileAttributesW` and `GetFileAttributesExW` of a path whose part
before its first `:` is not one letter, or that has no `:`. Any other function given such a path
still panics, until the title is seen doing it.

Source: observed: the title's call in `hle`'s log and its stack (`GetFileAttributesW`) in a `tempo
run` that loads the story; `GetFileAttributesW` of that path on Windows 11 from a folder without
it (`INVALID_FILE_ATTRIBUTES`, error 123); larp's `crates/larp-hle/src/modules/files.rs`
(`translate` gives no host path for a path off its drives, and `wide` then passes the title's
path to the host as it is).
Used by: `tempo_hle::files::{GetFileAttributesW, GetFileAttributesExW}`.

## Persistent local storage is the root of drive R

For Xbox devices, `XPersistentLocalStorageGetPath` gives "a folder mounted to the root of a
drive", whose space the game's `MicrosoftGame.config` provisions (`<PersistentLocalStorage>`,
`<SizeMB>`), always present while the game runs. The letter is inferred: the remote console tools
name a drive of the title's view by its letter after an `x` (`xd:\` for the scratch drive D,
`xg:\` for the game's drive G), and the same page copies files to and from persistent local storage
through `xr:\`. The title keeps the path in a buffer of 0x100 bytes and creates `settings\`,
`cloudpers\` and `cloudcache\` under it.

`XPersistentLocalStorageGetPath(size_t pathSize, char* path, size_t* pathUsed)`: on Xbox a buffer
smaller than the path fails with E_FAIL. The public sample copies `pathUsed` characters of the
buffer as the whole string, so the count includes the terminator; the title does not read it.

Source: public — https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpersistentlocalstorage/functions/xpersistentlocalstoragegetpath,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpersistentlocalstorage/functions/xpersistentlocalstoragegetpathsize,
https://learn.microsoft.com/en-us/gaming/gdk/docs/features/console/storage/local-storage
("Persistent Local Storage", "Accessing game data with the remote console tools"); observed — the
title's call (+0x28d0e00) and `tempo run` (hle's log of the directories it creates).
Used by: `tempo_hle::files` (drive R), `tempo_hle::xgameruntime::storage`.

## The title reads unaligned from files it opens unbuffered

The title opens its archives on `G:` with `CreateFileW` flags 0x20000000,
`FILE_FLAG_NO_BUFFERING`, and no `FILE_FLAG_OVERLAPPED`. On the first it opens it then reads 0xd50 bytes at offset 0x22b0 into a buffer at an address ending in
0x2b0. On Windows an unbuffered handle needs offsets and sizes that are whole multiples of the
volume's sector size and sector-aligned buffers; the host refuses that read with
`ERROR_INVALID_PARAMETER` (87), a failure the title does not ask for by its flags alone.

`hle` opens every file without `FILE_FLAG_NO_BUFFERING`: the host's cache gives the same bytes and
takes any offset, size and buffer. The title's other flags pass as they are.

Source: observed — `tempo run` with the reads logged (handle, offset, size, buffer, result and
error) and the open's flags. Public — https://learn.microsoft.com/en-us/windows/win32/fileio/file-buffering
(alignment and file access requirements).
Used by: `tempo_hle::files::CreateFileW`.
