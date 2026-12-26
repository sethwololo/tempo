//! The host card's maker, for what only NVIDIA's cards have: DLSS and Reflex
//! ([`nvidia_only`]); on another card the frame generator falls back to AMD's
//! FSR (`crate::framegen`). Decided once, before the host device is made
//! ([`at_adapter`]). After larp-dilih 1.2.3's
//! module of the same name (GPL-3.0-or-later), its card's maker alone: the
//! wave-size and shader-compiler choices it also makes are not taken.
//!
//! Under Wine the card's maker is what vkd3d-proton says, which may hide an
//! NVIDIA card as AMD's: there [`nvidia_only`] lets everything be tried.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::*;

pub const NVIDIA: u32 = 0x10DE;
pub const AMD: u32 = 0x1002;
pub const INTEL: u32 = 0x8086;

/// The host card's PCI vendor id; 0 until the device is made or where it
/// cannot be asked.
static VENDOR: AtomicU32 = AtomicU32::new(0);
/// The host card's PCI device id, as [`VENDOR`].
static DEVICE: AtomicU32 = AtomicU32::new(0);

/// The maker's name for vendor id `id`.
pub fn name(id: u32) -> &'static str {
    match id {
        NVIDIA => "NVIDIA",
        AMD => "AMD",
        INTEL => "Intel",
        0x1414 => "Microsoft (software)",
        0 => "unknown",
        _ => "other",
    }
}

/// The host card's PCI vendor id (0: not known).
pub fn vendor() -> u32 {
    VENDOR.load(Relaxed)
}

/// Whether the host card is one of AMD's before RDNA 4 (the RX 7000 and 6000
/// series and older), on Windows itself: where the driver's shader compiler
/// is given fewer pipelines at once (`crate::pipeline`'s workers). The RX
/// 9000 series' device ids are `0x75xx` (0x7550 and 0x7551 Navi 48, 0x7590
/// Navi 44, in the PCI ID repository's list,
/// <https://github.com/pciutils/pciids/blob/master/pci.ids>, as of
/// 2026-12-19); a card not known is not counted, nor one under Wine, where
/// another compiler runs.
/// After funk-larp's `is_windows_amd_non_rdna4` (`crates/larp-gpu/src/
/// pipeline/make.rs`, GPL-3.0-or-later).
pub(crate) fn amd_before_rdna4() -> bool {
    amd_before_rdna4_for(vendor(), DEVICE.load(Relaxed), crate::host::on_wine())
}

fn amd_before_rdna4_for(vendor: u32, device: u32, wine: bool) -> bool {
    !wine && vendor == AMD && device & 0xFF00 != 0x7500
}

/// Ok where NVIDIA's features may be tried: an NVIDIA card, a card not
/// known, or any card under Wine (module comment); else why not.
pub(crate) fn nvidia_only() -> Result<(), String> {
    nvidia_only_for(vendor(), crate::host::on_wine())
}

fn nvidia_only_for(vendor: u32, wine: bool) -> Result<(), String> {
    if wine || vendor == 0 || vendor == NVIDIA {
        Ok(())
    } else {
        Err(format!("the host card is {}'s, not NVIDIA's", name(vendor)))
    }
}

/// The host device is about to be made on the adapter `luid`: notes its card's
/// maker.
pub(crate) fn at_adapter(luid: Option<LUID>) {
    let Some(luid) = luid else {
        return;
    };
    // SAFETY: plain factory and adapter queries.
    let desc = unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(luid))
            .and_then(|a| a.GetDesc1())
    };
    match desc {
        Ok(desc) => {
            VENDOR.store(desc.VendorId, Relaxed);
            DEVICE.store(desc.DeviceId, Relaxed);
            tracing::info!(
                "host GPU: {} (vendor {:#06x}, device {:#06x})",
                name(desc.VendorId),
                desc.VendorId,
                desc.DeviceId
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "host GPU: its maker is not known (NVIDIA's features are tried)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_features_are_tried_on_nvidia_unknown_and_wine() {
        assert!(nvidia_only_for(NVIDIA, false).is_ok());
        assert!(nvidia_only_for(0, false).is_ok());
        assert!(nvidia_only_for(AMD, true).is_ok());
        assert!(nvidia_only_for(AMD, false).is_err());
        assert!(nvidia_only_for(INTEL, false).is_err());
    }

    #[test]
    fn amd_cards_before_rdna_4_are_told_from_the_rest() {
        // (Navi 32 0x747e: RX 7700 XT, 7800 XT; Navi 31 0x744c: RX 7900; Navi 48 0x7550:
        // RX 9070; Navi 44 0x7590: RX 9060 XT)
        assert!(amd_before_rdna4_for(AMD, 0x747e, false));
        assert!(amd_before_rdna4_for(AMD, 0x744c, false));
        assert!(!amd_before_rdna4_for(AMD, 0x7550, false));
        assert!(!amd_before_rdna4_for(AMD, 0x7590, false));
        assert!(!amd_before_rdna4_for(AMD, 0x747e, true));
        assert!(!amd_before_rdna4_for(NVIDIA, 0x2c02, false));
        assert!(!amd_before_rdna4_for(0, 0, false));
    }
}
