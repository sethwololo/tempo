//! The title's camera for the frame whose upscaler dispatch is being
//! recorded, read from the title through what `apps/tempo` set
//! ([`set_source`]) and checked against that dispatch ([`View::of`]), for
//! what needs to know where the picture was seen from: frame generation
//! ([`crate::framegen`], [`crate::xefg`]), Streamline's constants
//! ([`crate::streamline`]) and Ray Reconstruction's guides ([`crate::dlss`]).

use std::sync::OnceLock;

/// The title's camera for the frame it is drawing: its camera matrix (rows
/// right, up, back and position in the world; a point of the camera's
/// space times the matrix is the point in the world) and its projection's
/// near and far distance, vertical field of view in degrees and aspect.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub matrix: [[f32; 4]; 4],
    pub near: f32,
    pub far: f32,
    pub fov_degrees: f32,
    pub aspect: f32,
}

static SOURCE: OnceLock<fn() -> Option<Camera>> = OnceLock::new();

/// Sets what reads the title's camera on the thread that records its
/// upscaler dispatch. Without one no frame is generated.
pub fn set_source(source: fn() -> Option<Camera>) {
    let _ = SOURCE.set(source);
}

/// Whether something reads the title's camera ([`set_source`]).
pub(crate) fn is_read() -> bool {
    SOURCE.get().is_some()
}

/// The title's camera now, on the thread that records its upscaler dispatch.
pub(crate) fn read() -> Option<Camera> {
    SOURCE.get().and_then(|read| read())
}

/// A matrix, a row in each array, in the precision the products are made in.
pub(crate) type M4 = [[f64; 4]; 4];

pub(crate) const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// `m` as the card takes it.
pub(crate) fn single(m: &M4) -> [[f32; 4]; 4] {
    m.map(|row| row.map(|v| v as f32))
}

/// A camera as the vendors' features want it. Vectors are rows and a matrix stands
/// to their right, as in the title: translation in the fourth row.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// Camera space to the world, and back.
    pub(crate) to_world: M4,
    pub(crate) from_world: M4,
    /// Camera space to clip space without jitter, and back.
    pub(crate) to_clip: M4,
    pub(crate) from_clip: M4,
    pub(crate) near: f32,
    pub(crate) far: f32,
    /// Radians.
    pub(crate) fov: f32,
    pub(crate) aspect: f32,
}

impl View {
    /// From the title's camera, if it is one: finite, its axes of length
    /// one and at right angles, and its projection the one the dispatch
    /// names.
    pub(crate) fn of(
        camera: &Camera,
        planes: [f32; 2],
        fov_given: f32,
        depth_inverted: bool,
    ) -> Option<View> {
        let m = camera.matrix;
        let axis = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
        let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let all = [right, up, back, at];
        if !all.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let unit = |a: [f64; 3]| (dot(a, a) - 1.0).abs() < 0.02;
        let square = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() < 0.02;
        if !(unit(right)
            && unit(up)
            && unit(back)
            && square(right, up)
            && square(up, back)
            && square(back, right))
        {
            return None;
        }
        // Whichever way round the record has them (the title swaps the
        // dispatch's two when its depth is inverted).
        let (near, far) = (
            f64::from(camera.near.min(camera.far)),
            f64::from(camera.near.max(camera.far)),
        );
        let fov = f64::from(camera.fov_degrees).to_radians();
        let aspect = f64::from(camera.aspect);
        if !(near > 0.0
            && far > near
            && far.is_finite()
            && fov > 0.01
            && fov < 3.1
            && aspect > 0.1
            && aspect < 10.0)
        {
            return None;
        }
        // The dispatch's planes and field of view come from this record.
        let (least, most) = (
            f64::from(planes[0].min(planes[1])),
            f64::from(planes[0].max(planes[1])),
        );
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());
        if !(close(near, least) && close(far, most) && close(fov, f64::from(fov_given))) {
            return None;
        }
        let to_world = [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ];
        // The inverse of a rotation and a translation.
        let from_world = [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot(at, right), -dot(at, up), -dot(at, back), 1.0],
        ];
        // The camera looks down its negative third axis; depth runs from 0
        // at the near plane to 1 at the far one, or the other way round.
        let (sx, sy) = (1.0 / ((fov / 2.0).tan() * aspect), 1.0 / (fov / 2.0).tan());
        let (a, b) = if depth_inverted {
            (near / (far - near), near * far / (far - near))
        } else {
            (far / (near - far), near * far / (near - far))
        };
        let to_clip = [
            [sx, 0.0, 0.0, 0.0],
            [0.0, sy, 0.0, 0.0],
            [0.0, 0.0, a, -1.0],
            [0.0, 0.0, b, 0.0],
        ];
        let from_clip = [
            [1.0 / sx, 0.0, 0.0, 0.0],
            [0.0, 1.0 / sy, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0 / b],
            [0.0, 0.0, -1.0, a / b],
        ];
        Some(View {
            to_world,
            from_world,
            to_clip,
            from_clip,
            near: near as f32,
            far: far as f32,
            fov: fov as f32,
            aspect: aspect as f32,
        })
    }

    /// A camera at the origin that never moves, for what must be told a camera
    /// where the title's is not known: the dispatch's planes and field of view
    /// where they are a camera's, else some that are.
    pub(crate) fn still(planes: [f32; 2], fov: f32, aspect: f32, depth_inverted: bool) -> View {
        let ordered = [planes[0].min(planes[1]), planes[0].max(planes[1])];
        let camera = |planes: [f32; 2], fov: f32, aspect: f32| {
            let camera = Camera {
                matrix: IDENTITY,
                near: planes[0],
                far: planes[1],
                fov_degrees: fov.to_degrees(),
                aspect,
            };
            View::of(&camera, planes, fov, depth_inverted)
        };
        camera(ordered, fov, aspect)
            .or_else(|| camera([0.1, 1000.0], 1.0, 16.0 / 9.0))
            .expect("a unit camera is one")
    }

    /// This camera's clip space to `other`'s.
    pub(crate) fn clip_to_clip_of(&self, other: &View) -> M4 {
        mul(
            &mul(&mul(&self.from_clip, &self.to_world), &other.from_world),
            &other.to_clip,
        )
    }

    /// The camera in the world: its right, up and forward axes and its
    /// position.
    pub(crate) fn axes(&self) -> [[f32; 3]; 4] {
        let row = |i: usize, sign: f64| [0, 1, 2].map(|j| (self.to_world[i][j] * sign) as f32);
        [row(0, 1.0), row(1, 1.0), row(2, -1.0), row(3, 1.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_camera_is_the_dispatchs_or_a_plain_one() {
        let v = View::still([5000.0, 0.15], 0.9, 1.5, true);
        assert_eq!((v.near, v.far, v.aspect), (0.15, 5000.0, 1.5));
        assert!((v.fov - 0.9).abs() < 1e-5);
        let [right, up, forward, at] = v.axes();
        assert_eq!((right, up), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(forward, [0.0, 0.0, -1.0]);
        assert_eq!(at, [0.0; 3]);
        // It does not move: a frame's clip space is the frame's before.
        let still = single(&v.clip_to_clip_of(&v));
        for (row, one) in still.iter().flatten().zip(IDENTITY.iter().flatten()) {
            assert!((row - one).abs() < 1e-5, "{still:?}");
        }
        for (planes, fov, aspect) in [
            ([0.0, 0.0], 0.0, 0.0),
            ([f32::NAN, 1.0], 1.0, 1.0),
            ([0.1, f32::INFINITY], 1.0, 1.0),
        ] {
            let v = View::still(planes, fov, aspect, false);
            assert_eq!((v.near, v.far), (0.1, 1000.0));
        }
    }
}
