//! What the launcher runs: the game (`tempo run <game> --execute`) and the
//! pipelines' precompile (`tempo precompile`), each a child process with
//! no console ([`Job`]), its output read line by line into a log the pages
//! show and into a file of its own (`<data>/logs/<date> <time>.log`).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::choices::Choices;

/// The variables safe mode sets: the layer's own picture options off,
/// over the settings file (each wins over it; `tempo_game::settings`).
pub const SAFE_MODE: &[(&str, &str)] = &[
    ("TEMPO_UPSCALER", "off"),
    ("TEMPO_FRAME_GENERATION", "0"),
    ("TEMPO_REFLEX", "off"),
];

/// Lines the log keeps in memory; the file has them all.
const KEPT: usize = 50_000;

/// What a run starts from.
pub struct Launch<'a> {
    /// `tempo.exe`.
    pub tempo: &'a Path,
    pub game: &'a Path,
    pub choices: &'a Choices,
    /// The data directory, the run's working directory.
    pub data: &'a Path,
}

/// The command a launch runs.
pub fn command(launch: &Launch) -> Command {
    let c = launch.choices;
    let mut cmd = Command::new(launch.tempo);
    cmd.arg("run")
        .arg(launch.game)
        .arg("--execute")
        .args(["--console", c.console.arg()]);
    if let Some(profile) = &c.profile {
        cmd.args(["--profile", profile]);
    }
    if let Some(mb) = c.stream_budget {
        cmd.arg("--stream-budget").arg(mb.to_string());
    }
    if let Some(mb) = c.card_budget {
        cmd.arg("--card-budget").arg(mb.to_string());
    }
    if c.safe_mode {
        cmd.envs(SAFE_MODE.iter().copied());
    }
    if c.easter_egg {
        cmd.env(tempo_theme::easter_egg::VAR, "1");
    }
    // What the layer reads only at its start, from the title's settings file (the launcher's
    // Settings page and the game's menu write it).
    if let Some(path) = settings_file(launch.data, launch.game) {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| tempo_game::settings::file::default_text());
        launch_env(&mut cmd, &tempo_game::settings::file::File::parse(&text));
    }
    piped(&mut cmd, launch.data);
    cmd
}

/// The title's settings file for the game `game`: `<data>/<title>/settings.ini`.
pub fn settings_file(data: &Path, game: &Path) -> Option<PathBuf> {
    let title = tempo_core::title::Title::beside(game.parent()?);
    Some(data.join(title.folder_name()).join("settings.ini"))
}

/// Gives the run each option read only at its start that `file` sets, in its variable: what
/// the choice gives it (`Choice::variable`; a choice whose variable is left out leaves the
/// run's default), or a value it does not list as it is.
fn launch_env(cmd: &mut Command, file: &tempo_game::settings::file::File) {
    for def in tempo_game::settings::SETTINGS
        .iter()
        .filter(|s| s.at_launch())
    {
        let Some(var) = def.env else { continue };
        match crate::pages::settings::current(file, def) {
            Ok(None) => {}
            Ok(Some(i)) => {
                if let Some(value) = def.choices[i].variable() {
                    cmd.env(var, value);
                }
            }
            Err(text) => {
                cmd.env(var, text);
            }
        }
    }
}

/// The command that makes the pipelines of earlier runs into the cache.
pub fn precompile(tempo: &Path, data: &Path) -> Command {
    let mut cmd = Command::new(tempo);
    cmd.arg("precompile");
    piped(&mut cmd, data);
    cmd
}

/// A child of the launcher's: no console, its output to pipes, in the data
/// directory.
fn piped(cmd: &mut Command, data: &Path) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The log is read as text: no colour codes in it.
    cmd.env("NO_COLOR", "1")
        .current_dir(data)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
}

/// The output of the current or the last job.
#[derive(Default)]
pub struct Log {
    /// The last [`KEPT`] lines.
    pub lines: std::collections::VecDeque<String>,
    /// Lines let go from the front.
    pub dropped: usize,
    /// The run's file, and the open file the lines go to.
    pub path: Option<PathBuf>,
    file: Option<std::fs::File>,
}

impl Log {
    fn push(&mut self, line: String) {
        if let Some(file) = &mut self.file {
            // A full disk loses the file's lines, not the run.
            let _ = writeln!(file, "{line}");
        }
        if self.lines.len() == KEPT {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(line);
    }
}

pub enum State {
    Idle,
    Running {
        since: Instant,
    },
    Ended {
        code: Option<i32>,
        after: Duration,
    },
    /// Ended by [`Job::stop`].
    Stopped {
        after: Duration,
    },
    Failed(String),
}

pub struct Job {
    child: Option<Child>,
    /// [`Job::stop`] was asked for this run.
    stopping: bool,
    pub state: State,
    pub log: Arc<Mutex<Log>>,
}

impl Default for Job {
    fn default() -> Job {
        Job {
            child: None,
            stopping: false,
            state: State::Idle,
            log: Arc::default(),
        }
    }
}

impl Job {
    pub fn running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }

    /// Starts `cmd`; its output goes to a new log, whose file is named
    /// by the time and `name`.
    pub fn start(&mut self, cmd: Command, data: &Path, name: &str, ctx: &eframe::egui::Context) {
        if self.running() {
            return;
        }
        self.stopping = false;
        self.state = match self.spawn(cmd, data, name, ctx) {
            Ok(()) => State::Running {
                since: Instant::now(),
            },
            Err(e) => State::Failed(format!("{e:#}")),
        };
    }

    fn spawn(
        &mut self,
        mut cmd: Command,
        data: &Path,
        name: &str,
        ctx: &eframe::egui::Context,
    ) -> Result<()> {
        let logs = data.join("logs");
        std::fs::create_dir_all(&logs).with_context(|| format!("creating {}", logs.display()))?;
        let path = logs.join(format!("{}{name}.log", stamp()));
        let file =
            std::fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        keep_last(&logs, name, KEPT_LOGS);
        *self.log.lock().unwrap() = Log {
            path: Some(path),
            file: Some(file),
            ..Log::default()
        };
        self.log.lock().unwrap().push(format!("launcher: {cmd:?}"));
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}", cmd.get_program().to_string_lossy()))?;
        // The game's window takes the focus when it shows (`tempo-hle` `lifecycle`): Windows lets a
        // process bring its window forward only when the one in front allows it, and the
        // launcher is in front as Play is pressed.
        // SAFETY: a plain call with the child's process id.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id())
        };
        let out = child.stdout.take().expect("piped");
        let err = child.stderr.take().expect("piped");
        read_into(out, self.log.clone(), ctx.clone());
        read_into(err, self.log.clone(), ctx.clone());
        self.child = Some(child);
        Ok(())
    }

    /// Notes the end of a run that ended.
    pub fn poll(&mut self) {
        let (State::Running { since }, Some(child)) = (&self.state, &mut self.child) else {
            return;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                self.state = if self.stopping {
                    State::Stopped {
                        after: since.elapsed(),
                    }
                } else {
                    State::Ended {
                        code: status.code(),
                        after: since.elapsed(),
                    }
                };
                self.child = None;
            }
            Ok(None) => {}
            Err(e) => {
                self.state = State::Failed(format!("waiting for it: {e}"));
                self.child = None;
            }
        }
    }

    /// Ends the run at once, as a crash would.
    pub fn stop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            self.stopping = true;
            self.log
                .lock()
                .unwrap()
                .push("launcher: stopped".to_owned());
        }
    }
}

/// Reads `pipe` line by line into `log` until it closes, on a thread of
/// its own.
fn read_into(pipe: impl Read + Send + 'static, log: Arc<Mutex<Log>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&bytes);
                    let line = line.trim_end_matches(['\r', '\n']).to_owned();
                    log.lock().unwrap().push(line);
                    ctx.request_repaint();
                }
            }
        }
    });
}

/// The logs kept of each kind (runs, precompiles): the newest, the one just made among them.
pub const KEPT_LOGS: usize = 6;

/// Deletes all but the newest `keep` logs in `logs` of the kind `name` names (`""` for a run's,
/// `" precompile"`): those whose name is a [`stamp`] followed by `name`. Their names sort as
/// their times do.
fn keep_last(logs: &Path, name: &str, keep: usize) {
    let Ok(entries) = std::fs::read_dir(logs) else {
        return;
    };
    let mut ours: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_log_of(p, name))
        .collect();
    ours.sort();
    let gone = ours.len().saturating_sub(keep);
    for old in &ours[..gone] {
        let _ = std::fs::remove_file(old);
    }
}

/// Whether `path` is a log named by a [`stamp`] and then `name`.
fn is_log_of(path: &Path, name: &str) -> bool {
    let Some(file) = path.file_name().and_then(|f| f.to_str()) else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".log") else {
        return false;
    };
    // `2026-12-08 21-30-05`: 19 characters, digits where the stamp has them.
    let (time, rest) = stem.split_at(stem.len().min(19));
    let shaped = time.len() == 19
        && time.char_indices().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => c == '-',
            10 => c == ' ',
            _ => c.is_ascii_digit(),
        });
    shaped && rest == name
}

/// The local date and time, for a log's name: `2026-12-08 21-30-05`.
pub fn stamp() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: writes the structure it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_logs_of_a_kind_are_kept() {
        let dir = std::env::temp_dir().join(format!("tempo-logs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut runs = Vec::new();
        for m in 0..9 {
            let run = format!("2026-12-10 15-{m:02}-00.log");
            std::fs::write(dir.join(&run), "").unwrap();
            std::fs::write(
                dir.join(format!("2026-12-10 15-{m:02}-30 precompile.log")),
                "",
            )
            .unwrap();
            runs.push(run);
        }
        std::fs::write(dir.join("launcher-crash.log"), "").unwrap();
        keep_last(&dir, "", 6);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let kept_runs: Vec<&String> = left
            .iter()
            .filter(|f| is_log_of(&dir.join(f), ""))
            .collect();
        assert_eq!(kept_runs, runs[3..].iter().collect::<Vec<_>>());
        // The precompiles and the crash log are another kind, untouched.
        assert_eq!(
            left.iter()
                .filter(|f| f.ends_with(" precompile.log"))
                .count(),
            9
        );
        assert!(left.iter().any(|f| f == "launcher-crash.log"));
        keep_last(&dir, " precompile", 6);
        let precompiles = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(" precompile.log"))
            .count();
        assert_eq!(precompiles, 6);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    use crate::choices::Console;

    fn args(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn env(cmd: &Command, key: &str) -> Option<String> {
        cmd.get_envs()
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn a_launch_passes_the_choices_on() {
        let choices = Choices {
            profile: Some("Ana".to_owned()),
            console: Console::SeriesS,
            stream_budget: Some(6000),
            ..Choices::default()
        };
        // The settings file's options read at the start: a choice gives its variable what the
        // runtime reads, or leaves it out; a size not listed goes as it is.
        let file = tempo_game::settings::file::File::parse(
            "[display]\nresolution = 2560x1440\nhdr = off\n[effects]\nvignette = off\n[game]\nmovies = skip intros\n",
        );
        let mut cmd = Command::new("tempo.exe");
        launch_env(&mut cmd, &file);
        assert_eq!(env(&cmd, "TEMPO_RESOLUTION").as_deref(), Some("2560x1440"));
        assert_eq!(env(&cmd, "TEMPO_NO_VIGNETTE").as_deref(), Some("1"));
        assert_eq!(env(&cmd, "TEMPO_SKIP_BINK").as_deref(), Some("1"));
        assert_eq!(env(&cmd, "TEMPO_HDR"), None);
        let launch = Launch {
            tempo: Path::new("tempo.exe"),
            game: Path::new(r"C:\Games\title\game.exe"),
            choices: &choices,
            data: Path::new(r"C:\data"),
        };
        let cmd = command(&launch);
        assert_eq!(
            args(&cmd),
            [
                "run",
                r"C:\Games\title\game.exe",
                "--execute",
                "--console",
                "series-s",
                "--profile",
                "Ana",
                "--stream-budget",
                "6000"
            ]
        );
        assert_eq!(env(&cmd, "NO_COLOR").as_deref(), Some("1"));
        assert_eq!(env(&cmd, "TEMPO_UPSCALER"), None);
        assert_eq!(env(&cmd, "TEMPO_RESOLUTION"), None);
    }

    #[test]
    fn safe_mode_turns_the_layer_s_options_off() {
        let choices = Choices {
            safe_mode: true,
            ..Choices::default()
        };
        let launch = Launch {
            tempo: Path::new("tempo.exe"),
            game: Path::new("game.exe"),
            choices: &choices,
            data: Path::new("."),
        };
        let cmd = command(&launch);
        for (key, value) in SAFE_MODE {
            assert_eq!(env(&cmd, key).as_deref(), Some(*value));
        }
        assert!(!args(&cmd).contains(&"--profile".to_owned()));
    }

    #[test]
    fn the_log_keeps_its_last_lines() {
        let mut log = Log::default();
        for n in 0..KEPT + 3 {
            log.push(n.to_string());
        }
        assert_eq!(log.dropped, 3);
        assert_eq!(log.lines.front().map(String::as_str), Some("3"));
    }
}
