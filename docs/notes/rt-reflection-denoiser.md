# The title's denoiser of its ray-traced reflections

What the title does to its opaque ray-traced reflections between tracing them and lighting with
them, at the highest tier of its ray-tracing settings, and what DLSS Ray Reconstruction is given
in its place. Programs are named by their hash (the first 16 hex digits of the BLAKE3 of the
container); the names beside them are the ones the programs carry.

## Three programs denoise the opaque reflections: two neighbour blurs, then a temporal resolve

Each frame the reflections are traced at half the render size each way, one ray to a 2x2 quad of
render pixels. `63381c3250b287fa` (`CS_SpatialFilter_Std`) and `ff6fdf23ce0b9048`
(`CS_SpatialFilter`) then spread each ray over its neighbours, and `71883e40620a567a`
(`CS_TemporalResolve2_Opaque_FrameStatistics`) blends the result into a history. Glass has
programs of its own (`34992f2b65a789a5`, `cad2edef5ecea3ba`), which nothing here touches.

Source: observed — 2026-12-18, a capture of the frame's dispatches with their views (diagnostics
build, `TEMPO_DUMP_DRAW_BYTES`): the blurs write R11G11B10F at the render size (2560x1440 in
that capture) from rays at half of it (1280x720), over lists of 8x8 tiles, and their constants
hold a seed that goes through four phases, (1,1) (0,0) (1,0) (0,1), one a frame. The pass names and the split into opaque and glass: larp-frontier
`docs/rt-denoisers.md` (GPL-3.0-or-later), after rickestrickster/larp v1.3.0-rr-release.
Used by: `tempo_shader::emit::by_hash::rr_variant_of`.

## The temporal resolve blends its history by a weight with a floor of 0.25

In the translation of `71883e40620a567a` one maximum has the constant 0.25 as an operand (the
console code holds it as the literal `0x3e800000`), and its result is a factor of exactly three
multiply-adds of the form `(history - current) * weight + current`, one a colour channel: a
linear blend from the frame's own value to the history's. A register that held the weight holds
other values later in the program (a luma sum is one), so a product by "what was in that
register" is not by itself the blend; the difference's second term being the addend is what tells
it.

With the three blends replaced by `current` the program still validates, and with the weight
held to at most a cap the history counts for fewer frames.

Source: observed — 2026-12-18, the DXIL the translator emits for the program, disassembled
(`dxc -dumpbin`), as on a host of 32-lane waves and of 64-lane waves, with and without the
clean-up passes: one `FMax(0.25, x)`, three `FMad(d, w, c)` with `d = h - c`. That this weight is
the history's, and the idea of capping it: rickestrickster/larp v1.3.0-rr-release
(`crates/larp-shader/src/emit/bitcode/opt.rs`), by way of larp-frontier.
Used by: `tempo_shader::emit::bitcode::opt` (`Module::cap_rt_temporal_resolve`,
`Module::blend_weight`).

## The neighbour blurs test a sample count against 0 in front of their loop

Each of the two blurs compares a 32-bit integer with 0 and branches, when it is not 0, into the
block that begins the blur's loop; that block multiplies by `0x915F77F5`, the multiplier of the
loop's random numbers. With the count made 0 the program takes the other side: every pixel of a
quad takes its quad's own ray, and the program goes on to write everything it writes (the colour,
and the hit distance and normal the resolve reads).

Source: observed — 2026-12-18, the same disassembly: one such compare in each program; run
`r1raw` (below), in which the reflections are whole with the count at 0. That the path is the one
the program has for a mirror: rickestrickster/larp v1.3.0-rr-release, by way of larp-frontier.
Used by: `tempo_shader::emit::bitcode::opt` (`Module::bypass_rt_spatial_filter`).

## At the resolve's dispatch, the view 16 dwords into its second table holds the hit distance

The view at 16 dwords of the second root table of `71883e40620a567a` is an RGBA16F texture of
the render size with one subresource, in a layout a copy can read at that point of the list. Its
top-left quarter (half the size each way) holds, in red, the signed distance in metres each
reflected ray went, written by the neighbour blurs; later in the frame the texture is used for
something else.

Source: observed — 2026-12-18, runs `r1hit` and `r1raw`: the layer's line at the first copy
(`half=960x544` for a 1920x1088 render, the format checked before the copy). What the quarter
holds: larp-frontier `crates/larp-gpu/src/rrhit.rs`, after rickestrickster/larp
v1.3.0-rr-release (`crates/larp-gpu/src/dlssrr.rs`), read back below.
Used by: `tempo_gpu::rrhit`, `tempo_gpu::rrdecode` (the hit distance's fill),
`tempo_gpu::draw::State::rr_hit_distance`.

## A reflected ray that met nothing holds 10000 there, a pixel with no ray 0

In the quarter's red, a reflected ray that met nothing (the sky, or past what is traced) holds
exactly 10000 or -10000; a pixel with no ray holds 0 or -0. Every other value is a distance in
metres, up to the far plane (some beyond 1000). No value is larger than 10000, and none is NaN
or infinite. Taking 10000 as a distance puts the reflection of the sky at the surface's depth,
or at a cap the fill chooses: the fill takes it as far instead.

| Share of the quarter (13 readings) | Least | Most |
|---|---|---|
| 10000 or -10000 | 18 % | 29 % |
| 0 or -0 | 10 % | 36 % |
| between 1000 and 10000 | 0.6 % | 1.3 % |

Source: observed — 2026-12-21, run `rs93` (RTX 4090, 3840x2160, DLSS Ultra Quality with Ray
Reconstruction, a 2960x1664 render, standing in a street by day): the quarter copied to a
readback buffer at the resolve's dispatch every 240th snapshot (a local probe, not in the tree)
and counted. The threshold of 9999: larp-more-better v0.8.1 (`crates/larp-gpu/src/rrdecode.rs`).
Used by: `tempo_gpu::rrdecode` (the hit distance's fill).

## The resolve seen at the upscaler's dispatch holds the frame before's camera

At the resolve's dispatch, the constants 152 dwords into its second root table (480 bytes) hold a
camera twice over, both copies the same: a rotation whose columns are the camera's right, up and
back axes, a projection with the jitter in its third row (x as -2 × the pixels over the width,
y as 2 × the pixels over the height), the rotation's inverse, then the camera's position negated,
and after them a view-projection matrix, also twice. That camera and jitter are those of the
upscaler dispatch recorded before the resolve, never those of the dispatch after it, which is the
one whose Ray Reconstruction takes the resolve's hit distance. The camera the layer's camera
hook gives at that dispatch is the one in step with the dispatch: the resolve's is the frame
before's. Taking the camera from these constants, as larp-more-better does, would give Ray
Reconstruction last frame's camera while it moves. Whether the resolve itself is the frame
before's (recorded after that frame's upscale), which would make its hit distance a frame old
too, is not shown here; for the glass reflections' resolve the panes' layer shows it is (the next
section), and this camera points the same way.

| Camera turning, by day | Dispatches |
|---|---|
| resolve's jitter is the previous dispatch's | 2,488 |
| resolve's jitter is the dispatch's own | 0 |
| neither (jitter 0, the first frames) | 210 |
| camera standing still: resolve's camera = hook's | 2,091 of 2,091 |
| camera moving: resolve's camera = hook's at the dispatch before | 524 of 607 |

Source: observed — 2026-12-21, runs `rs104` to `rs107` (RTX 4090, 3840x2160, DLSS Ultra Quality
with Ray Reconstruction, a 2960x1664 render, the street by day, the right stick turned left and
right by posted keys): local probes, not in the tree, reading the constants at each resolve and
comparing them with the hook's camera and the dispatch's jitter at each upscaler dispatch. The
place of the constants and of the camera in them: larp-more-better v0.8.1
(`crates/larp-gpu/src/rrhit.rs`, `read_cbv_camera`), which reads the position with the other
sign.
Used by: `tempo_gpu::dlssfg::camera_matrices` (the camera stays the hook's).

## The glass reflections' resolve sees the panes' layer and their rays' distance

Below the highest tier of ray-traced reflections, the temporal resolve of the reflections in glass
(`34992f2b65a789a5`) runs once a frame, with the same two textures each time:

- 936 dwords into its first root table, an R32G32_UINT texture of the render size, of which it
  loads the second word at its pixel. Where a pane of glass was drawn, the first word holds an
  octahedral normal in bits 0 to 23 (12 bits of u, then 12 of v) and a roughness in bits 24 to 28
  (most of them 0 to 3, out of 31), and the second the pane's depth as a float, inverted as the
  scene's is; elsewhere both are 0 (the one is never set without the other).
- 16 dwords into its second root table, an R16G16_FLOAT texture of half the render size, which it
  gathers around the pixel. Its red holds 0 (about half the texels), exactly -1 (a third or more),
  exactly 10000 (about 0.2 %), and otherwise a distance in metres; green is set exactly where red
  is.

Between the resolve and the next upscaler dispatch the panes are drawn again: the layer read back
at that dispatch holds as many of them (within 0.5 %) but not the same words, and the depth of its
nearest pane is the same at every reading and differs from the one at the resolve, as a frame
with another jitter would. With the camera of the previous section, this answers the question it
leaves open: the resolve is recorded after the upscaler dispatch of the frame it resolves, and a
snapshot taken at it holds the reflections of the frame before the next dispatch's.

| Night street, a glass front across the view | At the resolve | At the next dispatch |
|---|---|---|
| layer pixels with a pane (of 4.93 M) | 235,606–242,067 | 234,530–241,018 |
| their nearest depth | 0.0022089–0.0022141 | 0.0021967–0.0021975 |
| distance texels 0 / -1 / 10000 (of 1.23 M) | 602,496 / 498,555 / 1,900 | 602,496 / 498,808 / 1,900 |

Source: observed — 2026-12-22, runs `rs113` and `rs114` (RTX 4090, 3840x2160, DLSS Ultra Quality
with Ray Reconstruction, a 2960x1664 render, the night street of the profile's save): both
textures copied to readback buffers at the resolve's dispatch every 240th time and again at the
next upscaler dispatch (a local probe, not in the tree), and counted; the loads in the resolve's
disassembly (`image_load` of the second word at 0x4e8, `image_gather4_lz` of the second table's
view at 0x78c). The meaning of the layer's words: larp-more-better v0.8.1
(`crates/larp-gpu/src/rrraw/guides/glass.rs`, `surfaces.rs`), which reads the same views at the
full-rate resolve `1069ceb574bc92ca`.
Used by: `tempo_gpu::rrglass`, `tempo_gpu::rrdecode` (the panes' guides).

## Ray Reconstruction given the panes' own guides looks the same in a standing view

Handed the panes' normal, roughness, the specular albedo of glass and their rays' distance in
place of the surface's behind them (`TEMPO_RR_GLASS_GUIDES=1`), Ray Reconstruction gives a
standing view at night the same picture: the mean of a burst with them and of one without, in
the same run and light, differ only where the scene moves by itself (the character breathing,
clouds, windows lit and put out, leaves), and the glass front across the street measures the
same grain and flicker either way. What the guides do to a reflection in moving glass, or seen
from a moving camera, is not measured.

| Glass front across the street (8-frame bursts) | Fixed grain | Flicker | Blotches |
|---|---|---|---|
| with the panes' guides (4 bursts) | 6.78 | 1.10 | 0.37 |
| without (4 bursts) | 6.84 | 1.43 | 0.60 |
| with, one burst / without, one burst, same light | 6.55 / 6.59 | 0.91 / 0.91 | 0.18 / 0.17 |

(The differences in the first two rows come from passers-by in single bursts, which a burst
mean takes in.)

Source: measured — 2026-12-22, runs `rs117` and `rs118` (as above, the night street of the
profile's save, standing): the guides turned on and off every 200 presents by a local change,
not in the tree; only bursts 80 presents or more after a change counted. Fixed grain is the
spread of the high-pass of a burst's mean, flicker the per-pixel spread in time, blotches the
same after a blur (8-bit codes); the region is the glass front's, (0.47, 0.42)–(0.60, 0.55) of
the frame.
Used by: `TEMPO_RR_GLASS_GUIDES` stays off by default.

## The colour Ray Reconstruction is handed holds no NaN, infinity or negative value

The colour the title hands its upscaler (RGBA16F, the render size) holds, in red, green and blue,
no NaN, no infinity, no negative value and nothing above 65000, by night or by day, standing or
turning. Its brightest pixels are lights: at most 18144 by night, 4696 by day. The guard
larp-more-better puts in front of Ray Reconstruction (NaN, infinity and negatives to 0, a cap at
65000, a pass over the whole colour each frame) has nothing to catch here, and no evaluation of
Ray Reconstruction has failed in the layer's logs, so neither the guard nor its fall back to
Super Resolution in the same frame is in the tree.

| Run | Readings | Pixels | NaN, infinity, negative, above 65000 | Above 1000 | Brightest |
|---|---|---|---|---|---|
| `rs108`, night, standing by the car | 32 | 157.6 M | 0 | 116 | 18144 |
| `rs109`, day, camera turning | 24 | 118.2 M | 0 | 6 | 4696 |

Source: observed — 2026-12-21, runs `rs108` and `rs109` (RTX 4090, 3840x2160, DLSS Ultra Quality
with Ray Reconstruction, a 2960x1664 render): a local probe, not in the tree, copying the colour
to a readback buffer at every 120th evaluation, right before it, and counting it; the logs: 923
runs' lines searched for a failed evaluation. The guard: larp-more-better v0.8.1
(`crates/larp-gpu/src/dlss/mask_combine.rs`).
Used by: `tempo_gpu::dlss` (the colour is handed over as the title gives it).

## Moving the rays' noise from frame to frame takes no grain away

The reflections' pre-passes, which pick each ray's direction (`fd8393c7f4e0e3da`
`CS_RayPrePass_Opaque`, `7168dd781ca7efb9` `CS_RayPrePass_Opaque_SSR`, `d2b169b82f67ec5b`
`CS_RayPrePass_Alpha`, `049459e0c78e0d50` `CS_RayPrePass_Water`, `11276d0c8bbe180a`
`CS_RayPrePass_Water_SSR`), read it from a table of noise bytes 128 texels square in eight
slices. The texel is the pixel's position wrapped at 128; the slice is the frame number modulo a
count of at most eight, which the surface's roughness sets, less the attempt. A pixel is given
the same eight directions over and over, which NVIDIA's guide for Ray Reconstruction advises
against ([rt-signals.md](rt-signals.md), "What Ray Reconstruction asks of a signal").

Moving the table while Ray Reconstruction denoises, by 37 columns and 89 rows a step (wrapping at
128), so that a pixel goes through 64 directions before they repeat, takes no fixed grain away
from a reflection standing still. Stepping every eight frames, the pattern does change from one
burst to the next, but the blotches that flicker within a burst grow past every run without the
change. Stepping every frame, nothing differs from the title's noise. The flickering points on the
ground differ from run to run as much with the change as without it.

| Car paint, at night | Grain | The same pattern from burst to burst | Blotches that flicker | Points on the ground a frame |
|---|---|---|---|---|
| The title's noise (`rs100`, `rs101`, `rs108`, `rs111`) | 2.69, 3.22, 3.33, 4.14 | 0.947, 0.984, 0.976, 0.992 | 0.190, 0.177, 0.201, 0.175 | 1.4, 0.4, 1.2, 3.3 |
| A step every eight frames (`rs110`) | 2.64 | 0.880 | 0.228 | 3.0 |
| A step every frame (`rs112`) | 3.90 | 0.979 | 0.167 | 2.4 |

Source: observed — 2026-12-21, the pre-passes' code, disassembled (`tempo shader-info --disasm`):
the texel and the slice joined by mask into the index of a typed buffer load of one byte.
Measured — 2026-12-21 and 22, runs `rs100`, `rs101`, `rs108` and `rs110` to `rs112` (`rs110` to
`rs112` one build, `rs111` with the change switched off): RTX 4090, 3840x2160, DLSS Ultra Quality
with Ray Reconstruction (a 2960x1664 render), the night scene beside the car, standing still,
eight bursts of eight presented frames a run. In luma levels of 255 over the car's paint (47 % to
66 % of the width, 60 % to 74 % of the height): the grain, the standard deviation of the burst
mean less its Gaussian blur of radius 2; the same pattern, the correlation of that between
successive bursts; the blotches, each pixel's standard deviation over the burst after a Gaussian
blur of radius 3, averaged. The points: counted as in "The history is what removes the bright
points on rough ground" below, on the ground of the next section. The change was a local patch,
not in the tree, after larp-more-better v0.8.1 (`crates/larp-shader/src/emit/lower/rr_raw.rs`,
`raw_cycle`, there for the opaque pre-pass alone).
Used by: nothing: the pre-passes run as the title's while Ray Reconstruction denoises.

## Ray Reconstruction's hit distance flickers an edge when rough surfaces get it

Ray Reconstruction is given the reflections' hit distance from the quarter above. Given on
surfaces up to a roughness of 0.85 (larp-more-better's fill: a 3x3 mean stopped by depth and
normal, a ray that met nothing taken as far), it makes the lower edge of a car's sill, beside the
bright light of its underglow, flicker; given only below 0.48, with a steady 64 m above, it does
not. What keeps that fill quiet is the specular albedo: with the material's F0 as it is stored,
in place of F0 integrated with the environment BRDF as NVIDIA's guide asks for (Streamline
`docs/ProgrammingGuideDLSS_RR.md`, 4.2.1), the same edge flickers far more.

| Specular albedo | Hit distance | Points a frame (two runs where two) |
|---|---|---|
| F0 | 5x5 harmonic mean below 0.48, 64 m cap (the fill before) | 0.1, 1.4 |
| F0 | 3x3 mean below 0.85, a miss far | 16.5 |
| environment BRDF | the fill before | 1.1 |
| environment BRDF | 3x3 mean below 0.85, a miss far | 2.5 |
| environment BRDF | the fill before, a miss far and no 64 m cap | 2.8 |
| environment BRDF | 3x3 mean below 0.48, a miss far, 64 m above | 0.6, 0.4 |

Source: measured — 2026-12-21, runs `rs94` to `rs101`: RTX 4090, 3840x2160, DLSS Ultra Quality
with Ray Reconstruction (a 2960x1664 render), the night scene beside the car (save of the city,
clock set by a script), standing still, eight bursts of eight presented frames a run. Counted
with the method of the next section but one, on the ground under the car clear of the
character's leg (from 48 % to 70 % of the width, 81 % to 94 % of the height): every point is on
the sill's edge. The darker asphalt to the right holds none in any run. All of it standing
still: what the hit distance does to a reflection in motion is not measured.
Used by: `tempo_gpu::rrdecode` (the specular albedo, the hit distance's fill and its roughness
limit).

## Ray Reconstruction given the denoised reflections leaves them as they are

With the title's denoiser running, Ray Reconstruction in place of Super Resolution changes
neither the grain nor the frame-to-frame change of a reflection: it is given a picture that is
already filtered, and filters it once more. The edges of a reflection on a car door stay ragged
and blotched, as the long history leaves them.

Source: measured — 2026-12-18, GeForce RTX 4090, Ryzen 7 9800X3D, 3840x2160 output, DLSS Performance
(1920x1088 render), a night scene standing still beside a dark car whose door reflects the
character, three bursts of four presented frames a run. On the door (a quarter of the screen's
width), the standard deviation of the picture minus its blur as a share of the mean level, and
the mean change between consecutive frames as that share: Super Resolution 11.3 % and 7.5 %;
Ray Reconstruction 11.3 % and 7.4 %. Frame time: 18.57 ms with Super Resolution, 19.36 ms with
Ray Reconstruction (the scene is held by the processor: the card's own time is about 1.0 ms more).
Used by: the `ray_reconstruction` row's design (`tempo_game::settings`).

## The history is what removes the bright points on rough ground, and what blurs the edges

A reflected ray from rough ground now and then meets a small light, and its quad of pixels is
far brighter than its neighbours for that frame. The title's long history averages such a quad
away. Ray Reconstruction does not: given the frame's own rays, it shows them as points that
flicker over dark ground, plain to the eye. The neighbour blurs remove few of them.

The same long history is what leaves a reflection's edges ragged under Ray Reconstruction: with
the history held to 0.5 or less, the edges on the car door come out clean. At 0.9 both hold: no
points, and the edges cleaner than with the title's history, if softer than with none.

| Reflections' denoiser under Ray Reconstruction | Points a frame |
|---|---|
| The title's (its own history weight, with its floor of 0.25) | 0.0 (two runs) |
| History weight held to 0.9, blurs kept | 0.0 (two runs) |
| History weight held to 0.75, blurs kept | 24.6 |
| History weight held to 0.5, blurs kept | 95.8 |
| No history, blurs kept | 128.3 |
| No history, no blurs (the frame's own rays) | 73.5 and 176.1 (two runs) |

Source: measured — 2026-12-18, the same scene and settings, on the dark ground under the car
(a quarter of the screen's width by 13 % of its height, clear of what moves): in each burst of four presented frames, the
pixels of a frame more than 10 levels (of 255) above the burst's median at that pixel, averaged
over three bursts a run (`TEMPO_RR_RT_BLEND`, `TEMPO_RR_RT_BLUR`). Observed — the same day, a
15-second recording of the screen during the run with no history and no blurs: the points come
and go from frame to frame all over the ground. The edges: the door's pictures of the runs side
by side. All of it standing still: how the shorter history behaves in motion is not measured.
Used by: `tempo_shader::emit::by_hash::rr_variant_of` (the variant's history weight, 0.9, and
the blurs kept), `tempo_gpu::pipeline::rr_pipeline`.

## At full rate another program resolves them, counting its history in frames

With the reflections traced at full rate (the `rt_reflection_rays = full` row: one ray a pixel),
`71883e40620a567a` is not dispatched; `4031c6c05fa7ec48` resolves the opaque reflections in its
place (and `1069ceb574bc92ca` the glass's). Its history weight is `1 - 1/n`, `n` a count of
frames per pixel: one more than the count the pixel's history holds, held to a most the constants
give (at most 31), scaled down by how far the history's value is from the frame's, and at least 1.
That is the weight where the view 40 dwords into its second table holds a negative value for the
pixel and the pixel's own ray has a light; elsewhere it is 1 or 0.9, by a bit of the pixel's
history.

The most is one instruction, `v_min_i32 v12, v19, v12` at byte 0x1e54 of its code (8,768 bytes,
FNV-1a `0xe827beb1db4ec962`): v19 the most, v12 the pixel's count plus one. An inline constant
`k` in place of v19 holds the history to at most `k` frames; `k = 1` leaves the frame's own rays.
Like `71883e40620a567a`, it writes the colour scaled by a constant either as floats or as RGB9E5
words (the layout of `DXGI_FORMAT_R9G9B9E5_SHAREDEXP`, packed as Microsoft's MiniEngine
`Pack_R9G9B9_E5_FLOAT` does), by a constant at byte 0x2a0 of the constant buffer viewed 1032 dwords into its first root table
(0: floats): through
the views 120 and 136 dwords into its second root table (`71883e40620a567a`: 128 and 144), and
its per-pixel history state through the view 128 dwords in (136).

Source: observed — 2026-12-22, the program's disassembly (`tempo shader-info --disasm` of the
census container); runs `rs141` (the row on, with Ray Reconstruction: the hit distance, taken at
`71883e40620a567a`, never taken) and `rs142` (the variant with `k = 1`: the translation's note
says it, and the reflections come through with the points of the next section). The two outputs:
larp-more-better v0.8.1 (`crates/larp-gpu/src/rrraw.rs`, `OUTPUTS`), which writes both as
R32_UINT.
Used by: `tempo_shader::emit::by_hash::rr_full_rate_count`, `tempo_gpu::rroutliers`.

## The frame's own rays at full rate show points on a lit wall, which a neighbourhood clamp takes away

Given the frame's own rays at full rate (the variant above with `k = 1`), Ray Reconstruction
shows bright points over the wall beside a lit window across the street at dusk, gold on brown,
new in every frame; with the title's history (no variant at full rate then) the same wall is
grainy but has none. Right after the resolve, a pass of ours that brings each pixel brighter
than its 5x5 neighbours allow (their mean plus two deviations of the luminance compressed as
`L / (1 + L)`) down to that brightness takes them away: the wall comes out as grainy as with the
title's history, and the edges of the window, the curtain and the woman at it stay as sharp as
without the pass. Painted magenta where it acts, the pass is seen on that wall and almost nowhere
else in the frame.

| The wall beside the window (250x300 pixels, 8-frame bursts) | Points a frame, by burst | Mean |
|---|---|---|
| The title's history (`rs141`) | 152, 731, 780, 764, 1,380 | 761 |
| The frame's own rays (`rs142`) | 1,027, 548, 1,059, 751 | 846 |
| The frame's own rays, held to the neighbours (`rs145`) | 512, 690, 297, 885, 1,208 | 718 |

The counts (pixels of a frame more than 10 levels of 255 above the burst's median there) move
more from burst to burst than from run to run, with the camera and the woman moving: they do not
tell the runs apart. Four frames in a row of each run, side by side, do.

Source: observed — 2026-12-22, runs `rs141`, `rs142`, `rs144` (the pass painting) and `rs145`
(RTX 4090, 2560x1440, DLAA with Ray Reconstruction, the title's settings otherwise, the
profile's save at dusk; `TEMPO_RR_RT_BLEND=0`, `TEMPO_RR_RT_BLUR=0`, `TEMPO_RR_RT_OUTLIERS=2`).
What the pass costs is not measured.
Used by: `tempo_gpu::rroutliers`.


## A lone ray has no spread, so the resolve takes it for certain and throws its history away

`71883e40620a567a` holds a pixel's history against the frame's own rays in the 3x3 pixels around it.
It sums the brightness of those that have one and its square, by weights (the neighbours' rays that
go another way count for less), and has their mean `m` and spread `s`. A history of brightness `h`
counts whole while `|h - m|` is under `(1 + x) s` and not at all past twice that (`x` is 1, or how
well the pixel's place in the frame before fits, 0 to 1). What does not count is brought to the
rays' own range, and the frame's value then weighs up to 0.75.

At one ray to four pixels or fewer most of the nine have none. Where a single one has, `s` is 0 and
any history is outside: the pixel becomes that ray at once, and comes back over the dozen frames its
history takes to fill. On a dark polished floor that is a stain some 8 pixels wide that comes in one
frame and fades, new ones in every frame, in no fixed place and at no period. The title's own
upscaler smooths them away; DLSS and DLAA show them.

The layer adds `m` squared over the sum of the weights to the variance: what a mean of so few rays
does not know. A lone ray then has a spread as wide as itself, nine that agree a third of that.

| New dark stains a frame (mean, and the median frame) | View along the porch | View past the column | Points that stay |
|---|---|---|---|
| the title's, its own rate | 15.3 (12) | 21.3 (20) | 25 |
| the title's, one ray to four | 12.1 (12) | 50.2 (7) | 36 |
| the variance widened, the title's rate | 3.2 (0) | 4.6 (3) | – |
| the variance widened, one ray to four | 0.6 (0) | 1.4 (0) | 19 |
| a spread of at least half the history, one ray to four | 3.3 (1) | 0.2 (0) | 129 |
| a spread of at least the mean, one ray to four | 6.1 (4) | 3.0 (1) | 49 |
| the resolve left out, the title's rate | – | 1.0 | – |
| the title's upscaler, the title's resolve | 3.4 (3) | 1.3 | 2 |

A spread taken from the history keeps bright points as well as it keeps the rest: they stood still on
the floor. Taken from the rays it does not.

With DLAA the median frame has 1 and 0 stains (17.1 a frame before, past the column, at the title's
rate). At night, with lamps in the floor, the far floor goes from 14.4 a frame to 0.2 (the title's
upscaler: 0.0). With the camera going sideways at 0.8 and 1.2 m/s, and behind passers-by, no trail was
seen that the title's resolve does not leave.

The full-rate resolve and the glass's and the water's work their spread out the same way
(`4031c6c05fa7ec48`, `34992f2b65a789a5`, `9a33a94e28209a2f`); no stain was seen that is theirs, and
they are left as they are.

Source: observed — 2026-12-23, the program's listing (`tempo shader-info --disasm`: the variance at
0xc88, its root at 0xcd4, the trust from 0x1c00 to 0x1c80), and runs with the program left out;
measured — the same day, GeForce RTX 4090, 2560x1440, DLSS at quality, a scripted still camera under a
hotel's porch at 7:45 and at 22:00, 64 frames in a row a view, one run each. A stain is a block of 4x4
pixels that falls by 6 % or more against its surroundings (100 pixels) from one frame to the next;
where the mean is far over the median someone walked by. A point that stays is a pixel of the bursts'
mean a quarter brighter than the 11x11 around it.
Used by: `tempo_shader::emit::by_hash` (`by_hash/few_rays.rs`).

## A pixel just come into view shows its own ray, as smoke over a polished floor

What `71883e40620a567a` gives a pixel with no history, or one of a few frames, is little: the mean of
the rays in the 5x5 cells around it while there is no history, and its own ray (or its neighbours'
in the 3x3 pixels) from then on, with a fixed weight: an eighth or more a frame from the fourth on.
At one ray to four pixels a cell of 5x5 holds few rays that agree, and what each one met is as bright
as a lamp or as dark as a wall. Behind someone who walks over a polished floor the ground that
appears is then a smoke of blotches 8 to 30 pixels wide, that takes a dozen frames and more to go. The two
neighbour blurs before the resolve do not reach that far. Painted with one colour, the reflection
takes the smoke with it: it is no shadow's and no indirect light's.

The layer changes what goes into a history that is not full (none, or 1 to 6 frames), on surfaces
rougher than 0.08 and where the reflections are traced at half the render size each way: the title's
own rate, which leaves some of those rays out, and one ray to four pixels. At full size another
program resolves them, below.

- 16 more rays are read, up to 16 pixels away, in pairs opposite each other. A pair counts where the
  pixel's depth is halfway between theirs, which holds on any plane however it leans, and each of them
  where it is as rough (within 0.05) and its ray has a light. The title's own mean weighs 4 among them.
- That mean goes into the history until it is full, and each frame weighs as much as the others
  (`1 / n`), so the first frames, the worst, do not stay.

A full history is the title's own, so a view that stands still does not change. With Ray
Reconstruction the title's resolve stays as it is: that denoiser wants the frame's own rays.

How much the floor differs from one pass of the same walk to the next, some 4 frames after the
character uncovered it (of 255; fine: under 8 pixels, blotches: 8 and more), with the title's resolve
and this one in turns in the same run, the title's before and after this one's:

| One ray to four pixels, but for the last two rows | Fine, the title's | Fine, this | Blotches, the title's | Blotches, this |
|---|---|---|---|---|
| DLSS at performance, by day | 1.26, 1.30 | 0.82 | 2.70, 1.83 | 0.84 |
| the title's upscaler, its render scale at 1/1, by day | 0.88, 0.98 | 0.53 | 0.77, 0.82 | 0.35 |
| the same, at night | 0.50, 0.27 | 0.25 | 0.31, 0.07 | 0.05 |
| DLAA, by day | 1.44 | 1.47 | 1.00 | 0.86 |
| DLAA, at night | 0.53, 0.36 | 0.31 | 0.29, 0.10 | 0.07 |
| the title's upscaler at 1/1 and its own rate of rays, by day | 0.88 | 0.78 | 0.65 | 0.48 |
| the same, at night | 0.61, 0.50 | 0.37 | 0.44, 0.31 | 0.16 |

With the global illumination's (`docs/notes/screen-probe-history.md`), a flight of a minute over the
city takes 18.09 ms a frame on average (18.03 to 18.15), 18.12 without them (17.97 to 18.37). The 99th
frame in a hundred is 30.7 ms (29.8 to 31.2) and 28.9 (25.8 to 32.4), a difference smaller than what
the runs without them differ by.

Tried and left out: the 5x5 mean alone with the even weights (fine 0.90, blotches 1.06 in the first
row's run), and that mean for settled pixels too (0.90 and 1.19), which gives nothing more.

At one ray a pixel, and under the ultra tier of global illumination, `4031c6c05fa7ec48` resolves them.
There is no smoke then: each pixel has a ray, and each frame weighs as much as the others already.
What the ground shows for its first 3 to 5 frames is a fine bright grain, the rays themselves. For the
first 3 frames the layer puts the mean of 17 rays in place of the pixel's own: the pixel's and 16 up to
14 pixels away over the count of frames, in pairs as above. The same walk by day, some 4 frames after
the ground came into view: fine 1.75 the title's, 1.25 this; blotches 0.92 and 1.01, no better. At
night both are the same, 0.36 and 0.34 fine.

This program's count of frames falls wherever the light is not certain, in a settled view too, so what
is done to a short history softens a still one: the fine relief of the floor and the walls loses 3% by
day and about 1% at night. Tried and left out: doing it until the history is full (fine 1.16, relief 4
to 5% softer), the first frame alone (nothing gained by 4 frames later), and leaving out the rays whose
surface faces another way (fine 1.31, against 1.20 with them in the same run).

What it costs is under what two like runs differ by: over the flight below, at one ray a pixel, a frame
takes 19.83 ms with it (19.59 to 19.95, three runs) and 19.56 ms without (19.04 to 19.95, four runs).

Source: observed — 2026-12-23, the program's listing (`tempo shader-info --disasm`) and a run with
the resolve's reflection painted; measured — the same day, GeForce RTX 4090, 2560x1440, the character
put 6 cm further each frame across a scripted still camera under a hotel's porch, the world stopped,
at 8:00 and 22:00, four passes a value. Each pass's last frame, 16 later, is taken off it, and so is
what changes evenly, since the clouds' light drifts; the first value at night comes while the light
still settles after the clock's jump. Only the values of one row compare.
The flight: VIrage 0.7.3, its zone `vice-city-downtown-1`, 3840x2160 with the title's upscaler at 2/3,
no frame limit, three runs each way in turns.
Used by: `tempo_shader::emit::young_light` (`TEMPO_RT_YOUNG_LIGHT=title` puts the title's back).
