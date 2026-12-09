//! `tempo precompile`: the host pipelines of every creation earlier runs
//! listed, made with no title and kept in the cache, as a run's start
//! makes them while the title's menu shows (`tempo_gpu::pipeline`
//! `make_listed`). The cache is prepared as `run` prepares it, so that the
//! pipelines are the ones a run asks for.
//!
//! Its progress is a line a second, `precompile     <made> of <of> made`,
//! which the launcher reads.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};

pub fn run() -> Result<()> {
    let cfg = tempo_core::Config::load()?;
    tempo_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    tempo_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    let began = Instant::now();
    let mut said: Option<Instant> = None;
    let queued = tempo_hle::modules::d3d12x::make_listed(|made, of| {
        if said.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) || made == of {
            println!("precompile     {made} of {of} made");
            said = Some(Instant::now());
        }
    })
    .context("no host D3D12 device")?;
    if queued == 0 {
        println!("precompile     no list of earlier runs' pipelines in the cache: a run makes it");
    } else {
        println!(
            "precompile     done: {queued} pipelines in {:.0} s",
            began.elapsed().as_secs_f64()
        );
    }
    Ok(())
}
