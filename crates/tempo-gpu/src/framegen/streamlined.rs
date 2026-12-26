//! DLSS frame generation's side of a present ([`super::present`]):
//! Streamline's swap chain makes the generated frames at the host's own
//! present, shows them and paces them
//! ([`crate::streamline::generation`]); here it is told what of the
//! frame it needs, and nothing of ours is shown.
//!
//! What a frame is generated from has to stay as it is until the card is done
//! with the present, in work no fence of ours covers: the textures given are
//! taken in turn and kept for some presents after ([`KEPT_PRESENTS`]).
//!
//! After Darner's Streamline frame generation (GPL-3.0-or-later; a fork of the
//! same base) by way of the tempo-framegen build.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC};

use super::{
    COPY_SETS, FAILED, GENERATED, GENERATED_EACH, Generator, INPUT_REST, NO_CAMERA, NO_INPUTS,
    Over, OwnLists, PICTURE_REST, RESETS, RUNNING, STEPPED_ASIDE, SUBMITTED, TITLE_FRAMES,
    forget_inputs, held, swap_chain_buffers, texture,
};
use crate::camera::View;
use crate::host::{Host, transition};
use crate::hudless::Without;
use crate::planes::Part;
use crate::streamline::Seen;
use crate::streamline::generation::{self, Frame, Picture};

/// The camera of the last frame generated to, and where in the back buffer its
/// picture was; none where the one before the next was not.
static EARLIER: Mutex<Option<(View, Part)>> = Mutex::new(None);

/// Our lists for the pictures of [`Apart`].
static LISTS: Mutex<Option<OwnLists>> = Mutex::new(None);

/// A frame's picture and its interface apart, of the back buffer's size.
#[derive(Clone)]
struct Apart {
    /// The picture without the interface, in the back buffer's format.
    picture: ID3D12Resource,
    /// How much the interface hides of it, of one channel.
    opacity: ID3D12Resource,
}

/// Textures for them, taken in turn, with the size and format they are made
/// for.
struct Turns {
    sets: Vec<Apart>,
    next: usize,
    made_for: ([u32; 2], i32),
}

static TURNS: Mutex<Option<Turns>> = Mutex::new(None);

/// Presents after which what was given for one is let go.
const KEPT_PRESENTS: usize = 8;

/// What was given at each of the last [`KEPT_PRESENTS`] presents, the newest
/// last.
static KEPT: Mutex<VecDeque<Option<Box<dyn Any + Send>>>> = Mutex::new(VecDeque::new());

/// The next textures for a frame, of `size`, the picture's in `format`: render
/// targets, in [`PICTURE_REST`] between uses.
fn next_apart(size: [u32; 2], format: DXGI_FORMAT) -> Option<Apart> {
    let mut slot = held(&TURNS);
    let made_for = (size, format.0);
    if slot.as_ref().is_none_or(|t| t.made_for != made_for) {
        let target = |format| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            texture(&desc, PICTURE_REST)
        };
        let sets = (0..COPY_SETS)
            .map(|_| {
                Some(Apart {
                    picture: target(format)?,
                    opacity: target(OPACITY)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        // The ones before stay with the presents they were given to.
        *slot = Some(Turns {
            sets,
            next: 0,
            made_for,
        });
    }
    let slot = slot.as_mut()?;
    let at = slot.next % slot.sets.len();
    slot.next = at + 1;
    Some(slot.sets[at].clone())
}

/// The format of [`Apart::opacity`].
const OPACITY: DXGI_FORMAT = DXGI_FORMAT_R8_UNORM;

/// The picture without the interface and how much the interface hides of it,
/// drawn at the back buffer's size on a list of ours that runs before the
/// present: the title's picture and the planes of the present over it
/// (`over`), or, where the title composed its interface into the picture
/// itself, what the layer copied in front of that (`crate::hudless`). The
/// layer's own panels hide all that is under them. None where there is
/// neither; no opacity where the interface could not be copied.
fn apart(
    host: &Host,
    shown: &crate::resource::HostTexture,
    over: &[Over],
    copy: Option<&Without>,
    window: [u32; 2],
    format: DXGI_FORMAT,
) -> Option<(ID3D12Resource, Option<ID3D12Resource>)> {
    if over.is_empty() && copy.is_none() {
        return None;
    }
    let Apart { picture, opacity } = next_apart(window, format)?;
    let mut lists = held(&LISTS);
    if lists.is_none() {
        *lists = OwnLists::new(host);
    }
    let lists = lists.as_mut()?;
    let (mut drawn, mut hides) = (false, false);
    let ran = lists.run(host, |list| {
        // The title's textures are read where their layouts hold a shader's
        // read, or bracketed to where one does.
        let mut read = Vec::new();
        let mut unread = Vec::new();
        for texture in std::iter::once(shown).chain(over.iter().map(|plane| plane.0)) {
            let (there, back) =
                crate::barriers::bracket(texture, crate::barriers::ACCESS_SHADER_RESOURCE);
            read.extend(there);
            unread.extend(back);
        }
        // The layer's copies are left as they rest, a copy's destination.
        let copies: Vec<&ID3D12Resource> = copy
            .filter(|_| over.is_empty())
            .into_iter()
            .flat_map(|copy| std::iter::once(&copy.picture).chain(&copy.interface))
            .collect();
        let of_copies = |before, after| {
            let moved = copies.iter().map(|copy| transition(copy, before, after));
            moved.collect::<Vec<_>>()
        };
        let of_ours = |before, after| {
            [
                transition(&picture, before, after),
                transition(&opacity, before, after),
            ]
        };
        let interfaces: Vec<(&ID3D12Resource, DXGI_FORMAT)> = if over.is_empty() {
            let interface = copy.and_then(|copy| copy.interface.as_ref());
            // SAFETY: a live texture.
            let viewed = |t: &ID3D12Resource| unsafe { t.GetDesc() }.Format;
            interface.map(|i| (i, viewed(i))).into_iter().collect()
        } else {
            let planes = over.iter().map(|plane| (&plane.0.texture, plane.1));
            planes.collect()
        };
        let (under, viewed) = match copy.filter(|_| over.is_empty()) {
            // SAFETY: a live texture.
            Some(copy) => (&copy.picture, unsafe { copy.picture.GetDesc() }.Format),
            None => (&shown.texture, format),
        };
        // SAFETY: an open list of ours; the textures read are in the states
        // said above and put back; ours from their state of rest, left in it.
        unsafe {
            crate::barriers::record_textures(list, &read);
            if !copies.is_empty() {
                list.ResourceBarrier(&of_copies(
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                ));
            }
            list.ResourceBarrier(&of_ours(PICTURE_REST, D3D12_RESOURCE_STATE_RENDER_TARGET));
            drawn =
                crate::planes::record(host, list, &picture, window, format, under, viewed, false);
            hides = !interfaces.is_empty();
            let clear = |value: f32, parts: Option<&[RECT]>| {
                let target = host.rtv(0, Some(&opacity), None);
                list.ClearRenderTargetView(target, &[value; 4], parts);
            };
            clear(0.0, None);
            for interface in interfaces {
                hides &=
                    crate::planes::record_opacity(host, list, &opacity, window, OPACITY, interface);
            }
            let panels = crate::overlay::covered(window);
            if !panels.is_empty() {
                clear(1.0, Some(&panels));
            }
            list.ResourceBarrier(&of_ours(D3D12_RESOURCE_STATE_RENDER_TARGET, PICTURE_REST));
            if !copies.is_empty() {
                list.ResourceBarrier(&of_copies(
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                ));
            }
            crate::barriers::record_textures(list, &unread);
        }
    });
    let copies = copy.map(|copy| (copy.picture.clone(), copy.interface.clone()));
    lists.retire(Box::new((picture.clone(), opacity.clone(), copies)));
    (ran && drawn).then_some((picture, hides.then_some(opacity)))
}

/// The host is about to present a frame of the title's with `count` frames to
/// be generated to it (`plain`: none to this one, which is read back at once).
/// None is either behind a menu that covers the screen, the title's or the
/// layer's: nothing moves there.
pub(super) fn present(
    host: &Host,
    (shown, over, copy): (&crate::resource::HostTexture, &[Over], Option<&Without>),
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
    count: u32,
) {
    let _zone = tempo_tracy::zone!("frame generation: what DLSS is given");
    TITLE_FRAMES.fetch_add(1, Relaxed);
    let index = Generator::Dlss.index();
    // Counted from its first present on, so that the next dispatches' depth
    // and motion vectors are copied ([`super::dispatched`]).
    RUNNING.store(index as u32 + 1, Relaxed);
    if GENERATED_EACH.swap(count, Relaxed) != count {
        tracing::info!(
            generated_each = count,
            "DLSS frame generation: on, {count} generated to each frame of the title ({}x); Streamline shows and paces them",
            count + 1
        );
    }
    let mut earlier = held(&EARLIER);
    let inputs = held(&SUBMITTED).take();
    let view = inputs.as_ref().and_then(super::Inputs::view);
    let aside = match (&inputs, &view) {
        _ if plain || super::behind_a_menu() => Some(&STEPPED_ASIDE),
        (None, _) => Some(&NO_INPUTS),
        (_, None) => Some(&NO_CAMERA),
        _ => None,
    };
    let number = crate::reflex::presenting_frame();
    let buffers = swap_chain_buffers();
    let (Some(inputs), Some(view), None) = (inputs, view, aside) else {
        if let Some(counter) = aside {
            counter.fetch_add(1, Relaxed);
        }
        generation::frame(number, None, window, buffers, count);
        *earlier = None;
        keep(None);
        return;
    };
    let (hudless, opacity) = match apart(host, shown, over, copy, window, format) {
        Some((picture, opacity)) => (Some(picture), opacity),
        None => (None, None),
    };
    let shown = crate::planes::picture_part(window);
    let before = earlier.as_ref().filter(|(_, part)| *part == shown);
    let reset = inputs.reset || before.is_none();
    let picture = |texture, size| Picture {
        texture,
        state: INPUT_REST.0 as u32,
        part: Part::whole(size),
    };
    let of_ours = |texture| Picture {
        texture,
        state: PICTURE_REST.0 as u32,
        part: shown,
    };
    let frame = Frame {
        seen: Seen {
            view: &view,
            before: before.map_or(&view, |(view, _)| view),
            jitter: inputs.jitter,
            vectors_scale: inputs.vectors_scale,
            vectors_size: inputs.vectors_size,
            reset,
            depth_inverted: inputs.depth_inverted,
            vectors_jittered: inputs.vectors_jittered,
        },
        depth: picture(&inputs.copies.depth, inputs.render),
        vectors: picture(&inputs.copies.vectors, inputs.vectors_size),
        shown,
        hudless: hudless.as_ref().map(of_ours),
        opacity: opacity.as_ref().map(of_ours),
    };
    let each = generation::frame(number, Some(&frame), window, buffers, count);
    if each > 0 {
        GENERATED[index].fetch_add(u64::from(each), Relaxed);
        RESETS.fetch_add(u64::from(reset), Relaxed);
    } else {
        FAILED[index].fetch_add(1, Relaxed);
    }
    *earlier = (each > 0).then_some((view, shown));
    say_running(each, [hudless.is_some(), opacity.is_some()]);
    keep(Some(Box::new((inputs.copies.clone(), hudless, opacity))));
}

/// Keeps what was given for a present until the card is done with it.
fn keep(given: Option<Box<dyn Any + Send>>) {
    let mut kept = held(&KEPT);
    kept.push_back(given);
    while kept.len() > KEPT_PRESENTS {
        kept.pop_front();
    }
}

/// Every ten seconds: how many frames the driver showed for each of the
/// title's that frames were generated to since the last line.
fn say_running(each: u32, [hudless, interface]: [bool; 2]) {
    static SINCE: Mutex<Option<(Instant, u64, u64)>> = Mutex::new(None);
    let (presents, shown) = generation::shown();
    let mut since = held(&SINCE);
    match *since {
        Some((at, p0, s0)) if at.elapsed() >= Duration::from_secs(10) => {
            tracing::info!(
                generated_each = each,
                presented_each =
                    format_args!("{:.2}", (shown - s0) as f64 / (presents - p0).max(1) as f64),
                hudless,
                interface,
                "DLSS frame generation: running (Streamline shows and paces)"
            );
            *since = Some((Instant::now(), presents, shown));
        }
        Some(_) => {}
        None => *since = Some((Instant::now(), presents, shown)),
    }
}

/// Frames are no longer generated by DLSS: its swap chain is gone, or another
/// generator takes over.
pub(super) fn off() {
    if super::running() != Some(Generator::Dlss) {
        return;
    }
    generation::resizing();
    GENERATED_EACH.store(0, Relaxed);
    RUNNING.store(0, Relaxed);
    *held(&EARLIER) = None;
    forget_inputs();
    tracing::info!("DLSS frame generation: off; the title's frames are presented as they are");
}

/// The swap chain's buffers are about to be made again ([`super::before_resize`]).
pub(super) fn before_resize() {
    generation::resizing();
    *held(&EARLIER) = None;
    if let Some(lists) = held(&LISTS).as_ref() {
        lists.wait();
    }
}
