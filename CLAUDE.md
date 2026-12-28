# tempo-core

Runs a console title's x86-64 code natively on Windows 11, implementing the console's system APIs and
its D3D12 variant on host D3D12. It is developed on NVIDIA; fixes for other GPUs and CPUs are
welcome when they act only on their own vendor. The goal is a complete layer: the title runs whole and
stable, as a PC game would.

## Code base

Since 2026-12-08 the code is CNF's larp (a modified VIctory), renamed tempo (`apps/tempo`,
`crates/tempo-*`, `TEMPO_*` switches, user files in `%LOCALAPPDATA%\tempo\{data,cache}`) and
otherwise imported whole, to be refactored and simplified with what the earlier, from-scratch
base taught. History starts at the import (rewritten 2026-12-09); that base lives on in
[docs/notes/](docs/notes/), whose facts still hold, and in a local archive (`CLAUDE.local.md`). [docs/architecture.md](docs/architecture.md) maps this tree, its principles, and the earlier
base's decisions the notes cite.
[docs/switches.md](docs/switches.md) lists this tree's switches.

This is not a from-scratch project: code from larp's forks is taken in whole or by feature, and
the process follows from that (decided 2026-12-10). The legal floor of the provenance rules below
is never relaxed.

Machine-specific paths and rules for unpublished sources live in `CLAUDE.local.md` (untracked):
@CLAUDE.local.md

## Provenance

The code is GPL-3.0-or-later. The console's own documentation is the primary source of truth
(public where it can be; an unpublished source is handled as below). Among VIctory and its forks,
larp (CNF, [github.com/larpcity/larp](https://github.com/larpcity/larp), GPL-3.0-or-later) is the
base of comparison, for its code and as an oracle to run. Other projects (other implementations of
the console, format and texture tools) may be read for how they do what we need and for leads to
facts. Code may be adapted from any of them whose licence GPL-3.0 can take (GPL-3.0, MIT,
Apache-2.0, BSD: AMD's addrlib, Microsoft's silicon-rans): the item names its origin in a comment
(project and path, plus the upstream the item itself names) and keeps any licence notice it
carries, and [CREDITS.md](CREDITS.md) lists each project with its copyright. Code under a licence
GPL-3.0 cannot take (GPL-2.0-only, for one), or with no licence, stays out; its ideas may still guide
code written anew.

One exception, decided 2026-12-07: BCPack is decoded by the `bcpack-rs` crate (MIT OR Apache-2.0),
a Cargo dependency pinned by revision. Part of its tables come, by its own documentation, from the
table file VIctory shipped, whose origin is not clean; none of its tables or code is copied into
this repository, and [CREDITS.md](CREDITS.md) says where they come from.

Code ported from larp's forks (LarpCity, bandaid, Darner and the forks they carry) is its own
source for the facts it encodes: its file header names the project and path it came from (and the
upstream it names), and [CREDITS.md](CREDITS.md) lists the project and its contributors. What stays
out, whatever brings it in:

- data blobs whose origin is not clean (the BCPack table file VIctory shipped, and code that
  needs it);
- the title's own code: decompiled programs, rewritten or not, are a derivative of it. A change to a
  title program is a patch applied at translation (the program's hash, an offset, the words written)
  or a pass of our own, never the program's text;
- the title's executable and file names (shader and pass names learned from its programs may stay in
  comments);
- text, layouts or names that only the GDKX gives (`CLAUDE.local.md`).

Facts we find ourselves (what a value means, what the title does, what the hardware does) enter as
a note in [docs/notes/](docs/notes/) with their source (public, observed or measured), and the code
cites the note. Running another implementation to observe behaviour is a source.

A commit that relies on a fact only the GDKX gives carries the trailer `Justification: pending` and
a row in the local ledger (see `CLAUDE.local.md`). The pre-push hook refuses those commits; before
they are pushed they are rewritten once the fact is justified, or dropped. The remote is
github.com/sethwololo/tempo (`origin`), with a second copy at git.gtahub.st/sethwololo/tempo
(`gtahub`): only `main`, `develop`, the branches of pull requests and the release tags are pushed
to either, never a local branch kept for reference or `refs/synthetic/*`.

Anything from the title (binaries, programs, dumps, captures, screenshots) lives in `local/`, which is
ignored.

## Rules of the code

- **Fail loudly** on the CPU side: an unimplemented import traps naming `dll!function`; an unexpected
  state panics with the values that made it unexpected. The GPU side is tolerant: work it cannot
  make is skipped and counted, and the frame goes on.
- **One way per thing**: a feature a player chooses is a row of `tempo_game::settings` (the F10 menu and
  the launcher show it), not a new `TEMPO_*` variable; a new switch exists only for an experiment,
  and the inherited ones are folded into defaults or settings over time.
- **Concrete types**: one function per console API method; a trait, generic or new crate needs a
  second real user first. Ported code may keep its own shape until it is simplified.
- **No network**: nothing reaches an external server on the title's behalf; network imports are
  offline, never passed through to the host.
- **Known crates** over our own code where a maintained, fast one fits (architecture principle 7).
- **Measure a batch, not each change** (decided 2026-12-27): a change is checked for being right (the
  checks below, a short run in the game); performance is measured once for the batch it belongs to, with
  the built-in benchmark, and the numbers go in the commit that closes the batch. Whatever is kept or
  published (that commit, the notes, the README, a release) is measured as the console is: the Series X
  preset at 3840x2160 with the title's own upscaler, no limit of frames, HDR off. Parity with the console
  comes first, what goes beyond it after; a run set as the title is played (DLSS) is for a look of our own.
- **A prototype closes an idea**, never a study or an estimate of it. What another fork ships is built and
  tried before it is turned down.
- **The better picture is the default**: a picture steadier or truer than the console's ships on, with a
  value that gives the title's own back. The console is the reference for what the picture shows.
- **A function of the title's written anew** is written by two hands: one reads the original and states its
  inputs, outputs and order; the other writes ours from that statement alone. Both run side by side in the
  game, and their results are compared.

## Checks

A change is done when these pass, with no warnings, over the whole tree (they do since 2026-12-08):

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Commits

Commits on `develop` and its branches need no asking, nor does merging a branch into `develop` once the
checks pass; a push, a tag and a version always wait for the user's word. The message's subject is `crate: <what is now true>`, a present-tense
sentence about behaviour ("loader: an import missing from the table traps with its dll and name"),
followed by why and, where a batch was measured, its numbers. A change that has translated shaders made
again is gathered with others like it, so that a version has them made once. A ported feature may be one large commit.

Work is committed on `develop` (or a branch from it, merged back); `main` only receives `develop`
when a release is cut. Versions follow semantic versioning: the release sets `version` in
`Cargo.toml` on `develop`, `main` is fast-forwarded to it and tagged `vMAJOR.MINOR.PATCH`, and the
package is built here with a played session's counts (`scripts/dist.ps1 -Train`, then `-Pgo`) and
published by hand. See CONTRIBUTING.md, "Versions and releases".
