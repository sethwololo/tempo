# The console's DXGI objects

## The title asks its device for IDXGIDevice, then the adapter, its first output and the output's mode list, to learn whether the display has a 120 Hz mode

A function at +0x2481ca0 calls the device's table entry at +0 (`QueryInterface`) on the device
in a global (+0x8759d00) with `rdx` = an IID in `.rdata` (+0x61ece88,
{54EC77FA-1377-44E6-8C32-88FD5F44C84C}, `IID_IDXGIDevice` in the Windows SDK's `dxgi.h`) and
`r8` = a local for the result. Each HRESULT goes to a function at +0x4e9b660, and a negative one
releases what was obtained so far and returns. Then:

1. the DXGI device's entry at +0x38 (slot 7, `GetAdapter`) with a local for the adapter;
2. the adapter's entry at +0x38 (slot 7, `EnumOutputs`) with `edx` = 0 and a local for the output;
3. the output's entry at +0xa8 (slot 21) twice, with `edx` = 0, `r8` = 0, `r9` = a 32-bit count
   and on the stack first null (the count is read back), then a stack buffer of `count * 0x20`
   bytes; the second HRESULT is checked;
4. it walks the buffer in steps of 0x20 bytes and sets a byte (+0x760e660, cleared at the start)
   if any entry holds 0x78 (120) at +8;
5. it stores a rational into a global (+0xa9438d4, one u64): 120/1 (`0x1_0000_0078`) if that
   byte is set, else 60/1 (`0x1_0000_003c`), and releases the output, the adapter and the DXGI
   device through their entries at +0x10.

The entry at +0xa8 is called like `GetDisplayModeList(EnumFormat, Flags, pNumModes, pDesc)` with format 0
(`DXGI_FORMAT_UNKNOWN`) and flags 0: "Set pDesc to NULL so that pNumModes returns the number of
display modes ...; otherwise, pNumModes returns the number of display modes returned in pDesc".
Each entry is 0x20 bytes, four more than a `DXGI_MODE_DESC` (`Width`, `Height`, then
`DXGI_RATIONAL RefreshRate`, numerator first): +8 is the refresh rate's numerator. The console
output's table differs from the PC's here: on the PC, slot 21 of `IDXGIOutput1` is
`GetDisplaySurfaceData1`.

Darner's notes on the title agree: the display's rate is 60, or 120 if the output's mode list has a
120 Hz mode, and the title derives its frame interval from it; at 30 and 60 frames per second the
interval is the same with either display (33,333 us in the menus).

Source: observed: the title disassembled at +0x2481ca0..+0x2481e72, the IID read from the file,
the trap at the first call (`ID3D12Device::QueryInterface, called from <exe>+0x2481cd5`);
Darner's `crates/darner-loader/src/frame_rate.rs` (its notes on the title, facts only); public:
https://learn.microsoft.com/en-us/windows/win32/api/unknwn/nf-unknwn-iunknown-queryinterface(refiid_void),
https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgidevice-getadapter,
https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiadapter-enumoutputs,
https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgioutput-getdisplaymodelist,
https://learn.microsoft.com/en-us/previous-versions/windows/desktop/legacy/bb173064(v=vs.85)
(`DXGI_MODE_DESC`), the Windows SDK's `shared/dxgi.h`.
Used by: `tempo_gpu::device::QueryInterface`, `tempo_gpu::dxgi`, which report one display mode at
60 Hz: the rate a console shows the menus at, which keeps the title's frame interval independent of
the host's monitor.
