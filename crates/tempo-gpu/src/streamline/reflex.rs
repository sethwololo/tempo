//! Reflex (`sl.reflex`) and the markers of a frame's stages (`sl.pcl`), for
//! [`crate::reflex`]. Frame generation goes by both, so with Streamline there
//! every call of theirs is made through it, the mode on or off.

use super::{Core, abi, api, calls, function_of, said, token};

/// `sl.reflex`'s and `sl.pcl`'s functions.
pub(super) struct Functions {
    set_options: abi::SlReflexSetOptions,
    sleep: abi::SlReflexSleep,
    state: abi::SlReflexGetState,
    marker: abi::SlPclSetMarker,
    /// The message NVIDIA's overlay sends the program's window, 0 for none.
    ping: u32,
}

impl Functions {
    pub(super) fn of(core: &Core) -> Result<Self, String> {
        let (reflex, pcl) = (abi::FEATURE_REFLEX, abi::FEATURE_PCL);
        let pcl_state = function_of!(core, pcl, c"slPCLGetState", abi::SlPclGetState)?;
        let mut state = abi::PclState {
            base: abi::BaseStructure::new(abi::PCL_STATE, 1),
            stats_window_message: 0,
        };
        // SAFETY: a structure to fill.
        said("slPCLGetState", unsafe { pcl_state(&mut state) });
        Ok(Functions {
            set_options: function_of!(
                core,
                reflex,
                c"slReflexSetOptions",
                abi::SlReflexSetOptions
            )?,
            sleep: function_of!(core, reflex, c"slReflexSleep", abi::SlReflexSleep)?,
            state: function_of!(core, reflex, c"slReflexGetState", abi::SlReflexGetState)?,
            marker: function_of!(core, pcl, c"slPCLSetMarker", abi::SlPclSetMarker)?,
            ping: state.stats_window_message,
        })
    }
}

fn functions() -> Option<&'static Functions> {
    api()?.reflex.as_ref()
}

/// Reflex goes through Streamline in this run.
pub(crate) fn there() -> bool {
    functions().is_some()
}

/// The driver's low latency mode (`sl::ReflexMode`: 0 off, 1 on, 2 on with
/// boost): Streamline's result.
pub(crate) fn mode(mode: u32) -> i32 {
    let Some(functions) = functions() else {
        return abi::RESULT_FEATURE_NOT_SUPPORTED;
    };
    let options = abi::ReflexOptions {
        base: abi::BaseStructure::new(abi::REFLEX_OPTIONS, 1),
        mode,
        // The frame cap is the title's own.
        frame_limit_us: 0,
        use_markers_to_optimize: false,
        virtual_key: 0,
        id_thread: 0,
    };
    let _one = calls();
    // SAFETY: filled options.
    let code = unsafe { (functions.set_options)(&options) };
    said("slReflexSetOptions", code);
    code
}

/// The driver's sleep before the simulation of `frame`; with the mode off it
/// returns at once. Whether the call was taken.
pub(crate) fn sleep(frame: u64) -> bool {
    let (Some(functions), Some(api)) = (functions(), api()) else {
        return false;
    };
    // SAFETY: a live token; the call is thread safe (`sl_reflex.h`).
    token(&api.core, frame as u32).is_some_and(|t| abi::done(unsafe { (functions.sleep)(t) }))
}

/// A marker (`sl::PCLMarker`, the numbers of NVAPI's) of `frame`. Whether the
/// call was taken.
pub(crate) fn marker(kind: u32, frame: u64) -> bool {
    let (Some(functions), Some(api)) = (functions(), api()) else {
        return false;
    };
    // SAFETY: a live token; the call is thread safe (`sl_pcl.h`).
    token(&api.core, frame as u32)
        .is_some_and(|t| abi::done(unsafe { (functions.marker)(kind, t) }))
}

/// The driver's reports of the last frames into `state`: Streamline's result.
pub(crate) fn reports(state: &mut abi::ReflexState) -> i32 {
    let Some(functions) = functions() else {
        return abi::RESULT_FEATURE_NOT_SUPPORTED;
    };
    let _one = calls();
    // SAFETY: a structure to fill.
    unsafe { (functions.state)(state) }
}

/// `message` is the one that asks the program to mark the frame that takes the
/// player's next input ([`abi::PC_LATENCY_PING`]).
pub(crate) fn is_ping(message: u32) -> bool {
    functions().is_some_and(|f| f.ping != 0 && f.ping == message)
}
