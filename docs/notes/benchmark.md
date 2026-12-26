# The benchmark

`tempo benchmark` takes the title straight into its world and flies a camera of ours through it.
Offsets here are of the one build it knows (executable BLAKE3 `b99f876b74d4a77f…`, version
1.0.2.1) and stand in `tempo_game::benchmark`. How VIrage does it was the lead:
[VIrage](https://github.com/VIrage-bench/VIrage) 0.7.3 (GPL-3.0-or-later), `crates/virage/src`.

## With its opening's scripts refused, the title stands in its story's world with nothing pressed

Source: VIrage's `boot.rs`; observed 2026-12-24. With the two waits of the start for its front
end's pages passed, the call that puts those pages up left out and six scripts refused by the
hash of their names, a title with an empty storage folder is in its story, the player's character
able to move, 15 s after its program starts (RTX 4090, Ryzen 7 9800X3D, shaders already made). The
mode's object holds the same number at 0x40 (the mode it is in) and 0x48 (the one it was asked for)
from then on.

Used by: `tempo_game::benchmark::Benchmark`, `tempo::benchmark::install`

## One script of the opening has the title load round a place of its own, and models are read over and over

Source: observed 2026-12-25 (`2163727E`, refused since). Left to run, it asks the title every 0.4 s,
for one frame, to load what is round a fixed place below the city, by the script function at
`<exe>+0x4a94550`: a second viewpoint, listed at `<exe>+0xab56fb0` beside the camera. A model near
that place and far from the camera is then wanted in one detail for that frame and in another the
next, so it is let go and read again, each about every 0.4 s, for as long as the benchmark runs. In a
scene 200 m to 400 m from it (RTX 4090, Ryzen 7 9800X3D, 4K):

| | with it | refused |
|---|---|---|
| inflated while the camera stands, MB/s (of them read before in the last minute) | 289 (251) | 95 (38) |
| inflated while the camera goes at 37 m/s, MB/s (the same) | 472 (404) | 284 (220) |

Inflating took about two processors' time there. The title played from a save never made the
request in 65 s, and stood still at 8 to 16 MB/s, so results from before are slower than the game
wherever that place is near.

Used by: `tempo_game::benchmark::Benchmark`

## A script function takes one call: its arguments and results are cells of eight bytes

Source: [ScriptHook VI's NativeDB](https://github.com/modpapi/scripthook-vi) (CC BY 4.0), by VIrage's
`natives.rs`, and for the puddles VISE's table (MIT); observed 2026-12-24, each
call used here did what its name says. The call holds a pointer to the arguments, a pointer to the
results and their two counts. An entity is two cells; a vector is two, x and y in the first and z in
the second; a float is a cell's low half. They can be called on a thread that runs the title's
scripts, right after the outermost function of one returned.

Used by: `tempo::benchmark::script`

## A camera belongs to the script that was running when it was made, and goes with it

Source: observed 2026-12-24. Made where the title names no owner (the function at `<exe>+0x4f61e80`
writes 0), no camera comes back; asked for so with one of ours already there, the title read through
a null pointer (`<exe>+0xd3b915`, 2026-12-26). In one run of several scenes the picture came from
elsewhere at the second scene, though the camera was placed each frame; another run of the same
scenes kept its camera throughout.

Observed 2026-12-26, with the owner's number, the scripts alive and the camera's own entry written
down each frame. The owner's number is that of a script, given in the order they are started. Two
kinds may own a camera when the world appears: script 2, which runs every frame, starts the others
and was alive to the end of every run; and one it starts 0.1 to 0.5 s before (`2F44071A`), which ends
in the frame the player's character reaches the place it is taken to, 0.3 to 3 s later. Another
(`55231D1E`), started after a travel, ends with the next one. Whichever ran first after the world
appeared got the camera. With the short one, the title let the camera go at the end of the travel
(the look-up at `<exe>+0x5855030` gives 0 for its number from then on) and drew from the player's own
camera, 1.89 to 2.77 m from where ours was put, the character having been taken there. The character
showed too: a script's request to hide something is kept under that script's number (the function at
`<exe>+0x11712a0`) and goes with it. That was the picture of 4 of 50 night runs of one still scene,
measured as if nothing had happened: the check then allowed 5 m.

So the camera is made for the oldest script seen in a second, the character is hidden in the same
call, the scene begins again as soon as the title no longer has the camera, and the picture may come
from no more than half a metre away, over what the camera goes in a quarter of a second. In a run of
the eight scenes it stayed within that quarter of a second (at most 4.96 m behind at 37 m/s) and at
0.000 m where the camera stands.

Used by: `tempo::benchmark::Oldest`, `tempo::benchmark::Director::begin_again`,
`tempo_game::benchmark::Benchmark::camera`

## A weather is asked for by the hash of its name, and what is read back is a forecast

Source: observed 2026-12-24: `sunny` gives a clear sky and `rain` rain at once (the names are
VIrage's and VISE's). The function that names the next weather went on reading the same few hashes
(`57F53C65`, `631A746F`) whatever was asked, in VIrage's own records too, so it does not say whether
the weather asked for is there. Rain asked for so leaves the streets dry for as long as a scene lasts:
the puddles have a level of their own, 0 to 1.

Used by: `tempo::benchmark::scenes`

## The player's character is let go some frames before it is taken elsewhere

Source: observed 2026-12-24. With the character unfrozen and the title's teleport asked for in one
frame, the title once read through a null pointer on a thread of its physics (`<exe>+0x4e5984b`,
walking the contacts of a group of bodies at rest), on the fifth of five travels. With half a second
between the two, eighteen travels of up to 9 km in one run passed. VIrage, too, lets go of it at the
end of a pass and asks for the teleport frames later.

Used by: `tempo::benchmark::LEAVE`

## With the start cut short, a draw can ask for descriptors before their rings are set up

Source: observed 2026-12-24 and 2026-12-25. One benchmark run in some dozens, and one of VIrage's,
which cuts the start in the same places, ended 5.5 s in at a breakpoint of the title's own
(`<exe>+0x31f50`). It is in the function that takes room in one of the rings the title puts its
shader descriptors in; the ring's limit was still 0. The caller was the first draws' job, binding a
global block's table: it asks for room only when the block's contents have changed since. In six
starts looked at, that first bind came 0.6 to 1.0 s before the rings were set up (the function at
`<exe>+0xcc8170`, which sets the pointer at `<exe>+0x77ae3a8` last), and none of them had anything to
ask for. No start of the game itself, with nothing left out, is known to have stopped there.

The set-up does not wait for that job: with the first bind held back on purpose, the rings were there
787 ms later and the run went on to its end. So a thread that asks too early waits for them.

Used by: `tempo_game::benchmark::Benchmark::descriptors`, `tempo::benchmark::descriptors`

## Two equal runs differ by up to 4 %, and the card's clock is part of it

Source: measured 2026-12-24 (RTX 4090 with the driver's settings as installed, Ryzen 7 9800X3D,
3840x2160, every option at its default, the PC untouched). Five runs of the eight scenes gave 60.5,
58.1, 58.4, 59.1 and 58.3 fps. A scene's own rate moved more: 52.7 to 59.1 in `noon`, 44.7 to 52.1
in `drive`, 1 to 9 % in the others. The 1 % low went from 27.0 to 33.1 and the 0.1 % low from 13.9
to 24.5, being a few frames each. The page dims a change of about that size. Two more, with the
people of the first scene (`nightclub` until 2026-12-25) waited for and the card's clock steady, gave
60.2 and 59.5.

In some runs, for several seconds that are not the same ones each time, a frame takes 15 to 50 %
longer with much the same draws, and the layer's passes whose work is fixed get 10 to 25 % dearer
with it. In one such run Windows' reading of the card's clock (`D3DKMTQueryAdapterInfo`, an engine's
`D3DKMT_NODE_PERFDATA`) went from 2,790 MHz at the start of `nightclub` to 1,980 ten seconds later,
and was back at 2,790 only at the end of `rain`; a frame of `nightclub` went from 18 to 21 ms. The
card was at 60 to 66 degrees and about half its power, so neither was what held it; why the driver
does it is not known. With `nvidia-smi` reading the clock beside them, two runs stayed at 2,775 to
2,790 MHz throughout. So each scene keeps its mean clock, and the page says where it fell.

The 1 % low of one short scene says little: 14 s are some 800 frames, and their worst 1 % is eight of
them. Eighteen runs of one dense scene with one program (2026-12-25) gave averages of 57.1 to 61.6 fps
and 1 % lows of 32.9 to 43.0. Three good runs in a row looked like the effect of a tool that had been
closed, and alternating runs with and without it showed none. To compare long frames, alternate the
runs and count the frames past one and a half times the median over all of them.

Used by: `tempo_gpu::benchmark::clock`, `tempo_core::benchmark::Report::slowed`, the launcher's
`NOISE`

## A nightclub's crowd comes at a time of the title's choosing, a hotel pool's is there on arrival

Source: observed 2026-12-24, in thirty visits of about 25 s to a nightclub's inside, a scene of the
benchmark until 2026-12-25, and nine runs that begin there. Its people were there within ten seconds
of arriving in a quarter of the visits, came later in some (once after 58 s) and did not come before
the visit ended in half of them, whatever the hour (22, 23 or 0), whether the camera looked at the
floor or up from it, and whether the player's character was held there unseen or left loose and
visible. They come all at once: the draws of a frame go from 2,500 to 5,000 to between 5,300 and
8,800, the fewest with the Series S's settings and every option low. The scene waited up to 75 s for
them, and still began without them in some runs.

By a hotel's pool the people are there with the place: 136 runs of one view of it (2026-12-25, 13
o'clock, sunny, 1 to 8 s given to settle) all had 9,549 to 10,687 draws a frame. It is the scene
`pool`, in the nightclub's place.

Used by: `tempo::benchmark::scenes`
