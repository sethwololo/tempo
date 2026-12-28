//! The benchmark (`tempo benchmark <game>`): the title started straight into its world, a camera
//! of ours flown through a few scenes of it ([`scenes`]) with the player's settings, and each
//! scene's frames measured (`tempo_gpu::benchmark`) into a report the launcher shows
//! (`tempo_core::benchmark`).
//!
//! - The start: the title's notices, start screen and opening are left out by changes to its
//!   code (`tempo_game::benchmark`), so that nothing has to be pressed. Its storage and saves are
//!   a folder of the benchmark's own, empty at each start (`crate::run`): it begins a new game
//!   each time, and the player's are neither read nor written.
//! - The scenes: the title's own script functions ([`script`]) set the hour, the weather and the
//!   camera, called on the thread that runs its scripts, right after one of them ([`tick`]).
//! - What is not the player's to choose in it ([`VARIABLES`]): no frame rate limit nearer than
//!   240, no wait for the screen, no mod and no movie, so that two runs measure the same.
//!
//! After VIrage 0.7.3 (GPL-3.0-or-later): how the title is taken straight into its world, where
//! its scripts can be joined, and the order a scene is made in.

mod scenes;
mod script;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tempo_core::benchmark::{self as report, Report};
use tempo_game::benchmark::Benchmark;
use tempo_gpu::benchmark as measure;
use tempo_hle::benchmark::{self as shown, Card};

use scenes::{Place, Scene};
use script::{Entity, Script};

/// What a benchmark's run is given whatever the settings say.
pub const VARIABLES: &[(&str, &str)] = &[
    // The most the title's own limit takes: none, in what a PC gets of it.
    ("TEMPO_FRAME_RATE", "240"),
    (tempo_game::settings::MODS_VAR, "0"),
    ("TEMPO_SKIP_BINK", "1"),
    // The same world for everyone.
    ("TEMPO_ULTIMATE", "0"),
];

/// The camera's field of view, in degrees.
const VIEW: f32 = 50.0;
/// The mode of the title's story for so many frames in a row, before its script functions are
/// called: they reach things that are not there yet while it loads.
const STORY_FRAMES: u32 = 30;
/// A thread's scripts are joined until it has run none for so long.
const PINNED_FOR: Duration = Duration::from_millis(250);
/// The title is given so long to have its world there, not counting the time shaders are made.
const START: Duration = Duration::from_secs(180);
/// A thread that asks for room for descriptors before the title set their rings up waits for it
/// so long: they came within a second of the first draws' (docs/notes/benchmark.md).
const RINGS: Duration = Duration::from_secs(30);
/// A character this near a place is there, in metres.
const THERE: f32 = 5.0;
const TRAVEL: Duration = Duration::from_secs(20);
const ASK_AGAIN: Duration = Duration::from_secs(6);
/// The way flown once under the card, so that what is seen from it is loaded and its shaders made.
const PREVIEW: f32 = 3.0;
/// The picture without the card before the frames count.
const LEAD: Duration = Duration::from_millis(700);
/// Between the player's character let go and the teleport: with both in one frame, the title's
/// physics once walked a contact that was gone (2026-12-24).
const LEAVE: Duration = Duration::from_millis(500);
/// How long a script that may own a camera is waited for.
const OWNER: Duration = Duration::from_secs(20);
/// The scripts that may own a camera are watched for so long before one is made: each runs every
/// frame.
const WATCH: Duration = Duration::from_secs(1);
/// The picture is the camera's when drawn from this near where it was put, in metres. The
/// player's own camera is some two metres from a character that stands there.
const ASIDE: f32 = 0.5;
/// How long the picture may come from elsewhere before the camera is taken for lost, and how
/// many times a scene is begun again for it.
const ASTRAY: Duration = Duration::from_secs(1);
const AGAIN: u32 = 5;
const ELSEWHERE: &str = "the picture is drawn from elsewhere";

/// What a run is asked to measure.
pub struct Asked {
    scenes: Vec<Scene>,
    /// The scenes' text, hashed.
    set: String,
}

impl Asked {
    /// The scenes of `file`, ours without one.
    pub fn read(file: Option<&Path>) -> Result<Asked> {
        let text = match file {
            Some(file) => std::fs::read_to_string(file)
                .with_context(|| format!("reading {}", file.display()))?,
            None => scenes::OWN.to_owned(),
        };
        // (a checkout may end its lines otherwise)
        let set = blake3::hash(text.replace('\r', "").as_bytes()).to_hex()[..16].to_owned();
        let scenes = scenes::read(&text).map_err(anyhow::Error::msg)?;
        Ok(Asked { scenes, set })
    }
}

/// Empties the folder the title's storage and saves of a benchmark are in: `<title>/benchmark`.
pub fn fresh_storage(title: &Path) -> Result<PathBuf> {
    let folder = title.join("benchmark");
    if folder.exists() {
        std::fs::remove_dir_all(&folder)
            .with_context(|| format!("emptying {}", folder.display()))?;
    }
    let storage = folder.join("storage");
    std::fs::create_dir_all(&storage).with_context(|| format!("creating {}", storage.display()))?;
    Ok(storage)
}

type StartScript = unsafe extern "C" fn(u64, usize) -> u64;
type ScriptCall = unsafe extern "C" fn(usize, usize, u32, usize, usize, u32) -> i64;
type Descriptors = unsafe extern "C" fn(u32, u32, u32) -> u64;

static TABLE: Mutex<Option<&'static Benchmark>> = Mutex::new(None);
static START_SCRIPT: AtomicUsize = AtomicUsize::new(0);
static SCRIPT_CALL: AtomicUsize = AtomicUsize::new(0);
static DESCRIPTORS: AtomicUsize = AtomicUsize::new(0);
/// Where the title's pointer that says its descriptor rings are set up is.
static DESCRIPTORS_READY: AtomicUsize = AtomicUsize::new(0);
static DIRECTOR: Mutex<Option<Director>> = Mutex::new(None);

/// In place of the title's function that starts a script: the opening's are refused, as when a
/// start fails.
unsafe extern "C" fn start_script(name: u64, args: usize) -> u64 {
    let table = *TABLE.lock().unwrap_or_else(PoisonError::into_inner);
    if table.is_some_and(|t| t.refused.contains(&(name as u32))) {
        return 0;
    }
    // SAFETY: the title's own function, kept before this one took its place, with what it was
    // called with.
    unsafe {
        let original: StartScript = std::mem::transmute(START_SCRIPT.load(Ordering::Acquire));
        original(name, args)
    }
}

/// In place of the title's function that runs a script's function: that, and after the outermost
/// of a thread, [`tick`].
unsafe extern "C" fn script_call(
    thread: usize,
    function: usize,
    arg_count: u32,
    args: usize,
    results: usize,
    result_count: u32,
) -> i64 {
    thread_local! {
        static DEPTH: Cell<u32> = const { Cell::new(0) };
    }
    DEPTH.set(DEPTH.get() + 1);
    // SAFETY: the title's function as it was, with what it was called with.
    let result = unsafe {
        let original: ScriptCall = std::mem::transmute(SCRIPT_CALL.load(Ordering::Acquire));
        original(thread, function, arg_count, args, results, result_count)
    };
    DEPTH.set(DEPTH.get() - 1);
    if DEPTH.get() == 0 {
        tick();
    }
    result
}

/// In place of the title's function that takes room for descriptors: that, once their rings are
/// set up. Until then it would stop the title.
unsafe extern "C" fn descriptors(size: u32, align: u32, ring: u32) -> u64 {
    // SAFETY: a pointer of the title's data, in its image for as long as the process lives.
    let ready = unsafe { &*(DESCRIPTORS_READY.load(Ordering::Relaxed) as *const AtomicUsize) };
    if ready.load(Ordering::Acquire) == 0 {
        rings_awaited(ready, size, ring);
    }
    // SAFETY: the title's function as it was, with what it was called with.
    unsafe {
        let original: Descriptors = std::mem::transmute(DESCRIPTORS.load(Ordering::Acquire));
        original(size, align, ring)
    }
}

#[cold]
fn rings_awaited(ready: &AtomicUsize, size: u32, ring: u32) {
    let since = Instant::now();
    while ready.load(Ordering::Acquire) == 0 && since.elapsed() < RINGS {
        std::thread::sleep(Duration::from_millis(1));
    }
    tracing::info!(
        "benchmark: {size:#x} bytes of descriptors were asked of ring {ring} before it was set up: \
         waited {} ms, {}",
        since.elapsed().as_millis(),
        if ready.load(Ordering::Acquire) == 0 {
            "and it still is not"
        } else {
            "and it is now"
        }
    );
}

/// Makes the title at `base` a benchmark's: before it runs. `data` is the data directory the
/// report goes to, `settings` the player's settings file.
pub fn install(
    blake3_hex: &str,
    base: usize,
    asked: Asked,
    data: PathBuf,
    settings: &Path,
) -> Result<()> {
    let table = tempo_game::benchmark::table(blake3_hex)
        .context("the benchmark does not know this version of the game")?;
    // SAFETY: the table is of this exact image (its hash), mapped at `base`, whose code does not
    // run yet; the bytes are compared first. `script_call` and `descriptors` have the signatures
    // of what they replace.
    unsafe {
        for c in table.changes {
            tempo_loader::patch(base + c.rva, c.old, c.new)?;
        }
        tempo_loader::detour(
            base + table.script_call.rva,
            table.script_call.entry,
            table.script_call.rip_relative,
            script_call as *const () as usize,
            &SCRIPT_CALL,
        )?;
        DESCRIPTORS_READY.store(base + table.descriptors_ready, Ordering::Relaxed);
        tempo_loader::detour(
            base + table.descriptors.rva,
            table.descriptors.entry,
            table.descriptors.rip_relative,
            descriptors as *const () as usize,
            &DESCRIPTORS,
        )?;
    }
    *TABLE.lock().unwrap_or_else(PoisonError::into_inner) = Some(table);
    std::thread::Builder::new()
        .name("tempo: benchmark start".into())
        .spawn(move || take_start_script(base, table))?;
    let text = std::fs::read_to_string(settings).unwrap_or_default();
    let director = Director {
        // SAFETY: as above; the director is asked only from `tick`.
        script: unsafe { Script::new(base, table) },
        mode: base + table.mode,
        table,
        scenes: asked.scenes,
        report: Report {
            tempo: env!("CARGO_PKG_VERSION").to_owned(),
            set: asked.set,
            settings: changed(&text),
            system: report::System {
                processor: crate::check::brand(),
                threads: std::thread::available_parallelism().map_or(0, |n| n.get() as u32),
                windows: crate::check::windows_build(),
                ..measure::system()
            },
            ..Report::default()
        },
        data,
        current: 0,
        stage: Stage::Start {
            waited: Duration::ZERO,
            last: Instant::now(),
            story: 0,
        },
        player: None,
        camera: 0,
        looks_from: [0.0; 3],
        again: 0,
        card: None,
    };
    println!(
        "benchmark      {} scenes, {:.0} s measured",
        director.scenes.len(),
        director.scenes.iter().map(|s| s.seconds).sum::<f32>()
    );
    director.place_card(0);
    *DIRECTOR.lock().unwrap_or_else(PoisonError::into_inner) = Some(director);
    measure::start();
    Ok(())
}

/// The options `text`, a settings file, has at something else than their default, in the pages'
/// order: those a frame's cost may hang on, and not what the benchmark sets itself.
fn changed(text: &str) -> Vec<(String, String)> {
    use tempo_game::settings::{Page, Setting, file, placed};
    /// Of the pages that are not about the picture or the world.
    const OTHERS: [&str; 5] = ["display_mode", "hdr", "console", "safe_mode", "shader_math"];
    /// Of the display's page, the headings that are.
    const DISPLAY: [&str; 4] = ["upscaler", "sharpening", "frame_generation", "input_delay"];
    let parsed = file::File::parse(text);
    let value = |s: &Setting| {
        let value = parsed.entries().filter(|e| e.key == s.key).last()?.value;
        (file::pick(s, value) != Some(None)).then(|| (s.key.to_owned(), value.to_owned()))
    };
    placed()
        .iter()
        .filter(|p| match p.section.page {
            Page::Display if DISPLAY.contains(&p.section.id) => true,
            Page::Display | Page::Controls | Page::Game | Page::Tempo => {
                OTHERS.contains(&p.setting.key)
            }
            _ => true,
        })
        .filter_map(|p| value(p.setting))
        .collect()
}

/// Waits until the title has set its pointer to the function that starts a script, then puts
/// ours there: nothing runs in the title that could be asked to.
fn take_start_script(base: usize, table: &'static Benchmark) {
    let slot = (base + table.start_script) as *const AtomicUsize;
    // SAFETY: a pointer of the title's data in the image mapped at `base`, for as long as the
    // process lives; the title writes it whole.
    let slot = unsafe { &*slot };
    let before = base + table.start_script_before;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(600) {
        let now = slot.load(Ordering::Acquire);
        if now != 0 && now != before {
            START_SCRIPT.store(now, Ordering::Release);
            slot.store(start_script as *const () as usize, Ordering::Release);
            tracing::info!("benchmark: the title's opening is left out");
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    tracing::error!("benchmark: the title never set the function that starts its scripts");
}

/// A title thread is between two of its scripts: the director is asked once a frame, always on
/// one thread; and where it waits for a script that may own a camera, after the first such one,
/// whatever thread ran it.
fn tick() {
    static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
    static THREAD: AtomicU32 = AtomicU32::new(0);
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let frame = tempo_gpu::frame::current();
    let Ok(mut director) = DIRECTOR.try_lock() else {
        return;
    };
    let Some(d) = director.as_mut() else { return };
    let now = Instant::now();
    if matches!(d.stage, Stage::Camera { .. }) && d.script.owner() != 0 {
        return d.frame(now);
    }
    if FRAME.load(Ordering::Relaxed) == frame {
        return;
    }
    // SAFETY: a plain call.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if THREAD.load(Ordering::Relaxed) != me && last.is_some_and(|t| now - t < PINNED_FOR) {
            return;
        }
        THREAD.store(me, Ordering::Relaxed);
        *last = Some(now);
    }
    FRAME.store(frame, Ordering::Relaxed);
    d.frame(now);
}

/// Where the benchmark is.
enum Stage {
    /// The title loads its world; the frames in a row it was in its story.
    Start {
        waited: Duration,
        last: Instant,
        story: u32,
    },
    /// The world is there: a camera is made for a script that lasts to own.
    Camera {
        since: Instant,
        oldest: Oldest,
    },
    /// The player's character is let go where it was, some frames before it is taken away.
    Leave {
        since: Instant,
    },
    /// The player's character is taken to the scene; since when it is there.
    Travel {
        since: Instant,
        /// When the teleport was last asked for.
        asked: Instant,
        there: Option<Instant>,
    },
    /// The place fills under the card.
    Settle {
        since: Instant,
        /// Since when no shader is waited for.
        made: Option<Instant>,
        /// Since when the picture is not drawn from where the camera was put.
        astray: Option<Instant>,
    },
    /// The picture shows, and does not count yet.
    Lead {
        since: Instant,
    },
    /// The camera goes and the frames count.
    Film {
        since: Instant,
        astray: Option<Instant>,
    },
    Done,
}

/// The number of the script that was started first, of those seen that may own a camera, and when
/// the first of them was seen. A camera goes with its owner: the scripts the title starts as its
/// world appears and after a travel end with the next travel, and the one that starts them goes on
/// (docs/notes/benchmark.md).
#[derive(Clone, Copy, Default)]
struct Oldest(Option<(u32, Instant)>);

impl Oldest {
    /// `owner`, 0 for none, is running at `now`: whether a camera is made for it to own.
    fn owns(&mut self, owner: u32, now: Instant) -> bool {
        if owner == 0 {
            return false;
        }
        let (oldest, since) = self
            .0
            .map_or((owner, now), |(oldest, since)| (oldest.min(owner), since));
        self.0 = Some((oldest, since));
        owner == oldest && now - since > WATCH
    }
}

struct Director {
    script: Script,
    /// The address of the title's pointer to its mode's object.
    mode: usize,
    table: &'static Benchmark,
    scenes: Vec<Scene>,
    report: Report,
    data: PathBuf,
    current: usize,
    stage: Stage,
    player: Option<Entity>,
    camera: u64,
    /// Where the camera was last put.
    looks_from: [f32; 3],
    /// How many times this scene was begun again with another camera.
    again: u32,
    card: Option<Card>,
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Whether a picture drawn from `drawn` is not that of the camera put at `put`, `gone_by` metres
/// from the place before it.
fn elsewhere(drawn: [f32; 3], put: [f32; 3], gone_by: f32) -> bool {
    distance(drawn, put) > ASIDE + gone_by
}

impl Director {
    /// The card of scene `n`, before the director is asked anything.
    fn place_card(&self, n: usize) {
        shown::show(&self.card_of(n, 0));
    }

    fn card_of(&self, n: usize, shaders: u64) -> Card {
        Card {
            scene: self.scenes[n].id.clone(),
            number: n + 1,
            of: self.scenes.len(),
            shaders,
        }
    }

    /// The card says how many shaders are waited for, as that changes.
    fn say(&mut self, shaders: u64) {
        let card = self.card_of(self.current, shaders);
        if self.card.as_ref() != Some(&card) {
            shown::show(&card);
            self.card = Some(card);
        }
    }

    /// The title is in its story: the mode it is in is the one it was asked for, and it is one of
    /// the story's.
    fn in_story(&self) -> bool {
        // SAFETY: the title's pointer, zero until it makes the object, which it keeps; both words
        // are read as its own code reads them.
        let (now, asked) = unsafe {
            let object = (self.mode as *const usize).read_volatile();
            if object == 0 {
                return false;
            }
            (
                ((object + self.table.mode_now_at) as *const u32).read_volatile(),
                ((object + self.table.mode_asked_at) as *const u32).read_volatile(),
            )
        };
        now == asked && self.table.story.contains(&now)
    }

    /// Since when the picture is not drawn from where the camera was last put, `gone_by` metres
    /// from the place before it, if it is not.
    fn astray(&self, since: Option<Instant>, gone_by: f32, now: Instant) -> Option<Instant> {
        elsewhere(self.script.camera_drawn_at(), self.looks_from, gone_by)
            .then(|| since.unwrap_or(now))
    }

    /// The scene from its beginning, with a camera made anew: the title lets a script's things
    /// go with the script, and the one that owned the camera has ended, or another's is drawn from.
    fn begin_again(&mut self, now: Instant, why: &str) {
        self.again += 1;
        if self.again > AGAIN {
            return self.fail("the picture was not drawn from the benchmark's camera");
        }
        tracing::info!(
            "benchmark: scene {} has lost its camera: {why}",
            self.current + 1
        );
        measure::leave();
        self.say(0);
        self.stage = Stage::Camera {
            since: now,
            oldest: Oldest::default(),
        };
    }

    fn fail(&mut self, why: &'static str) {
        tracing::error!("benchmark: {why}");
        println!("benchmark      ended without a result: {why}");
        self.stage = Stage::Done;
        shown::end(why, 2);
    }

    /// The title's next frame.
    fn frame(&mut self, now: Instant) {
        let shaders = measure::waiting();
        let made = !matches!(
            self.stage,
            Stage::Start { .. } | Stage::Camera { .. } | Stage::Done
        );
        if made && !self.script.camera_exists(self.camera) {
            return self.begin_again(now, "the script that owned it has ended");
        }
        let stage = std::mem::replace(&mut self.stage, Stage::Done);
        self.stage = match stage {
            Stage::Done => Stage::Done,
            Stage::Start {
                waited,
                last,
                story,
            } => {
                self.say(shaders);
                let waited = start_waited(waited, now - last, shaders);
                if waited > START {
                    return self.fail("the game's world was not there in time");
                }
                let story = if self.in_story() { story + 1 } else { 0 };
                if story >= STORY_FRAMES
                    && let Some(player) = self.script.player()
                {
                    tracing::info!("benchmark: the world is there");
                    self.player = Some(player);
                    Stage::Camera {
                        since: now,
                        oldest: Oldest::default(),
                    }
                } else {
                    Stage::Start {
                        waited,
                        last: now,
                        story,
                    }
                }
            }
            Stage::Camera { since, mut oldest } => {
                if oldest.owns(self.script.owner(), now) {
                    let Place {
                        position,
                        heading,
                        pitch,
                    } = self.scenes[self.current].at(0.0);
                    self.camera = self.script.make_camera(position, heading, pitch, VIEW);
                    if self.camera == 0 {
                        return self.fail("the game made no camera");
                    }
                    self.travel(now)
                } else if now - since > OWNER {
                    return self.fail("no script could own a camera");
                } else {
                    Stage::Camera { since, oldest }
                }
            }
            Stage::Leave { since } => {
                if now - since > LEAVE {
                    self.travel(now)
                } else {
                    Stage::Leave { since }
                }
            }
            Stage::Travel {
                since,
                mut asked,
                there,
            } => {
                self.say(shaders);
                let to = self.scenes[self.current].at(0.0).position;
                let near = self
                    .player
                    .is_some_and(|p| distance(self.script.position(p), to) < THERE);
                if near && let Some(player) = self.player {
                    self.script.freeze(player, true);
                }
                // (one asked for once was never made, 2026-12-24; the next was)
                if !near && now - asked > ASK_AGAIN {
                    asked = now;
                    self.teleport();
                }
                let there = (near && self.script.faded_in()).then(|| there.unwrap_or(now));
                if there.is_some_and(|t| now - t > Duration::from_secs(1)) || now - since > TRAVEL {
                    if there.is_none() {
                        tracing::warn!(
                            "benchmark: the player's character did not reach scene {}",
                            self.current + 1
                        );
                    }
                    // Again, now that the place is there: a teleport may have changed them.
                    self.set_scene();
                    Stage::Settle {
                        since: now,
                        made: None,
                        astray: None,
                    }
                } else {
                    Stage::Travel {
                        since,
                        asked,
                        there,
                    }
                }
            }
            Stage::Settle {
                since,
                made,
                astray,
            } => {
                self.say(shaders);
                let gone = now - since;
                // (the camera flies ahead of the picture until the scene was looked over)
                let still = gone.as_secs_f32() > PREVIEW + 1.0;
                let astray = still.then(|| self.astray(astray, 0.0, now)).flatten();
                if astray.is_some_and(|t| now - t > ASTRAY) {
                    return self.begin_again(now, ELSEWHERE);
                }
                let (seconds, settle) = {
                    let scene = &self.scenes[self.current];
                    (scene.seconds, scene.settle)
                };
                let preview = gone.as_secs_f32() / PREVIEW;
                self.look(if preview < 1.0 {
                    preview * seconds
                } else {
                    0.0
                });
                let made = (shaders == 0).then(|| made.unwrap_or(now));
                // (a time of its own for each scene, the same in every run: the streets fill as
                // it goes)
                let past = gone.as_secs_f32() - PREVIEW - settle;
                let ready = made.is_some_and(|t| now - t > Duration::from_secs(1)) && past > 0.0;
                if ready {
                    tracing::info!(
                        "benchmark: scene {} ({}) is ready after {:.1} s, at {} o'clock",
                        self.current + 1,
                        self.scenes[self.current].id,
                        gone.as_secs_f32(),
                        self.script.hour(),
                    );
                    self.card = None;
                    shown::hide();
                    Stage::Lead { since: now }
                } else {
                    Stage::Settle {
                        since,
                        made,
                        astray,
                    }
                }
            }
            Stage::Lead { since } => {
                self.look(0.0);
                if now - since > LEAD {
                    let scene = &self.scenes[self.current];
                    measure::begin(measure::Shown {
                        name: shown::scene_name(&scene.id),
                        number: self.current + 1,
                        of: self.scenes.len(),
                        seconds: scene.seconds,
                    });
                    Stage::Film {
                        since: now,
                        astray: None,
                    }
                } else {
                    Stage::Lead { since }
                }
            }
            Stage::Film { since, astray } => {
                let gone = (now - since).as_secs_f32();
                let scene = &self.scenes[self.current];
                if gone >= scene.seconds {
                    match measure::end(&scene.id) {
                        Some(taken) => {
                            let f = taken.figures();
                            println!(
                                "benchmark      {}: {:.1} fps, 1% low {:.1}, 0.1% low {:.1}, card {:.1} ms at {} MHz, processor {:.1} ms, {} draws a frame, {} shaders made",
                                taken.id,
                                f.average,
                                f.low,
                                f.lowest,
                                taken.card_ms,
                                taken.card_clock,
                                taken.processor_ms,
                                taken.draws,
                                taken.compiled
                            );
                            self.report.scenes.push(taken);
                        }
                        None => return self.fail("a scene showed no frame"),
                    }
                    self.current += 1;
                    self.again = 0;
                    if self.current == self.scenes.len() {
                        return self.finish();
                    }
                    self.say(0);
                    if let Some(player) = self.player {
                        self.script.freeze(player, false);
                    }
                    Stage::Leave { since: now }
                } else {
                    let hour = scene.hour_at(gone);
                    if hour != scene.hour_at(gone - 0.1) {
                        self.script.set_hour(hour);
                    }
                    let gone_by = distance(scene.at(gone - 0.25).position, scene.at(gone).position);
                    let astray = self.astray(astray, gone_by, now);
                    if astray.is_some_and(|t| now - t > ASTRAY) {
                        return self.begin_again(now, ELSEWHERE);
                    }
                    self.look(gone);
                    Stage::Film { since, astray }
                }
            }
        };
    }

    /// Puts the camera where it is `second` into the scene, and the world loaded around it.
    fn look(&mut self, second: f32) {
        let scene = &self.scenes[self.current];
        let place = scene.at(second);
        self.script
            .place_camera(self.camera, place.position, place.heading, place.pitch);
        self.script.focus(place.position, scene.velocity(second));
        self.looks_from = place.position;
    }

    fn set_scene(&self) {
        let scene = &self.scenes[self.current];
        self.script.set_hour(scene.hour);
        self.script.set_weather(&scene.weather);
        self.script.set_puddles(scene.puddles);
    }

    /// Takes the player's character, unseen, to the scene: the title keeps its world around it.
    fn travel(&mut self, now: Instant) -> Stage {
        self.say(0);
        self.set_scene();
        self.look(0.0);
        if let Some(player) = self.player {
            self.script.show(player, false);
        }
        self.teleport();
        Stage::Travel {
            since: now,
            asked: now,
            there: None,
        }
    }

    /// Asks the title to take the player's character to the scene, unless it is there.
    fn teleport(&self) {
        let to = self.scenes[self.current].at(0.0);
        if let Some(player) = self.player
            && distance(self.script.position(player), to.position) > THERE
        {
            self.script.teleport(to.position, to.heading);
        }
    }

    /// Every scene is measured: the report is written and the run ends.
    fn finish(&mut self) {
        self.report.taken = tempo_core::logging::stamp();
        self.report.output = measure::output();
        let f = self.report.figures();
        println!(
            "benchmark      {:.1} fps, 1% low {:.1}, 0.1% low {:.1}",
            f.average, f.low, f.lowest
        );
        match self.report.write(&self.data) {
            Ok(path) => {
                println!("benchmark      written to {}", path.display());
                shown::end("the benchmark is over", 0);
            }
            Err(e) => {
                tracing::error!("benchmark: {e:#}");
                shown::end("the benchmark's result was not written", 2);
            }
        }
    }
}

/// How long the title has been without its world by now, `took` after the frame before with
/// `shaders` still to be made. None of it while they are: they are made first, however long that takes,
/// and the title stands on its loading screen for most of it, one frame that ends with none left. So no
/// frame counts for more than a second.
fn start_waited(waited: Duration, took: Duration, shaders: u64) -> Duration {
    if shaders > 0 {
        return Duration::ZERO;
    }
    waited + took.min(Duration::from_secs(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_the_options_not_at_their_default() {
        let text = "[display]\nupscaler = dlss\ntaa = default\nframe_rate = 60\nno_such = 1\n\
                    hdr = on\nmouse_invert = on\n";
        let named = [("upscaler", "dlss"), ("hdr", "on")];
        assert_eq!(
            changed(text),
            named.map(|(k, v)| (k.to_owned(), v.to_owned()))
        );
        assert!(changed("").is_empty());
    }

    #[test]
    fn a_picture_from_beside_the_camera_is_not_its_own() {
        // Observed: the player's own camera, behind a character that stands where ours was put.
        // It is 1.89 to 2.77 m away.
        let (put, behind) = ([1938.0, 440.0, 6.8], [1938.0, 438.35, 7.72]);
        assert!(!elsewhere(put, put, 0.0));
        assert!(elsewhere(behind, put, 0.0));
        // In a scene that goes slowly too: half a metre in a quarter of a second.
        assert!(elsewhere(behind, put, 0.5));
        // A picture some frames behind a camera at 37 m/s is its own.
        assert!(!elsewhere([1938.0, 443.0, 6.8], put, 9.25));
    }

    #[test]
    fn a_camera_is_made_for_the_script_that_was_started_first() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut oldest = Oldest::default();
        // The one that ends with the travel runs first.
        assert!(!oldest.owns(0x19, at(0)));
        assert!(!oldest.owns(0x2, at(1)));
        assert!(!oldest.owns(0, at(1010)));
        assert!(!oldest.owns(0x19, at(1020)));
        assert!(oldest.owns(0x2, at(1021)));
    }

    #[test]
    fn our_scenes_are_a_set_of_their_own() {
        let asked = Asked::read(None).unwrap();
        assert_eq!(asked.set.len(), 16);
        assert!(Asked::read(Some(Path::new("no such file"))).is_err());
    }

    #[test]
    fn the_time_shaders_are_made_is_no_wait_for_the_world() {
        let second = Duration::from_secs(1);
        // Frames with shaders to be made, then the one the title stood in until the last was.
        let waited = start_waited(second * 9, second / 60, 1577);
        assert_eq!(waited, Duration::ZERO);
        let waited = start_waited(waited, second * 200, 0);
        assert_eq!(waited, second);
        assert_eq!(start_waited(waited, second / 2, 0), second * 3 / 2);
    }
}
