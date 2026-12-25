//! The renderer without the title: scenes of our own, on Windows' software adapter and on this PC's
//! card, against what a plain loop over the pixels says they are.

use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::*;
use crate::core::random::Random;
use crate::core::{
    Argument, CardAddress, HURRY, Health, HeapPlan, PAGE, Parts, Scissor, Shape, SkipReason, Skips,
    Use, Viewport,
};
use crate::d3d12::testing::{TestCard, compile, open, software};
use crate::d3d12::{
    Adapter, Asked, Bindings, Buffer, Card, ClearTo, Code, Drawing, Param, ParamKind, PipelineDesc,
    Programs, Put, QueueKind, Stage, TargetKind, Texture, TextureDesc, Work, Written,
};

const PLAN: HeapPlan = HeapPlan {
    engine: 64,
    fixed: 8,
    all: 256,
};
/// The target's pixels each way, and a picture's.
const SIDE: u32 = 96;
const PICTURE: u32 = 8;
/// The engine's view numbers: the corners of a box, then the pictures.
const CORNERS: u32 = 5;
const PICTURES: std::ops::Range<u32> = 20..28;
/// Where the views of the same pictures to be written are.
const PAINTED: u32 = 40;

fn renderer(test: &TestCard, written: Written) -> Renderer {
    let settings = Settings {
        plan: PLAN,
        written,
        frame_memory: 4 << 20,
        pipeline_threads: 2,
        targets: 8,
    };
    Renderer::new(test.card.clone(), settings).expect("a renderer")
}

/// The pipelines of the tests' programs.
struct Pipelines {
    boxes: Arc<Asked>,
    paint: Arc<Asked>,
}

fn param(stage: Stage, kind: ParamKind, register: u32, space: u32) -> Param {
    Param {
        stage,
        kind,
        register,
        space,
    }
}

/// What the programs of a box are given: the slots of its corners and its picture, and its place.
fn box_bindings(first: Stage) -> Bindings {
    let constants = ParamKind::Constants(2);
    Bindings {
        params: vec![
            param(first, constants, 0, 0),
            param(first, ParamKind::ConstantView, 1, 1),
            param(Stage::Pixel, constants, 0, 0),
            param(Stage::Pixel, ParamKind::ConstantView, 1, 1),
        ],
        samplers: Vec::new(),
    }
}

fn box_drawing() -> Box<Drawing> {
    let mut drawing = Drawing::plain(&[DXGI_FORMAT_R32_UINT]);
    drawing.depth_format = DXGI_FORMAT_D32_FLOAT;
    drawing.depth = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL,
        ..Default::default()
    };
    Box::new(drawing)
}

impl Pipelines {
    /// `meshes`: the boxes come out of a mesh program, not one of vertices.
    fn ask(renderer: &Renderer, meshes: bool) -> Option<Pipelines> {
        let pixel = Some(compile("pixel_main", "ps_6_6")?);
        let (programs, first) = if meshes {
            let mesh = compile("mesh_main", "ms_6_6")?;
            let drawing = box_drawing();
            (
                Programs::Mesh {
                    mesh,
                    pixel,
                    drawing,
                },
                Stage::Mesh,
            )
        } else {
            let vertex = compile("vertex_main", "vs_6_6")?;
            let drawing = box_drawing();
            (
                Programs::Vertices {
                    vertex,
                    pixel,
                    drawing,
                },
                Stage::Vertex,
            )
        };
        let boxes = PipelineDesc {
            programs,
            bindings: box_bindings(first),
        };
        let paint = PipelineDesc {
            programs: Programs::Compute(compile("paint_main", "cs_6_6")?),
            bindings: Bindings {
                params: vec![param(Stage::Compute, ParamKind::Constants(2), 0, 0)],
                samplers: Vec::new(),
            },
        };
        let ask = |desc| renderer.pipelines.ask(desc).expect("a signature");
        Some(Pipelines {
            boxes: ask(boxes),
            paint: ask(paint),
        })
    }
}

/// A box of the scene, in pixels.
#[derive(Clone, Copy, Debug)]
struct Place {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    /// In steps of 1/16.
    depth: u32,
    number: u32,
    picture: u32,
}

impl Place {
    fn random(random: &mut Random, number: u32) -> Place {
        let mut side = || {
            let first = random.below(u64::from(SIDE) - 1) as u32;
            (
                first,
                first + 1 + random.below(u64::from(SIDE - first - 1)) as u32,
            )
        };
        let ((left, right), (top, bottom)) = (side(), side());
        Place {
            left,
            top,
            right,
            bottom,
            depth: random.below(16) as u32,
            number,
            picture: PICTURES.start + random.below(PICTURES.len() as u64) as u32,
        }
    }

    /// The bytes the programs' `Place` is.
    fn words(&self) -> [u32; 6] {
        let part = |pixels: u32| (pixels as f32 / SIDE as f32).to_bits();
        [
            part(self.left),
            part(self.top),
            part(self.right),
            part(self.bottom),
            (self.depth as f32 / 16.0).to_bits(),
            self.number,
        ]
    }
}

/// What the scene is by a loop over its pixels. `values` are the pictures', by view number.
fn expected(places: &[Place], values: &[u32]) -> Vec<u32> {
    let mut depth = vec![16; (SIDE * SIDE) as usize];
    let mut pixels = vec![0; depth.len()];
    for p in places {
        for y in p.top..p.bottom {
            for x in p.left..p.right {
                let at = (y * SIDE + x) as usize;
                if p.depth <= depth[at] {
                    depth[at] = p.depth;
                    let texel = PICTURE * (y % PICTURE) + x % PICTURE;
                    pixels[at] = p.number << 16 | (values[p.picture as usize] + texel);
                }
            }
        }
    }
    pixels
}

/// What the scenes are drawn with, all on one renderer.
struct Scene<'r> {
    renderer: &'r Renderer,
    pipelines: Pipelines,
    meshes: bool,
    colour: Target,
    depth: Target,
    back: ObjectHandle,
    /// The picture of each view number, and its value.
    pictures: Vec<Option<ObjectHandle>>,
    values: Vec<u32>,
}

fn all(object: &Object) -> Parts {
    match object {
        Object::Texture(texture) => Parts::all(texture.desc.shape()),
        Object::Buffer(_) => panic!("a buffer has no parts"),
    }
}

fn texture(card: &Card, desc: TextureDesc) -> Object {
    Object::Texture(Texture::new(card, desc).expect("a texture"))
}

fn buffer(card: &Card, memory: D3D12_HEAP_TYPE, bytes: u64) -> Buffer {
    Buffer::new(card, memory, bytes, D3D12_RESOURCE_FLAG_NONE).expect("a buffer")
}

impl<'r> Scene<'r> {
    fn new(renderer: &'r Renderer, meshes: bool) -> Option<Scene<'r>> {
        let card = &renderer.card;
        let pipelines = Pipelines::ask(renderer, meshes)?;
        let plain = TextureDesc::plain(SIDE, SIDE, DXGI_FORMAT_R32_UINT);
        let target = |kind, desc: TextureDesc| {
            let object = texture(card, desc);
            let parts = all(&object);
            let handle = renderer.add(object);
            let target = renderer.target(kind, handle, desc.format, parts);
            target.expect("a view of a target")
        };
        let colour = target(
            TargetKind::Colour,
            TextureDesc {
                flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                clear: Some(ClearTo::Colour([0.0; 4])),
                ..plain
            },
        );
        let depth = target(
            TargetKind::Depth,
            TextureDesc {
                format: DXGI_FORMAT_D32_FLOAT,
                flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                clear: Some(ClearTo::Depth(1.0)),
                ..plain
            },
        );
        let rows = u64::from(SIDE * 4).next_multiple_of(256) * u64::from(SIDE);
        let back = Object::Buffer(buffer(card, D3D12_HEAP_TYPE_READBACK, rows));
        // Two triangles, by their corners between 0 and 1.
        let corners = buffer(card, D3D12_HEAP_TYPE_UPLOAD, 256);
        let ones = [0., 0., 1., 0., 0., 1., 0., 1., 1., 0., 1., 1.].map(f32::to_bits);
        corners.write(bytes_of(&ones)).expect("the corners");
        let shows = Shows::Bytes {
            first: 0,
            bytes: 48,
            written: false,
        };
        let corners = renderer.add(Object::Buffer(corners));
        renderer.show(CORNERS, Some((corners, shows)));
        Some(Scene {
            renderer,
            pipelines,
            meshes,
            colour,
            depth,
            back: renderer.add(back),
            pictures: vec![None; PLAN.engine as usize],
            values: vec![0; PLAN.engine as usize],
        })
    }

    fn recorder(&self) -> Recorder<'r> {
        let mut recorder = Recorder::new(self.renderer, QueueKind::Graphics);
        // (Each thing here is drawn once.)
        recorder.unready = Unready::Wait(Duration::from_secs(60));
        recorder
    }

    /// Another picture behind view `n`, painted by a program: the engine gives the old one up at
    /// once, whatever the card still does with it.
    fn repaint(&mut self, recorder: &mut Recorder<'_>, n: u32, value: u32) {
        let desc = TextureDesc {
            flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..TextureDesc::plain(PICTURE, PICTURE, DXGI_FORMAT_R32_UINT)
        };
        let object = texture(&self.renderer.card, desc);
        let parts = all(&object);
        let handle = self.renderer.add(object);
        let shows = |written| Shows::Texels {
            format: DXGI_FORMAT_R32_UINT,
            parts,
            written,
        };
        if let Some(before) = self.pictures[n as usize].replace(handle) {
            self.renderer.remove(before);
        }
        self.values[n as usize] = value;
        // (A slot the card may be reading by a list on its way is not written over: a picture that
        // changes gets its new views when nothing reads them.)
        self.renderer.show(n, Some((handle, shows(false))));
        self.renderer
            .show(n + PAINTED - PICTURES.start, Some((handle, shows(true))));
        recorder.use_texture(handle, parts, Use::Written);
        recorder.set_pipeline(Work::Dispatches, &self.pipelines.paint);
        recorder.set_constant(Work::Dispatches, 0, 0, n + PAINTED - PICTURES.start);
        recorder.set_constant(Work::Dispatches, 0, 1, value);
        recorder.dispatch([1, 1, 1]);
        recorder.use_texture(handle, parts, Use::Read);
    }

    fn clear(&self, recorder: &mut Recorder<'_>) {
        recorder.clear(self.colour, [0.0; 4]);
        recorder.clear_depth(self.depth, 1.0);
    }

    /// What all boxes are drawn with.
    fn set_up(&self, recorder: &mut Recorder<'_>) {
        let side = SIDE as f32;
        recorder.set_targets(&[self.colour], Some(self.depth));
        recorder.set_viewport(Viewport {
            width: side,
            height: side,
            farthest: 1.0,
            ..Default::default()
        });
        recorder.set_scissor(Scissor {
            right: SIDE as i32,
            bottom: SIDE as i32,
            ..Default::default()
        });
        recorder.set_topology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    }

    fn draw(&self, recorder: &mut Recorder<'_>, places: &[Place]) {
        self.set_up(recorder);
        self.boxes(recorder, places);
    }

    fn boxes(&self, recorder: &mut Recorder<'_>, places: &[Place]) {
        for place in places {
            recorder.set_pipeline(Work::Draws, &self.pipelines.boxes);
            for stage in [0, 2] {
                recorder.set_constant(Work::Draws, stage, 0, CORNERS);
                recorder.set_constant(Work::Draws, stage, 1, place.picture);
            }
            let Some(put) = recorder.put(bytes_of(&place.words()), 256) else {
                continue;
            };
            recorder.set_argument(Work::Draws, 1, Argument::Address(put.at));
            recorder.set_argument(Work::Draws, 3, Argument::Address(put.at));
            if self.meshes {
                recorder.draw_mesh([1, 1, 1]);
            } else {
                recorder.draw(0..6, 0..1);
            }
        }
    }

    fn copy_back(&self, recorder: &mut Recorder<'_>) {
        recorder.copy(self.colour.texture, self.back);
    }

    /// Runs lists and gives the target's pixels as the last copy left them.
    fn run(&self, lists: Vec<Finished>) -> Vec<u32> {
        let kind = QueueKind::Graphics;
        let ticket = self.renderer.submit(kind, lists).expect("the lists run");
        self.renderer
            .wait(kind, ticket)
            .expect("the card gets there");
        let back = self.renderer.object(self.back).expect("the rows");
        let Object::Buffer(back) = &*back else {
            panic!("the rows are a buffer");
        };
        let bytes = back.read().expect("the rows");
        let pitch = bytes.len() / SIDE as usize;
        let rows = bytes.chunks_exact(pitch);
        rows.flat_map(|row| {
            let texels = row[..SIDE as usize * 4].chunks_exact(4);
            texels.map(|t| u32::from_le_bytes(t.try_into().expect("four bytes")))
        })
        .collect()
    }
}

/// Both cards a scene is drawn on, one after the other, where this PC has them.
fn on_each_card(enough: impl Fn(&Card) -> bool, scene: impl Fn(&TestCard)) {
    for adapter in [Adapter::Software, Adapter::Best] {
        if let Some(test) = open(adapter, |card| {
            card.features.shader_model >= 0x66 && enough(card)
        }) {
            println!("on {}", test.card.name);
            scene(&test);
            test.silent();
        }
    }
}

/// Geometry, pictures by their numbers, a program that paints them, depth, several lists into one
/// target: for some frames, in which pictures come and go under the same numbers. Recorded by one
/// thread or by eight, the scene is the same (rule 8), and it is what the loop over the pixels
/// says.
fn frames(test: &TestCard, meshes: bool) {
    let renderer = renderer(test, Written::best(&test.card));
    let Some(mut scene) = Scene::new(&renderer, meshes) else {
        return;
    };
    let mut random = Random::seeded(7);
    let mut skips = Skips::default();
    let mut first = scene.recorder();
    let mut recorders: Vec<_> = (0..8).map(|_| scene.recorder()).collect();
    for frame in 0..5u32 {
        for n in PICTURES {
            if frame == 0 || random.once_in(3) {
                scene.repaint(&mut first, n, (frame * 16 + n) << 8);
            }
        }
        let painted: Vec<_> = first.end(&mut skips).into_iter().collect();
        scene.run(painted);
        // Each list draws its share of the boxes, one behind the other.
        let places: Vec<_> = (0..200)
            .map(|n| Place::random(&mut random, frame * 200 + n))
            .collect();
        let shares: Vec<_> = places.chunks(places.len() / recorders.len()).collect();
        let expected = expected(&places, &scene.values);
        for threads in [false, true] {
            scene.clear(&mut first);
            let mut lists: Vec<_> = first.end(&mut skips).into_iter().collect();
            if threads {
                let scene = &scene;
                lists.extend(std::thread::scope(|scope| {
                    let running: Vec<_> = recorders
                        .iter_mut()
                        .zip(&shares)
                        .map(|(recorder, share)| {
                            scope.spawn(move || {
                                let mut skips = Skips::default();
                                scene.draw(recorder, share);
                                let list = recorder.end(&mut skips);
                                assert_eq!(skips, Skips::default());
                                list.expect("a list")
                            })
                        })
                        .collect();
                    let lists = running.into_iter().map(|t| t.join().expect("a recorder"));
                    lists.collect::<Vec<_>>()
                }));
            } else {
                for (recorder, share) in recorders.iter_mut().zip(&shares) {
                    scene.draw(recorder, share);
                    lists.extend(recorder.end(&mut skips));
                }
            }
            scene.copy_back(&mut first);
            lists.extend(first.end(&mut skips));
            let pixels = scene.run(lists);
            let wrong = pixels.iter().zip(&expected).position(|(a, b)| a != b);
            if let Some(at) = wrong {
                let (x, y) = (at as u32 % SIDE, at as u32 / SIDE);
                panic!(
                    "frame {frame}, threads {threads}: {:#x} at {x}, {y}, not {:#x}",
                    pixels[at], expected[at]
                );
            }
        }
        renderer.turn();
    }
    assert_eq!(skips, Skips::default());
    // The card was through with every list: two turns later nothing of the old frames is left.
    renderer.turn();
    renderer.turn();
    assert_eq!(renderer.waiting(), Waiting::default());
    assert_eq!(renderer.loss(), None);
}

#[test]
fn a_scene_recorded_by_many_threads_is_the_one_a_loop_over_the_pixels_gives() {
    on_each_card(|_| true, |test| frames(test, false));
}

#[test]
fn a_scene_of_meshes_is_the_same() {
    on_each_card(
        |card| card.features.mesh_tier > 0,
        |test| frames(test, true),
    );
}

fn skipped(all: &[SkipReason]) -> Skips {
    let mut skips = Skips::default();
    all.iter().for_each(|&reason| skips.count(reason));
    skips
}

/// The box most tests below draw, over the picture of view `picture`.
fn one_box(picture: u32) -> Place {
    Place {
        left: 3,
        top: 5,
        right: 60,
        bottom: 70,
        depth: 2,
        number: 9,
        picture,
    }
}

/// Work that cannot be made is left out and counted by its reason, and the frame goes on: what is
/// recorded beside it is drawn.
#[test]
fn what_cannot_be_drawn_is_counted_and_the_frame_goes_on() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let Some(mut scene) = Scene::new(&renderer, false) else {
        return;
    };
    let mut recorder = scene.recorder();
    let left_out = |recorder: &mut Recorder<'_>, reasons: &[SkipReason]| {
        let mut skips = Skips::default();
        assert!(recorder.end(&mut skips).is_none(), "nothing was recorded");
        assert_eq!(skips, skipped(reasons));
    };
    recorder.draw(0..3, 0..1);
    recorder.dispatch([1, 1, 1]);
    left_out(&mut recorder, &[SkipReason::NoProgram; 2]);
    // A program that is given nothing.
    recorder.set_pipeline(Work::Draws, &scene.pipelines.boxes);
    recorder.draw(0..6, 0..1);
    left_out(&mut recorder, &[SkipReason::NoArgument]);

    scene.repaint(&mut recorder, PICTURES.start, 77 << 8);
    scene.clear(&mut recorder);
    let place = one_box(PICTURES.start);
    scene.draw(&mut recorder, &[place]);
    // A program the driver does not have.
    let broken = PipelineDesc {
        programs: Programs::Compute(Code {
            name: u64::MAX,
            dxil: Arc::from(&b"no program"[..]),
        }),
        bindings: Bindings::default(),
    };
    let broken = renderer.pipelines.ask(broken).expect("a signature");
    recorder.set_pipeline(Work::Dispatches, &broken);
    recorder.dispatch([1, 1, 1]);
    // A picture that is gone, and more than the frames' memory has.
    let gone = renderer.add(texture(
        &test.card,
        TextureDesc::plain(4, 4, DXGI_FORMAT_R32_UINT),
    ));
    renderer.remove(gone);
    assert!(!recorder.use_texture(gone, Parts::all(Shape::ONE), Use::Read));
    assert_eq!(recorder.put(&vec![0; 5 << 20], 256), None);
    scene.copy_back(&mut recorder);
    let mut skips = Skips::default();
    let list = recorder.end(&mut skips).expect("a list");
    let reasons = [
        SkipReason::PipelineRefused,
        SkipReason::ObjectGone,
        SkipReason::NoFrameMemory,
    ];
    assert_eq!(skips, skipped(&reasons));
    assert_eq!(scene.run(vec![list]), expected(&[place], &scene.values));
    // (The debug layer says what is wrong with the broken program, and nothing else.)
    for said in test.said() {
        assert!(said.contains("Compute"), "{said}");
    }
}

/// The engine sets its state once and records through several lists, with other uses of the targets
/// in between: each list is told all of it, and each draw finds its targets as it needs them.
#[test]
fn a_list_goes_on_with_the_state_of_the_one_before() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let Some(mut scene) = Scene::new(&renderer, false) else {
        return;
    };
    let mut skips = Skips::default();
    let mut recorder = scene.recorder();
    scene.repaint(&mut recorder, PICTURES.start, 5 << 8);
    let mut random = Random::seeded(3);
    let places: Vec<_> = (0..12)
        .map(|n| Place {
            picture: PICTURES.start,
            ..Place::random(&mut random, n)
        })
        .collect();
    let mut lists = Vec::new();
    scene.clear(&mut recorder);
    scene.set_up(&mut recorder);
    for (n, share) in places.chunks(2).enumerate() {
        scene.boxes(&mut recorder, share);
        if n % 2 == 0 {
            // (The target is read, and drawn to again without a word of the engine's.)
            scene.copy_back(&mut recorder);
        } else {
            lists.extend(recorder.end(&mut skips));
        }
    }
    scene.copy_back(&mut recorder);
    lists.extend(recorder.end(&mut skips));
    assert_eq!((lists.len(), &skips), (4, &Skips::default()));
    assert_eq!(scene.run(lists), expected(&places, &scene.values));
    test.silent();
}

/// Whatever a texture is used as after whatever else, the barrier between the two is one the API has:
/// the debug layer goes through each.
#[test]
fn a_texture_goes_from_every_use_to_every_other() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let coloured = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    let written = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let deep = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    let both = [Use::Read, Use::CopyTo];
    let of = [
        (
            DXGI_FORMAT_R8G8B8A8_UNORM,
            coloured | written,
            [Use::Target, Use::Written],
        ),
        (DXGI_FORMAT_D32_FLOAT, deep, [Use::Depth, Use::DepthRead]),
    ];
    let mut recorder = Recorder::new(&renderer, QueueKind::Graphics);
    let mut skips = Skips::default();
    for (format, flags, others) in of {
        let desc = TextureDesc {
            flags,
            clear: flags
                .contains(coloured)
                .then_some(ClearTo::Colour([0.0; 4])),
            ..TextureDesc::plain(SIDE, SIDE, format)
        };
        let object = texture(&test.card, desc);
        let parts = all(&object);
        let handle = renderer.add(object);
        let uses = [both, others].concat();
        for (from, to) in uses.iter().flat_map(|a| uses.iter().map(move |b| (a, b))) {
            for next in [from, to] {
                assert!(recorder.use_texture(handle, parts, *next));
                recorder.memory();
            }
        }
        // (A list of barriers alone is something the debug layer remarks on.)
        if flags.contains(coloured) {
            let target = renderer.target(TargetKind::Colour, handle, format, parts);
            recorder.clear(target.expect("a view of a target"), [0.0; 4]);
        }
    }
    let list = recorder.end(&mut skips).expect("a list");
    let ticket = renderer.submit(QueueKind::Graphics, vec![list]);
    let ticket = ticket.expect("the list runs");
    renderer
        .wait(QueueKind::Graphics, ticket)
        .expect("the card gets there");
    assert_eq!(skips, Skips::default());
    test.silent();
}

/// Rule 5 with the recorders: a list writes to no memory another one was given meanwhile, though
/// the memory was gone round and the recorder is the same.
#[test]
fn a_new_list_has_memory_of_its_own() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let mut skips = Skips::default();
    let [mut first, mut second] = [(); 2].map(|()| Recorder::new(&renderer, QueueKind::Graphics));
    let page = |put: Put| put.offset / PAGE;
    let before = page(first.put(&[1; 100], 256).expect("room"));
    let list = first.end(&mut skips).expect("a list");
    let ticket = renderer.submit(QueueKind::Graphics, vec![list]);
    let ticket = ticket.expect("the list runs");
    renderer
        .wait(QueueKind::Graphics, ticket)
        .expect("the card gets there");
    renderer.turn();
    // The frame is over, and the list's page is given to another, as all are.
    let pages = renderer.memory.most().1 / PAGE;
    let others: Vec<_> = (0..pages)
        .map(|_| page(second.put(&[2; PAGE as usize], 256).expect("room")))
        .collect();
    assert!(others.contains(&before));
    assert_eq!(first.put(&[3; 100], 256), None);
    drop(second);
    renderer.turn();
    assert_eq!(
        first.put(&[3; 100], 256),
        None,
        "a list of that frame is open"
    );
    drop(first);
    test.silent();
}

/// Rule 5 the other way round: what one list was given can be read by the others of its frame, so
/// it is not written again while one of them is there.
#[test]
fn what_is_put_in_a_frame_stays_for_all_its_lists() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let mut skips = Skips::default();
    let [mut first, mut second, mut third] =
        [(); 3].map(|()| Recorder::new(&renderer, QueueKind::Graphics));
    let kind = QueueKind::Graphics;
    let whole = vec![1; renderer.memory.most().1 as usize / 2];
    first.put(&whole, 256).expect("room");
    second.put(&[0; 4], 4).expect("room");
    let list = first.end(&mut skips).expect("a list");
    let ticket = renderer.submit(kind, vec![list]).expect("the list runs");
    renderer.wait(kind, ticket).expect("the card gets there");
    renderer.turn();
    assert_eq!(third.put(&whole, 256), None);
    let list = second.end(&mut skips).expect("a list");
    let ticket = renderer.submit(kind, vec![list]).expect("the list runs");
    renderer.wait(kind, ticket).expect("the card gets there");
    drop(third);
    renderer.turn();
    renderer.turn();
    assert!(first.put(&whole, 256).is_some());
    drop((first, second));
    test.silent();
}

/// Rules 3 and 5 while the card is slow: neither a list it is not through with is recorded again,
/// however many frames go by, nor what was put for it.
#[test]
fn what_the_card_is_not_through_with_is_not_written_again() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let kind = QueueKind::Graphics;
    let mut skips = Skips::default();
    let mut recorder = Recorder::new(&renderer, kind);
    let quarter = vec![1; renderer.memory.most().1 as usize / 4];
    let held_back = renderer.hold_back(kind);
    for n in 0..6 {
        assert_eq!(recorder.put(&quarter, 256).is_some(), n < 4);
        let list = recorder.end(&mut skips).expect("a list");
        renderer.submit(kind, vec![list]).expect("the list runs");
        renderer.turn();
    }
    // (The debug layer names a list whose memory is written while the card reads it.)
    test.silent();
    drop(held_back);
    let ticket = renderer.submit(kind, Vec::new()).expect("a ticket");
    renderer.wait(kind, ticket).expect("the card gets there");
    renderer.turn();
    assert!(recorder.put(&quarter, 256).is_some());
    drop(recorder);
    test.silent();
}

/// Rule 3 for a list that does not end: the frames' memory runs out behind it, but not for long;
/// what was given up goes in spite of it; and then it does not run, should it end after all.
#[test]
fn a_list_that_does_not_end_is_left_behind() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let Some(mut scene) = Scene::new(&renderer, false) else {
        return;
    };
    let mut skips = Skips::default();
    let (mut recorder, mut stuck) = (scene.recorder(), scene.recorder());
    let [first, second] = [PICTURES.start, PICTURES.start + 1];
    scene.repaint(&mut recorder, first, 3 << 8);
    scene.repaint(&mut recorder, second, 9 << 8);
    let places = [first, second].map(one_box);
    scene.clear(&mut stuck);
    scene.draw(&mut stuck, &places[..1]);
    scene.copy_back(&mut stuck);

    let picture = scene.pictures[first as usize].expect("a picture");
    let there = Arc::downgrade(&renderer.object(picture).expect("a picture"));
    renderer.remove(picture);
    scene.values[first as usize] = 0;
    // Each frame takes an eighth of the memory, and none comes back.
    let share = vec![0; (renderer.memory.most().1 / 8) as usize];
    let right = expected(&places[1..], &scene.values);
    let (time, _) = HURRY;
    let (mut left_out, mut clock) = (0, Duration::ZERO);
    while renderer.waiting().given_up == 0 {
        assert!(there.upgrade().is_some(), "the list may still run");
        assert!(clock <= 2 * time, "the memory has run out");
        left_out += u32::from(recorder.put(&share, 256).is_none());
        let list = recorder.end(&mut skips).expect("a list");
        let ticket = renderer.submit(QueueKind::Graphics, vec![list]);
        let ticket = ticket.expect("the list runs");
        let through = renderer.wait(QueueKind::Graphics, ticket);
        through.expect("the card gets there");
        clock += time / 40;
        renderer.turn_at(clock);
    }
    assert!(clock >= time && left_out > 0, "{clock:?}, {left_out}");
    assert_eq!(skips.of(SkipReason::NoFrameMemory), skips.total());

    // From then on the frames go on beside it.
    for _ in 0..20 {
        assert!(recorder.put(&share, 256).is_some());
        scene.clear(&mut recorder);
        scene.draw(&mut recorder, &places[1..]);
        scene.copy_back(&mut recorder);
        let list = recorder.end(&mut skips).expect("a list");
        assert_eq!(scene.run(vec![list]), right);
        renderer.turn_at(clock);
    }
    let waits = renderer.waiting();
    assert_eq!((waits.open, waits.given_up), (0, 1));
    let list = stuck.end(&mut skips).expect("a list");
    drop(stuck);
    assert!(there.upgrade().is_none(), "nothing holds it any more");
    assert_eq!(scene.run(vec![list]), right, "the list did not run");
    let waits = renderer.waiting();
    assert_eq!((waits.given_up, waits.refused), (0, 1));
    assert_eq!(skips.total(), u64::from(left_out));
    drop(recorder);
    test.silent();
}

/// Rule 3 with the card: what the engine gives up while a list is open stays until that list is
/// through, however many frames go by; and what shows it shows nothing from then on.
#[test]
fn what_is_given_up_under_an_open_list_stays_until_the_list_is_through() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let Some(mut scene) = Scene::new(&renderer, false) else {
        return;
    };
    let mut skips = Skips::default();
    let mut recorder = scene.recorder();
    scene.repaint(&mut recorder, PICTURES.start, 3 << 8);
    let place = one_box(PICTURES.start);
    scene.clear(&mut recorder);
    scene.draw(&mut recorder, &[place]);
    scene.copy_back(&mut recorder);

    let picture = scene.pictures[PICTURES.start as usize].expect("a picture");
    let there = Arc::downgrade(&renderer.object(picture).expect("a picture"));
    renderer.remove(picture);
    assert!(renderer.object(picture).is_none());
    for _ in 0..20 {
        renderer.turn();
    }
    assert!(there.upgrade().is_some(), "a list that is open uses it");
    assert_eq!(renderer.waiting().open, 1);
    let list = recorder.end(&mut skips).expect("a list");
    assert_eq!(scene.run(vec![list]), expected(&[place], &scene.values));

    // The list is through: its views show nothing, then it goes. (The recorder forgets it when it
    // begins another list.)
    renderer.turn();
    scene.values[PICTURES.start as usize] = 0;
    scene.clear(&mut recorder);
    scene.draw(&mut recorder, &[place]);
    scene.copy_back(&mut recorder);
    let list = recorder.end(&mut skips).expect("a list");
    let pixels = scene.run(vec![list]);
    let mut nothing = expected(&[place], &scene.values);
    nothing.iter_mut().for_each(|p| *p &= !0xffff);
    assert_eq!(pixels, nothing);
    renderer.turn();
    assert!(there.upgrade().is_none(), "nothing uses it any more");
    assert_eq!(skips, Skips::default());
    test.silent();
}

/// A program of the console's kind, translated in the renderer form, reads what the engine set
/// through every way there is: a table's list, constants in the frames' memory, a buffer that begins
/// on a row of 16 bytes or between two, and a view it writes. What it reads as constants behind a
/// view's end is nought, as on the console.
#[test]
fn a_translated_program_reads_what_its_table_names() {
    use tempo_shader::emit::renderer::{as_renderer_form, list_word_of_arena, list_word_of_view};
    use tempo_shader::harness::bindings::{self, BUFFER, CONSTANTS, Reads, TABLE, WRITTEN};

    let reads = Reads {
        buffer: 8,
        constants: 32,
    };
    let program = bindings::program(reads);
    let shader = as_renderer_form(|| bindings::translate(&program)).expect("a translation");
    on_each_card(
        |_| true,
        |test| {
            let settings = Settings {
                plan: TITLE_PLAN,
                written: Written::best(&test.card),
                frame_memory: 1 << 20,
                pipeline_threads: 1,
                targets: 1,
            };
            let renderer = Renderer::new(test.card.clone(), settings).expect("a renderer");
            let mut asked = Bindings::default();
            let stage = StagePlan::new(&shader, Stage::Compute, &mut asked).expect("a plan");
            let pipeline = PipelineDesc {
                programs: Programs::Compute(Code {
                    name: 0,
                    dxil: shader.dxil.clone().into(),
                }),
                bindings: asked,
            };
            let pipeline = renderer.pipelines.ask(pipeline).expect("a signature");

            // A buffer of the engine's; what the program writes; and where that is read.
            let words: Vec<u32> = (0..64).map(|n| 0x100 + n).collect();
            let source = buffer(&test.card, D3D12_HEAP_TYPE_UPLOAD, 256);
            source.write(bytes_of(&words)).expect("the words");
            let source_at = source.at;
            let source = renderer.add(Object::Buffer(source));
            let written = Buffer::new(
                &test.card,
                D3D12_HEAP_TYPE_DEFAULT,
                256,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            )
            .expect("a buffer to write");
            let written = renderer.add(Object::Buffer(written));
            let (reads_at, writes_at) = (400_000, 7);
            let shows = |first, bytes, written| Shows::Bytes {
                first,
                bytes,
                written,
            };
            renderer.show(writes_at, Some((written, shows(0, 256, true))));

            let mut recorder = Recorder::new(&renderer, QueueKind::Graphics);
            recorder.unready = Unready::Wait(Duration::from_secs(60));
            // (Something before them, so that the constants do not begin with the memory.)
            recorder.put(&[0; 700], 4).expect("room");
            let constants: Vec<u32> = (0..64).map(|n| 0x200 + n).collect();
            let constants = recorder.put(bytes_of(&constants), 256).expect("room");
            recorder.set_pipeline(Work::Dispatches, &pipeline);

            // Where the buffer's view begins and how long it is, how long the constants are, and
            // how many views have to be copied for it. The program reads bytes 8 to 12 of the
            // buffer and 32 to 36 of the constants as constants, and dwords 11 and 15 through its
            // lists.
            let cases = [
                (48, 200, 256, 0),
                (28, 200, 256, 1),
                (48, 8, 256, 1),
                (28, 8, 36, 1),
                (48, 200, 32, 1),
                (0, 0, 0, 0),
                // (Seen before, but memory was written since; and then in a list of its own.)
                (48, 8, 256, 1),
            ];
            let mut copied = 0;
            let (mut skips, mut lists) = (Skips::default(), Vec::new());
            let mut backs = Vec::new();
            for (n, &(begins, bytes, constant_bytes, copies)) in cases.iter().enumerate() {
                let slot = reads_at + n as u32;
                let row = begins / 16 * 16;
                renderer.show(slot, Some((source, shows(row, 256 - row, false))));
                let entry = |word: Option<u32>, at, bytes, of| Entry {
                    word: word.expect("a word"),
                    at,
                    bytes,
                    of,
                };
                let nowhere = CardAddress(0);
                let mut table = [Entry::default(); 3];
                table[WRITTEN as usize] =
                    entry(list_word_of_view(writes_at, 0), nowhere, 256, Some(written));
                let word = list_word_of_view(slot, (begins % 16) as u32);
                table[BUFFER as usize] = entry(word, source_at.plus(begins), bytes, Some(source));
                let word = list_word_of_arena(constants.offset);
                table[CONSTANTS as usize] = entry(word, constants.at, constant_bytes, None);
                let offsets = [44, 60, 0, 0];
                let mut roots = [Root::None; 2];
                roots[0] = Root::Constants(&offsets);
                roots[usize::from(TABLE)] = Root::Table(&table);
                // (Said twice, nothing is copied twice in one list.)
                assert!(recorder.give(Work::Dispatches, &stage, &roots, 0));
                if n + 1 == cases.len() {
                    lists.extend(recorder.end(&mut skips));
                    copied += copies;
                }
                assert!(recorder.give(Work::Dispatches, &stage, &roots, 0));
                recorder.dispatch([1, 1, 1]);
                recorder.memory();
                let back = buffer(&test.card, D3D12_HEAP_TYPE_READBACK, 256);
                let back = renderer.add(Object::Buffer(back));
                recorder.copy(written, back);
                recorder.memory();
                backs.push(back);
                copied += copies;
            }
            lists.extend(recorder.end(&mut skips));
            assert_eq!((renderer.copied(), &skips), (copied, &Skips::default()));

            let kind = QueueKind::Graphics;
            let ticket = renderer.submit(kind, lists).expect("the lists run");
            renderer.wait(kind, ticket).expect("the card gets there");
            for (back, (begins, bytes, constant_bytes, _)) in backs.into_iter().zip(cases) {
                let back = renderer.object(back).expect("a buffer");
                let Object::Buffer(back) = &*back else {
                    panic!("a buffer");
                };
                let read = back.read().expect("what was written");
                let found: Vec<u32> = read[..16]
                    .chunks_exact(4)
                    .map(|w| u32::from_le_bytes(w.try_into().expect("four bytes")))
                    .collect();
                let first = 0x100 + begins as u32 / 4;
                let within = |end, bytes, value| if end <= bytes { value } else { 0 };
                let expected = [
                    within(12, bytes, first + 2),
                    first + 11,
                    within(36, constant_bytes, 0x200 + 8),
                    0x200 + 15,
                ];
                assert_eq!(
                    found, expected,
                    "{begins} {bytes} {constant_bytes}: {found:#x?}"
                );
            }
        },
    );
}

/// The card is lost: that is known at the next word to it, said once, and nothing is asked of it
/// any more.
#[test]
fn a_lost_card_is_said_once_and_asked_for_nothing_more() {
    let Some(test) = software(|_| true) else {
        return;
    };
    let renderer = renderer(&test, Written::OverBus);
    let Some(mut scene) = Scene::new(&renderer, false) else {
        return;
    };
    let mut recorder = scene.recorder();
    let mut skips = Skips::default();
    scene.repaint(&mut recorder, PICTURES.start, 1 << 8);
    let list = recorder.end(&mut skips).expect("a list");
    test.lose();
    assert!(renderer.health.runs(), "nobody has asked yet");
    // (The queue may take the list all the same: it is the fence that tells.)
    let _ = renderer.submit(QueueKind::Graphics, vec![list]);
    assert_eq!(renderer.health.now(), Health::Reported);
    let why = renderer.loss().expect("why").to_owned();
    scene.clear(&mut recorder);
    assert!(recorder.end(&mut skips).is_none());
    assert_eq!(skips, skipped(&[SkipReason::CardLost; 2]));
    renderer.turn();
    assert_eq!(renderer.loss(), Some(why.as_str()));
    drop(recorder);
    test.said();
}
