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
    // What the title takes only at its start, in each option's variable:
    // what the choice gives it (`Choice::variable`; a choice whose
    // variable is left out leaves the run's default), or the text as it is.
    for (key, text) in &c.at_launch {
        let Some(def) = tempo_game::settings::SETTINGS
            .iter()
            .find(|s| s.key == key && s.at_launch())
        else {
            continue;
        };
        let Some(var) = def.env else { continue };
        let choice = def
            .choices
            .iter()
            .find(|ch| ch.text.eq_ignore_ascii_case(text));
        match choice.map(|ch| ch.variable()) {
            Some(Some(value)) => {
                cmd.env(var, value);
            }
            Some(None) => {}
            None => {
                cmd.env(var, text);
            }
        }
    }
    piped(&mut cmd, launch.data);
    cmd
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
        let at_launch = Choices {
            at_launch: [("resolution".to_owned(), "2560x1440".to_owned())].into(),
            ..choices.clone()
        };
        let cmd = command(&Launch {
            tempo: Path::new("tempo.exe"),
            game: Path::new("game.exe"),
            choices: &at_launch,
            data: Path::new("."),
        });
        assert_eq!(env(&cmd, "TEMPO_RESOLUTION").as_deref(), Some("2560x1440"));
        // A choice gives its variable what the runtime reads, or leaves it out.
        let switches = Choices {
            at_launch: [
                ("vignette".to_owned(), "off".to_owned()),
                ("movies".to_owned(), "skip intros".to_owned()),
                ("hdr".to_owned(), "off".to_owned()),
            ]
            .into(),
            ..choices.clone()
        };
        let cmd = command(&Launch {
            tempo: Path::new("tempo.exe"),
            game: Path::new("game.exe"),
            choices: &switches,
            data: Path::new("."),
        });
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
