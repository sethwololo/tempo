//! This computer against what the layer needs, as `tempo check` answers
//! (run once, when the launcher opens): the card and its driver, the
//! Direct3D 12 runtime, the vendors' runtimes a run finds, the processor
//! and Windows. Asked again once a component is installed or removed.

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// `tempo check`'s lines, by their keys.
pub struct System(BTreeMap<String, String>);

/// How a finding weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// A run cannot work.
    Blocks,
    /// A run works with less, or untested.
    Warns,
    /// Worth knowing.
    Notes,
}

impl System {
    pub fn parse(text: &str) -> System {
        System(
            text.lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    fn nvidia(&self) -> bool {
        self.get("vendor") == Some("10DE")
    }

    /// The card in one line: its name, memory and driver.
    pub fn card(&self) -> String {
        let mut line = self.get("adapter").unwrap_or("no card found").to_owned();
        if let Some(mb) = self
            .get("memory")
            .and_then(|m| m.trim_end_matches(" MB").parse::<u64>().ok())
        {
            line.push_str(&format!(", {:.0} GB", mb as f64 / 1024.0));
        }
        if let Some(driver) = self.get("driver") {
            line.push_str(&format!(", driver {driver}"));
            if self.nvidia()
                && let Some(release) = nvidia_release(driver)
            {
                line.push_str(&format!(" ({release})"));
            }
        }
        line
    }

    /// The processor in one line.
    pub fn processor(&self) -> String {
        format!(
            "{}, {} threads",
            self.get("processor").unwrap_or("unknown"),
            self.get("threads").unwrap_or("?")
        )
    }

    /// What stands in a run's way or changes it, worst first.
    pub fn findings(&self) -> Vec<(Weight, String)> {
        let mut out = Vec::new();
        match self.get("device") {
            Some("yes") => {
                if self.get("barriers") != Some("yes") {
                    out.push((
                        Weight::Blocks,
                        "The card's driver has no Direct3D 12 enhanced barriers, which the layer requires: update the driver.".to_owned(),
                    ));
                }
                if self.get("mesh") != Some("yes") {
                    out.push((
                        Weight::Warns,
                        "No mesh shaders at shader model 6.6: the title's mesh programs are skipped, and what they draw is missing.".to_owned(),
                    ));
                }
            }
            Some(no) => out.push((
                Weight::Blocks,
                format!(
                    "No Direct3D 12 device on this card ({}).",
                    no.trim_start_matches("no: ")
                ),
            )),
            None => {}
        }
        if self.get("vendor").is_some() && !self.nvidia() {
            out.push((
                Weight::Warns,
                "The layer is made for NVIDIA cards: this one is untested.".to_owned(),
            ));
        }
        if let Some(build) = self.get("windows").and_then(|b| b.parse::<u32>().ok())
            && build < 22_000
        {
            out.push((
                Weight::Warns,
                format!("The layer is made for Windows 11; this is Windows build {build}."),
            ));
        }
        if let Some(missing) = self.get("software").filter(|s| *s != "none") {
            out.push((
                Weight::Notes,
                format!("This processor lacks some of the console's instructions ({missing}): the layer does them in software, more slowly."),
            ));
        }
        if let Some(runtime) = self.get("runtime")
            && !runtime.starts_with("Agility")
        {
            out.push((
                Weight::Notes,
                "Windows' own Direct3D 12 runtime is used: the layer prefers the Agility SDK's (Components installs it).".to_owned(),
            ));
        }
        if let Some(why) = self.get("dlss").and_then(|v| v.strip_prefix("no: ")) {
            out.push((Weight::Notes, format!("No DLSS upscaling: {why}.")));
        }
        if let Some(why) = self.get("streamline").and_then(|v| v.strip_prefix("no: ")) {
            out.push((
                Weight::Notes,
                format!("No DLSS frame generation, which needs NVIDIA Streamline (Components installs it): {why}."),
            ));
        }
        out
    }
}

/// NVIDIA's release number of a driver Windows numbers `32.0.16.2147`:
/// the last digit of the third part and the fourth, as `621.47`.
fn nvidia_release(driver: &str) -> Option<String> {
    let parts: Vec<u32> = driver
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let [_, _, c, d] = parts[..] else { return None };
    let n = (c % 10) * 10_000 + d;
    Some(format!("{}.{:02}", n / 100, n % 100))
}

/// Runs `tempo check` on a thread; its answer, or why there is none.
pub fn check(tempo: &Path, ctx: &eframe::egui::Context) -> Arc<OnceLock<Result<System, String>>> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Arc::new(OnceLock::new());
    let (tempo, answer, ctx) = (tempo.to_owned(), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let ran = std::process::Command::new(&tempo)
            .arg("check")
            .env("NO_COLOR", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let found = match ran {
            Ok(o) if o.status.success() => Ok(System::parse(&String::from_utf8_lossy(&o.stdout))),
            Ok(o) => Err(format!("tempo check ended with {}", o.status)),
            Err(e) => Err(format!("{}: {e}", tempo.display())),
        };
        let _ = answer.set(found);
        ctx.request_repaint();
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "adapter        NVIDIA GeForce RTX 4090
vendor         10DE
memory         24138 MB
driver         32.0.16.2147
runtime        Agility SDK 620 (D3D12\\D3D12Core.dll)
device         yes
barriers       yes
mesh           yes
dlss           yes
streamline     yes
fsr            no: no FidelityFX loader at x
windows        26300
processor      AMD Ryzen 7 9800X3D 8-Core Processor
threads        16
software       none
";

    #[test]
    fn a_computer_with_all_the_layer_needs_has_no_findings() {
        let s = System::parse(GOOD);
        assert!(s.findings().is_empty());
        assert_eq!(
            s.card(),
            "NVIDIA GeForce RTX 4090, 24 GB, driver 32.0.16.2147 (621.47)"
        );
        assert_eq!(
            s.processor(),
            "AMD Ryzen 7 9800X3D 8-Core Processor, 16 threads"
        );
    }

    #[test]
    fn what_is_missing_is_found_worst_first() {
        let text = GOOD
            .replace("barriers       yes", "barriers       no")
            .replace("software       none", "software       clzero rdpru")
            .replace("vendor         10DE", "vendor         1002");
        let weights: Vec<Weight> = System::parse(&text)
            .findings()
            .iter()
            .map(|f| f.0)
            .collect();
        assert_eq!(weights, [Weight::Blocks, Weight::Warns, Weight::Notes]);
    }

    #[test]
    fn nvidia_s_release_is_read_from_windows_numbering() {
        assert_eq!(nvidia_release("32.0.15.6094").as_deref(), Some("560.94"));
        assert_eq!(nvidia_release("31.0.15.3623").as_deref(), Some("536.23"));
        assert_eq!(nvidia_release("bad"), None);
    }
}
