//! The check, when the host device is made, that the host's structure gives a hit triangle's
//! positions (`super::structures_read`, NVIDIA's shader extension,
//! `docs/notes/host-structure-positions.md`).
//!
//! The driver says whether the card supports the extension; nothing says that the sequence
//! the translator emits is still the one the driver finds. One that it did not find would
//! give programs the counter's values for positions: wrong shading of what rays hit, and no
//! fault. So before a program is translated to read the structures, the layer runs one of its
//! own (`tempo_shader::emit::structure_check`, the same sequence from the same emitter) over
//! a structure it knows, built as the title's are, and compares what comes back:
//!
//! - a bottom level of one triangle, built through the driver's entry point
//!   (`crate::nvapi::build_bottom_read`), with 16-bit indices that are not in the vertices'
//!   order (the answer is in the order of the indices);
//! - a top level of one instance of it, moved (the answer is in the bottom level's space, not
//!   the world's);
//! - a ray through the triangle, and ten dwords read back: the committed status and the nine
//!   coordinates.
//!
//! All of it on a queue, a list and buffers of the check's own, let go when it ends: the host
//! (`crate::host::Host`) is not made yet where this runs.
//!
//! That the mode waits for a check at start is larp-more-better's (GPL-3.0-or-later,
//! crates/larp-gpu/src/nvapi.rs, `boot_self_test_rt_positions`). Its check runs a program
//! compiled ahead and kept as bytes; this one is written here, and its program is the
//! emitter's.

use std::time::{Duration, Instant};

use tempo_shader::emit::sites::{SLOT_RTAS, SLOT_STRUCTURE};
use tempo_shader::emit::{ROOT_CBV_SPACE, STRUCTURE_CHECK_DWORDS};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

/// The triangle's vertices, in its bottom level's space (values a float holds whole).
const VERTICES: [[f32; 3]; 3] = [[1.25, -2.5, 3.0], [4.5, -2.5, 3.0], [1.25, 6.75, 3.0]];
/// Its indices: the last vertex first.
const INDICES: [u16; 3] = [2, 0, 1];
/// Where its instance stands in the world.
const MOVED: [f32; 3] = [10.0, 20.0, 30.0];
/// The ray: from in front of the triangle as it stands in the world, straight through it.
const ORIGIN: [f32; 3] = [12.0, 20.0, 0.0];
const DIRECTION: [f32; 3] = [0.0, 0.0, 1.0];
const REACH: f32 = 100.0;
/// How long the card has for it.
const WAIT: Duration = Duration::from_secs(5);

/// What the program stores for the triangle: status 1 (a triangle committed), then the
/// vertices in the order of the indices, as bits.
fn expected() -> [u32; STRUCTURE_CHECK_DWORDS] {
    let mut words = [0u32; STRUCTURE_CHECK_DWORDS];
    words[0] = 1;
    for (corner, &index) in INDICES.iter().enumerate() {
        for (axis, value) in VERTICES[usize::from(index)].iter().enumerate() {
            words[1 + corner * 3 + axis] = value.to_bits();
        }
    }
    words
}

/// Whether the host's structure gives the known triangle's positions to the layer's check
/// program on `device` (an NVIDIA card whose driver says it has the extension); else why
/// not, for the log.
pub(super) fn passes(device: &ID3D12Device) -> Result<(), String> {
    let (got, took) = read(device).map_err(|e| format!("the check could not be run ({e})"))?;
    let want = expected();
    if got != want {
        return Err(format!(
            "the structure gave {got:08x?} for a triangle that is {want:08x?} (the committed status, then nine \
             coordinates as bits)"
        ));
    }
    let [buffers, pipeline, card] = took.map(|t| t.as_millis());
    tracing::info!(
        buffers,
        pipeline,
        card,
        "host ray tracing: the structure gave the check's triangle (ms: its buffers and sizes, its pipeline, the \
         card's work)"
    );
    Ok(())
}

fn buffer(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    size: u64,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(256).next_multiple_of(256),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            state,
            None,
            &mut made,
        )?;
    }
    made.ok_or_else(windows::core::Error::empty)
}

/// `bytes` at the start of the upload buffer `to`.
fn fill(to: &ID3D12Resource, bytes: &[u8]) -> windows::core::Result<()> {
    let mut data = std::ptr::null_mut();
    // SAFETY: an upload buffer of at least 256 bytes, mapped for the copy; `bytes` is shorter.
    unsafe {
        to.Map(0, None, Some(&raw mut data))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
        to.Unmap(0, None);
    }
    Ok(())
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier does not release (`ManuallyDrop`).
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// The dwords the check program stored, run over the known triangle, and how long its parts
/// took: the buffers and sizes, the pipeline, the card's work.
fn read(
    device: &ID3D12Device,
) -> windows::core::Result<([u32; STRUCTURE_CHECK_DWORDS], [Duration; 3])> {
    let start = Instant::now();
    let device5 = device.cast::<ID3D12Device5>()?;
    let refused = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
    const NONE: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_NONE;
    const WRITTEN: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    // The triangle: its vertices, and its indices at byte 64.
    let inputs = buffer(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        256,
        NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let mut bytes = [0u8; 128];
    for (i, v) in VERTICES.iter().flatten().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in INDICES.iter().enumerate() {
        bytes[64 + i * 2..64 + i * 2 + 2].copy_from_slice(&v.to_le_bytes());
    }
    fill(&inputs, &bytes)?;
    // SAFETY: a live buffer.
    let inputs_at = unsafe { inputs.GetGPUVirtualAddress() };
    let geometry = [D3D12_RAYTRACING_GEOMETRY_DESC {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
        Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
        Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
            Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                Transform3x4: 0,
                IndexFormat: DXGI_FORMAT_R16_UINT,
                VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                IndexCount: 3,
                VertexCount: 3,
                IndexBuffer: inputs_at + 64,
                VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                    StartAddress: inputs_at,
                    StrideInBytes: 12,
                },
            },
        },
    }];
    let bottom_sizes =
        crate::nvapi::bottom_sizes_read(&device5, 0, &geometry).ok_or_else(refused)?;
    // Its instance, moved: D3D12's 64 bytes (a 3x4 transform, the id and mask, the hit group
    // and flags, the bottom level's address).
    let instance = buffer(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        256,
        NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let top_inputs = |instances: u64| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_NONE,
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            InstanceDescs: instances,
        },
    };
    let mut top_sizes = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    // SAFETY: plain inputs; the address is only compared with null.
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(
            &top_inputs(instance.GetGPUVirtualAddress()),
            &mut top_sizes,
        );
    }
    const STRUCTURE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE;
    const UNORDERED: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let card = D3D12_HEAP_TYPE_DEFAULT;
    let bottom = buffer(
        device,
        card,
        bottom_sizes.ResultDataMaxSizeInBytes,
        WRITTEN,
        STRUCTURE,
    )?;
    let top = buffer(
        device,
        card,
        top_sizes.ResultDataMaxSizeInBytes,
        WRITTEN,
        STRUCTURE,
    )?;
    let scratch = buffer(
        device,
        card,
        bottom_sizes
            .ScratchDataSizeInBytes
            .max(top_sizes.ScratchDataSizeInBytes),
        WRITTEN,
        UNORDERED,
    )?;
    let out = buffer(device, card, 256, WRITTEN, UNORDERED)?;
    let back = buffer(
        device,
        D3D12_HEAP_TYPE_READBACK,
        256,
        NONE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    let mut described = [0u8; 64];
    let rows: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, MOVED[0]],
        [0.0, 1.0, 0.0, MOVED[1]],
        [0.0, 0.0, 1.0, MOVED[2]],
    ];
    for (i, v) in rows.iter().flatten().enumerate() {
        described[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    // (instance id 0, mask 0xff; hit group 0, no flags)
    described[48..52].copy_from_slice(&0xff00_0000u32.to_le_bytes());
    // SAFETY: a live buffer.
    described[56..64].copy_from_slice(&unsafe { bottom.GetGPUVirtualAddress() }.to_le_bytes());
    fill(&instance, &described)?;

    // The program, its root signature (the structure, the output, and the extension's slot
    // as a table: a null structured view, as `crate::descriptor::host` binds it) and its
    // pipeline, made while the driver is told the slot.
    let buffers = start.elapsed();
    let code = tempo_shader::emit::structure_check(ORIGIN, DIRECTION, REACH);
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
        NumDescriptors: 1,
        BaseShaderRegister: u32::from(SLOT_STRUCTURE),
        RegisterSpace: ROOT_CBV_SPACE,
        OffsetInDescriptorsFromTableStart: 0,
    };
    let view = |kind: D3D12_ROOT_PARAMETER_TYPE, register: u32| D3D12_ROOT_PARAMETER {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: register,
                RegisterSpace: ROOT_CBV_SPACE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let params = [
        view(D3D12_ROOT_PARAMETER_TYPE_SRV, u32::from(SLOT_RTAS)),
        view(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &raw const range,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let root = crate::host::root_signature_from_params(device, &params)?;
    let pipeline: ID3D12PipelineState = {
        let _slot = crate::nvapi::extension_slot(device, u32::from(SLOT_STRUCTURE), ROOT_CBV_SPACE)
            .ok_or_else(refused)?;
        // SAFETY: the program's bytes and the root signature outlive the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            })?
        }
    };
    // SAFETY: plain creation; one descriptor, written before it is bound.
    let heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?
    };
    let null = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV {
                NumElements: 1,
                StructureByteStride: 256,
                ..Default::default()
            },
        },
    };
    // SAFETY: the heap's one slot; a null resource is allowed with a description.
    unsafe {
        device.CreateUnorderedAccessView(
            None::<&ID3D12Resource>,
            None::<&ID3D12Resource>,
            Some(&null),
            heap.GetCPUDescriptorHandleForHeapStart(),
        );
    }

    let pipeline_made = start.elapsed() - buffers;
    // SAFETY: plain creation of a queue, an allocator, a list on it and a fence.
    let (queue, list, fence, _allocator) = unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            ..Default::default()
        })?;
        let allocator: ID3D12CommandAllocator =
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list: ID3D12GraphicsCommandList4 =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        (queue, list, fence, allocator)
    };
    let all_written = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        ..Default::default()
    };
    // SAFETY: an open list of ours; every buffer it names lives until the fence is reached
    // or the wait is given up (they are dropped after it, below).
    unsafe {
        let built = crate::nvapi::build_bottom_read(
            &list,
            &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: bottom.GetGPUVirtualAddress(),
                Inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                    Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                    Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_NONE,
                    NumDescs: 1,
                    DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                    Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                        pGeometryDescs: geometry.as_ptr(),
                    },
                },
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
            },
            None,
        );
        if !built {
            return Err(refused());
        }
        list.ResourceBarrier(std::slice::from_ref(&all_written));
        list.BuildRaytracingAccelerationStructure(
            &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: top.GetGPUVirtualAddress(),
                Inputs: top_inputs(instance.GetGPUVirtualAddress()),
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
            },
            None,
        );
        list.ResourceBarrier(std::slice::from_ref(&all_written));
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(&root);
        list.SetPipelineState(&pipeline);
        list.SetComputeRootShaderResourceView(0, top.GetGPUVirtualAddress());
        list.SetComputeRootUnorderedAccessView(1, out.GetGPUVirtualAddress());
        list.SetComputeRootDescriptorTable(2, heap.GetGPUDescriptorHandleForHeapStart());
        list.Dispatch(1, 1, 1);
        list.ResourceBarrier(&[transition(
            &out,
            UNORDERED,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        list.CopyBufferRegion(&back, 0, &out, 0, 4 * STRUCTURE_CHECK_DWORDS as u64);
        list.Close()?;
        queue.ExecuteCommandLists(&[Some(list.cast()?)]);
        queue.Signal(&fence, 1)?;
    }
    let began = Instant::now();
    // SAFETY: a plain query.
    while unsafe { fence.GetCompletedValue() } < 1 {
        // (all ones: the device was removed)
        // SAFETY: as above.
        if began.elapsed() > WAIT || unsafe { fence.GetCompletedValue() } == u64::MAX {
            // What the list names is not let go under the card: the check's objects stay.
            std::mem::forget((bottom, top, scratch, out, back, inputs, instance));
            std::mem::forget((pipeline, root, heap, queue, list, fence, _allocator));
            return Err(refused());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut words = [0u32; STRUCTURE_CHECK_DWORDS];
    let mut data = std::ptr::null_mut();
    // SAFETY: a readback buffer of 256 bytes the card has written, mapped for the copy.
    unsafe {
        back.Map(0, None, Some(&raw mut data))?;
        std::ptr::copy_nonoverlapping(data.cast::<u32>(), words.as_mut_ptr(), words.len());
        back.Unmap(0, None);
    }
    Ok((
        words,
        [
            buffers,
            pipeline_made,
            start.elapsed() - buffers - pipeline_made,
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_expected_is_the_triangle_by_its_indices() {
        let e = expected();
        assert_eq!(e[0], 1);
        // The first corner is the last vertex, the second the first.
        assert_eq!(f32::from_bits(e[1]), 1.25);
        assert_eq!(f32::from_bits(e[2]), 6.75);
        assert_eq!(f32::from_bits(e[4]), 1.25);
        assert_eq!(f32::from_bits(e[5]), -2.5);
        assert_eq!(f32::from_bits(e[7]), 4.5);
        assert!(e[1..].iter().step_by(3).all(|w| w % 2 == 0));
    }

    /// The ray meets the triangle where its instance stands (inside its three edges).
    #[test]
    fn the_ray_goes_through_the_triangle() {
        let p = [ORIGIN[0] - MOVED[0], ORIGIN[1] - MOVED[1]];
        let [a, b, c] = VERTICES.map(|v| [v[0], v[1]]);
        let side = |u: [f32; 2], v: [f32; 2]| {
            (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])
        };
        let sides = [side(a, b), side(b, c), side(c, a)];
        assert!(sides.iter().all(|s| *s > 0.0) || sides.iter().all(|s| *s < 0.0));
        let distance = VERTICES[0][2] + MOVED[2] - ORIGIN[2];
        assert!(distance > 0.0 && distance < REACH);
    }
}
