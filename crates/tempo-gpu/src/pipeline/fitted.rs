//! The pairs of a mesh and a pixel program that hand on more than D3D12 lets a mesh program: both
//! translated again without the values the pixel program does not read
//! (`tempo_shader::emit::handed`, `docs/notes/mesh-output-limit.md`). NVIDIA's driver takes the whole
//! programs too, another may not.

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

/// `mesh` and `pixel` cut down to what is read, where the whole of it is too much for the host.
/// `None` where they run as they are: the usual pair, one with a program of our own (made against the
/// whole of it), and one that is too much even so.
pub(super) fn of(mesh: &Arc<Shader>, pixel: Option<&Arc<Shader>>) -> Option<Fitted> {
    let too_much = |read| handed::hands_on_too_much(&mesh.container, read).unwrap_or(false);
    if !*mesh.too_much.get_or_init(|| too_much(None)) {
        return None;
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
            tracing::warn!(%shader.hash, error = %e, "shader: does not translate with only what its pair reads");
            None
        }
    };
    place.get_or_init(make).clone()
}
