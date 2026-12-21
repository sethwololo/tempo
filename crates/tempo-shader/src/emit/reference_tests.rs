//! The reference cases of [`crate::harness::instructions`] run through this
//! tree's DXIL on a D3D12 card: what the translation computes for an
//! instruction, beside what its model (and the reference interpreter, which
//! follows the models) says.
//!
//! A case's program is wrapped in console instructions of our own: a preamble
//! that fills the registers the case starts from, out of root constants, and
//! an epilogue that stores the registers the case ends in to a buffer. The
//! whole is a one-thread console compute program, translated as a title's
//! is. So a lane of the case is a dispatch: 64 dispatches for a case with
//! per-lane values, one for a case of scalars alone. VCC of a per-lane case
//! holds the lane's bit at bit 0, and its 64 bits are put together from the
//! 64 dispatches; EXEC after a `v_cmpx` is told by which lanes stored at
//! all. Nothing here runs a wave of several lanes, so what the translation
//! does across lanes is not checked.
//!
//! The epilogue reads SCC, which a title's program does only after an
//! instruction whose SCC the translation gives. Where it gives none (the
//! overflow of `s_add_i32`, `s_sub_i32`, `s_addk_i32`) the case runs without
//! that read and SCC is the reference interpreter's: the value is still the
//! card's ([`Card::borrowed`] counts those runs).

use std::collections::HashMap;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::buffer_tests::gpu::{
    ONE_AT_A_TIME, S_ENDPGM, bind_table, buffer, buffer_store_dword, device, s_load_dwordx4,
    s_mov_b32, transition, vop1,
};
use super::host::{Host, one_view_table};
use super::{HostShader, validator};
use crate::gfx10::{self, Encoding};
use crate::harness::asm::{Arg, Mods, assemble};
use crate::harness::instructions::{
    End, Outcome, Reference, Row, Runs, Start, check, check_dot2_f32, check_half_to_int,
    check_mix_inline, check_modifiers, check_packed_inline, check_sdwa,
};
use crate::native::{
    ComputeIo, FLOAT_MODE, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo,
    UsedResource,
};
use crate::{io, ir, resource, structure};

/// Root constants of the wrapped program, in `s0..s9`: the case's start
/// values, then [`NONCE`].
const CONSTANTS: u8 = 10;
/// The root constant every dispatch gets a number of its own in, stored
/// last: a lane whose stores did not happen is told by it.
const NONCE: u8 = CONSTANTS - 1;
/// Where the preamble keeps the root constants (`s80..s89`), so a case may
/// start from and write `s0..s9`.
const HELD: u8 = 80;
/// SCC as the case left it (1 or 0).
const SCC_AT: u8 = 96;
/// The descriptor of the buffer the epilogue stores to, `s[100:103]`.
const DESCRIPTOR: u8 = 100;
/// The VGPR the epilogue stores scalars through.
const THROUGH: u8 = 15;
/// The VGPR the preamble makes a lane's bit of VCC from.
const BIT: u8 = 14;
/// VGPRs the wrapped program declares.
const VGPRS: u16 = 16;
const VCC: u8 = 106;
const EXEC: u8 = 126;
/// Operand codes of the inline constants 0 and 1.
const ZERO: u8 = 128;
const ONE: u16 = 129;

/// A register the epilogue stores, a dword each in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    V(u8),
    S(u8),
    Scc,
    Nonce,
}

/// A case's program wrapped and translated, with its pipeline.
struct Built {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    shader: HostShader,
    kept: Vec<Kept>,
    /// A dispatch per lane (the case has per-lane values), else one.
    lanes: bool,
    /// The case writes EXEC lane by lane (`v_cmpx`): a lane it leaves out
    /// stores nothing, and that is how its bit is told.
    exec: bool,
    /// SCC is not read: the reference's stands for it.
    borrows: bool,
}

/// How a wrapped program runs and what it stores.
struct Shape {
    kept: Vec<Kept>,
    lanes: bool,
    exec: bool,
    /// LDS the case's instructions use.
    lds: bool,
}

type Key = (Vec<u8>, Vec<u8>, Vec<u8>, u8);

/// The card and what every case shares on it.
struct Card {
    host: Host,
    queue: ID3D12CommandQueue,
    alloc: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    signalled: u64,
    /// What the epilogue stores to (heap slots 0..16, a raw view).
    target: ID3D12Resource,
    zeros: ID3D12Resource,
    back: ID3D12Resource,
    heap: ID3D12DescriptorHeap,
    /// Buffers for the unordered root views a translation declares.
    scratch: Vec<ID3D12Resource>,
    validator: Option<validator::Validator>,
    built: HashMap<Key, Built>,
    dispatches: u64,
    /// Runs whose SCC is the reference's.
    borrowed: u64,
}

/// The wrapped program of `code` for a case that starts as `start`; with
/// `scc`, one that stores SCC where the case has scalar instructions.
fn wrapped(code: &[u8], start: &Start, scc: bool) -> Result<(Vec<u32>, Shape), String> {
    let words: Vec<u32> = code
        .chunks_exact(4)
        .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
        .collect();
    let Some((&S_ENDPGM, body)) = words.split_last() else {
        return Err("the case's program does not end in s_endpgm".to_owned());
    };
    if start.v.len() + start.s.len() > usize::from(NONCE) {
        return Err(format!(
            "the case starts from {} registers, more than the {NONCE} root constants",
            start.v.len() + start.s.len()
        ));
    }
    let insts = gfx10::decode(code).map_err(|e| e.to_string())?;
    let scalar = |e: Encoding| {
        matches!(
            e,
            Encoding::Sop2 | Encoding::Sopk | Encoding::Sop1 | Encoding::Sopc | Encoding::Sopp
        )
    };
    let (mut sgprs, vgprs) = gfx10::exec::Program::new(code, false)
        .map_err(|e| e.to_string())?
        .used();
    // Every vector instruction runs under EXEC; only `v_cmpx` writes it here.
    sgprs.retain(|&s| s != EXEC && s != EXEC + 1);
    let named = |part: &str| {
        insts
            .iter()
            .any(|i| i.name().is_some_and(|n| n.contains(part)))
    };
    let exec = named("v_cmpx");
    if named("exec") || start.s.iter().any(|s| s.0 == EXEC || s.0 == EXEC + 1) {
        return Err("no case that starts from EXEC or names it".to_owned());
    }
    if let Some(taken) = sgprs.iter().find(|&&s| (HELD..VCC).contains(&s)) {
        return Err(format!("the case uses s{taken}, one of the wrapping's"));
    }
    if let Some(taken) = vgprs.iter().find(|&&v| v >= BIT) {
        return Err(format!("the case uses v{taken}, the wrapping's or past it"));
    }
    let lanes = !start.v.is_empty() || !insts.iter().all(|i| scalar(i.encoding));
    let starts_s = |reg: u8| start.s.iter().any(|s| s.0 == reg);
    let starts_v = |reg: u8| start.v.iter().any(|v| v.0 == reg);

    let asm = |name: &str, dst: Option<Arg>, src: &[Arg]| {
        assemble(name, dst, src, Mods::default()).ok_or(format!("{name} is not assembled"))
    };
    let zero = Arg::Code(ZERO.into());
    let mut w = vec![s_mov_b32(CONSTANTS + 1, ZERO)];
    w.extend(s_load_dwordx4(DESCRIPTOR, CONSTANTS));
    let scalars = insts.iter().any(|i| scalar(i.encoding));
    if scalars {
        // SCC starts clear, as the reference's does.
        w.extend(asm("s_cmp_lg_u32", None, &[zero, zero])?);
    }
    w.extend((0..CONSTANTS).map(|k| s_mov_b32(HELD + k, k)));
    // What the case does not start is zero, as the reference's wave is.
    w.extend(
        (0..CONSTANTS)
            .filter(|&r| !starts_s(r))
            .map(|r| s_mov_b32(r, ZERO)),
    );
    w.extend(
        (0..8)
            .filter(|&r| !starts_v(r))
            .map(|r| vop1(0x001, r, u16::from(ZERO))),
    );
    let mut held = HELD;
    for &(reg, _) in &start.v {
        w.push(vop1(0x001, reg, u16::from(held)));
        held += 1;
    }
    for &(reg, _) in &start.s {
        match reg {
            // A lane's bit of VCC is a mask made by a comparison, as a
            // program's are, not a number moved into the register.
            VCC if lanes => {
                w.push(vop1(0x001, BIT, u16::from(held)));
                w.extend(asm("v_cmp_ne_u32", None, &[Arg::V(BIT), zero])?);
            }
            r if lanes && r == VCC + 1 => {}
            _ => w.push(s_mov_b32(reg, held)),
        }
        held += 1;
    }
    match start.float_mode {
        FLOAT_MODE => {}
        // Halves and doubles round toward zero: MODE's bits 2 and 3, written
        // as a program whose header says so would find them.
        0xCC => w.extend([0xBA80_0881, 3]),
        other => return Err(format!("no start in float mode {other:#x}")),
    }
    w.extend_from_slice(body);

    let mut kept = vec![Kept::V(0), Kept::V(1)];
    if scalars && scc {
        w.extend(asm(
            "s_cselect_b32",
            Some(Arg::S(SCC_AT)),
            &[Arg::Code(ONE), zero],
        )?);
        kept.push(Kept::Scc);
    }
    if scalars {
        kept.extend([Kept::S(0), Kept::S(1)]);
    }
    // (a `v_cmpx` writes EXEC alone, whatever its three-operand form names)
    if !exec && sgprs.iter().any(|&s| s == VCC || s == VCC + 1) {
        kept.push(Kept::S(VCC));
        // (the one lane of a dispatch has no high half to read)
        if !lanes {
            kept.push(Kept::S(VCC + 1));
        }
    }
    kept.push(Kept::Nonce);
    for (k, &what) in kept.iter().enumerate() {
        let from = match what {
            Kept::V(reg) => {
                w.extend(buffer_store_dword(reg, DESCRIPTOR, 4 * k as u16));
                continue;
            }
            Kept::S(reg) => reg,
            Kept::Scc => SCC_AT,
            Kept::Nonce => HELD + NONCE,
        };
        w.push(vop1(0x001, THROUGH, u16::from(from)));
        w.extend(buffer_store_dword(THROUGH, DESCRIPTOR, 4 * k as u16));
    }
    w.push(S_ENDPGM);
    let lds = insts.iter().any(|i| i.encoding == Encoding::Ds);
    Ok((
        w,
        Shape {
            kept,
            lanes,
            exec,
            lds,
        },
    ))
}

/// `words` as a one-thread console compute program of [`CONSTANTS`] root
/// constants and a table holding one raw buffer (with 512 bytes of LDS for
/// `lds`), translated as a title's program is.
fn translated(words: &[u32], lds: bool) -> Result<HostShader, String> {
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: VGPRS,
        layout: vec![
            RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: u32::from(CONSTANTS),
                base_register: 0,
                user_data: 0,
                slot: 0,
            },
            RootParam {
                root: RootType::Table,
                table_offset_dwords: 0,
                sgprs: 1,
                base_register: 0,
                user_data: CONSTANTS,
                slot: 1,
            },
        ],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: CONSTANTS,
            slot: 1,
        }],
        io: StageIo::Cs(ComputeIo {
            rsrc2: (u32::from(CONSTANTS) + 1) << 1 | u32::from(lds) << 15,
            threads: [1, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        postfx: Vec::new(),
    };
    let err = |e: crate::ShaderError| e.to_string();
    let p = ir::build(&native.code, native.wave64, native.vgprs).map_err(err)?;
    let st = structure::structure(&p).map_err(err)?;
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).map_err(err)?;
    let io = io::raise(&p, &native).map_err(err)?;
    let c = crate::dxbc::Container {
        digest: [0; 16],
        version: (0, 0),
        size: 0,
        parts: Vec::new(),
        raw: &[],
    };
    super::emit(&c, &native, &p, &st, &io, &res).map_err(err)
}

impl Card {
    fn new(warp: bool) -> Result<Self, String> {
        let host = device(warp)?;
        let device = &host.device;
        let err = |e: windows::core::Error| e.message().to_string();
        // SAFETY: D3D12 calls on a live device with valid descriptions.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .map_err(err)?;
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .map_err(err)?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .map_err(err)?;
            list.Close().map_err(err)?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
            let target = buffer(
                device,
                256,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            let zeros = buffer(
                device,
                1 << 16,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_COMMON,
            );
            let back = buffer(
                device,
                64 * 256,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(err)?;
            // The table reads zeros, so its descriptor is the view at heap
            // slot 0 (as the base's `run` has it).
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: 64,
                        Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                        ..Default::default()
                    },
                },
            };
            let step = device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            for k in 0..16 {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu.ptr + k * step,
                };
                device.CreateUnorderedAccessView(&target, None, Some(&uav), at);
            }
            Ok(Self {
                host,
                queue,
                alloc,
                list,
                fence,
                signalled: 0,
                target,
                zeros,
                back,
                heap,
                scratch: Vec::new(),
                validator: validator::Validator::load(
                    validator::Validator::default_path().as_deref(),
                )
                .ok(),
                built: HashMap::new(),
                dispatches: 0,
                borrowed: 0,
            })
        }
    }

    fn build(&mut self, code: &[u8], start: &Start) -> Result<Built, String> {
        match self.build_reading(code, start, true) {
            Err(why) if why.ends_with("the carry of a scalar operation is not supported") => {
                self.build_reading(code, start, false)
            }
            built => built,
        }
    }

    fn build_reading(&mut self, code: &[u8], start: &Start, scc: bool) -> Result<Built, String> {
        let (words, shape) = wrapped(code, start, scc)?;
        if std::env::var_os("WRAPPED").is_some() {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            for i in gfx10::decode(&bytes).map_err(|e| e.to_string())? {
                eprintln!(
                    "{:#06x} {} {:08x?}",
                    i.offset,
                    i.name().unwrap_or("?"),
                    i.words
                );
            }
        }
        // A translation that panics is a finding of its own: the instruction is told, and
        // the others still run.
        let shader = std::panic::catch_unwind(|| translated(&words, shape.lds))
            .map_err(|panic| {
                let said = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or(panic.downcast_ref::<&str>().copied())
                    .unwrap_or("something that is no text");
                format!("the translation panicked: {said}")
            })?
            .map_err(|e| format!("not translated: {e}"))?;
        if let Some(v) = &mut self.validator {
            let mut copy = shader.dxil.clone();
            v.validate(&mut copy)
                .map_err(|e| format!("the DXIL is not valid: {e}"))?;
        }
        let (root, pso) = self
            .host
            .compute_pipeline(&shader)
            .map_err(|e| format!("no pipeline: {e}"))?;
        Ok(Built {
            root,
            pso,
            shader,
            kept: shape.kept,
            lanes: shape.lanes,
            exec: shape.exec,
            borrows: !scc,
        })
    }

    /// One dispatch of `built` per row of `constants`; what each stored.
    fn dispatch(
        &mut self,
        built: &Built,
        constants: &[[u32; CONSTANTS as usize]],
    ) -> Result<Vec<Vec<u32>>, String> {
        let err = |e: windows::core::Error| e.message().to_string();
        let device = &self.host.device;
        let list = &self.list;
        let shader = &built.shader;
        let bytes = 4 * built.kept.len() as u64;
        // SAFETY: D3D12 calls on live objects with valid descriptions; the
        // list's resources outlive its execution (waited for below).
        unsafe {
            self.alloc.Reset().map_err(err)?;
            list.Reset(&self.alloc, None).map_err(err)?;
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&built.root);
            list.SetPipelineState(&built.pso);
            // Root views after the user data, by slot then kind, as
            // `Host::root_signature_for` declares them; all read zeros.
            let mut views: Vec<(u8, u8)> = shader
                .root_cbvs
                .iter()
                .map(|&r| (r, 0))
                .chain(shader.root_srvs.iter().map(|&r| (r, 1)))
                .chain(shader.root_uavs.iter().map(|&r| (r, 2)))
                .collect();
            views.sort_unstable();
            views.dedup();
            if views.len() > 16 {
                return Err(format!("{} root views, over the heap's 16", views.len()));
            }
            let zero_va = self.zeros.GetGPUVirtualAddress();
            let mut unordered = 0;
            for (k, &(slot, kind)) in views.iter().enumerate() {
                let param = 1 + k as u32;
                let resource = if kind == 2 {
                    if unordered == self.scratch.len() {
                        self.scratch.push(buffer(
                            device,
                            1 << 16,
                            D3D12_HEAP_TYPE_DEFAULT,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        ));
                    }
                    unordered += 1;
                    &self.scratch[unordered - 1]
                } else {
                    &self.zeros
                };
                if one_view_table(slot, kind) {
                    bind_table(device, list, &self.heap, 16 + k, param, kind == 2, resource);
                    continue;
                }
                match kind {
                    0 => list.SetComputeRootConstantBufferView(param, zero_va),
                    1 => list.SetComputeRootShaderResourceView(param, zero_va),
                    _ => list
                        .SetComputeRootUnorderedAccessView(param, resource.GetGPUVirtualAddress()),
                }
            }
            let dwords = shader.user_data_dwords().max(1) as usize;
            for (i, case) in constants.iter().enumerate() {
                let mut ud = vec![0u32; dwords];
                for u in &shader.user_data {
                    ud[u.index as usize] = match (u.root, u.slot) {
                        (RootType::Constants, 0) => case[u.dword as usize],
                        (RootType::Table, 1) => 0,
                        (RootType::Other(super::USER_ZERO), 0) => 0,
                        other => return Err(format!("unexpected user data {other:?}")),
                    };
                }
                list.SetComputeRoot32BitConstants(0, ud.len() as u32, ud.as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[transition(
                    &self.target,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                list.CopyBufferRegion(&self.back, 256 * i as u64, &self.target, 0, bytes);
                list.ResourceBarrier(&[transition(
                    &self.target,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
            }
            list.Close().map_err(err)?;
            self.queue
                .ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
            self.signalled += 1;
            self.queue
                .Signal(&self.fence, self.signalled)
                .map_err(err)?;
            let start = std::time::Instant::now();
            while self.fence.GetCompletedValue() < self.signalled {
                if let Err(e) = device.GetDeviceRemovedReason() {
                    return Err(format!("device removed: {e}"));
                }
                if start.elapsed().as_secs() > 60 {
                    return Err("the dispatches did not complete".to_owned());
                }
                std::thread::yield_now();
            }
            self.dispatches += constants.len() as u64;
            let mut p = std::ptr::null_mut();
            self.back.Map(0, None, Some(&mut p)).map_err(err)?;
            let out = (0..constants.len())
                .map(|i| {
                    std::slice::from_raw_parts(p.cast::<u32>().add(64 * i), built.kept.len())
                        .to_vec()
                })
                .collect();
            self.back.Unmap(0, None);
            Ok(out)
        }
    }
}

impl Runs for Card {
    fn run(&mut self, code: &[u8], start: &Start) -> Result<End, String> {
        let key: Key = (
            code.to_vec(),
            start.v.iter().map(|v| v.0).collect(),
            start.s.iter().map(|s| s.0).collect(),
            start.float_mode,
        );
        if !self.built.contains_key(&key) {
            let built = self.build(code, start)?;
            self.built.insert(key.clone(), built);
        }
        let built = self.built.remove(&key).expect("built above");
        let count = if built.lanes { 64 } else { 1 };
        let mask = |reg: u8| -> u64 {
            let of = |r: u8| start.s.iter().find(|s| s.0 == r).map_or(0, |s| s.1);
            u64::from(of(reg)) | u64::from(of(reg + 1)) << 32
        };
        let constants: Vec<[u32; CONSTANTS as usize]> =
            (0..count)
                .map(|lane| {
                    let mut c = [0; CONSTANTS as usize];
                    let given = start.v.iter().map(|v| v.1[lane]).chain(start.s.iter().map(
                        |&(reg, value)| match reg {
                            // VCC of a per-lane case: the lane's bit.
                            VCC if built.lanes => (mask(reg) >> lane & 1) as u32,
                            r if built.lanes && r == VCC + 1 => 0,
                            _ => value,
                        },
                    ));
                    for (at, value) in c.iter_mut().zip(given) {
                        *at = value;
                    }
                    c[usize::from(NONCE)] = self.dispatches as u32 + lane as u32 + 1;
                    c
                })
                .collect();
        let stored = self.dispatch(&built, &constants);
        let kept = built.kept.clone();
        let (lanes, exec, borrows) = (built.lanes, built.exec, built.borrows);
        self.built.insert(key, built);
        let stored = stored?;

        let mut s = [0u32; 128];
        for &(reg, value) in &start.s {
            s[usize::from(reg)] = value;
        }
        let mut end = End {
            s: vec![s; count],
            scc: vec![false; count],
            v: [[0; 64]; 8],
        };
        let (mut vcc, mut ran) = (0u64, 0u64);
        for (lane, (stored, sent)) in stored.iter().zip(&constants).enumerate() {
            let nonce = sent[usize::from(NONCE)];
            if stored.last() != Some(&nonce) {
                if exec {
                    continue;
                }
                return Err(format!(
                    "lane {lane} did not store what it ended in ({:#x?} for {nonce:#x})",
                    stored.last()
                ));
            }
            ran |= 1 << lane;
            for (&what, &value) in kept.iter().zip(stored) {
                match what {
                    Kept::V(reg) if lanes => end.v[usize::from(reg)][lane] = value,
                    Kept::V(reg) => end.v[usize::from(reg)] = [value; 64],
                    Kept::S(VCC) if lanes => {
                        if value > 1 {
                            return Err(format!(
                                "lane {lane} alone leaves VCC at {value:#x}, more than its bit"
                            ));
                        }
                        vcc |= u64::from(value) << lane;
                    }
                    Kept::S(reg) => end.s[lane][usize::from(reg)] = value,
                    Kept::Scc => end.scc[lane] = value != 0,
                    Kept::Nonce => {}
                }
            }
        }
        if lanes {
            let masks = [(kept.contains(&Kept::S(VCC)), VCC, vcc), (exec, EXEC, ran)];
            for (told, first, mask) in masks {
                for s in end.s.iter_mut().filter(|_| told) {
                    s[usize::from(first)] = mask as u32;
                    s[usize::from(first) + 1] = (mask >> 32) as u32;
                }
            }
        }
        if borrows {
            let reference = Reference.run(code, start)?;
            end.scc.fill(reference.scc[0]);
            self.borrowed += 1;
        }
        Ok(end)
    }
}

/// A line per instruction that left its model or was not run.
fn failed(outcomes: &[Outcome]) -> Vec<String> {
    outcomes
        .iter()
        .filter(|o| o.skipped.is_some() || !o.wrong.is_empty())
        .map(|o| {
            format!(
                "{}{}: {}{}",
                o.name,
                if o.toward_zero { " toward zero" } else { "" },
                o.skipped
                    .as_ref()
                    .map_or(String::new(), |why| format!("not run: {why}; ")),
                o.wrong.join("; ")
            )
        })
        .collect()
}

/// The vendor of `device`'s adapter (PCI id), 0 when it is not told.
fn vendor(device: &ID3D12Device) -> u32 {
    use windows::Win32::Graphics::Dxgi::*;
    // SAFETY: plain DXGI calls on a live device.
    unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()))
            .and_then(|a| a.GetDesc1())
            .map_or(0, |d| d.VendorId)
    }
}

const NVIDIA: u32 = 0x10de;

/// The instructions of [`check`] that leave their models through this
/// translation on an NVIDIA card, or do not run, and why (measured
/// 2026-12-20, docs/notes/reference-cases-on-the-card.md): name, whether the
/// row is the one with halves rounded toward zero, the reason.
const KNOWN: &[(&str, bool, &str)] = &[
    // Not translated; no program of the title holds them.
    ("v_mad_u32_u16", false, "not translated"),
    ("v_ldexp_f32", false, "not translated"),
    ("v_cvt_pk_u16_u32", false, "not translated"),
    ("v_cvt_pknorm_u16_f32", false, "not translated"),
    ("v_cvt_pknorm_i16_f32", false, "not translated"),
    ("s_absdiff_i32", false, "not translated"),
    ("s_pack_ll_b32_b16", false, "not translated"),
    ("s_pack_lh_b32_b16", false, "not translated"),
    ("s_pack_hh_b32_b16", false, "not translated"),
    ("s_cmovk_i32", false, "not translated"),
    ("s_brev_b64", false, "not translated"),
    ("s_flbit_i32_b64", false, "not translated"),
    // A pixel program's instruction; the cases are compute programs.
    ("s_wqm_b32", false, "not translated in a compute program"),
    ("s_wqm_b64", false, "not translated in a compute program"),
    // The pass that takes a legacy product as the host's plain one (2097152
    // of `TEMPO_SHADER_OPT`): a zero times an infinity or a NaN, and the
    // sign of a zero.
    ("v_mul_legacy_f32", false, "the plain-product pass"),
    // A literal factor of zero (or a denormal, which is zero): the host's
    // compiler folds `a * 0 + b` to `b`. No program of the title holds it.
    ("v_fmamk_f32", false, "the host folds a zero literal"),
    // The host's own logarithm and sine: 1e-7 off next to 1, and to a
    // multiple of a half turn.
    ("v_log_f32", false, "the host's function"),
    ("v_sin_f32", false, "the host's function"),
    // A signalling NaN comes back quiet where the console gives the other
    // operand, and a denormal is not flushed. No program of the title holds
    // them.
    ("ds_min_f32", false, "NaNs and denormals"),
    ("ds_max_f32", false, "NaNs and denormals"),
];

/// A number moved into VCC and then read as a lane mask is a cross-lane form
/// the lane analysis does not look for: the program is refused by name (an
/// assertion once, which a release build did not hold).
#[test]
fn a_number_read_as_a_lane_mask_in_a_compute_program_is_refused() {
    let asm = |name: &str, dst: Option<Arg>, src: &[Arg]| {
        assemble(name, dst, src, Mods::default()).expect(name)
    };
    let mut w = vec![s_mov_b32(CONSTANTS + 1, ZERO)];
    w.extend(s_load_dwordx4(DESCRIPTOR, CONSTANTS));
    w.push(s_mov_b32(VCC, 0));
    w.push(s_mov_b32(VCC + 1, ZERO));
    w.extend(asm(
        "v_cndmask_b32",
        Some(Arg::V(0)),
        &[Arg::V(1), Arg::V(2)],
    ));
    w.extend(buffer_store_dword(0, DESCRIPTOR, 0));
    w.push(S_ENDPGM);
    let why = match translated(&w, false) {
        Ok(_) => panic!("translated"),
        Err(why) => why,
    };
    assert!(
        why.contains("a cross-lane operation the lane analysis did not find"),
        "{why}"
    );
}

/// Every instruction with a model computes it through this translation on
/// the card, but those of [`KNOWN`]: a change that makes another leave its
/// model fails here. Held to the list on an NVIDIA card, where it was
/// measured; on another vendor's the differences are printed.
#[test]
fn the_translation_follows_the_models_on_the_card_but_where_known() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut card = match Card::new(false) {
        Ok(card) => card,
        Err(e) => {
            eprintln!("no SM 6.6 hardware device ({e}); skipped");
            return;
        }
    };
    let outcomes = check(&mut card, &|_| true);
    let left: Vec<&Outcome> = outcomes
        .iter()
        .filter(|o| o.skipped.is_some() || !o.wrong.is_empty())
        .collect();
    let known = |o: &Outcome| KNOWN.iter().any(|k| k.0 == o.name && k.1 == o.toward_zero);
    let new: Vec<Outcome> = left
        .iter()
        .filter(|o| !known(o))
        .map(|&o| Outcome {
            name: o.name,
            toward_zero: o.toward_zero,
            cases: o.cases,
            wrong: o.wrong.clone(),
            skipped: o.skipped.clone(),
        })
        .collect();
    for k in KNOWN {
        if !left.iter().any(|o| o.name == k.0 && o.toward_zero == k.1) {
            eprintln!(
                "{}{} follows its model here ({} where it was measured)",
                k.0,
                if k.1 { " toward zero" } else { "" },
                k.2
            );
        }
    }
    let new = failed(&new);
    if vendor(&card.host.device) != NVIDIA {
        eprintln!(
            "not an NVIDIA card: {} instructions outside the list measured on one\n{}",
            new.len(),
            new.join("\n")
        );
        return;
    }
    assert!(
        new.is_empty(),
        "{} instructions leave their models that did not:\n{}",
        new.len(),
        new.join("\n")
    );
}

/// What every battery of the harness finds, printed: the models, then the
/// forms the interpreter is the reference of (modifiers, SDWA, inline
/// constants, packed halves). `INSTRUCTIONS=<part of a name>` keeps the
/// instructions that have it; `WRAPPED=1` lists each wrapped program.
#[test]
#[ignore = "prints what each battery finds; under a minute on a card"]
fn the_forms_beside_the_interpreter_on_the_card() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let only = std::env::var("INSTRUCTIONS").ok();
    let mut card = Card::new(false).expect("an SM 6.6 hardware device");
    let row = |r: &Row| only.as_deref().is_none_or(|o| r.name.contains(o));
    let name = |n: &str| only.as_deref().is_none_or(|o| n.contains(o));
    type Battery<'a> = (&'a str, Box<dyn Fn(&mut Card) -> Vec<Outcome> + 'a>);
    let batteries: [Battery; 7] = [
        ("models", Box::new(|c| check(c, &row))),
        ("modifiers", Box::new(|c| check_modifiers(c, &row))),
        ("sdwa", Box::new(|c| check_sdwa(c, &row))),
        ("mix inline", Box::new(|c| check_mix_inline(c, &name))),
        (
            "packed inline",
            Box::new(|c| check_packed_inline(c, &name, false)),
        ),
        (
            "half to int",
            Box::new(|c| check_half_to_int(c, &name, false)),
        ),
        ("dot2", Box::new(|c| check_dot2_f32(c, &name))),
    ];
    for (battery, run) in batteries {
        let began = std::time::Instant::now();
        let (pipelines, dispatches) = (card.built.len(), card.dispatches);
        let outcomes = run(&mut card);
        let cases: u64 = outcomes.iter().map(|o| o.cases).sum();
        let failed = failed(&outcomes);
        eprintln!(
            "== {battery}: {} instructions, {cases} cases, {} pipelines, {} dispatches in {:.1} s; {} left their reference or did not run",
            outcomes.len(),
            card.built.len() - pipelines,
            card.dispatches - dispatches,
            began.elapsed().as_secs_f64(),
            failed.len()
        );
        for line in &failed {
            eprintln!("{line}");
        }
    }
    eprintln!("{} runs with the reference's SCC", card.borrowed);
}
