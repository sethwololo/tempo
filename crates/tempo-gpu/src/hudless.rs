//! The colour of a presented frame without the title's interface, for
//! frame generation's UI exclusion (DLSS's HUD-less colour, FSR's
//! `hudless`): where the interface is drawn into the texture the title
//! presents by one triangle of the interface composite, the texture as it
//! is before that draw is copied into one of our textures in front of it,
//! with the interface the draw lays over it, and the present after the
//! list's submission tags the frame with the copies.
//!
//! A copy is recorded by [`before_target_draw`], called from
//! `crate::draw` before a draw into a single colour target with no
//! depth, while frame generation is on ([`wanted`]): the target is one
//! the title presents ([`SHOWN`]) and the draw is the title's interface
//! composite ([`INTERFACE_COMPOSITE`]; `triangle`: one triangle, one
//! instance). One copy a list ([`crate::host::HostList::hudless`]); a
//! list that recorded one has it taken at its submission
//! ([`submitted`], from `crate::host`), and the present of its target
//! ([`presented`], from `crate::framegen`) takes the first copy submitted
//! for it since the target's last present.
//!
//! On an HDR10 output the title lays its interface over the scene in nits,
//! with a program of its own ([`INTERFACE_COMPOSITE_HDR`]), and only then
//! codes both for the display into the texture it presents
//! (`crate::tonemap::BLIT`). The scene is copied in front of the first
//! ([`before_target_draw`]), and in front of the second that same draw is
//! made once more, of the scene alone and into the copy ([`Coded`]): the
//! title's own coding, its grain included (`docs/notes/streamline.md`).
//! The two are in lists recorded side by side, so they are matched as the
//! lists are submitted ([`scene_submitted`], [`submitted`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATE_RENDER_TARGET, ID3D12Resource,
};
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

/// The title's interface composite where the interface is no plane of the
/// present: one triangle that blends the interface target over the
/// frame's colour, the frame's last draw into the texture it presents.
/// The hashes are the shaders' content hashes (`pipeline.rs` `Shader::hash`,
/// blake3's first 16 hex digits).
pub(crate) const INTERFACE_COMPOSITE: [&str; 2] = ["0602c2384acbb3b2", "a78d088fa55aa495"];

/// The same on an HDR10 output: the interface, coded as SDR, over the scene
/// in nits, in a texture the title's blit reads next.
const INTERFACE_COMPOSITE_HDR: [&str; 2] = ["88f437208de70cbf", "6cf64d35bc433830"];

/// Whether draws are looked at for the colour without the interface:
/// frame generation is on (`crate::framegen`), and the capture has not been
/// switched off with `TEMPO_FG_HUDLESS=0` (the escape hatch if the composite
/// detection ever misbehaves on a machine: frame generation then works
/// exactly as it did before this capture existed).
#[inline]
pub(crate) fn wanted() -> bool {
    static OFF: AtomicBool = AtomicBool::new(false);
    static CHECKED: AtomicBool = AtomicBool::new(false);
    if !CHECKED.load(Ordering::Relaxed) {
        let off = std::env::var("TEMPO_FG_HUDLESS")
            .is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"));
        OFF.store(off, Ordering::Relaxed);
        CHECKED.store(true, Ordering::Relaxed);
        if off {
            tracing::info!("hudless: TEMPO_FG_HUDLESS=0, interface capture off");
        }
    }
    !OFF.load(Ordering::Relaxed) && crate::framegen::generated_each() != 0
}

/// The host textures of the last presents (their addresses): the textures
/// the title presents (it has two, in turn).
static SHOWN: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static SHOWN_NEXT: AtomicU32 = AtomicU32::new(0);

/// What was copied of a frame in front of its interface composite.
pub(crate) struct Without {
    /// The colour without the interface.
    pub picture: ID3D12Resource,
    /// The interface the composite lays over it, by its alpha.
    pub interface: Option<ID3D12Resource>,
}

/// The copies made in front of one composite.
struct Copied {
    id: u64,
    /// The host texture presented (its address).
    target: usize,
    of: Without,
    /// On an HDR10 output, the host texture whose scene was coded (its
    /// address): the interface is that of its composite.
    scene: Option<usize>,
}

/// The copies recorded in lists not submitted yet, and those submitted and
/// not presented yet, in submission order.
static HUD_PENDING: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static HUD_SUBMITTED: Mutex<Vec<Copied>> = Mutex::new(Vec::new());
static HUD_NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The scene copied in front of an [`INTERFACE_COMPOSITE_HDR`].
struct Under {
    id: u64,
    /// The host texture composed in (its address).
    target: usize,
    interface: Option<ID3D12Resource>,
}

/// Those in lists not submitted yet, and the last submitted that no blit has
/// taken since ([`submitted`]).
static UNDER: Mutex<Vec<Under>> = Mutex::new(Vec::new());
static READY: Mutex<Option<Under>> = Mutex::new(None);

/// The host textures the last interfaces of an HDR10 output were composed in
/// (their addresses).
static COMPOSED: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static COMPOSED_NEXT: AtomicU32 = AtomicU32::new(0);

/// What of an HDR10 frame is kept from its interface composite to its blit,
/// each made like the texture the interface is composed in: the scene without
/// it, and with it while the blit reads the other. One of each is enough: both
/// draws run on one queue, a frame's composite after the blit of the one before.
#[derive(Clone)]
struct Scenes {
    alone: ID3D12Resource,
    whole: ID3D12Resource,
}

static SCENES: Mutex<Option<(D3D12_RESOURCE_DESC, Scenes)>> = Mutex::new(None);

/// The textures the copies go to in turn (a present reads one while later
/// lists may already be recorded), with their size and format.
struct HudlessTextures {
    size: [u32; 2],
    format: i32,
    textures: [ID3D12Resource; 4],
}

/// Which of the two copies a texture is for.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Picture = 0,
    Interface = 1,
}

/// By [`Kind`].
static HUD_TEXTURES: [Mutex<Option<HudlessTextures>>; 2] = [const { Mutex::new(None) }; 2];

// Since the last line about it (every ten seconds): copies recorded,
// presents tagged with one, presents with frame generation on that had
// none, composite draws, those after a copy in their list, draws of other
// pipelines into a presented texture, copies with no free texture.
static HUD_COUNTS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
const HUD_COPIES: usize = 0;
const HUD_TAGGED: usize = 1;
const HUD_MISSING: usize = 2;
const HUD_COMPOSITES: usize = 3;
const HUD_AGAIN: usize = 4;
const HUD_OTHERS: usize = 5;
const HUD_BUSY: usize = 6;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before a draw of `pipeline` into `target` alone (no depth), with frame
/// generation: if `target` is a texture the title presents and the draw is
/// the title's interface composite ([`INTERFACE_COMPOSITE`]; `triangle`:
/// one triangle, one instance), the target as it is now, the frame
/// without the interface, and what the draw lays over it (`interface`: the
/// title's texture its pixel program reads) are copied into textures of ours,
/// recorded into `list` in front of the draw; the present after the list's
/// submission takes them ([`Without`]). One copy a list. Other
/// pipelines that draw into a presented texture are named in the log once
/// each with their shader hashes: the interface is in the copy if one of
/// them draws it before the composite, and the hashes say whether the
/// composite's are [`INTERFACE_COMPOSITE`]'s.
pub(crate) fn before_target_draw(
    list: &HostList,
    target: This,
    pipeline: &HostPipeline,
    triangle: bool,
    interface: impl FnOnce() -> Option<This>,
) {
    let Some(texture) = crate::resource::host_resource(target) else {
        return;
    };
    let shown = texture.as_raw() as usize;
    if triangle && crate::hdr::hdr_active() && drawn_by(pipeline, INTERFACE_COMPOSITE_HDR) {
        keep_scene(list, target, shown, interface);
        return;
    }
    if !among(&SHOWN, shown) {
        return;
    }
    let composite = triangle && drawn_by(pipeline, INTERFACE_COMPOSITE);
    if !composite {
        HUD_COUNTS[HUD_OTHERS].fetch_add(1, Ordering::Relaxed);
        static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let key = std::ptr::from_ref(pipeline) as usize;
        let mut seen = lock(&SEEN);
        if !seen.contains(&key) && seen.len() < 24 {
            seen.push(key);
            let hashes: Vec<&str> = pipeline
                .stages
                .iter()
                .map(|s| s.shader.hash.as_str())
                .collect();
            tracing::info!(
                pipeline = %pipeline.name,
                state = %pipeline.state,
                triangle,
                hashes = ?hashes,
                after_the_copy_in_its_list = list.hudless() != 0,
                "frame generation: this pipeline draws into the texture the title presents (the scene's \
                 composite does; an interface drawn here before the interface composite would be in the \
                 colour without the interface)"
            );
        }
        return;
    }
    HUD_COUNTS[HUD_COMPOSITES].fetch_add(1, Ordering::Relaxed);
    if list.hudless() != 0 {
        HUD_COUNTS[HUD_AGAIN].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let id = HUD_NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(picture) = copy_now(list, target, Kind::Picture, id) else {
        return;
    };
    let interface = interface().and_then(|read| copy_now(list, read, Kind::Interface, id));
    let copied_interface = interface.is_some();
    copied(id, shown, Without { picture, interface }, None);
    list.mark_hudless(id);
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Ordering::Relaxed) {
        // SAFETY: a live texture.
        let desc = unsafe { texture.GetDesc() };
        tracing::info!(
            width = desc.Width,
            height = desc.Height,
            format = desc.Format.0,
            interface = copied_interface,
            pipeline = %pipeline.name,
            state = %pipeline.state,
            "frame generation: the colour without the interface is copied in front of the title's \
             interface composite (first time)"
        );
    }
}

fn drawn_by(pipeline: &HostPipeline, programs: [&str; 2]) -> bool {
    let has = |hash: &&str| pipeline.stages.iter().any(|s| s.shader.hash == **hash);
    programs.iter().all(has)
}

/// [`before_target_draw`]'s part for an HDR10 output: the scene in `target`,
/// and the interface about to be laid over it, copied for the blit that
/// follows ([`Coded::of`]).
fn keep_scene(
    list: &HostList,
    target: This,
    address: usize,
    interface: impl FnOnce() -> Option<This>,
) {
    HUD_COUNTS[HUD_COMPOSITES].fetch_add(1, Ordering::Relaxed);
    if list.hudless_scene() != 0 {
        HUD_COUNTS[HUD_AGAIN].fetch_add(1, Ordering::Relaxed);
        return;
    }
    noted(&COMPOSED, &COMPOSED_NEXT, address);
    let Some(held) = crate::resource::host_copy(target) else {
        return;
    };
    let Some(scenes) = scenes_of(&held) else {
        return;
    };
    let id = HUD_NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    copy_between(list, &held.texture, &scenes.alone, Way::OfTarget);
    list.keep(&scenes.alone);
    list.hold(Box::new(held));
    let interface = interface().and_then(|read| copy_now(list, read, Kind::Interface, id));
    let mut under = lock(&UNDER);
    under.retain(|u| id.saturating_sub(u.id) < 16);
    under.push(Under {
        id,
        target: address,
        interface,
    });
    drop(under);
    list.mark_hudless_scene(id);
}

/// `address` is one of the last `held`, from here on if it was not.
fn noted(held: &[AtomicUsize; 4], next: &AtomicU32, address: usize) {
    if !among(held, address) {
        held[next.fetch_add(1, Ordering::Relaxed) as usize % held.len()]
            .store(address, Ordering::Relaxed);
    }
}

fn among(held: &[AtomicUsize; 4], address: usize) -> bool {
    held.iter().any(|h| h.load(Ordering::Relaxed) == address)
}

/// The textures of [`Scenes`] for `scene`, if it has one part.
fn scenes_of(scene: &crate::resource::HostTexture) -> Option<Scenes> {
    if scene.shape() != [1, 1, 1] {
        return None;
    }
    let desc = D3D12_RESOURCE_DESC {
        Alignment: 0,
        Flags: D3D12_RESOURCE_FLAG_NONE,
        // SAFETY: a live texture.
        ..unsafe { scene.texture.GetDesc() }
    };
    let mut slot = lock(&SCENES);
    if slot.as_ref().is_none_or(|(of, _)| *of != desc) {
        let texture = || crate::framegen::texture(&desc, D3D12_RESOURCE_STATE_COPY_DEST);
        let scenes = Scenes {
            alone: texture()?,
            whole: texture()?,
        };
        // (the lists that name the ones before keep them)
        *slot = Some((desc, scenes));
    }
    slot.as_ref().map(|(_, scenes)| scenes.clone())
}

/// A copy of a whole texture of one part, between one of the title's and one
/// of ours, by what the draw the list records next does with the title's. A
/// list does not know the layouts its textures are in where it starts, but
/// the draw needs them in one (`crate::barriers`).
enum Way {
    /// Out of the draw's render target.
    OfTarget,
    /// Out of a texture its programs read: the title's barriers let the
    /// layer's copies read it too.
    OfRead,
    /// Into such a texture, in this layout.
    IntoRead(u32),
}

/// Records it into `list`. Ours rests as a copy's destination.
fn copy_between(list: &HostList, title: &ID3D12Resource, ours: &ID3D12Resource, way: Way) {
    use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_RENDER_TARGET, WHOLE};
    let (into, around) = match way {
        Way::OfTarget => (false, Some((LAYOUT_RENDER_TARGET, ACCESS_COPY_SOURCE))),
        Way::OfRead => (false, None),
        Way::IntoRead(layout) => (true, Some((layout, ACCESS_COPY_DEST))),
    };
    let around =
        around.map(|(layout, access)| crate::barriers::around(title, WHOLE, layout, access));
    let (rest, read) = (
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    let of_ours = |before, after| [crate::host::transition(ours, before, after)];
    if let Some([there, _]) = &around {
        crate::barriers::record_textures(&list.list, std::slice::from_ref(there));
    }
    // SAFETY: an open list; two live textures of one size, with one part each
    // and formats of one family, each in the state its side of the copy needs
    // and put back.
    unsafe {
        if into {
            list.list.ResourceBarrier(&of_ours(rest, read));
            list.list.CopyResource(title, ours);
            list.list.ResourceBarrier(&of_ours(read, rest));
        } else {
            list.list.CopyResource(ours, title);
        }
    }
    if let Some([_, back]) = &around {
        crate::barriers::record_textures(&list.list, std::slice::from_ref(back));
    }
}

/// The title's HDR blit about to be made a first time, of the scene without
/// the interface and into a texture of ours.
pub(crate) struct Coded {
    id: u64,
    /// The texture presented (its address).
    shown: usize,
    scene: std::sync::Arc<crate::resource::HostTexture>,
    /// The layout the blit reads it in.
    layout: u32,
    scenes: Scenes,
    /// The render target of that draw.
    pub picture: ID3D12Resource,
}

impl Coded {
    /// In front of the title's blit from its texture `read` into `target`, all of the draw's
    /// state set: what the interface was composed in holds the scene alone from here on, and
    /// [`Coded::picture`] is a render target. `None` where no interface is composed in `read`,
    /// or `target` is not presented.
    pub(crate) fn of(list: &HostList, target: This, read: This) -> Option<Coded> {
        let shown = crate::resource::host_resource(target)?;
        let address = shown.as_raw() as usize;
        let scene = crate::resource::host_copy(read)?;
        if list.hudless() != 0
            || !among(&SHOWN, address)
            || !among(&COMPOSED, scene.texture.as_raw() as usize)
        {
            return None;
        }
        let id = HUD_NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
        let scenes = scenes_of(&scene)?;
        let picture = hudless_texture(shown, Kind::Picture, id)?;
        let layout = list.layout_read(&scene);
        copy_between(list, &scene.texture, &scenes.whole, Way::OfRead);
        copy_between(list, &scene.texture, &scenes.alone, Way::IntoRead(layout));
        for ours in [&scenes.alone, &scenes.whole, &picture] {
            list.keep(ours);
        }
        // SAFETY: an open list; the texture rests as a copy's destination.
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(
                &picture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
        }
        Some(Coded {
            id,
            shown: address,
            scene,
            layout,
            scenes,
            picture,
        })
    }

    /// After that draw: the scene has its interface again, and the present that follows the
    /// list's submission takes the copies.
    pub(crate) fn done(self, list: &HostList) {
        // SAFETY: an open list; the texture is a render target since [`Coded::of`].
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(
                &self.picture,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
        }
        copy_between(
            list,
            &self.scene.texture,
            &self.scenes.whole,
            Way::IntoRead(self.layout),
        );
        let without = Without {
            picture: self.picture,
            interface: None,
        };
        let scene = self.scene.texture.as_raw() as usize;
        copied(self.id, self.shown, without, Some(scene));
        list.mark_hudless(self.id);
        list.hold(Box::new(self.scene));
    }
}

/// Copy `id` of a frame to be shown in host texture `target` is recorded, on an HDR10 output of
/// what was composed in host texture `scene`.
fn copied(id: u64, target: usize, of: Without, scene: Option<usize>) {
    let mut pending = lock(&HUD_PENDING);
    pending.retain(|c| id.saturating_sub(c.id) < 16);
    pending.push(Copied {
        id,
        target,
        of,
        scene,
    });
    HUD_COUNTS[HUD_COPIES].fetch_add(1, Ordering::Relaxed);
}

/// Copies the title's texture `source` as it is at this point of `list`'s
/// recording into a texture of ours, which is then in a copy's destination
/// state; `None` where there is none for it or it has more than one part.
fn copy_now(list: &HostList, source: This, kind: Kind, id: u64) -> Option<ID3D12Resource> {
    let held = crate::resource::host_copy(source)?;
    if held.shape() != [1, 1, 1] {
        static SAID: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
        if !SAID[kind as usize].swap(true, Ordering::Relaxed) {
            tracing::warn!(
                ?kind,
                "frame generation: the texture has more than one subresource and is not copied in front of the \
                 interface composite (said once)"
            );
        }
        return None;
    }
    let copy = hudless_texture(&held.texture, kind, id)?;
    let way = match kind {
        Kind::Picture => Way::OfTarget,
        Kind::Interface => Way::OfRead,
    };
    copy_between(list, &held.texture, &copy, way);
    list.keep(&copy);
    // The host copy outlives the title's release of its resource until the
    // list has run.
    list.hold(Box::new(held));
    Some(copy)
}

/// One of the four textures of `kind` (the first of them, from `id` on, that
/// no pending or submitted copy still names), made like `target` in the swap
/// chain's format; `None` if `target` is no plain 2D texture of a format that
/// is shown, or all four are in use.
fn hudless_texture(target: &ID3D12Resource, kind: Kind, id: u64) -> Option<ID3D12Resource> {
    // SAFETY: a live texture.
    let desc = unsafe { target.GetDesc() };
    let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
        && desc.SampleDesc.Count == 1;
    let format = crate::host::swap_format(desc.Format).filter(|_| plain);
    let Some(format) = format else {
        static SAID: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
        if !SAID[kind as usize].swap(true, Ordering::Relaxed) {
            tracing::warn!(
                ?kind,
                format = desc.Format.0,
                levels = desc.MipLevels,
                samples = desc.SampleDesc.Count,
                "frame generation: the texture cannot be copied in front of the interface composite; none is \
                 tagged (said once)"
            );
        }
        return None;
    };
    let size = [desc.Width as u32, desc.Height];
    let mut slot = lock(&HUD_TEXTURES[kind as usize]);
    if slot
        .as_ref()
        .is_none_or(|t| t.size != size || t.format != format.0)
    {
        let mut ours = desc;
        ours.Format = format;
        ours.Flags = match kind {
            // (drawn into where the output is HDR10: [`Coded`])
            Kind::Picture => D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            Kind::Interface => D3D12_RESOURCE_FLAG_NONE,
        };
        ours.Alignment = 0;
        let textures = (0..4)
            .map(|_| crate::framegen::texture(&ours, D3D12_RESOURCE_STATE_COPY_DEST))
            .collect::<Option<Vec<_>>>()?;
        let textures: [ID3D12Resource; 4] = textures.try_into().ok()?;
        *slot = Some(HudlessTextures {
            size,
            format: format.0,
            textures,
        });
    }
    let textures = &slot.as_ref()?.textures;
    // A texture a copy still to be presented names is not written over.
    let under = lock(&UNDER);
    let ready = lock(&READY);
    let pending = lock(&HUD_PENDING);
    let submitted = lock(&HUD_SUBMITTED);
    let busy = |t: &ID3D12Resource| {
        let at = t.as_raw() as usize;
        pending
            .iter()
            .chain(submitted.iter())
            .flat_map(|c| std::iter::once(&c.of.picture).chain(&c.of.interface))
            .chain(
                under
                    .iter()
                    .chain(&*ready)
                    .filter_map(|u| u.interface.as_ref()),
            )
            .any(|copy| copy.as_raw() as usize == at)
    };
    for i in 0..4 {
        let pick = (id as usize + i) % 4;
        if !busy(&textures[pick]) {
            return Some(textures[pick].clone());
        }
    }
    drop((under, ready, pending, submitted));
    HUD_COUNTS[HUD_BUSY].fetch_add(1, Ordering::Relaxed);
    None
}

/// A host list that kept the scene in front of an HDR10 output's interface
/// composite `id` is submitted, before what the list recorded of a blit
/// ([`submitted`]).
pub(crate) fn scene_submitted(id: u64) {
    if id == 0 {
        return;
    }
    let mut under = lock(&UNDER);
    if let Some(at) = under.iter().position(|u| u.id == id) {
        *lock(&READY) = Some(under.swap_remove(at));
    }
}

/// A host list that recorded copy `id` of the colour without the interface
/// is submitted (in submission order, before the present that follows it).
/// One of an HDR10 output is dropped where no composite was submitted since
/// the last blit: the scene it was coded from is an earlier frame's.
pub(crate) fn submitted(id: u64) {
    if id == 0 {
        return;
    }
    let copied = {
        let mut pending = lock(&HUD_PENDING);
        let at = pending.iter().position(|c| c.id == id);
        at.map(|i| pending.swap_remove(i))
    };
    if let Some(mut copied) = copied {
        if let Some(scene) = copied.scene {
            let Some(under) = lock(&READY).take_if(|u| u.target == scene) else {
                return;
            };
            copied.of.interface = under.interface;
            static ONCE: AtomicBool = AtomicBool::new(false);
            if !ONCE.swap(true, Ordering::Relaxed) {
                tracing::info!(
                    interface = copied.of.interface.is_some(),
                    "frame generation: the title's HDR picture is coded once more without the \
                     interface (first time)"
                );
            }
        }
        let mut submitted = lock(&HUD_SUBMITTED);
        if submitted.len() >= 8 {
            submitted.remove(0);
        }
        submitted.push(copied);
    }
}

/// At a present of host texture `shown`: it is one the title presents
/// ([`SHOWN`]), and the first copy of it submitted since its last present,
/// if any, is the frame's. Called for every present, frame generation or
/// not: a copy is never left for a later frame's present to take.
pub(crate) fn presented(shown: &ID3D12Resource) -> Option<Without> {
    let shown_addr = shown.as_raw() as usize;
    noted(&SHOWN, &SHOWN_NEXT, shown_addr);
    let mut submitted = lock(&HUD_SUBMITTED);
    let first = submitted
        .iter()
        .position(|c| c.target == shown_addr)
        .map(|i| submitted.remove(i));
    submitted.retain(|c| c.target != shown_addr);
    if first.is_some() {
        HUD_COUNTS[HUD_TAGGED].fetch_add(1, Ordering::Relaxed);
    } else if wanted() {
        HUD_COUNTS[HUD_MISSING].fetch_add(1, Ordering::Relaxed);
    }
    // Every ten seconds: where the copies stand.
    static REPORT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut report = lock(&REPORT);
    let now = std::time::Instant::now();
    if report.is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_secs(10)) {
        *report = Some(now);
        drop(report);
        let take = |n: usize| HUD_COUNTS[n].swap(0, Ordering::Relaxed);
        tracing::debug!(
            copies = take(HUD_COPIES),
            tagged = take(HUD_TAGGED),
            missing = take(HUD_MISSING),
            composites = take(HUD_COMPOSITES),
            again = take(HUD_AGAIN),
            others = take(HUD_OTHERS),
            busy = take(HUD_BUSY),
            "frame generation: hudless copies, last ten seconds"
        );
    }
    first.map(|c| c.of)
}
