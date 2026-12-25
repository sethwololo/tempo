//! Pipelines. The driver takes milliseconds and more to make one, so threads of our own do it, each
//! pipeline once however many draws ask for it; a draw asks whether it is there.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Bindings, Card, CardError, Signature, Signatures, refused};
use crate::core::Id;

/// A program for the host, compiled, and its name: the same name is the same program.
#[derive(Clone)]
pub struct Code {
    pub name: u64,
    pub dxil: Arc<[u8]>,
}

/// What of a draw is part of its pipeline beside the programs. The numbers are D3D12's own.
#[derive(Clone)]
pub struct Drawing {
    pub blend: D3D12_BLEND_DESC,
    pub raster: D3D12_RASTERIZER_DESC,
    pub depth: D3D12_DEPTH_STENCIL_DESC,
    /// The kind of thing drawn, for programs of vertices.
    pub topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE,
    pub targets: Vec<DXGI_FORMAT>,
    /// `DXGI_FORMAT_UNKNOWN` for none.
    pub depth_format: DXGI_FORMAT,
    pub samples: u32,
}

impl Drawing {
    /// Triangles, both sides, over what is there, with no depth.
    pub fn plain(targets: &[DXGI_FORMAT]) -> Drawing {
        let mut blend = D3D12_BLEND_DESC::default();
        for target in &mut blend.RenderTarget {
            target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        }
        Drawing {
            blend,
            raster: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            depth: D3D12_DEPTH_STENCIL_DESC::default(),
            topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            targets: targets.to_vec(),
            depth_format: DXGI_FORMAT_UNKNOWN,
            samples: 1,
        }
    }

    /// Every number of it, in one order.
    fn numbers(&self, to: &mut Vec<u32>) {
        let b = &self.blend;
        to.extend([
            b.AlphaToCoverageEnable.0 as u32,
            b.IndependentBlendEnable.0 as u32,
        ]);
        for t in &b.RenderTarget {
            to.extend([
                t.BlendEnable.0 as u32,
                t.LogicOpEnable.0 as u32,
                t.SrcBlend.0 as u32,
                t.DestBlend.0 as u32,
                t.BlendOp.0 as u32,
                t.SrcBlendAlpha.0 as u32,
                t.DestBlendAlpha.0 as u32,
                t.BlendOpAlpha.0 as u32,
                t.LogicOp.0 as u32,
                t.RenderTargetWriteMask.into(),
            ]);
        }
        let r = &self.raster;
        to.extend([
            r.FillMode.0 as u32,
            r.CullMode.0 as u32,
            r.FrontCounterClockwise.0 as u32,
            r.DepthBias as u32,
            r.DepthBiasClamp.to_bits(),
            r.SlopeScaledDepthBias.to_bits(),
            r.DepthClipEnable.0 as u32,
            r.MultisampleEnable.0 as u32,
            r.AntialiasedLineEnable.0 as u32,
            r.ForcedSampleCount,
            r.ConservativeRaster.0 as u32,
        ]);
        let d = &self.depth;
        to.extend([
            d.DepthEnable.0 as u32,
            d.DepthWriteMask.0 as u32,
            d.DepthFunc.0 as u32,
            d.StencilEnable.0 as u32,
            d.StencilReadMask.into(),
            d.StencilWriteMask.into(),
        ]);
        for face in [&d.FrontFace, &d.BackFace] {
            to.extend([
                face.StencilFailOp.0 as u32,
                face.StencilDepthFailOp.0 as u32,
                face.StencilPassOp.0 as u32,
                face.StencilFunc.0 as u32,
            ]);
        }
        to.push(self.topology.0 as u32);
        to.push(self.targets.len() as u32);
        to.extend(self.targets.iter().map(|f| f.0 as u32));
        to.extend([self.depth_format.0 as u32, self.samples]);
    }
}

/// Which programs a pipeline runs.
#[derive(Clone)]
pub enum Programs {
    Compute(Code),
    Vertices {
        vertex: Code,
        pixel: Option<Code>,
        drawing: Box<Drawing>,
    },
    Mesh {
        mesh: Code,
        pixel: Option<Code>,
        drawing: Box<Drawing>,
    },
}

/// A pipeline to be made. The programs' names say what they are given, so `bindings` is no part
/// of the key.
#[derive(Clone)]
pub struct PipelineDesc {
    pub programs: Programs,
    pub bindings: Bindings,
}

/// What tells one pipeline from another.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key(Vec<u32>);

impl PipelineDesc {
    fn key(&self) -> Key {
        let mut all = Vec::with_capacity(160);
        let name = |all: &mut Vec<u32>, code: Option<&Code>| {
            let name = code.map_or(0, |c| c.name);
            all.extend([code.is_some().into(), name as u32, (name >> 32) as u32]);
        };
        match &self.programs {
            Programs::Compute(code) => {
                all.push(0);
                name(&mut all, Some(code));
            }
            Programs::Vertices {
                vertex: first,
                pixel,
                drawing,
            }
            | Programs::Mesh {
                mesh: first,
                pixel,
                drawing,
            } => {
                all.push(1 + u32::from(matches!(self.programs, Programs::Mesh { .. })));
                name(&mut all, Some(first));
                name(&mut all, pixel.as_ref());
                drawing.numbers(&mut all);
            }
        }
        Key(all)
    }
}

/// A finished pipeline.
pub struct Pipeline {
    pub(crate) raw: ID3D12PipelineState,
    pub id: Id,
}

/// A pipeline somebody asked for. Its signature is there at once, so a draw's arguments can be
/// given before the driver is through with the rest.
pub struct Asked {
    desc: PipelineDesc,
    pub signature: Arc<Signature>,
    made: OnceLock<Result<Pipeline, String>>,
}

/// How it stands with a pipeline.
pub enum Stands<'a> {
    Ready(&'a Pipeline),
    /// The driver, or a rule of D3D12's, does not have it; why.
    Refused(&'a str),
    BeingMade,
}

impl Asked {
    /// Whether it is there, asking nobody (a load of one word).
    pub fn stands(&self) -> Stands<'_> {
        match self.made.get() {
            Some(Ok(pipeline)) => Stands::Ready(pipeline),
            Some(Err(why)) => Stands::Refused(why),
            None => Stands::BeingMade,
        }
    }
}

#[derive(Default)]
struct Queue {
    asked: HashMap<Key, Arc<Asked>>,
    waiting: VecDeque<Arc<Asked>>,
    ends: bool,
}

struct Shared {
    card: Card,
    signatures: Signatures,
    next: AtomicU32,
    queue: Mutex<Queue>,
    /// Work came, or the end.
    work: Condvar,
    /// A pipeline was made or refused.
    made: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// All pipelines of a run, and the threads that make them.
pub struct Pipelines {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Pipelines {
    pub fn new(card: &Card, threads: usize) -> Pipelines {
        let shared = Arc::new(Shared {
            card: card.clone(),
            signatures: Signatures::default(),
            next: AtomicU32::new(0),
            queue: Mutex::default(),
            work: Condvar::new(),
            made: Condvar::new(),
        });
        let threads = (0..threads.max(1))
            .filter_map(|n| {
                let shared = shared.clone();
                std::thread::Builder::new()
                    .name(format!("pipelines {n}"))
                    .spawn(move || work(&shared))
                    .ok()
            })
            .collect();
        Pipelines { shared, threads }
    }

    /// The pipeline of `desc`, made or to be made. (This looks through all of them under a lock:
    /// a recorder keeps what it got.)
    pub fn ask(&self, desc: PipelineDesc) -> Result<Arc<Asked>, CardError> {
        let key = desc.key();
        if let Some(asked) = self.shared.queue().asked.get(&key) {
            return Ok(asked.clone());
        }
        let shared = &self.shared;
        let signature = shared.signatures.get(&shared.card, &desc.bindings)?;
        let mut queue = shared.queue();
        // (Somebody may have asked meanwhile.)
        if let Some(asked) = queue.asked.get(&key) {
            return Ok(asked.clone());
        }
        let asked = Arc::new(Asked {
            desc,
            signature,
            made: OnceLock::new(),
        });
        queue.asked.insert(key, asked.clone());
        queue.waiting.push_back(asked.clone());
        drop(queue);
        shared.work.notify_one();
        Ok(asked)
    }

    /// Sleeps until the pipeline is made or refused, `most` at the longest: the engine draws many
    /// things once and keeps the result, and such a draw cannot be left out.
    pub fn wait<'a>(&self, asked: &'a Asked, most: Duration) -> Stands<'a> {
        let end = Instant::now() + most;
        let mut queue = self.shared.queue();
        while asked.made.get().is_none() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let woken = self.shared.made.wait_timeout(queue, left);
            queue = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
        asked.stands()
    }
}

impl Drop for Pipelines {
    fn drop(&mut self) {
        self.shared.queue().ends = true;
        self.shared.work.notify_all();
        for thread in self.threads.drain(..) {
            // (One that panicked has said so.)
            let _ = thread.join();
        }
    }
}

fn work(shared: &Shared) {
    let mut queue = shared.queue();
    loop {
        if queue.ends {
            return;
        }
        let Some(asked) = queue.waiting.pop_front() else {
            queue = shared
                .work
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(queue);
        let made = make(shared, &asked).map_err(|e| e.to_string());
        // (Set under the lock, so nobody looks before it and sleeps behind it.)
        queue = shared.queue();
        let _ = asked.made.set(made);
        shared.made.notify_all();
    }
}

fn make(shared: &Shared, asked: &Asked) -> Result<Pipeline, CardError> {
    let (card, signature) = (&shared.card, &asked.signature);
    let raw = match &asked.desc.programs {
        Programs::Compute(code) => compute(card, signature, code),
        Programs::Vertices {
            vertex,
            pixel,
            drawing,
        } => vertices(card, signature, vertex, pixel.as_ref(), drawing),
        Programs::Mesh {
            mesh,
            pixel,
            drawing,
        } => mesh_pipeline(card, signature, mesh, pixel.as_ref(), drawing),
    }?;
    Ok(Pipeline {
        raw,
        id: Id(shared.next.fetch_add(1, Ordering::Relaxed)),
    })
}

fn bytes_of(code: Option<&Code>) -> D3D12_SHADER_BYTECODE {
    code.map_or(D3D12_SHADER_BYTECODE::default(), |c| {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: c.dxil.as_ptr().cast(),
            BytecodeLength: c.dxil.len(),
        }
    })
}

/// A pointer for a description, which takes one without counting it.
fn borrowed(signature: &Signature) -> std::mem::ManuallyDrop<Option<ID3D12RootSignature>> {
    // SAFETY: an interface pointer is one pointer; the copy is never released (`ManuallyDrop`).
    unsafe { std::mem::transmute_copy(&signature.raw) }
}

fn compute(
    card: &Card,
    signature: &Signature,
    code: &Code,
) -> Result<ID3D12PipelineState, CardError> {
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: borrowed(signature),
        CS: bytes_of(Some(code)),
        ..Default::default()
    };
    // SAFETY: what the description points at lives through the call.
    unsafe { card.device.CreateComputePipelineState(&desc) }
        .map_err(refused("a pipeline for computing"))
}

fn formats(drawing: &Drawing) -> ([DXGI_FORMAT; 8], u32) {
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    let count = drawing.targets.len().min(8);
    formats[..count].copy_from_slice(&drawing.targets[..count]);
    (formats, count as u32)
}

fn vertices(
    card: &Card,
    signature: &Signature,
    vertex: &Code,
    pixel: Option<&Code>,
    drawing: &Drawing,
) -> Result<ID3D12PipelineState, CardError> {
    let (targets, count) = formats(drawing);
    let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: borrowed(signature),
        VS: bytes_of(Some(vertex)),
        PS: bytes_of(pixel),
        BlendState: drawing.blend,
        SampleMask: u32::MAX,
        RasterizerState: drawing.raster,
        DepthStencilState: drawing.depth,
        PrimitiveTopologyType: drawing.topology,
        NumRenderTargets: count,
        RTVFormats: targets,
        DSVFormat: drawing.depth_format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: drawing.samples,
            Quality: 0,
        },
        ..Default::default()
    };
    // SAFETY: as above.
    unsafe { card.device.CreateGraphicsPipelineState(&desc) }
        .map_err(refused("a pipeline for drawing"))
}

/// One part of a pipeline's description as a stream: what it is, then the part itself, both on
/// pointers' multiples.
#[repr(C, align(8))]
struct Part<T> {
    kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE,
    is: T,
}

fn mesh_pipeline(
    card: &Card,
    signature: &Signature,
    mesh: &Code,
    pixel: Option<&Code>,
    drawing: &Drawing,
) -> Result<ID3D12PipelineState, CardError> {
    #[repr(C)]
    struct Stream {
        signature: Part<std::mem::ManuallyDrop<Option<ID3D12RootSignature>>>,
        mesh: Part<D3D12_SHADER_BYTECODE>,
        pixel: Part<D3D12_SHADER_BYTECODE>,
        blend: Part<D3D12_BLEND_DESC>,
        mask: Part<u32>,
        raster: Part<D3D12_RASTERIZER_DESC>,
        depth: Part<D3D12_DEPTH_STENCIL_DESC>,
        targets: Part<D3D12_RT_FORMAT_ARRAY>,
        depth_format: Part<DXGI_FORMAT>,
        samples: Part<DXGI_SAMPLE_DESC>,
    }
    let (targets, count) = formats(drawing);
    let mut stream = Stream {
        signature: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE,
            is: borrowed(signature),
        },
        mesh: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS,
            is: bytes_of(Some(mesh)),
        },
        pixel: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS,
            is: bytes_of(pixel),
        },
        blend: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND,
            is: drawing.blend,
        },
        mask: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK,
            is: u32::MAX,
        },
        raster: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER,
            is: drawing.raster,
        },
        depth: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
            is: drawing.depth,
        },
        targets: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
            is: D3D12_RT_FORMAT_ARRAY {
                RTFormats: targets,
                NumRenderTargets: count,
            },
        },
        depth_format: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT,
            is: drawing.depth_format,
        },
        samples: Part {
            kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
            is: DXGI_SAMPLE_DESC {
                Count: drawing.samples,
                Quality: 0,
            },
        },
    };
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: size_of::<Stream>(),
        pPipelineStateSubobjectStream: (&raw mut stream).cast(),
    };
    // SAFETY: the stream is laid out as D3D12 reads it, and lives through the call.
    unsafe { card.device.CreatePipelineState(&desc) }
        .map_err(refused("a pipeline for drawing meshes"))
}
