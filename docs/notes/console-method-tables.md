# Console method tables

The console's D3D12, DXGI and texture computer objects are called through a table of functions at
+0, one slot per method. `gpu` builds one table per interface; a slot it does not implement traps,
naming the method (docs/notes/console-imports.md). This note is what names a slot.

## The tables keep the PC's methods at the PC's positions as far as the title is seen to call them

Every slot `gpu` implements is one the title called: a slot is implemented when a run traps on it,
and its note records the call (the slot's offset and the arguments in their registers). Against
the PC's tables in the Windows SDK's `d3d12.h` and `dxgi.h`:

- Every object's slots 0 to 2 are `IUnknown`'s: the title releases objects through slot 2 and
  `gpu` counts their references there.
- Every D3D12 object's slots 3 to 6 are `ID3D12Object`'s: the title names pipelines and root
  signatures through slot 6 (+0x30) as the PC's `SetName`, and every D3D12 interface derives from
  `ID3D12Object` on the PC.
- Each interface then follows the PC's order up to the last slot the title calls before one it
  calls elsewhere than the PC's position:
  - the device: slots 7 to 41 (it calls `CreateCommandQueue` at 8 through
    `CreateCommandSignature` at 41, each with the PC's arguments), then a slot at 48 that is not
    the PC's;
  - the command list: slots 7 to 25 (`Close` at 9, the draws, dispatch and copies at 12 to 15,
    the pipeline state at 25), then `SetDescriptorHeaps` at 32 where the PC has it at 28;
  - the command allocator: slots 7 and 8 (`Reset` at 8); the descriptor heap: 7 to 10 (both heap
    starts, at 9 and 10); the fence: 7 and 8 (`GetCompletedValue`); the resource: 7 to 11 (`Map`,
    `Unmap`, `GetDesc`, `GetGPUVirtualAddress`);
  - the DXGI device and adapter: slots 0 to 7 (`GetAdapter` and `EnumOutputs` at 7, after
    `IDXGIObject`'s), the PC's whole `IDXGIDevice` and `IDXGIAdapter` tables.
- Past those runs, the title calls some of the PC's methods at other slots, with the PC's
  arguments: the queue's `Signal` at 16 and `GetTimestampFrequency` at 18 (the PC's 14 and 16);
  the list's root signature, root table, root constant and root view methods at 33 to 46 (the
  PC's plus 4), `IASetIndexBuffer` at 47, `IASetVertexBuffers` at 48, `OMSetRenderTargets` at 50,
  `ClearDepthStencilView` at 51, `ClearRenderTargetView` at 52, `RSSetShadingRate` at 126,
  `DispatchMesh` at 129 and `Barrier` at 146; the device's `CreatePipelineState` at 86, `GetResourceAllocationInfo2` at
  108 and `CreateCommittedResource3` at 127.

So a slot is named:

- with the PC's method, when it lies in one of the runs above or the title calls it with that
  method's arguments;
- with a name of ours, when the title calls it and the PC has no method that takes its
  arguments (the method's note says what the title passes and what `gpu` does);
- not at all otherwise: it traps as `Interface slot N`.

Each table is long enough for every slot the title has called; a call past its end would not
trap by name.

Source: public: `um/d3d12.h` and `shared/dxgi.h` in the Windows SDK 10.0.26100.0 (the PC's
tables, in C as `ID3D12DeviceVtbl` and the others). Observed: each implemented slot's call, in
the notes of its interface (d3d12-device.md, d3d12-command-lists.md, d3d12-queues.md,
d3d12-descriptors.md, d3d12-resources.md, d3d12-pipelines.md, d3d12-root-signatures.md,
d3d12-command-signatures.md, d3d12-queries.md, dxgi.md, xg-texture-layouts.md).
Used by: `tempo_gpu::object::names` and every table of `tempo_gpu`.
