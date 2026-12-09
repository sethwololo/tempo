# tempo-core

Runs a console title's x86-64 code natively on Windows 11, implementing the console's system APIs and
its D3D12 variant on host D3D12, NVIDIA only. The goal is a complete layer: the title runs whole and
stable, as a PC game would.

## Code base

Since 2026-12-08 the code is CNF's larp (a modified VIctory), renamed tempo (`apps/tempo`,
`crates/tempo-*`, `TEMPO_*` switches, user files in `%LOCALAPPDATA%\tempo\{data,cache}`) and
otherwise imported whole, to be refactored and simplified with what the earlier, from-scratch
base taught. That base lives on in git history (`main`) and in [docs/notes/](docs/notes/), whose
facts still hold. [docs/architecture.md](docs/architecture.md) and
[docs/switches.md](docs/switches.md) describe the earlier base: read them for its decisions, not for
the shape of this tree, until they are rewritten.

While the base is being taken in, the process rules are relaxed: a fact may enter the code before
its note, an inherited file need not pass `cargo fmt` or clippy before it is touched for its own
reasons, and commits may be larger. The rules of provenance below are not relaxed.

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

Adapted code answers to the same rules as ours: what it relies on must be justifiable, and a fact
it encodes that only an unpublished source gives is handled as below. A table or constant whose
origin is unknown stays out, even inside an item we adapt: the clean base comes first.

Facts we find ourselves (what a value means, what the title does, what the hardware does) enter as
a note in [docs/notes/](docs/notes/) with their source (public, observed or measured) before the
code that uses them; the code then cites the note. Running another implementation to observe
behaviour is a source.

A commit that relies on a fact whose public or observed source is still missing carries the trailer
`Justification: pending` and a row in the local ledger (see `CLAUDE.local.md`). The pre-push hook
refuses those commits; before the first push they are rewritten once the fact is justified, or
dropped. The repo has no remote yet: nothing is pushed anywhere.

Anything from the title (binaries, programs, dumps, captures, screenshots) lives in `local/`, which is
ignored.

## Rules of the code

- **Fail loudly** on the CPU side: an unimplemented import traps naming `dll!function`; an unexpected
  state panics with the values that made it unexpected. The GPU side is tolerant: work it cannot
  make is skipped and counted, and the frame goes on.
- **One way per thing**: the base's `TEMPO_*` switches are inherited; a new switch exists only for an
  experiment, and the refactor folds the old ones into defaults or settings.
- **Concrete types**: one function per console API method; a trait, generic or new crate needs a
  second real user first.
- **No network**: nothing reaches an external server on the title's behalf; network imports are
  offline, never passed through to the host.
- **Known crates** over our own code where a maintained, fast one fits (architecture principle 7).
- **Measure** before optimizing, and record the numbers in the commit message.

## Checks

A change is done when these pass with no warnings in what it touches (the inherited tree does not
pass them yet: see Code base):

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Commits

Commit only when the user asks. The message's subject is `crate: <what is now true>`, a present-tense
sentence about behaviour ("loader: an import missing from the table traps with its dll and name"),
followed by why and, for performance, the measurement.
