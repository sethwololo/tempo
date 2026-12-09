# Switches

> The switches below belong to the earlier base (`main`) and are not in the current tree, whose
> `TEMPO_*` switches came with CNF's larp (as `LARP_*`) (see CLAUDE.md, Code base).

Every `TEMPO_*` environment switch that exists right now. A switch is an experiment: it has an
owner and a date by which it becomes the default behaviour or is deleted, along with its row here.

| Switch | What it changes | Owner | Ends by |
|---|---|---|---|
| `TEMPO_D3D12_DEBUG=1`, `gbv` or `aftermath` | The host device runs under D3D12's debug layer, and its messages go to the log as warnings and errors; DRED records breadcrumbs and page faults, which a panic after a removal logs; every draw, dispatch, texture copy and fill is preceded by a barrier that serializes the GPU and by a mark naming its pipeline (`gpu::device`, `gpu::record`). `gbv` adds GPU-based validation. Needs Windows' Graphics Tools. `aftermath` instead turns NVIDIA's Nsight Aftermath on (no debug layer): a removed device's crash dump, each program's DXIL (with debug information) and HLSL go to `local/aftermath` under the working directory, and each draw and dispatch gets an event marker naming its pipeline (`gpu::aftermath`); `GFSDK_Aftermath_Lib.x64.dll` must be on `PATH`. | mhbzr | the phase 5 milestone: kept as a debugging aid or removed |
