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
before's (submitted after that frame's upscale), which would make its hit distance a frame old
too, is not known.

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
