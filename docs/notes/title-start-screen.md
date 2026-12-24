# The title's start screen

## The screen where the player picks an account is one plain ground with two buttons on it

Source: observed 2026-12-23, a frame's operations and pictures written by a diagnostics build
(`TEMPO_CAPTURE`) while the title waited at that screen. The frame has 11 draws. The scene's
target is cleared to 0 and nothing is drawn into it. The interface's target (3840x2160,
R8G8B8A8_UNORM) is cleared to 0 and filled with 0 again by one triangle (pixel program
`edc1cad8ffb79bc9`: the vertex's colour times a constant, which is 0). Then come indexed draws with
the interface's programs for plain shapes, vertex `d166c341988178de` and pixel `e370f602fa0db9b2`,
blended by their alpha: the first, of 60 indices, is the ground, (32, 32, 44) of 255; the rest, of
thousands of indices each, are the buttons and their text.

Used by: `tempo_gpu::start_screen`

## Its ground is two equal rectangles, the only shapes of their draw

Source: observed 2026-12-23, the draw's indices, vertices and constants read from title memory as
it was recorded, in two frames. The 60 indices name 16 vertices in a row, eight to a rectangle
(four corners, and four more a little further out, for a soft edge). A vertex is 16 bytes: its
colour in the first four, 32, 32, 44, 255 in all sixteen; four more, whose last is 255 at the
corners and 0 at the rim; and x and y as floats, about 32749 and 32736 from the middle at the
corners and 32765 at the rim. The constants hold four rows of four floats for each shape: what is
added to its colour (0), what multiplies it (1), and the two rows that place it: x times 0.0000305
and y times -0.0000305, which puts the corners at the target's edges.

Used by: `tempo_gpu::start_screen::is_ground`, `tempo_gpu::start_screen::covers`
