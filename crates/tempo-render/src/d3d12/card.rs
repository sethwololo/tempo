//! The card and its device.

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use super::{CardError, refused};
use crate::core::Features;

/// Which adapter to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adapter {
    /// The first of Windows' order for games that has all the renderer needs.
    Best,
    /// Windows' software adapter (WARP), whatever it lacks: for the tests.
    Software,
}

/// An open card: its device and what it can do. (A clone is the same card.)
#[derive(Clone)]
pub struct Card {
    pub(crate) device: ID3D12Device10,
    pub features: Features,
    pub name: String,
}

impl Card {
    pub fn open(adapter: Adapter) -> Result<Card, CardError> {
        // SAFETY: a plain creation.
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(refused("the list of graphics cards"))?;
        match adapter {
            Adapter::Software => {
                // SAFETY: as above.
                let warp: IDXGIAdapter1 = unsafe { factory.EnumWarpAdapter() }
                    .map_err(refused("the software adapter"))?;
                Card::of(&warp)
            }
            Adapter::Best => Card::best(&factory),
        }
    }

    /// The first card that lacks nothing; if there is none, what each lacks.
    fn best(factory: &IDXGIFactory6) -> Result<Card, CardError> {
        let mut short = Vec::new();
        for i in 0.. {
            // SAFETY: a plain query; it fails behind the last adapter.
            let Ok(adapter) = (unsafe {
                factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    i,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            }) else {
                break;
            };
            // SAFETY: a plain query.
            let software = unsafe { adapter.GetDesc1() }
                .is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0);
            if software {
                continue;
            }
            match Card::of(&adapter) {
                Ok(card) => {
                    let lacks = card.features.lacks();
                    if lacks.is_empty() {
                        return Ok(card);
                    }
                    short.push(format!("{}: {}", card.name, CardError::Lacks(lacks)));
                }
                Err(e) => short.push(e.to_string()),
            }
        }
        Err(CardError::NoCard(if short.is_empty() {
            "there is none".to_owned()
        } else {
            short.join("; ")
        }))
    }

    fn of(adapter: &IDXGIAdapter1) -> Result<Card, CardError> {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a live adapter, and an out pointer of ours.
        unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }
            .map_err(refused("a device"))?;
        let device: ID3D12Device10 = device
            .ok_or_else(|| CardError::NoCard("the device was not given".to_owned()))?
            .cast()
            .map_err(refused("a device with enhanced barriers"))?;
        // SAFETY: a plain query.
        let desc = unsafe { adapter.GetDesc1() }.map_err(refused("the adapter's description"))?;
        let end = desc.Description.iter().position(|&c| c == 0);
        let name = String::from_utf16_lossy(&desc.Description[..end.unwrap_or(128)]);
        Ok(Card {
            features: features(&device),
            device,
            name,
        })
    }

    /// Why the device went, if it did.
    pub fn lost(&self) -> Option<windows::core::Error> {
        // SAFETY: a plain query.
        unsafe { self.device.GetDeviceRemovedReason() }.err()
    }
}

/// The answer to one group of questions; zeros where the runtime does not know the group.
///
/// # Safety
/// `T` is the structure `group` fills.
unsafe fn answer<T: Default>(device: &ID3D12Device10, group: D3D12_FEATURE) -> T {
    let mut answer = T::default();
    // SAFETY: a structure of the size the query is told, by the caller the group's own.
    let known = unsafe {
        device.CheckFeatureSupport(group, (&raw mut answer).cast(), size_of::<T>() as u32)
    };
    if known.is_ok() { answer } else { T::default() }
}

fn features(device: &ID3D12Device10) -> Features {
    // (This one is asked with the highest model we know of.)
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_6,
    };
    // SAFETY: each group with its own structure.
    unsafe {
        let known = device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&raw mut model).cast(),
            size_of_val(&model) as u32,
        );
        let options: D3D12_FEATURE_DATA_D3D12_OPTIONS = answer(device, D3D12_FEATURE_D3D12_OPTIONS);
        let rays: D3D12_FEATURE_DATA_D3D12_OPTIONS5 = answer(device, D3D12_FEATURE_D3D12_OPTIONS5);
        let mesh: D3D12_FEATURE_DATA_D3D12_OPTIONS7 = answer(device, D3D12_FEATURE_D3D12_OPTIONS7);
        let barriers: D3D12_FEATURE_DATA_D3D12_OPTIONS12 =
            answer(device, D3D12_FEATURE_D3D12_OPTIONS12);
        let in_place: D3D12_FEATURE_DATA_D3D12_OPTIONS16 =
            answer(device, D3D12_FEATURE_D3D12_OPTIONS16);
        Features {
            shader_model: if known.is_ok() {
                model.HighestShaderModel.0 as u32
            } else {
                0
            },
            binding_tier: options.ResourceBindingTier.0 as u32,
            tiled_tier: options.TiledResourcesTier.0 as u32,
            mesh_tier: mesh.MeshShaderTier.0 as u32,
            ray_tier: rays.RaytracingTier.0 as u32,
            enhanced_barriers: barriers.EnhancedBarriersSupported.as_bool(),
            writes_in_place: in_place.GPUUploadHeapSupported.as_bool(),
        }
    }
}
