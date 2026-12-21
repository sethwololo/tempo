//! The layer's own shaders: the passes it adds around the title's programs (copies in the
//! card's memory, the indirect-argument clamp, ray tracing's set-up passes, depth planes, the
//! overlay, sharpening, tone mapping, frame generation's motion vectors).
//!
//! Their HLSL is in `src/hlsl/` (and `src/mvfg.hlsl`, `src/nis/`), and the build compiles each
//! into DXIL with dxc (`build.rs`, where the list of programs and their macros is):
//! [`program!`] gives a program's bytes, in the executable, with nothing compiled in the game.
//! Until this tree the game compiled them at their first use with the system's older compiler
//! (`D3DCompile`, the `*_5_1` profiles): 13 compilations and 296 ms of them in a run to a street
//! (measured 2026-12-21, one of 194 ms).
//!
//! `TEMPO_LAYER_FXC=1` compiles them in the game as before ([`fxc`]), to tell a fault of a
//! program's new form from one of the pass: the two compilers are given the same text, and the
//! macros the build gives dxc are the lines the game writes ahead of the text for the older one
//! (a test beside each such program holds the two together, [`macros`]). The driver's cache
//! probe is always compiled in the game: its text changes with every start
//! (`crate::drivercache`).

/// A program of the layer's: the DXIL the build made of it (`name`, a row of `build.rs`), or
/// under `TEMPO_LAYER_FXC` its `source` compiled now for `entry` and the older `target`.
/// `source` is only evaluated for the older compiler.
macro_rules! program {
    ($name:literal, $source:expr, $entry:literal, $target:literal) => {
        $crate::hlsl::code(
            include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/", $name, ".dxil")),
            || {
                $crate::hlsl::fxc(
                    $source,
                    ::windows::core::s!($entry),
                    ::windows::core::s!($target),
                )
            },
        )
    };
}
pub(crate) use program;

/// The macros the build compiled a program with, as `NAME=value;NAME=value` (`name`: the
/// program's name in capitals, its dots underscores).
#[cfg(test)]
macro_rules! macros {
    ($name:literal) => {
        env!(concat!("TEMPO_HLSL_", $name))
    };
}
#[cfg(test)]
pub(crate) use macros;

/// [`program!`]: `built`, or what `older` compiles under `TEMPO_LAYER_FXC`.
pub(crate) fn code(
    built: &'static [u8],
    older: impl FnOnce() -> windows::core::Result<Vec<u8>>,
) -> windows::core::Result<Vec<u8>> {
    if tempo_switch::flag!("TEMPO_LAYER_FXC") {
        older()
    } else {
        Ok(built.to_vec())
    }
}

/// Compiles function `entry` of `source` for `target` with the system's older compiler
/// (`D3DCompile`); its errors are said.
pub(crate) fn fxc(
    source: &str,
    entry: windows::core::PCSTR,
    target: windows::core::PCSTR,
) -> windows::core::Result<Vec<u8>> {
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::ID3DBlob;
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            windows::core::s!("tempo"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!(
                "shaders of ours: one did not compile: {}",
                String::from_utf8_lossy(text)
            );
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: the blob's own bytes.
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    /// Every program the build made is a DXIL container (`DXBC`, with a hash that is not
    /// zero: the validator signed it).
    #[test]
    fn a_built_program_is_a_signed_container() {
        for built in [
            include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/card_compare.dxil")).as_slice(),
            include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/postfx.ps.dxil")).as_slice(),
            include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/nis.hdr.dxil")).as_slice(),
        ] {
            assert_eq!(&built[..4], b"DXBC");
            assert!(built[4..20].iter().any(|&b| b != 0));
        }
    }

    /// The two compute programs that carry their root signature make a pipeline from the
    /// container alone, as their modules make it, on the default adapter (a computer with
    /// none skips it).
    #[test]
    fn a_built_program_with_its_root_signature_makes_a_pipeline() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_SHADER_BYTECODE, D3D12CreateDevice,
            ID3D12Device, ID3D12PipelineState, ID3D12RootSignature,
        };
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        let made = unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) };
        let (Ok(()), Some(device)) = (made, device) else {
            eprintln!("no Direct3D 12 device: skipped");
            return;
        };
        for (name, built) in [
            (
                "rr_decode",
                include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/rr_decode.dxil")).as_slice(),
            ),
            (
                "tonemap_bake",
                include_bytes!(concat!(env!("OUT_DIR"), "/hlsl/tonemap_bake.dxil")).as_slice(),
            ),
        ] {
            // SAFETY: the container lives through the calls; the description borrows the
            // root signature for its call.
            unsafe {
                let root: ID3D12RootSignature = device
                    .CreateRootSignature(0, built)
                    .unwrap_or_else(|e| panic!("{name}: no root signature in it: {e}"));
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: built.as_ptr().cast(),
                        BytecodeLength: built.len(),
                    },
                    ..Default::default()
                };
                device
                    .CreateComputePipelineState::<ID3D12PipelineState>(&desc)
                    .unwrap_or_else(|e| panic!("{name}: no pipeline of it: {e}"));
            }
        }
    }
}
