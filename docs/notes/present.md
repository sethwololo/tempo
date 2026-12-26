# Presenting

## The title presents one image a frame from its direct queue, to the window it made itself

Code at +0x24824a6..+0x24824c9 calls the queue's table entry at +0x100 with the queue, a count
from its frame state (`[r12+0x38]`), the address of a block on its stack (`rsp+0x100`) and the
address of another (`rsp+0xc0`), and hands the returned HRESULT to the function at +0x4e9b660, as
after `Signal`.

In our run the count is 1 and the first block reads, in 8-byte words: 0x19, the frame's token
from the origin wait (docs/notes/frame-pacing.md); 1, a count; the address of one resource of
ours, the committed 3840 x 2160 `R8G8B8A8_UNORM` render target of the title's first committed
resource (docs/notes/d3d12-resources.md); the address of a rectangle (0, 0, 3840, 2160), the
whole image; the address of four floats (0, 0, 1, 1), all of the display; then zeros. The second
block is all zeros.

The title has a window of its own: it imports `RegisterClassExA`, `CreateWindowExA`,
`ShowWindow`, `PeekMessageA` and `DispatchMessageA` from the host's window API sets, and when it
first presents, the process has one visible top-level window, of class `sgaWindowClass`, with a
client area of 2564 x 1421 on our display (smaller than the image). When `tempo` runs inside a
pseudoconsole, as under an editor's terminal, the process may also have, visible to
`IsWindowVisible`, the console's own window, of class `PseudoConsoleWindow` (seen in some runs,
at the first present); it is the host's, not the title's, and the window `GetConsoleWindow` names.

`gpu` presents on that window (architecture decision 8): the first present makes a flip swap
chain of two buffers on the host queue the title presents from, and each present shows the
title's image (below) with a sync interval of 1. Before that, the present waits for the origin of the frame its token names, so a
frame begun early is presented no sooner than its origin.

Source: observed: the title disassembled at +0x248249d..+0x24824ce, the blocks and the windows of
the process logged under `tempo run`, the import names read from the title's import table; public:
https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgifactory2-createswapchainforhwnd,
https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-flip-model,
https://learn.microsoft.com/en-us/windows/console/getconsolewindow ("For an application that is hosted
inside a pseudoconsole session, this function returns a window handle for message queue purposes
only").
Used by: `tempo_gpu::queue::{PresentPlanes, Plane, Parameters}`, `tempo_gpu::present`,
`tempo_gpu::frame::wait_for_origin`.

## The title's image is shown by copying it to a back buffer of its size, which DXGI stretches to the window

The image the title presents is a host texture of ours (docs/notes/d3d12-resources.md), drawn by
the lists the title submitted before; the host runs those to their end before the title's next
call (docs/notes/d3d12-queues.md). It is in layout 31, the host's `COMMON`
(docs/notes/d3d12-command-lists.md), where a copy may read it without a barrier. So `gpu` makes
the swap chain's buffers the image's size and format, copies the image into the back buffer and
presents it; `DXGI_SCALING_STRETCH` "directs DXGI to make the back-buffer contents scale to fit
the presentation target size", the window's client area. An image in another layout, or of
another format than `R8G8B8A8_UNORM` (28), the format of the title's display targets, panics.

Source: public: https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/ne-dxgi1_2-dxgi_scaling,
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html; observed: the images
presented in a run of the title (two 3840 x 2160 targets of format 28, alternating).
Used by: `tempo_gpu::present`.

## In the first scene of play, the title's upscaler dispatch names no reactive or composition mask

The upscale dispatch description of FidelityFX's API names, after the colour, depth, motion
vectors and exposure, a reactive mask and a transparency and composition mask
(`ffxDispatchDescUpscale` in `ffx_upscale.h`, each an `FfxApiResource` of 0x30 bytes, at 0xD8 and
0x108 of the description). In a run at 3840x2160 with the title rendering 2224x1248 for the
upscaler, standing still by day where play starts, both are null in every dispatch from the menus
to the end of the run: the line that says which masks a dispatch names is logged once, with
neither. So giving DLSS the title's reactive mask changes nothing in that scene; whether the title
names one elsewhere (rain, night, a vehicle) is not known, and the line says it when it does.

Source: observed: `upscaler: the masks the title's dispatch names` logged by `tempo run`
(2026-12-17, one line, `reactive=false composition=false`); public: FidelityFX SDK,
`ffx-api/include/ffx_api/ffx_upscale.h` (https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK).
Used by: `tempo_gpu::upscale::dispatch`, `tempo_gpu::dlss::reactive_input`.
