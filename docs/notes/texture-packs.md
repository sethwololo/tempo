# Texture packs: the card unpacks the title's textures

The title streams a texture's levels from its archives in blocks. The processor unpacks each block
(zlib, BCPack or both), takes it out of the console's tiles and copies it into upload memory. A pack
holds the same levels already in the form Direct3D 12 copies, compressed with GDeflate, so that the
card reads and unpacks them itself through the PC's DirectStorage. `tempo textures` makes the packs
from the user's own copy, into `cache\textures`; the title's folder is only read. The
`texture_packs` option uses them, and is off by default (last section).

The idea, the pack's format (`NVTXP001`, described in `tempo_formats::texpack`) and the rules of what a
pack may serve are larp-more-better 0.9.1's, over the archive reader and the untiling of vodka's pull
request #4240 by NightHammer1000.

## A pack serves only what it holds exactly

- A pack is of one archive: its length, its write time and the digest of its table and records are
  compared when the archive is opened, by a thread of its own. Until that ends, and whenever anything
  differs, the archive is read the title's way.
- A unit holds the levels of one block entry of one slice. The first read of a mip change to start asks
  for all the units of that change; the change's other reads of the same texture wait for the card
  with it. Any other read into the same buffer sends them all back to the title's way.
- The card writes a texture of its own, made for that change. The change shows it once the last of its
  reads has landed, in the order the title expects. A unit that fails is read the title's way.

Source: measured — `tempo textures --check` on one archive: 12,955 units equal to what the archive
gives now. `TEMPO_TEXTURE_PACKS=check` (the title's way, each read compared with its pack) through the
benchmark's noon and drive scenes: 33,489 reads compared, none different. About 97 % of the texture
reads are covered; the rest go into something other than a mip change's texture.
Used by: `tempo_gpu::texture_packs`, `tempo_gpu::mips`, `tempo_hle::modules::dstorage`.

## `dstorage.dll` finds `dstoragecore.dll` only where it is already loaded

Loaded by its full path from a folder that is not the program's, `dstorage.dll` 1.4.0 answers
`E_NOTIMPL` (0x80004001) to its first call. With `dstoragecore.dll` loaded first, from the same folder,
it works.

Source: observed — the codec's test (`cargo test -p tempo-gpu directstorage -- --ignored`) with and
without the core loaded first.
Used by: `tempo_gpu::directstorage::library`.

## What they cost to make, and what they give

- **Made**: the 57 archives (62.2 GB) in 175 s, 63.5 GB. The fastest effort's packs are about 5 %
  larger.
- **Used**: 52,714 to 53,571 reads (3.0 GB) by the card in a run of the two scenes, none unfinished; the
  pictures equal by eye to those without packs.
- **Unpacking on the processor**, with the layer's cache of decoded data off (as on a first visit) and
  the title on 6 of the 8 cores: at the end of the drive the storage threads inflate for 1.0 to 1.3 s
  a second with the packs, 1.7 to 2.8 s without. What is left is not textures.
- **The frame rate is no higher**, and was lower with the packs in each of the six pairs. The streets
  were never equally full, so how much of that is the packs' own is not known:

| Frames a second (draws a frame) | Noon, without | Noon, with | Drive, without | Drive, with |
|---|---|---|---|---|
| Decoded data cached | 78.0 (6,736) | 76.5 (6,229) | 71.2 (7,086) | 66.0 (7,242) |
| Not cached, 6 cores, first pair | 61.2 (6,059) | 59.0 (6,176) | 59.0 (6,562) | 50.5 (7,753) |
| Not cached, 6 cores, second pair | 61.7 (6,137) | 55.7 (6,618) | 56.3 (7,525) | 52.0 (7,606) |

- **Long frames** do not tell the two apart. Frames over 33 ms in the first pair, which began without
  packs: 22 without and 2 with at noon, 30 and 3 in the drive. In the second, which began with them: 11 and
  11, 8 and 3.

So the packs take work off the processor where data was never decoded before, and that work was not
what held the frame on this computer. The option stays off by default, and its text promises no frames.

Source: measured 2026-12-28 — RTX 4090, Ryzen 7 9800X3D, an NVMe drive, 1920x1080 with the title's own
upscaler, the benchmark's noon and drive scenes, one run a cell.
