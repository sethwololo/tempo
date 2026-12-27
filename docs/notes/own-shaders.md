# Programs of our own in place of the title's

Where the title's program does its work in a way a PC's card is slow at, the layer may run one of our own
that does the same. They are in `tempo-gpu/src/hlsl/own/`, run by `crate::own_shaders`, on every
vendor's card, on by default (`TEMPO_OWN_SHADERS=0` runs the title's).

## How one is written

The title's program is never the source of the text. Two hands do it, and what passes between them is a
sheet:

1. One reads the title's program and watches its dispatch (its inputs, what it writes, the counts), and
   writes what goes in, what comes out, what is free (an order that already changes from frame to frame,
   for one) and where the views are bound. Nothing of how the program does it.
2. Another, who never saw the program or its listing, writes the HLSL from the sheet alone.

Each is then run beside the translation of the title's program on the card, with made inputs, and
both are held to a model of the output written on the processor. It must give the same picture: a change of
the picture is a player's choice, not a program's.

## What binds it

The bindings are those of the translation in the form with no view bound on its own
(`tempo_shader::emit::without_promotion`): the user data at `b0`, the table lists at `t252 space1`, the
raw view shifts at `t253 space1`, and the views from the heap. Two slots of the heap (the null view
and the view of the whole heap) depend on the size the host's view heap has, 1,000,000 views where the
driver takes no more (NVIDIA) and 2^21 elsewhere, so the build makes two of each program. On a heap of
another size, or if the translation's user data moves, the title's program runs, and the log says why.

## The rays of the global illumination, cut into batches (`ray_batches.hlsl`)

It stands for `2809db6c31de483d`. Each screen tile has its rays sorted in 8 bins, already counted. The
program writes where each bin starts, and one record for every 32 rays of a bin in a dense list of the whole
screen, whose length a counter holds; the next pass runs a group for each record. The order of the list is
free. The title's program takes a place in the list for each bin with an atomic, in turn; ours adds up the
512 bins of a group's 64 tiles first, takes one range for all of them, and shares the writing among the
threads.

Measured 2026-12-27 on an RTX 4090 (rain street, 3840x2160 with the title's upscaler at 2/3, the card's
ms a frame, three runs of each at `ultra`, two at `high+`):

| Global illumination | The title's | Ours |
|---|---|---|
| `ultra` | 0.387 to 0.403 | 0.041 to 0.042 |
| `high+` | 0.190 to 0.229 | 0.021 |

At `medium` the title's takes 0.036 ms, so there is little to win. Equal to the model in every case tried
(empty tiles, full ones, large bins, bins at random); on random bins alone the two take the same time.

## One that gave nothing

A program written the same way for `ffdb43445541c981` (each ray put in the list of its bin) was right and
no faster: what it costs is the launch of its groups ([thread-group-launch.md](thread-group-launch.md)),
which joining them cured without a program of ours.
