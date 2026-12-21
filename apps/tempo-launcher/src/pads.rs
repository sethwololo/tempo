//! Whether a PlayStation controller is connected: its options are shown only then. The game reads
//! the pads itself (`tempo_hle::modules::gameinput::playstation`), by the same ids.

/// Sony's vendor id, and the DualShock 4 (both revisions and the wireless adapter), the DualSense
/// and the DualSense Edge.
const SONY: u32 = 0x054C;
const PADS: [u32; 5] = [0x05C4, 0x09CC, 0x0BA0, 0x0CE6, 0x0DF2];

/// Whether Windows lists one among its input devices.
pub fn playstation() -> bool {
    use windows_sys::Win32::UI::Input::{
        GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RID_DEVICE_INFO,
        RIDI_DEVICEINFO, RIM_TYPEHID,
    };
    const ITEM: u32 = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0;
    // SAFETY: with no list the call only counts.
    if unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut count, ITEM) } != 0 {
        return false;
    }
    // (one connected since then is seen at the next look)
    let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
    // SAFETY: room for `count` items, as said.
    let got = unsafe { GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, ITEM) };
    if got == u32::MAX {
        return false;
    }
    devices.truncate(got as usize);
    devices
        .iter()
        .filter(|device| device.dwType == RIM_TYPEHID)
        .any(|device| {
            let mut size = size_of::<RID_DEVICE_INFO>() as u32;
            let mut info = RID_DEVICE_INFO {
                cbSize: size,
                ..Default::default()
            };
            // SAFETY: `info` is as large as said, and its size is written in it.
            let got = unsafe {
                GetRawInputDeviceInfoW(
                    device.hDevice,
                    RIDI_DEVICEINFO,
                    (&raw mut info).cast(),
                    &mut size,
                )
            };
            if got == u32::MAX || got == 0 {
                return false;
            }
            // SAFETY: a device of this type fills the union's `hid`.
            let hid = unsafe { info.Anonymous.hid };
            is_pad(hid.dwVendorId, hid.dwProductId)
        })
}

fn is_pad(vendor: u32, product: u32) -> bool {
    vendor == SONY && PADS.contains(&product)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sony_s_pads_are_known_by_both_ids() {
        assert!(is_pad(0x054C, 0x0CE6));
        assert!(!is_pad(0x054C, 0x0001));
        assert!(!is_pad(0x045E, 0x0CE6));
        // The list is asked of Windows without a fault, whatever is connected.
        let _ = playstation();
    }
}
