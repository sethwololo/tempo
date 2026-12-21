//! What the host offers that the layer needs, asked of the run's own
//! device (`crate::host`) and, before any run, of a device made only to ask
//! ([`host`], for `tempo check`, which the launcher shows).
//!
//! The device is made on the default adapter, as the run's is
//! (`D3D12CreateDevice` with no adapter takes the first the DXGI factory
//! enumerates).

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

/// Whether `device` has D3D12's enhanced barriers and is an
/// `ID3D12Device10`, which the layer requires (`crate::host`
/// `enhanced_barriers`).
pub(crate) fn enhanced_barriers(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: writes `options` of the given size.
    let ok = unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS12,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
            .is_ok()
    };
    ok && options.EnhancedBarriersSupported.as_bool() && device.cast::<ID3D12Device10>().is_ok()
}

/// Whether `device` runs mesh shaders at shader model 6.6, which translated
/// mesh shaders need both of.
pub(crate) fn mesh_shaders(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_6,
    };
    // SAFETY: each query writes its own structure of the given size.
    let ok = unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS7,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
            .is_ok()
            && device
                .CheckFeatureSupport(
                    D3D12_FEATURE_SHADER_MODEL,
                    (&raw mut model).cast(),
                    size_of_val(&model) as u32,
                )
                .is_ok()
    };
    ok && options.MeshShaderTier != D3D12_MESH_SHADER_TIER_NOT_SUPPORTED
        && model.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0
}

/// The default adapter, as DXGI describes it.
pub struct Adapter {
    pub name: String,
    /// The PCI vendor id (NVIDIA's is 0x10DE).
    pub vendor: u32,
    /// Its own memory, in bytes.
    pub memory: u64,
    /// The driver's version, as Windows numbers it (`32.0.15.9174`).
    pub driver: Option<[u16; 4]>,
}

/// What [`host`] found.
pub struct Host {
    pub adapter: Option<Adapter>,
    /// A device was made at feature level 12_0; else why not.
    pub device: Result<(), String>,
    pub enhanced_barriers: bool,
    pub mesh_shaders: bool,
}

/// Makes a device on the default adapter and asks it what the layer
/// needs. Call it in a process that runs no title: the device is only for
/// the asking.
pub fn host() -> Host {
    let adapter = default_adapter();
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain device creation on the default adapter.
    let made = unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) };
    match (made, device) {
        (Ok(()), Some(device)) => Host {
            adapter,
            device: Ok(()),
            enhanced_barriers: enhanced_barriers(&device),
            mesh_shaders: mesh_shaders(&device),
        },
        (made, _) => Host {
            adapter,
            device: Err(made
                .err()
                .map_or_else(|| "no device".to_owned(), |e| e.message())),
            enhanced_barriers: false,
            mesh_shaders: false,
        },
    }
}

/// The default adapter, asked of DXGI.
pub fn default_adapter() -> Option<Adapter> {
    // SAFETY: plain DXGI queries; the description is written by the call.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let desc = adapter.GetDesc1().ok()?;
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        // The user-mode driver's version, which DXGI gives for this
        // interface (`IDXGIAdapter::CheckInterfaceSupport`).
        let driver = adapter
            .CheckInterfaceSupport(&IDXGIDevice::IID)
            .ok()
            .map(|v| {
                let v = v as u64;
                [
                    (v >> 48) as u16,
                    (v >> 32) as u16,
                    (v >> 16) as u16,
                    v as u16,
                ]
            });
        Some(Adapter {
            name: String::from_utf16_lossy(&desc.Description[..len]),
            vendor: desc.VendorId,
            memory: desc.DedicatedVideoMemory as u64,
            driver,
        })
    }
}
