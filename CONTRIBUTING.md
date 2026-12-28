# Contributing to tempo

Thank you for helping. Bug reports, fixes, performance work and support for other graphics cards
are all welcome. This page says what may enter the repository, how a change is checked, and how
to send it.

## Reporting a problem

Open an issue with:

- what you did and what happened (a crash, a wrong picture, a slow scene);
- your graphics card and driver version, your processor and your Windows version;
- the settings you changed from their defaults, if any;
- the log of that run: the launcher's *Logs* page shows it, and the files are in
  `%LOCALAPPDATA%\tempo\data\logs`.

One problem per issue. If a newer release fixed it, say so and close it.

## The rules that keep the project safe

These are not negotiable: a change that breaks one is refused, whatever it fixes.

- **Nothing from the game.** No executables, data files, shader programs, dumps, captures or
  decompiled code, rewritten or not, enters the repository. A change to one of the game's
  programs is made at translation time (by the program's hash, an offset and the words written) or
  by a pass of our own, never by carrying the program's text. Keep such material in `local/`,
  which git ignores.
- **Don't name the game's files.** Commits and tracked files never name the game's executable or
  the files it ships (archives, packs, their extensions or paths). Name a file by its role ("one
  of its texture archives") and quote a crash address as `<exe>+0x...`. The game's internal
  shader and pass names may appear in comments.
- **Only public sources.** Facts come from public documentation, from observation (what the game
  does, what the hardware does) or from measurement. Nothing under a non-disclosure agreement and
  nothing leaked. A fact the code relies on goes in a note under [docs/notes/](docs/notes/) with
  its source, and the code cites the note.
- **Licences.** tempo is GPL-3.0-or-later. Code may be adapted from projects whose licence
  GPL-3.0 can take (GPL-3.0, MIT, Apache-2.0, BSD): the item names its origin in a comment (the
  project and path, and the upstream the item itself names), keeps any licence notice it carries,
  and [CREDITS.md](CREDITS.md) lists the project and its copyright. Code under a licence GPL-3.0
  cannot take (GPL-2.0-only, for one), or with no licence, stays out; its ideas may still guide
  code written anew. Projects taken down by their rights holders are leads at most.
- **No network for the game.** Nothing reaches an external server on the game's behalf; the
  game's network functions answer offline. The launcher downloads only the vendors' components,
  from their vendors, when the player asks.

## How the code is written

- **Fail loudly on the CPU side**: an unimplemented import traps naming `dll!function`; an
  unexpected state panics with the values that made it unexpected.
- **Be tolerant on the GPU side**: work that cannot be made is skipped and counted, and the frame
  goes on.
- **One way per thing**: a choice the player makes is a row of `tempo_game::settings` (the F10
  menu and the launcher show it), not a new `TEMPO_*` variable. A new variable exists only for an
  experiment, is listed in [docs/switches.md](docs/switches.md), and is folded into a default or a
  setting later.
- **Concrete types**: one function per console API method; a trait, generic or new crate needs a
  second real user first.
- **Known crates** over our own code, where a maintained and fast one fits.
- **Vendor-specific fixes act only on their vendor.** tempo is developed on NVIDIA; fixes for
  AMD and Intel cards, or other processors, are welcome when they change nothing elsewhere.
- **Measure performance**: a pull request that is about speed says what it gains, in the same scene
  before and after, with the *Series X* preset at 3840x2160, no limit of frames and HDR off. A series
  of small changes is measured once, as a whole.
- **A better picture is on by default**: where a change makes the picture steadier or truer than the
  console's, it is the default, and a value of its option or switch gives the game's own back.
- **Texts the player reads go through `tempo_theme::text`**: the code names a text by an id that
  stays when its words change (`tr("launcher.play.play")`), and each language, English too, is a
  JSON file of ids and texts in `crates/tempo-theme/locales/` (`en.json`, `pt-BR.json`, ...),
  built into the programs. To add a text, give it an id in the code and add the id to `en.json`
  and to every other file; to change its English words, change `en.json` alone. An option of the
  settings needs no id written: its texts are `settings.<its key>.label` and `.about`, and the
  tests hold `en.json` to the English of the settings' own tables. The tests name an id a file
  lacks and one no code shows. Logs and errors stay in English. Most languages were written
  without a native speaker's review: a correction is a welcome pull request (one file, no code),
  and so is a new language (the module's first lines say how).

[docs/architecture.md](docs/architecture.md) maps the crates and explains a run.

## Checks

A change is ready when these pass with no warnings over the whole tree:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

GitHub runs the same three on every pull request and every push to `develop` and `main`
(`.github/workflows/check.yml`).

Some tests run shaders on the graphics card (or on WARP, Windows' software renderer, which is
what GitHub's machines have). A change
to the shader translator should also keep every program of a census translating and validating
(`tempo translate <folder of saved programs> --validate --pipelines`, see
[docs/switches.md](docs/switches.md) for `TEMPO_SHADER_SAVE`), and should be seen in the game.

After cloning, enable the repository's hooks once: `git config core.hooksPath .githooks`.

## Commits and pull requests

- Work happens on `develop`: branch from it and open pull requests against it. `main` holds the
  released versions only.
- The subject is `crate: <what is now true>`, a present-tense sentence about behaviour
  (`tempo-hle: an import missing from the table traps with its dll and name`). The body says why,
  and for a change made for speed, the measurement.
- One topic per pull request. Say how you tested it: the card and driver, the scene, what you
  looked at; for performance, the numbers before and after.
- A port of a feature from another project may be one large commit; name the project, the
  commit or release, and its authors.
- By contributing you agree that your work is licensed under GPL-3.0-or-later.

## Versions and releases

Versions follow [semantic versioning](https://semver.org): `MAJOR.MINOR.PATCH`.

- **PATCH**: fixes only.
- **MINOR**: new features, settings or supported game builds; what worked keeps working.
- **MAJOR**: saves, profiles, settings or the command line stop working as they did. Before 1.0.0,
  such a change may come in a minor version, and the release notes say so.

A release is cut from `develop`:

1. On `develop`, set `version` under `[workspace.package]` in `Cargo.toml`, and commit. Where the
   shader translator is as it was (`crates/tempo-shader` and `crates/tempo-gpu/src/shader_cache.rs`
   unchanged, the data files of `src/emit/by_hash/` apart: an entry there has only its own program
   made again), set it instead in `apps/tempo/Cargo.toml` and `apps/tempo-launcher/Cargo.toml`
   alone: the crates' version is in the key of every translated shader kept on disk and in the names
   a played session's counts go by, so a new one there has every player's shaders made again and the
   session played again. The next release that changes the translator gives both programs the
   workspace's version back.
2. Fast-forward `main` to `develop` (`git switch main`, `git merge --ff-only develop`).
3. Build the package here, with the counts of a played session
   ([docs/notes/release-pgo.md](docs/notes/release-pgo.md) says what to play and why):
   `scripts\dist.ps1 -Train -Install <folder>` puts the counting `tempo.exe` in an install's
   folder; play there for a few minutes (or run the benchmark, twice: with DLSS, and as tempo
   starts) and close the game; `scripts\dist.ps1 -Pgo -Install
   <folder>` puts the install's own program back and makes `target\dist\tempo-X.Y.Z.zip`. It
   warns when functions changed since the session: play it again then.
4. Tag it and push both: `git tag vX.Y.Z`, `git push origin main vX.Y.Z`.
5. Publish the package: `gh release create vX.Y.Z target\dist\tempo-X.Y.Z.zip --title "tempo
   X.Y.Z" --generate-notes`, with the notes' own text ahead of the generated ones.

No workflow publishes: a runner cannot play the session. `.github/workflows/release.yml`, run by
hand, only checks that the package builds on a clean machine.

The launcher updates itself from the release (`apps/tempo-launcher/src/update.rs`), so its shape
is kept: a tag `vX.Y.Z`, a file `tempo-X.Y.Z.zip` whose one folder holds `tempo.exe` and
`tempo-launcher.exe`, and the SHA-256 GitHub publishes for that file. `scripts/dist.ps1` makes
the package so; a launcher already out refuses one made otherwise.

Up to 0.8.0 the front end had versions of some of the title's functions written from the title's code
(`mips.rs`, `copyback.rs`, `pieces.rs` and one function of `hooks.rs`, in `apps/tempo/src`). The title's
own functions run in their place since 2026-12-28, and those versions were taken out of the history: a
commit or a tag from before does not build.
