//! The card for the tests: Windows' software adapter with the debug layer, whose every word
//! fails the test that caused it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::{Adapter, Card, Code};

/// A card a test has for itself. Devices of one adapter are one object of the runtime's, and so
/// are the debug layer's messages: tests with a card run one after the other.
pub(crate) struct TestCard {
    pub(crate) card: Card,
    _alone: MutexGuard<'static, ()>,
}

/// The software adapter, or `None`, said as `skipped: ...`, where this Windows has none that
/// does what a test asks for with `enough`.
pub(crate) fn software(enough: impl FnOnce(&Card) -> bool) -> Option<TestCard> {
    open(Adapter::Software, enough)
}

pub(crate) fn open(adapter: Adapter, enough: impl FnOnce(&Card) -> bool) -> Option<TestCard> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut debug: Option<ID3D12Debug> = None;
    // SAFETY: before this process' next device is made; without the SDK layers there is no
    // interface, and the test goes on without the layer.
    unsafe {
        if D3D12GetDebugInterface(&mut debug).is_ok()
            && let Some(debug) = debug
        {
            debug.EnableDebugLayer();
        } else {
            println!("without the debug layer (Windows' graphics tools are not installed)");
        }
    }
    let card = match Card::open(adapter) {
        Ok(card) => card,
        Err(e) => {
            println!("skipped: {e}");
            return None;
        }
    };
    if !card.features.enhanced_barriers || !enough(&card) {
        println!("skipped: {} has only {:?}", card.name, card.features);
        return None;
    }
    let test = TestCard {
        card,
        _alone: alone,
    };
    test.said();
    Some(test)
}

impl TestCard {
    /// What the debug layer said since the last call, but for its plain information.
    pub(crate) fn said(&self) -> Vec<String> {
        let mut all = Vec::new();
        let Ok(queue) = self.card.device.cast::<ID3D12InfoQueue>() else {
            return all;
        };
        // SAFETY: each message is read into memory of the size it asks for, aligned for it.
        unsafe {
            for i in 0..queue.GetNumStoredMessages() {
                let mut len = 0usize;
                let _ = queue.GetMessage(i, None, &mut len);
                let mut memory = vec![0u64; len.div_ceil(8)];
                let message = memory.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if queue.GetMessage(i, Some(message), &mut len).is_ok()
                    && (*message).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0
                {
                    let text = std::slice::from_raw_parts(
                        (*message).pDescription,
                        (*message).DescriptionByteLength.saturating_sub(1),
                    );
                    all.push(String::from_utf8_lossy(text).into_owned());
                }
            }
            queue.ClearStoredMessages();
        }
        all
    }

    /// Takes the device away, as a hung program or a driver's update does.
    pub(crate) fn lose(&self) {
        // SAFETY: what the call is made for.
        unsafe { self.card.device.RemoveDevice() };
    }

    /// The end of a test: the device is there, and the debug layer had nothing to say.
    pub(crate) fn silent(&self) {
        let said = self.said();
        assert!(
            said.is_empty(),
            "the debug layer said:\n{}",
            said.join("\n")
        );
        assert!(self.card.lost().is_none(), "the device is gone");
    }
}

/// Compiles a program of `test.hlsl` with the Windows SDK's compiler; `None`, said as
/// `skipped: ...`, where there is none.
pub(crate) fn compile(entry: &str, profile: &str) -> Option<Code> {
    static MADE: Mutex<BTreeMap<String, Code>> = Mutex::new(BTreeMap::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(code) = made.get(entry) {
        return Some(code.clone());
    }
    let Some(dxc) = dxc() else {
        println!("skipped: no Windows SDK with a shader compiler (dxc.exe)");
        return None;
    };
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/d3d12/test.hlsl");
    let to = std::env::temp_dir().join(format!("tempo-{}-{entry}.dxil", std::process::id()));
    let run = Command::new(dxc)
        .args(["-nologo", "-T", profile, "-E", entry, "-Fo"])
        .arg(&to)
        .arg(source)
        .output()
        .expect("the shader compiler runs");
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{entry}: {said}");
    let dxil = std::fs::read(&to).expect("what was compiled");
    let _ = std::fs::remove_file(&to);
    let code = Code {
        name: made.len() as u64,
        dxil: dxil.into(),
    };
    made.insert(entry.to_owned(), code.clone());
    Some(code)
}

fn dxc() -> Option<PathBuf> {
    let kits = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin").ok()?;
    kits.flatten()
        .map(|version| version.path().join(r"x64\dxc.exe"))
        .filter(|exe| exe.is_file())
        .max()
}
