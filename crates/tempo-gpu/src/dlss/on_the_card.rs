//! DLSS as this module asks for it, on the host's own card: every output and
//! scale the settings offer gets a mode that takes the title's render size,
//! both models write the picture they are given, and the card's memory comes
//! back when a size or a mode is left. Streamline starts once in a process, so
//! each of these tests needs one of its own (`--exact`).

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_POPUP};

use super::*;
use crate::host::transition;
use crate::upscale::{Upscaler, sized};

/// The scales of the settings' `upscaler_mode`.
const SCALES: [f64; 5] = [1.0, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0];
const OUTPUTS: [[u32; 2]; 10] = [
    [1366, 768],
    [1600, 900],
    [1680, 1050],
    [2560, 1600],
    [1920, 1080],
    [2560, 1440],
    [3840, 2160],
    [2560, 1080],
    [3440, 1440],
    [5120, 1440],
];
/// What the colour is filled with.
const COLOR: [f32; 4] = [0.5, 0.25, 1.0, 1.0];

struct Card {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    sent: u64,
    /// The views textures are filled through.
    views: ID3D12DescriptorHeap,
    /// Of a hidden window: Streamline lets go of what it frees at a present.
    swap_chain: IDXGISwapChain3,
    adapter: IDXGIAdapter3,
}

fn heap(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    }
}

const ONE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};

/// How the swap chain is made.
#[derive(PartialEq)]
enum Chain {
    /// Through Streamline's factory, as where DLSS or nothing makes frames.
    Streamlines,
    /// By the system's and given to Streamline after, as Intel's is.
    Another,
}

impl Card {
    fn new(chain: Chain) -> Card {
        crate::vendor::at_adapter(crate::host::host_adapter_luid());
        let streamline = streamline::load();
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain D3D12 object creation.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let proxy = streamline
                .expect("Streamline's files (TEMPO_STREAMLINE_DIR) and an NVIDIA card")
                .device_made(&device)
                .unwrap();
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue = D3D12_COMMAND_QUEUE_DESC {
                Type: kind,
                ..Default::default()
            };
            let queue = streamline::queue_made(proxy.CreateCommandQueue(&queue).unwrap()).unwrap();
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let adapter = factory.EnumAdapterByLuid(device.GetAdapterLuid()).unwrap();
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 64,
                Height: 64,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: ONE,
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let swap_chain = if chain == Chain::Another {
                let made = factory.CreateSwapChainForHwnd(&queue, window, &desc, None, None);
                streamline::swap_chain_of_another(made.unwrap().cast().unwrap())
            } else {
                let (factory, queue) =
                    streamline::swap_chain_factory(&factory.cast().unwrap()).unwrap();
                let made = factory.CreateSwapChainForHwnd(&queue, window, &desc, None, None);
                made.unwrap().cast().unwrap()
            };
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
            Card {
                queue,
                swap_chain,
                adapter,
                list: device.CreateCommandList(0, kind, &allocator, None).unwrap(),
                allocator,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(),
                sent: 0,
                views: device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                        NumDescriptors: 1,
                        ..Default::default()
                    })
                    .unwrap(),
                device,
            }
        }
    }

    /// What was recorded has run when this returns, and the list is open again.
    fn run(&mut self) {
        // SAFETY: a list of ours, submitted once and reset after it ran.
        unsafe {
            self.list.Close().unwrap();
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
            self.sent += 1;
            self.queue.Signal(&self.fence, self.sent).unwrap();
            self.fence
                .SetEventOnCompletion(self.sent, HANDLE::default())
                .unwrap();
            self.device.GetDeviceRemovedReason().unwrap();
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
    }

    /// A frame shown, as Streamline sees it.
    fn present(&self) {
        // SAFETY: a swap chain of ours, whose back buffers nothing holds.
        unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)).unwrap() }
    }

    /// The card's memory this process holds, in MB.
    fn used(&self) -> u64 {
        let mut own = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain query.
        unsafe {
            self.adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut own)
                .unwrap();
        }
        own.CurrentUsage >> 20
    }

    /// A texture filled with `value`, in the state a compute pass reads or,
    /// for an `output`, writes it in.
    fn texture(
        &self,
        size: [u32; 2],
        format: DXGI_FORMAT,
        value: [f32; 4],
        output: bool,
    ) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: ONE,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
                | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a texture of ours, filled through a view of its own.
        unsafe {
            self.device
                .CreateCommittedResource(
                    &heap(D3D12_HEAP_TYPE_DEFAULT),
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    None,
                    &mut made,
                )
                .unwrap();
            let made = made.unwrap();
            let view = self.views.GetCPUDescriptorHandleForHeapStart();
            self.device.CreateRenderTargetView(&made, None, view);
            self.list.ClearRenderTargetView(view, &value, None);
            let state = if output {
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
            };
            self.list.ResourceBarrier(&[transition(
                &made,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                state,
            )]);
            made
        }
    }

    /// The pixels in the middle and near two corners of `texture`, four half
    /// floats each, in the state an evaluation leaves its output in.
    fn pixels(&mut self, texture: &ID3D12Resource, size: [u32; 2]) -> [[f32; 4]; 3] {
        // SAFETY: a copy into a buffer of ours of the layout D3D12 gives.
        unsafe {
            let desc = texture.GetDesc();
            let (mut layout, mut bytes) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0);
            self.device.GetCopyableFootprints(
                &desc,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut bytes),
            );
            let mut buffer: Option<ID3D12Resource> = None;
            self.device
                .CreateCommittedResource(
                    &heap(D3D12_HEAP_TYPE_READBACK),
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: bytes,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: ONE,
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut buffer,
                )
                .unwrap();
            let buffer = buffer.unwrap();
            let (write, read) = (
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            self.list
                .ResourceBarrier(&[transition(texture, write, read)]);
            self.list.CopyTextureRegion(
                &D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&buffer),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: layout,
                    },
                },
                0,
                0,
                0,
                &D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        SubresourceIndex: 0,
                    },
                },
                None,
            );
            self.list
                .ResourceBarrier(&[transition(texture, read, write)]);
            self.run();
            let mut data = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut data)).unwrap();
            let [w, h] = size.map(|v| v as usize);
            let pixels = [[w / 2, h / 2], [8, 8], [w - 9, h - 9]].map(|[x, y]| {
                let at = y * layout.Footprint.RowPitch as usize + x * 8;
                let of = data.cast::<u8>().add(at).cast::<[u16; 4]>().read();
                of.map(crate::primitive::half_to_f32)
            });
            buffer.Unmap(0, None);
            pixels
        }
    }
}

fn render_size(output: [u32; 2], scale: f64) -> [u32; 2] {
    let [w, h] = output.map(|side| side as i32);
    let (w, h) = sized(Upscaler::Dlss, (w, h), scale);
    [w as u32, h as u32]
}

/// A model's evaluation of a constant picture of `render` for `output`, four
/// frames of it, and its viewport let go: the pixels written.
fn evaluated(
    card: &mut Card,
    model: Model,
    mode: Mode,
    render: [u32; 2],
    output: [u32; 2],
) -> Result<[[f32; 4]; 3], String> {
    let view = View::still([0.1, 5000.0], 1.0, 16.0 / 9.0, true);
    let half = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let read = |format, value| card.texture(render, format, value, false);
    let color = read(half, COLOR);
    let depth = read(DXGI_FORMAT_R32_FLOAT, [0.01; 4]);
    let vectors = read(DXGI_FORMAT_R16G16_FLOAT, [0.0; 4]);
    let albedo = read(DXGI_FORMAT_R8G8B8A8_UNORM, [0.5; 4]);
    let specular = read(DXGI_FORMAT_R8G8B8A8_UNORM, [0.04; 4]);
    let normals = read(half, [0.0, 0.0, 1.0, 0.5]);
    let hit = read(DXGI_FORMAT_R16_FLOAT, [10.0; 4]);
    let out = card.texture(output, half, [0.0; 4], true);
    card.run();
    let viewport = Viewport::new(model).ok_or("no viewport")?;
    let options = upscaling::Options {
        mode,
        preset: 0,
        output,
        hdr: true,
        auto_exposure: true,
        pre_exposure: 1.0,
    };
    for frame in 0..4 {
        let seen = Seen {
            view: &view,
            before: &view,
            jitter: [[0.25, -0.25], [-0.25, 0.25]][frame % 2],
            vectors_scale: [1.0, 1.0],
            vectors_size: render,
            reset: frame == 0,
            depth_inverted: true,
            vectors_jittered: false,
        };
        let inputs = upscaling::Inputs {
            color: &color,
            depth: &depth,
            vectors: &vectors,
            output: &out,
            exposure: None,
            reactive: None,
            guides: (model == Model::RayReconstruction).then_some(upscaling::Guides {
                albedo: &albedo,
                specular_albedo: &specular,
                normal_roughness: &normals,
                hit_distance: Some(&hit),
            }),
            render,
        };
        let done = upscaling::evaluate(card.list.as_raw(), &viewport, &options, &seen, &inputs);
        card.run();
        card.present();
        done?;
    }
    Ok(card.pixels(&out, output))
}

fn every_size_of_the_settings_is_taken_and_written(model: Model) {
    let mut card = Card::new(Chain::Streamlines);
    let context = Context {
        rr: false,
        flags: 0,
        mode: Mutex::new(None),
        feature: Mutex::new(None),
        refused: Mutex::new(None),
        before: Mutex::new(None),
    };
    let mut wrong = Vec::new();
    for output in OUTPUTS {
        for scale in SCALES {
            let render = render_size(output, scale);
            let mode = context.mode((model, render, output));
            let sizes = upscaling::sizes(model, mode, output).unwrap();
            let takes = (0..2).all(|i| {
                let [least, most, side] = [sizes.least[i], sizes.most[i], render[i]].map(f64::from);
                side >= least * (1.0 - OFF_A_THIRD) && side <= most * (1.0 + OFF_A_THIRD)
            });
            let pixels = evaluated(&mut card, model, mode, render, output);
            let line = format!("{render:?} to {output:?} as {mode:?} of {sizes:?}: {pixels:?}");
            eprintln!("{line}");
            let close = |p: &[f32; 4]| (0..3).all(|i| (p[i] - COLOR[i]).abs() < 0.03);
            if !takes || !pixels.is_ok_and(|p| p.iter().all(close)) {
                wrong.push(line);
            }
        }
    }
    // (its log comes from a thread of its own)
    std::thread::sleep(std::time::Duration::from_millis(300));
    wrong.extend(upscaling::gave_out(model));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a viewport held is back a few presents after it was let go: the same
/// memory is held after each of a few.
fn what_a_viewport_held_comes_back(chain: Chain) {
    let mut card = Card::new(chain);
    for model in [Model::SuperResolution, Model::RayReconstruction] {
        let after = [(); 4].map(|()| {
            let (render, output) = ([1920, 1088], [3840, 2160]);
            evaluated(&mut card, model, Mode::Performance, render, output).unwrap();
            let held = card.used();
            for _ in 0..8 {
                card.present();
            }
            let after = card.used();
            eprintln!("{model:?}: {held} MB held, {after} MB after it was let go");
            assert!(held > after + 200, "nothing came back: {held}, {after} MB");
            after
        });
        assert!(after[3] < after[0] + 32, "it grows: {after:?} MB");
    }
}

#[test]
#[ignore = "needs an NVIDIA card, Streamline's files (TEMPO_STREAMLINE_DIR) and a process of its own"]
fn super_resolution_takes_every_size_of_the_settings_and_writes_the_picture() {
    every_size_of_the_settings_is_taken_and_written(Model::SuperResolution);
}

#[test]
#[ignore = "needs an NVIDIA card, Streamline's files (TEMPO_STREAMLINE_DIR) and a process of its own"]
fn ray_reconstruction_takes_every_size_of_the_settings_and_writes_the_picture() {
    every_size_of_the_settings_is_taken_and_written(Model::RayReconstruction);
}

#[test]
#[ignore = "needs an NVIDIA card, Streamline's files (TEMPO_STREAMLINE_DIR) and a process of its own"]
fn a_viewports_memory_comes_back_at_the_presents() {
    what_a_viewport_held_comes_back(Chain::Streamlines);
}

#[test]
#[ignore = "needs an NVIDIA card, Streamline's files (TEMPO_STREAMLINE_DIR) and a process of its own"]
fn a_viewports_memory_comes_back_at_another_swap_chains_presents() {
    what_a_viewport_held_comes_back(Chain::Another);
}
