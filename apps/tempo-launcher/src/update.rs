//! The launcher's own update: what GitHub names as tempo's latest release, asked when the
//! launcher starts (unless the player turned that off) and on the player's click, and, on the
//! player's click only, that release's package downloaded, checked and put in the place of the
//! programs here.
//!
//! The download is checked against the SHA-256 GitHub publishes for it, which shows it arrived
//! whole. The programs are not signed: nothing here shows who made them beyond the address they
//! come from, which is this project's releases and no other. The package is opened and checked
//! in the cache directory before anything of the install changes; the files it replaces are
//! kept there for a roll back, and a swap that fails midway is undone. Files the package does
//! not hold (the vendors' runtimes, the replacement shaders) are left as they are.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use tempo_theme::text::tr;

use crate::components::{self, Install};

/// Where the latest release is asked for.
const LATEST: &str = "https://api.github.com/repos/sethwololo/tempo/releases/latest";

/// The project's releases: a package is downloaded from under `download/` here and from no
/// other address, whatever the answer names.
const RELEASES: &str = "https://github.com/sethwololo/tempo/releases/";

/// The launcher, and the program it runs: a package holds both.
const LAUNCHER: &str = "tempo-launcher.exe";
const PROGRAMS: [&str; 2] = [LAUNCHER, "tempo.exe"];

/// What a launcher started by an update is told: the version it was started from.
const UPDATED_FROM: &str = "--updated-from";

/// A file being put in, and the one it takes the place of, beside its name.
const NEW: &str = ".new";
const OLD: &str = ".old";

/// A version of tempo: `v0.2.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// `0.2.0` or `v0.2.0`; `None` for anything else, a pre-release's name among them.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut next = || parts.next()?.parse().ok();
        let version = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(version)
    }

    /// This launcher's.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("the launcher's version is three numbers")
    }

    /// Its package's name among a release's files.
    fn package(self) -> String {
        format!("tempo-{}.{}.{}.zip", self.0, self.1, self.2)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "v{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A release, as GitHub answers for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The day it was published, as `2026-12-16`.
    pub published: String,
    /// Its notes, in Markdown.
    pub notes: String,
    /// Its page.
    pub page: String,
    /// Its package: where it is downloaded from, its bytes and its SHA-256.
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Release {
    /// Reads GitHub's answer for a release. One with no package of its version's name, with a
    /// package elsewhere than the project's releases, or with no SHA-256 for it, is refused.
    pub fn read(json: &str) -> Result<Release, String> {
        let answer: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("GitHub's answer: {e}"))?;
        let text = |of: &serde_json::Value, key: &str| of[key].as_str().map(str::to_owned);
        let tag = text(&answer, "tag_name").ok_or("GitHub's answer names no release")?;
        let version = Version::parse(&tag)
            .ok_or_else(|| format!("the release {tag} is not named as a version"))?;
        let package = version.package();
        let asset = answer["assets"]
            .as_array()
            .and_then(|assets| assets.iter().find(|a| a["name"] == package.as_str()))
            .ok_or_else(|| format!("the release {tag} has no {package}"))?;
        let url = text(asset, "browser_download_url")
            .filter(|url| url.starts_with(&format!("{RELEASES}download/")))
            .ok_or_else(|| format!("{package} is not among the project's releases"))?;
        let sha256 = text(asset, "digest")
            .and_then(|digest| digest.strip_prefix("sha256:").map(str::to_owned))
            .filter(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .ok_or_else(|| format!("GitHub publishes no SHA-256 for {package}"))?;
        Ok(Release {
            version,
            published: text(&answer, "published_at")
                .and_then(|at| at.get(..10).map(str::to_owned))
                .unwrap_or_default(),
            notes: text(&answer, "body").unwrap_or_default(),
            page: format!("{RELEASES}tag/{version}"),
            url,
            bytes: asset["size"].as_u64().unwrap_or(0),
            sha256,
        })
    }
}

/// The latest release, being asked for or answered.
pub type Asked = Arc<OnceLock<Result<Release, String>>>;

/// Asks GitHub for the latest release, on a thread.
pub fn check(repaint: impl Fn() + Send + 'static) -> Asked {
    let out = Asked::default();
    let asked = out.clone();
    std::thread::spawn(move || {
        let _ = asked.set(latest());
        repaint();
    });
    out
}

fn latest() -> Result<Release, String> {
    let mut response = components::agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|e| format!("api.github.com: {e}"))?;
    let json = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("api.github.com: {e}"))?;
    Release::read(&json)
}

/// The updates' folder under the cache directory.
fn folder(cache: &Path) -> PathBuf {
    cache.join("update")
}

/// The version an update replaced, and the folder its files are kept in, if one is kept.
pub fn previous(cache: &Path) -> Option<(Version, PathBuf)> {
    let kept = std::fs::read_dir(folder(cache).join("previous")).ok()?;
    kept.flatten().find_map(|entry| {
        let version = Version::parse(&entry.file_name().to_string_lossy())?;
        entry.path().is_dir().then(|| (version, entry.path()))
    })
}

/// Updates the programs in `install` to `release` on a thread: downloads its package into
/// `cache`, checks and opens it there, then puts its files in, keeping the ones they replace.
pub fn update(
    release: Release,
    install: PathBuf,
    cache: PathBuf,
    repaint: impl Fn() + Send + 'static,
) -> Arc<Install> {
    let job = Arc::new(Install::new(release.bytes));
    let out = job.clone();
    std::thread::spawn(move || {
        let folder = folder(&cache);
        let (package, opened) = (folder.join("package.zip"), folder.join("package"));
        let kept = folder.join("previous.new");
        let result = (|| {
            for made in [&opened, &kept] {
                let _ = std::fs::remove_dir_all(made);
                std::fs::create_dir_all(made).map_err(|e| at(e, made))?;
            }
            let url = &release.url;
            components::download(
                &components::agent(),
                url,
                &package,
                &release.sha256,
                &out,
                &repaint,
            )?;
            components::step(&out, tr("common.unpacking"), &repaint);
            let files = unpack(&package, &opened)?;
            if out.cancel.load(Ordering::Relaxed) {
                return Err(components::CANCELLED.to_owned());
            }
            components::step(
                &out,
                tr("launcher.updates.putting_the_new_version_in"),
                &repaint,
            );
            let keep = kept.join(Version::current().to_string());
            swap(&opened, &files, &install, Some(&keep))?;
            // The version replaced is the one a roll back returns to: an earlier one goes.
            let previous = folder.join("previous");
            let _ = std::fs::remove_dir_all(&previous);
            let _ = std::fs::rename(&kept, &previous);
            Ok(())
        })();
        for made in [&opened, &kept] {
            let _ = std::fs::remove_dir_all(made);
        }
        let _ = std::fs::remove_file(&package);
        let _ = out.outcome.set(result);
        repaint();
    });
    job
}

/// Puts the version an update replaced back in `install`, on a thread; it is kept no longer.
pub fn roll_back(
    install: PathBuf,
    cache: PathBuf,
    repaint: impl Fn() + Send + 'static,
) -> Arc<Install> {
    let job = Arc::new(Install::new(0));
    let out = job.clone();
    std::thread::spawn(move || {
        let result = (|| {
            let (_, kept) = previous(&cache).ok_or("no earlier version is kept")?;
            components::step(
                &out,
                tr("launcher.updates.putting_the_earlier_version_back"),
                &repaint,
            );
            let files = files_under(&kept).map_err(|e| at(e, &kept))?;
            if let Some(lacks) = lacking(&files) {
                return Err(format!("the version kept has no {lacks}"));
            }
            swap(&kept, &files, &install, None)?;
            let _ = std::fs::remove_dir_all(folder(&cache).join("previous"));
            Ok(())
        })();
        let _ = out.outcome.set(result);
        repaint();
    });
    job
}

fn at(e: std::io::Error, path: &Path) -> String {
    format!("{}: {e}", path.display())
}

/// The program `files` lacks, if it lacks one.
fn lacking(files: &[PathBuf]) -> Option<&'static str> {
    PROGRAMS
        .into_iter()
        .find(|program| !files.iter().any(|f| f == Path::new(program)))
}

/// Opens the package `archive` into `to` and returns its files, as paths under its one folder.
/// A package that names a file outside that folder, or lacks one of the two programs, is
/// refused.
fn unpack(archive: &Path, to: &Path) -> Result<Vec<PathBuf>, String> {
    let open = std::fs::File::open(archive).map_err(|e| at(e, archive))?;
    let broken = |e: zip::result::ZipError| format!("the package: {e}");
    let mut zip = zip::ZipArchive::new(open).map_err(broken)?;
    let mut top = None;
    let mut files = Vec::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(broken)?;
        let named = entry.name().map_err(broken)?.into_owned();
        // A name that climbs (`..`), even to stay inside, or starts at a root, is no file of
        // the package.
        let climbs = named.split(['/', '\\']).any(|part| part == "..");
        let path = entry
            .enclosed_name()
            .filter(|p| !climbs && p.components().all(|c| matches!(c, Component::Normal(_))))
            .ok_or_else(|| format!("the package names a file outside its folder: {named}"))?;
        let mut parts = path.components();
        let first = parts.next().map(|c| c.as_os_str().to_owned());
        if top.get_or_insert_with(|| first.clone()) != &first {
            return Err(format!("the package is not one folder: {named}"));
        }
        let file = parts.as_path();
        if entry.is_dir() || file.as_os_str().is_empty() {
            continue;
        }
        let path = to.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| at(e, parent))?;
        }
        let mut out = std::fs::File::create(&path).map_err(|e| at(e, &path))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("{named}: {e}"))?;
        files.push(file.to_owned());
    }
    match lacking(&files) {
        Some(program) => Err(format!("the package has no {program}")),
        None => Ok(files),
    }
}

/// Every file under `dir`, as paths under it.
fn files_under(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    fn walk(dir: &Path, under: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = under.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                walk(&entry.path(), &path, out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, Path::new(""), &mut out)?;
    Ok(out)
}

/// `path` with `suffix` after its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| at(e, parent))?;
    }
    std::fs::copy(from, to).map(drop).map_err(|e| at(e, to))
}

/// Puts `files` (paths under `from`) in `install`, each in the place of the file of its name
/// there, and leaves every other file of `install` alone. With `keep`, the files replaced are
/// copied there first.
///
/// The new files are first copied beside the old ones under another name, so a full disk
/// stops it with nothing changed. Then each old file is renamed away and its new one renamed
/// in: a program that is running can be renamed, though not written over. If a rename fails,
/// those made are undone and the install is as it was. The old files are then removed, but for
/// one that is running (this launcher), which the next launcher removes ([`clear_old`]).
pub fn swap(
    from: &Path,
    files: &[PathBuf],
    install: &Path,
    keep: Option<&Path>,
) -> Result<(), String> {
    if let Some(keep) = keep {
        for file in files.iter().filter(|f| install.join(f).is_file()) {
            copy(&install.join(file), &keep.join(file))?;
        }
    }
    let new = |file: &PathBuf| beside(&install.join(file), NEW);
    let old = |file: &PathBuf| beside(&install.join(file), OLD);
    let unstage = || {
        for file in files {
            let _ = std::fs::remove_file(new(file));
        }
    };
    if let Err(why) = files.iter().try_for_each(|f| copy(&from.join(f), &new(f))) {
        unstage();
        return Err(why);
    }
    // The files whose new one is in, and whether an old one stands beside each.
    let mut put: Vec<(&PathBuf, bool)> = Vec::new();
    let renamed = files.iter().try_for_each(|file| {
        let here = install.join(file);
        let had = here.exists();
        if had {
            std::fs::rename(&here, old(file)).map_err(|e| at(e, &here))?;
        }
        if let Err(e) = std::fs::rename(new(file), &here) {
            if had {
                let _ = std::fs::rename(old(file), &here);
            }
            return Err(at(e, &here));
        }
        put.push((file, had));
        Ok(())
    });
    if let Err(why) = renamed {
        for (file, had) in put.into_iter().rev() {
            let here = install.join(file);
            let _ = std::fs::remove_file(&here);
            if had {
                let _ = std::fs::rename(old(file), &here);
            }
        }
        unstage();
        return Err(why);
    }
    for file in files {
        let _ = std::fs::remove_file(old(file));
    }
    Ok(())
}

/// Puts away what a [`swap`] of `files` that was stopped midway left in `install`: an old file
/// with none in its place goes back there, and the others beside their names go.
pub fn settle(files: &[PathBuf], install: &Path) {
    for file in files {
        let here = install.join(file);
        if !here.exists() {
            let _ = std::fs::rename(beside(&here, OLD), &here);
        }
        for left in [NEW, OLD] {
            let _ = std::fs::remove_file(beside(&here, left));
        }
    }
}

/// Starts the launcher now in `install`, told the version it takes over from.
pub fn restart(install: &Path, from: Version) -> std::io::Result<()> {
    std::process::Command::new(install.join(LAUNCHER))
        .arg(UPDATED_FROM)
        .arg(from.to_string())
        .spawn()
        .map(drop)
}

/// The version this launcher was started from by an update, as its arguments `args` say.
pub fn updated_from(args: impl IntoIterator<Item = String>) -> Option<Version> {
    let mut args = args.into_iter().skip_while(|a| a != UPDATED_FROM);
    Version::parse(&args.nth(1)?)
}

/// Removes the programs an update renamed away in `install`, on a thread: the launcher that
/// started this one may still be ending, and its file is its until then.
pub fn clear_old(install: PathBuf) {
    std::thread::spawn(move || {
        for _ in 0..40 {
            let left = PROGRAMS.into_iter().any(|program| {
                let old = beside(&install.join(program), OLD);
                std::fs::remove_file(&old).is_err() && old.exists()
            });
            if !left {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test `name`.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tempo-launcher-update-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A zip at `path` of these names and contents; a name ending in `/` is a folder.
    fn zip_of(path: &Path, entries: &[(&str, &str)]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, stored).unwrap();
            } else {
                zip.start_file(*name, stored).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| format!("{}: {e}", path.display()))
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    const ANSWER: &str = r#"{
        "tag_name": "v0.3.1",
        "published_at": "2027-01-05T13:13:22Z",
        "body": "What is new.",
        "assets": [
            {"name": "notes.txt", "size": 3, "digest": "sha256:00",
             "browser_download_url": "https://github.com/sethwololo/tempo/releases/download/v0.3.1/notes.txt"},
            {"name": "tempo-0.3.1.zip", "size": 14063725,
             "digest": "sha256:d36efc42d1d1f7d3a50134d149a6777e08a209c2aca3e8296f9bbf1cd5f4e6d2",
             "browser_download_url": "https://github.com/sethwololo/tempo/releases/download/v0.3.1/tempo-0.3.1.zip"}
        ]
    }"#;

    #[test]
    fn a_version_is_three_numbers_and_orders_by_them() {
        assert_eq!(Version::parse("v0.2.0"), Some(Version(0, 2, 0)));
        assert_eq!(Version::parse("1.10.3"), Some(Version(1, 10, 3)));
        for none in ["", "v1.2", "1.2.3.4", "v1.2.3-rc1", "latest"] {
            assert_eq!(Version::parse(none), None, "{none}");
        }
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        assert!(Version(1, 0, 0) > Version(0, 99, 99));
        assert_eq!(Version(0, 2, 0).to_string(), "v0.2.0");
        assert_eq!(
            Version::parse(&Version::current().to_string()),
            Some(Version::current())
        );
    }

    #[test]
    fn a_release_is_read_from_github_s_answer() {
        let release = Release::read(ANSWER).unwrap();
        assert_eq!(release.version, Version(0, 3, 1));
        assert_eq!(release.published, "2027-01-05");
        assert_eq!(release.notes, "What is new.");
        assert_eq!(
            release.page,
            "https://github.com/sethwololo/tempo/releases/tag/v0.3.1"
        );
        assert!(release.url.ends_with("/v0.3.1/tempo-0.3.1.zip"));
        assert_eq!(release.bytes, 14_063_725);
        assert!(release.sha256.starts_with("d36efc42"));
    }

    #[test]
    fn a_release_without_its_package_its_hash_or_from_elsewhere_is_refused() {
        let refused = |answer: String| Release::read(&answer).unwrap_err();
        assert!(refused("not json".to_owned()).starts_with("GitHub's answer"));
        assert!(refused("{}".to_owned()).contains("names no release"));
        assert!(refused(ANSWER.replace("v0.3.1\",", "nightly\",")).contains("not named"));
        // Another version's package is not this release's.
        assert!(
            refused(ANSWER.replace("\"tempo-0.3.1.zip\"", "\"tempo-0.3.0.zip\""))
                .contains("has no tempo-0.3.1.zip")
        );
        assert!(
            refused(ANSWER.replace("sha256:d36e", "sha512:d36e")).contains("publishes no SHA-256")
        );
        assert!(refused(ANSWER.replace("d36efc42", "d36e")).contains("publishes no SHA-256"));
        let elsewhere = ANSWER.replace(
            "https://github.com/sethwololo/tempo/releases/download/v0.3.1/tempo-0.3.1.zip",
            "https://example.com/sethwololo/tempo/releases/download/v0.3.1/tempo-0.3.1.zip",
        );
        assert!(refused(elsewhere).contains("not among the project's releases"));
    }

    #[test]
    fn the_launcher_reads_the_version_it_was_updated_from() {
        let args = |list: &[&str]| list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            updated_from(args(&["tempo-launcher.exe", "--updated-from", "v0.2.0"])),
            Some(Version(0, 2, 0))
        );
        assert_eq!(updated_from(args(&["tempo-launcher.exe"])), None);
        assert_eq!(updated_from(args(&["x", "--updated-from"])), None);
        assert_eq!(updated_from(args(&["x", "--updated-from", "soon"])), None);
    }

    #[test]
    fn a_package_is_opened_as_the_files_of_its_folder() {
        let dir = scratch("opened");
        let (package, to) = (dir.join("p.zip"), dir.join("to"));
        zip_of(
            &package,
            &[
                ("tempo-0.3.1/", ""),
                ("tempo-0.3.1/tempo.exe", "program"),
                ("tempo-0.3.1/tempo-launcher.exe", "launcher"),
                ("tempo-0.3.1/README.md", "read me"),
                ("tempo-0.3.1/shader-replace/", ""),
                ("tempo-0.3.1/docs/a.txt", "a"),
            ],
        );
        let mut files = unpack(&package, &to).unwrap();
        files.sort();
        let expected = ["README.md", "docs/a.txt", "tempo-launcher.exe", "tempo.exe"];
        assert_eq!(files, expected.map(PathBuf::from));
        assert_eq!(read(&to.join("tempo.exe")), "program");
        assert_eq!(read(&to.join("docs").join("a.txt")), "a");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_package_that_lacks_a_program_or_names_a_file_outside_its_folder_is_refused() {
        let dir = scratch("refused");
        let package = dir.join("p.zip");
        let refused = |entries: &[(&str, &str)]| {
            zip_of(&package, entries);
            let to = dir.join("to");
            let _ = std::fs::remove_dir_all(&to);
            unpack(&package, &to).unwrap_err()
        };
        assert!(refused(&[("tempo-0.3.1/tempo.exe", "program")]).contains("no tempo-launcher.exe"));
        assert!(
            refused(&[("tempo-0.3.1/tempo-launcher.exe", "launcher")]).contains("no tempo.exe")
        );
        let both = [
            ("tempo-0.3.1/tempo.exe", "program"),
            ("tempo-0.3.1/tempo-launcher.exe", "launcher"),
        ];
        for outside in [
            "tempo-0.3.1/../../evil.exe",
            "tempo-0.3.1/sub/../evil.exe",
            "../evil.exe",
        ] {
            let why = refused(&[both[0], both[1], (outside, "evil")]);
            assert!(why.contains("outside its folder"), "{outside}: {why}");
        }
        // (a name from the root is read as one beside the folder)
        for beside in ["other/evil.exe", "/evil.exe", "evil.exe"] {
            let why = refused(&[both[0], both[1], (beside, "evil")]);
            assert!(why.contains("not one folder"), "{beside}: {why}");
        }
        // Not a zip at all.
        std::fs::write(&package, "half a download").unwrap();
        assert!(unpack(&package, &dir.join("to")).is_err());
        assert!(!dir.join("evil.exe").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An install of the version `v` in `dir`: the two programs, a note, and a file of the
    /// player's that no package holds.
    fn install_of(dir: &Path, v: &str) {
        std::fs::create_dir_all(dir.join("components")).unwrap();
        std::fs::write(dir.join("tempo.exe"), format!("program {v}")).unwrap();
        std::fs::write(dir.join("tempo-launcher.exe"), format!("launcher {v}")).unwrap();
        std::fs::write(dir.join("README.md"), format!("read me {v}")).unwrap();
        std::fs::write(dir.join("components").join("runtime.dll"), "theirs").unwrap();
    }

    #[test]
    fn a_swap_puts_the_new_files_in_keeps_the_old_and_leaves_the_rest() {
        let dir = scratch("swap");
        let (install, new, keep) = (dir.join("install"), dir.join("new"), dir.join("keep"));
        install_of(&install, "1");
        std::fs::create_dir_all(new.join("docs")).unwrap();
        std::fs::write(new.join("tempo.exe"), "program 2").unwrap();
        std::fs::write(new.join("tempo-launcher.exe"), "launcher 2").unwrap();
        std::fs::write(new.join("docs").join("new.txt"), "new in 2").unwrap();
        let files = files_under(&new).unwrap();
        swap(&new, &files, &install, Some(&keep)).unwrap();
        assert_eq!(read(&install.join("tempo.exe")), "program 2");
        assert_eq!(read(&install.join("tempo-launcher.exe")), "launcher 2");
        assert_eq!(read(&install.join("docs").join("new.txt")), "new in 2");
        // What the package does not hold stays, and nothing is left beside the files.
        assert_eq!(read(&install.join("README.md")), "read me 1");
        assert_eq!(
            read(&install.join("components").join("runtime.dll")),
            "theirs"
        );
        assert_eq!(
            names(&install),
            [
                "README.md",
                "components",
                "docs",
                "tempo-launcher.exe",
                "tempo.exe"
            ]
        );
        // The files replaced are kept, and only they.
        assert_eq!(names(&keep), ["tempo-launcher.exe", "tempo.exe"]);
        assert_eq!(read(&keep.join("tempo.exe")), "program 1");

        // The way back: the files kept, put in the same way.
        let kept = files_under(&keep).unwrap();
        swap(&keep, &kept, &install, None).unwrap();
        assert_eq!(read(&install.join("tempo.exe")), "program 1");
        assert_eq!(read(&install.join("tempo-launcher.exe")), "launcher 1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_swap_that_fails_midway_leaves_the_install_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("undone");
        let (install, new) = (dir.join("install"), dir.join("new"));
        install_of(&install, "1");
        std::fs::create_dir_all(&new).unwrap();
        for name in ["README.md", "tempo-launcher.exe", "tempo.exe", "added.txt"] {
            std::fs::write(new.join(name), format!("{name} 2")).unwrap();
        }
        // In this order the first two are in when the third, held open with nothing shared
        // (as no running program's file is), cannot be renamed away.
        let files =
            ["added.txt", "README.md", "tempo.exe", "tempo-launcher.exe"].map(PathBuf::from);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(install.join("tempo.exe"))
            .unwrap();
        let why = swap(&new, &files, &install, None).unwrap_err();
        assert!(why.contains("tempo.exe"), "{why}");
        drop(held);
        assert_eq!(read(&install.join("README.md")), "read me 1");
        assert_eq!(read(&install.join("tempo.exe")), "program 1");
        assert_eq!(read(&install.join("tempo-launcher.exe")), "launcher 1");
        assert_eq!(
            names(&install),
            ["README.md", "components", "tempo-launcher.exe", "tempo.exe"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_version_kept_for_a_roll_back_is_found_by_its_folder_s_name() {
        let cache = scratch("previous");
        assert_eq!(previous(&cache), None);
        let kept = folder(&cache).join("previous").join("v0.2.0");
        std::fs::create_dir_all(&kept).unwrap();
        assert_eq!(previous(&cache), Some((Version(0, 2, 0), kept)));
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn the_old_programs_are_removed_at_the_next_start() {
        let dir = scratch("old");
        install_of(&dir, "2");
        std::fs::write(dir.join("tempo-launcher.exe.old"), "launcher 1").unwrap();
        std::fs::write(dir.join("notes.old"), "the player's").unwrap();
        clear_old(dir.clone());
        for _ in 0..100 {
            if !dir.join("tempo-launcher.exe.old").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!dir.join("tempo-launcher.exe.old").exists());
        assert!(dir.join("notes.old").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
