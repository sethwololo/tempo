# A frame kept whole, and replayed outside the game

With PIX's capture library in the process (`TEMPO_PIX=1`, `crates/tempo-gpu/src/pix.rs`) the layer
asks it for one frame: the host's D3D12 calls from one present to the next, with every object and
byte they read. The file replays with no game: in PIX, or by `pixtool` with no window. This note
holds how the frame is asked for, what the library refuses of the layer as it otherwise runs, and
what the replay gives. The runs are `rs77` to `rs83` of `local/`, 2026-12-20, on one machine (Ryzen
7 9800X3D, RTX 4090, Windows 11, PIX 2612.02), 3840x2160, the title's own upscaler, the game
standing in a street.

## The library takes a frame on the program's word

`WinPixGpuCapturer.dll` exports `CaptureNextFrame(path, frames)`, which Microsoft's header calls as
`PIXGpuCaptureNextFrames`: it writes the frames that follow the next present to the file at `path`
and returns an `HRESULT`. The header finds it by name in the loaded library, and so does the layer.

Source: public:
https://github.com/microsoft/PixEvents/blob/main/include/pix3_win.h (`PIXGpuCaptureNextFrames`,
which calls the export `CaptureNextFrame` of the loaded `WinPixGpuCapturer.dll`),
https://devblogs.microsoft.com/pix/programmatic-capture/ ("This API enqueues a Present-to-Present
GPU capture that will begin next time a qualifying Present() call is made").
Used by: `tempo_gpu::pix::{load, present}`: with `TEMPO_CAPTURE=<folder>` too, a file named `pix`
in the folder is taken at a present, and the frame after it is written to `frame-<n>.wpix` there.

## What the library refuses of the layer, and what the layer does with it in the process

- **Reserved buffers of acceleration structures.** At the making of ray tracing's structure memory
  the library said "PIX doesn't support reserved acceleration structure resources"; the frame then
  asked for stopped a submission for about 20 s, the host device was removed, and the file was not
  one `pixtool` opens (`rs77`). PIX's page on ray tracing says the same of where structures may
  lie: in committed or placed resources. With the library in the process the structure memory and
  the positions' pool are made whole (`crate::sparse`, as `TEMPO_RT_WHOLE` makes them).
- **Structure memory used again.** With the buffers whole, four captures ended the process
  inside the first `ExecuteCommandLists` of the captured frame, after 2.5 to 2.9 GB of the file
  were written (`rs78` to `rs80`, `rs82`; with and without the line behind the title's queue
  calls). At a capture's start the library asks the card for the serialized size of every
  structure it saw built or copied, and makes heaps of that size to read them back; the places it
  stopped at were those heaps' making refused (three runs) and a size under the 56 bytes of a
  serialized structure's header (one). The layer places several structures in one buffer and
  hands a freed range to the next structure of any size, and the title's own allocator does the
  same inside its block: a structure built over the middle of an older one leaves, for the
  library, the older one standing at its start, and what the card answers for it is whatever its
  bytes now say. That the library keeps such a structure is inferred from the cure, not read in its
  documentation. With the library in the process every structure has a buffer of its own, released
  with it (`rt::own_buffers`): a prebuilt structure's range is a slab of its size, and a structure
  the title builds or copies into its block goes the same way in place of into the block (an
  update is made where its source stands). The capture after that was whole (`rs83`). Giving only
  the prebuilt structures their own buffers was not enough (`rs82`).
- **A placed buffer of structures over another in one heap.** Once in the run the library said the
  layer was making "a placed acceleration structure buffer that overlaps with a non-placed
  acceleration structure buffer in the same heap": a piece of a heap of `crate::heaps` handed out
  again while the buffer that held it waits for the submissions in flight. The capture was whole
  all the same; nothing is done about it.

Source: observed (the runs above: the library's own lines in the log, its stack at each stop and
the calls made there; the cure); public: https://devblogs.microsoft.com/pix/directx-raytracing/
("your acceleration structures must be stored in committed or placed resources"); Microsoft's
DirectX Raytracing specification (`D3D12_SERIALIZED_RAYTRACING_ACCELERATION_STRUCTURE_HEADER`: a
32-byte driver identifier and three 64-bit fields).
Used by: `tempo_gpu::sparse::tier`, `tempo_gpu::rt::{own_buffers, Lease::take_once, placed}` and
the build and copy paths there.
`Known Issues and Restrictions` of PIX's ray-tracing page is where the quoted line stands.

## What a capture costs and what the replay gives (`rs83`)

- The file: 2.89 GB for one frame. Asking for it stopped the game for 29.6 s (one frame of 29,569
  ms); the game went on after it.
- With the library in the process and before the capture the street ran at 40 to 50 frames a
  second, and at 28 to 37 after it; without the library the same street holds the cap of 60
  ([paired-measurement.md](paired-measurement.md)). A run under the library is not a measure of the
  layer.
- `pixtool open-capture <file> save-event-list <csv> save-screenshot <png>` took 92 to 105 s, most
  of it the replay. The frame is 90,349 events in 233 lists: 5,425 `DispatchMesh`, 6,359
  `ExecuteIndirect`, 2,214 `Dispatch`, 849 other draws, 3,181 `SetPipelineState`. Each draw and
  dispatch of a title program has the layer's marker before it, with the programs' hashes
  (`HostList::note_program`), and the host's objects carry their names.
- `save-screenshot` gives the picture recorded when the capture was taken, not one the replay
  made (pixtool's page: "which was recorded when the original capture was taken"). What a replay
  made is read with `save-resource <png> --rtv=0 --global-id=<event>`, a target as it stood after
  one event. After the frame's last draw the target is the frame the game showed, at 3840x2160:
  against the recorded picture 412,243 of its 8,294,400 pixels differ, 9 of them by more than 8 of
  255.
- A replay is not the same to the bit twice: two replays of the file differ after the last draw in
  400,532 pixels by one step of 255, in 191 by more, in 23 by more than two, in 2 by more than
  eight. Where the steps come from was not looked for (the title's programs with atomics and its
  temporal targets are candidates). A comparison of two pictures therefore takes a threshold.
- After the event a third of the way through the mesh dispatches, the albedo target (render size,
  2560x1440) has the ground and the buildings not yet drawn: the replay stops where it is asked.
- The time of each event on the card (`--counters`) needs the user in Windows' Performance Log
  Users group, or PIX run as administrator; without it `save-event-list` with counters fails
  (`E_PIX_MISSING_PERFORMANCE_LOGGING_PERMISSIONS`).
- `export-to-cpp` (the frame as a C++ project) failed on this file with 0x80004005 and no reason
  given.

Source: measured and observed (`rs83`); public: https://devblogs.microsoft.com/pix/pixtool/.

## What this is not

The file holds the host's calls, not the title's: a replay runs neither the translator nor the
layer, so a changed layer cannot be run over a kept frame. It answers what a frame did (which
event wrote a target wrong, what a pass read, what an event cost on the card), and whether two
captures of one view by two builds end in the same picture, as far as the game can be made to
stand at the same frame. Under the library the layer also differs from itself: whole ray-tracing
buffers, a buffer for every structure, pipelines compiled apart (`crate::pipeline`, the blobs'
folder).
