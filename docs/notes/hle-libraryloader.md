# The library loader API set

What the title calls from `api-ms-win-core-libraryloader-*`. hle implements these over the
loader's own modules, because the host's implementation does not know images it did not load.

## GetModuleHandleW/A with a null name gives the handle of the process's executable; a module's handle is its base

With a name, they give the handle of a module already loaded, matched by file name (the `.dll`
extension may be left out), or null with the last error set. A module's handle is the address it is
loaded at.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getmodulehandlew
Used by: `tempo_hle::libraryloader::{GetModuleHandleW, GetModuleHandleA}`, `tempo_loader::module_handle`.

## GetModuleHandleExW with GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS (4) takes the name as an address in the module

It writes the handle to its third argument and returns non-zero, or zero with the last error set.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getmodulehandleexw
Used by: `tempo_hle::libraryloader::GetModuleHandleExW`, `tempo_loader::module_containing`.

## GetModuleFileNameW/A truncate to the buffer, null-terminated, and then return its size with ERROR_INSUFFICIENT_BUFFER

When the path fits, they return its length without the terminator. A null module means the
executable.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getmodulefilenamew
Used by: `tempo_hle::libraryloader::{GetModuleFileNameW, GetModuleFileNameA, copy_out}`.

## GetProcAddress takes an ordinal in the low word of the name, when the high word is zero

It returns null with the last error set when the module does not export the name.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getprocaddress
Used by: `tempo_hle::libraryloader::GetProcAddress`, `tempo_loader::proc_address`.

## LoadLibrary(Ex)W/A load a module and its dependencies, running their entry points for process attach

They return the module's handle; for a module already loaded, the same handle. FreeLibrary
decrements a reference count; the module is unloaded at zero (tempo never unloads).

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw,
https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-freelibrary
Used by: `tempo_hle::libraryloader::{LoadLibraryExW, LoadLibraryExA, LoadLibraryW, LoadLibraryA, FreeLibrary}`,
`tempo_loader::load_library`.

## DisableThreadLibraryCalls stops a DLL's entry point being called for thread attach and detach

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-disablethreadlibrarycalls
Used by: `tempo_hle::libraryloader::DisableThreadLibraryCalls`, `tempo_loader::disable_thread_calls`.
