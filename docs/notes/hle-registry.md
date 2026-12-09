# The registry

The title imports `ADVAPI32!RegOpenKeyW`, `RegQueryValueExW` and `RegCloseKey`. hle answers from a
registry of its own, holding only the keys below; the host's registry is never read.

## The title reads its device type from HKLM\Software\Microsoft\Windows NT\CurrentVersion\OEM, value ConsoleMode

Code linked into the executable calls `RegOpenKeyW(HKEY_LOCAL_MACHINE,
"Software\Microsoft\Windows NT\CurrentVersion\OEM")`, then `RegQueryValueExW(key, "ConsoleMode")`
into a 4-byte buffer, closes the key and maps the DWORD to a number:

| ConsoleMode | result |
|---|---|
| key or value missing | 1 |
| 0x60 | 6 |
| 0x64 | 7 |
| 0x68 | 8 |
| unknown values | 0 |

(0x10 to 0x58 give 2 to 5.) The results are `XSystemDeviceType` values: 1 `Pc`,
6 `XboxScarlettLockhart` (Xbox Series S), 7 `XboxScarlettAnaconda` (Xbox Series X),
8 `XboxScarlettDevkit`. So a missing key makes the title take itself for a PC, and 0x64 makes it an
Xbox Series X.

Source: observed — the RegOpenKeyW trap named its caller, `<exe>+0x55debb2`;
the RIP-relative loads before the call and before the query point at the UTF-16 strings above, and the
caller pushes `0xFFFFFFFF80000002` (HKEY_LOCAL_MACHINE) as the root. The table comes from stepping
the compare-and-branch sequence after the query (at +0x55dec03) for each input; a failed open branches
to `mov eax, 1` (+0x55dec76). Public, for the enum —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xsystem/enums/xsystemdevicetype
Used by: `tempo_hle::registry`.

## RegOpenKeyW returns the root itself for a null or empty subkey; the functions return a Win32 error code

`HKEY_LOCAL_MACHINE` is `(HKEY)(ULONG_PTR)((LONG)0x80000002)`, so `0xFFFFFFFF80000002` in a 64-bit
process. A missing key or value is `ERROR_FILE_NOT_FOUND` (2).

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regopenkeyw,
`winreg.h` in the Windows SDK (the `HKEY_LOCAL_MACHINE` definition)
Used by: `tempo_hle::registry::RegOpenKeyW`.

## RegQueryValueExW reports the size when there is no buffer, and ERROR_MORE_DATA (234) when the buffer is too small

`lpType` and `lpData` may be null; `lpcbData` may be null only when `lpData` is. On return
`*lpcbData` holds the value's size in bytes, whether or not it was copied. A DWORD value is type
`REG_DWORD` (4).

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regqueryvalueexw,
https://learn.microsoft.com/en-us/windows/win32/sysinfo/registry-value-types
Used by: `tempo_hle::registry::RegQueryValueExW`.
