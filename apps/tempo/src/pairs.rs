//! `tempo pairs`: the stages of listed pipelines translated together, as the layer has them or in the
//! renderer form (`tempo_shader::emit::renderer`), and whether what one hands on is what the other
//! takes.
//!
//! `tempo translate` checks each program on its own; a mesh program that hands on too much is only
//! right beside the pixel program it draws with (`tempo_shader::emit::handed`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tempo_shader::HwStage;
use tempo_shader::emit::handed::{self, Handed};
use tempo_shader::emit::host::{self, Host};
use tempo_shader::emit::validator::Validator;
use tempo_shader::emit::{self, HostShader};

use crate::shader::{MAX_FILE, sources};
use crate::translate::spread;

/// A container's name in the list: the first 8 bytes of its BLAKE3.
type Name = u64;

/// One line of the list: the first stage's program and the pixel program's.
type Pair = (Name, Option<Name>);

fn read_list(path: &Path) -> Result<Vec<Pair>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let name = |s: &str| u64::from_str_radix(s, 16);
    let mut pairs = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        let (Some(first), Some(pixel), None) = (words.next(), words.next(), words.next()) else {
            bail!("{}:{}: not two hashes: {line}", path.display(), n + 1);
        };
        let pixel = (pixel != "-").then(|| name(pixel)).transpose();
        match (name(first), pixel) {
            (Ok(first), Ok(pixel)) => pairs.push((first, pixel)),
            _ => bail!("{}:{}: not a hash: {line}", path.display(), n + 1),
        }
    }
    Ok(pairs)
}

/// The containers under `paths` that `wanted` names.
fn containers(paths: Vec<PathBuf>, wanted: &HashSet<Name>) -> Result<HashMap<Name, Vec<u8>>> {
    let mut found = HashMap::new();
    for root in crate::default_paths(paths)? {
        let files = walkdir::WalkDir::new(root).into_iter();
        for entry in files.filter_map(Result::ok) {
            let len = entry.metadata().map_or(0, |m| m.len());
            if !entry.file_type().is_file() || len > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else {
                continue;
            };
            for source in sources(&data) {
                let Some(bytes) = source.bytes() else {
                    continue;
                };
                let hash = blake3::hash(&bytes);
                let name = u64::from_be_bytes(hash.as_bytes()[..8].try_into().expect("8 bytes"));
                if wanted.contains(&name) {
                    found.entry(name).or_insert_with(|| bytes.into_owned());
                }
            }
        }
    }
    Ok(found)
}

/// What became of one pair.
struct Done {
    /// The first stage hands on only what the pixel program reads.
    cut: bool,
    /// The two hand on 16-bit values two to a component.
    paired: bool,
    mesh: bool,
}

fn translate(container: &[u8], renderer: bool) -> Result<HostShader, String> {
    let translate = || emit::translate(container);
    let done = match renderer {
        true => emit::as_renderer_form(translate),
        false => translate(),
    };
    done.map_err(|e| e.to_string())
}

/// Translates and checks one pair.
fn check(
    first: &[u8],
    pixel: Option<&[u8]>,
    renderer: bool,
    validator: &mut Validator,
    host: Option<&Host>,
) -> Result<Done, String> {
    let cut = handed::hands_on_too_much(first, None).map_err(|e| e.to_string())?;
    let whole = |container| translate(container, renderer);
    // (as `crate::pipeline::fitted` has them, on a card that gains by it)
    let halves = match pixel {
        Some(p) if !cut && !renderer => {
            handed::worth_pairing(first, p, &whole(p)?).map_err(|e| e.to_string())?
        }
        _ => Vec::new(),
    };
    let paired = !halves.is_empty();
    let whole = |container| handed::in_pairs(halves.clone(), || whole(container));
    let mut pixel = match pixel {
        Some(pixel) if cut => Some(handed::only_what_is_read(|| whole(pixel))?),
        pixel => pixel.map(whole).transpose()?,
    };
    let mut first = if cut {
        let read: Vec<Handed> = match &pixel {
            Some(p) => handed::read_by(p).map_err(|e| e.to_string())?,
            None => Vec::new(),
        };
        handed::for_reader(read, || whole(first))?
    } else {
        whole(first)?
    };
    let mesh = first.stage == HwStage::Ms;
    for (stage, shader) in [("first stage", Some(&mut first)), ("pixel", pixel.as_mut())] {
        let Some(shader) = shader else { continue };
        validator.validate(&mut shader.dxil).map_err(|text| {
            let error = text.lines().find(|l| l.contains("error"));
            format!("{stage}: {}", error.unwrap_or("refused"))
        })?;
    }
    if let Some(host) = host {
        let pixel = pixel.unwrap_or_else(host::stub_ps);
        let made = if mesh {
            host.mesh_pipeline(&first, &pixel).map(drop)
        } else {
            host.pipeline(&first, &pixel).map(drop)
        };
        made.map_err(|e| format!("pipeline: {e}"))?;
    }
    Ok(Done { cut, paired, mesh })
}

pub fn run(list: &Path, paths: Vec<PathBuf>, renderer: bool, pipelines: bool) -> Result<()> {
    if let Some(n) = std::env::var("TEMPO_HOST_MAX_WAVE")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        emit::set_host_max_wave(n);
    }
    let pairs = read_list(list)?;
    let wanted = pairs.iter().flat_map(|p| [Some(p.0), p.1]).flatten();
    let found = containers(paths, &wanted.collect())?;
    let dll = Validator::default_path();
    Validator::load(dll.as_deref()).map_err(anyhow::Error::msg)?;
    if pipelines {
        Host::new().map_err(anyhow::Error::msg)?;
    }

    #[derive(Default)]
    struct Tally {
        done: [usize; 2],
        cut: usize,
        paired: usize,
        failed: BTreeMap<String, (usize, String)>,
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let tallies = spread(
        threads,
        pairs.len(),
        || {
            let validator = Validator::load(dll.as_deref()).expect("loaded above");
            let host = pipelines.then(|| Host::new().expect("made above"));
            (Tally::default(), validator, host)
        },
        |(t, validator, host), i| {
            let (first, pixel) = pairs[i];
            let bytes = |name: Name| {
                let found = found.get(&name).map(Vec::as_slice);
                found.ok_or_else(|| "no container with this hash".to_owned())
            };
            let result = bytes(first).and_then(|first| {
                check(
                    first,
                    pixel.map(bytes).transpose()?,
                    renderer,
                    validator,
                    host.as_ref(),
                )
            });
            match result {
                Ok(done) => {
                    t.done[usize::from(done.mesh)] += 1;
                    t.cut += usize::from(done.cut);
                    t.paired += usize::from(done.paired);
                }
                Err(why) => {
                    let example = || (0, format!("{first:016x} {pixel:016x?}"));
                    t.failed.entry(why).or_insert_with(example).0 += 1;
                }
            }
        },
    );
    let mut total = Tally::default();
    for (t, ..) in tallies {
        total.done[0] += t.done[0];
        total.done[1] += t.done[1];
        total.cut += t.cut;
        total.paired += t.paired;
        for (why, (n, example)) in t.failed {
            total.failed.entry(why).or_insert((0, example)).0 += n;
        }
    }
    println!(
        "pairs        {} of {}: {} with a vertex program, {} with a mesh program, {} of these handing on only what is read \
         and {} their 16-bit values two to a component",
        total.done[0] + total.done[1],
        pairs.len(),
        total.done[0],
        total.done[1],
        total.cut,
        total.paired,
    );
    for (why, (n, example)) in &total.failed {
        println!("{n:9}  {why}  (e.g. {example})");
    }
    if !total.failed.is_empty() {
        bail!("some pairs do not fit");
    }
    Ok(())
}
