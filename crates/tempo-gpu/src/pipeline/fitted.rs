//! The pairs of a mesh and a pixel program that are better translated for one another
//! (`tempo_shader::emit::handed`):
//!
//! * those that hand on more than D3D12 lets a mesh program, without the values the pixel program
//!   does not read (`docs/notes/mesh-output-limit.md`). NVIDIA's driver takes the whole programs too,
//!   another may not;
//! * those whose pixel program reads many 16-bit values, with these two to a component as on the
//!   console ([`paired`], `docs/notes/mesh-output-halves.md`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tempo_shader::emit::handed;

use super::{Form, Handing, Shader, translate};

/// The stages of such a pair, by their programs' own hashes.
pub(super) struct Fitted {
    pub(super) mesh: Arc<Shader>,
    pub(super) pixel: Option<Arc<Shader>>,
}

/// Every program translated for a pair, by its hash: a pair has many pipelines, and a pixel program
/// many pairs. `None` for one that does not translate so.
type Made = HashMap<(String, Handing), Arc<OnceLock<Option<Arc<Shader>>>>>;

/// `TEMPO_PACK_HALVES`: whether the pairs of [`paired`] are translated so. On by default on
/// NVIDIA, where it was measured, and for the other vendors only when asked.
fn packs_halves() -> bool {
    if tempo_shader::emit::host_nvidia() {
        tempo_switch::flag!("TEMPO_PACK_HALVES", on)
    } else {
        tempo_switch::flag!("TEMPO_PACK_HALVES")
    }
}

/// `mesh` and `pixel` with the 16-bit values between them handed on two to a component, where the
/// card's time for it is worth it (`handed::worth_pairing`). `None` where they run as they are.
fn paired(mesh: &Arc<Shader>, pixel: &Arc<Shader>) -> Option<Fitted> {
    if !packs_halves() || mesh.translated()?.replaced || pixel.translated()?.replaced {
        return None;
    }
    let reads = &pixel.translated()?.host;
    let values = handed::worth_pairing(&mesh.container, &pixel.container, reads).ok()?;
    if values.is_empty() {
        return None;
    }
    let made = Fitted {
        mesh: cut(mesh, Handing::Paired(values.clone()))?,
        pixel: Some(cut(pixel, Handing::Paired(values))?),
    };
    tracing::debug!(mesh = %mesh.hash, pixel = %pixel.hash, "16-bit values handed on two to a component");
    Some(made)
}

/// `mesh` and `pixel` cut down to what is read, where the whole of it is too much for the host.
/// Else [`paired`]. `None` where they run as they are: the usual pair, one with a program of our own
/// (made against the whole of it), and one that is too much even so.
pub(super) fn of(mesh: &Arc<Shader>, pixel: Option<&Arc<Shader>>) -> Option<Fitted> {
    let too_much = |read| handed::hands_on_too_much(&mesh.container, read).unwrap_or(false);
    if !*mesh.too_much.get_or_init(|| too_much(None)) {
        return paired(mesh, pixel?);
    }
    // (made in any case: what is asked of a program before its pipeline is there is asked of these)
    let whole = |shader: &Shader| shader.translated().is_some_and(|t| !t.replaced);
    if !whole(mesh) || !pixel.is_none_or(|pixel| whole(pixel)) {
        return None;
    }
    let pixel = match pixel {
        Some(pixel) => Some(cut(pixel, Handing::Read)?),
        None => None,
    };
    let read = match &pixel {
        Some(pixel) => handed::read_by(&pixel.translated()?.host).ok()?,
        None => Vec::new(),
    };
    if too_much(Some(&read)) {
        tracing::warn!(
            mesh = %mesh.hash,
            pixel = pixel.as_ref().map(|p| p.hash.as_str()),
            read = read.len(),
            "mesh program: hands on more than D3D12 allows, and its pixel program reads too much of it to cut it \
             down; this driver may refuse the pipeline"
        );
        return None;
    }
    Some(Fitted {
        mesh: cut(mesh, Handing::For(read))?,
        pixel,
    })
}

/// `shader` translated to declare only what `handing` says.
fn cut(shader: &Shader, handing: Handing) -> Option<Arc<Shader>> {
    static MADE: Mutex<Option<Made>> = Mutex::new(None);
    let place = {
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        let key = (shader.hash.clone(), handing.clone());
        let made = made.get_or_insert_with(HashMap::new);
        made.entry(key).or_default().clone()
    };
    let make = || match translate(&shader.container, Form::Plain, &handing) {
        Ok(made) => {
            if let Handing::For(read) = &handing {
                tracing::info!(
                    %shader.hash,
                    read = read.len(),
                    "mesh program: past D3D12's limit, translated to hand on only what its pixel program reads"
                );
            }
            Some(Arc::new(shader.translated_as(made, handing.clone())))
        }
        Err(e) => {
            tracing::warn!(%shader.hash, error = %e, "shader: does not translate for its pair");
            None
        }
    };
    place.get_or_init(make).clone()
}
