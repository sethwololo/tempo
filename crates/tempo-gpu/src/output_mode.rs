//! The output mode and the sizes of the display planes composited into it
//! are independent. In particular a 1080p scene can carry a 4K UI plane.
use std::sync::Mutex;

type Size = (u32, u32);

/// The output's size as the run started and as it is.
#[derive(Clone, Copy)]
struct Output {
    first: Size,
    now: Size,
}

static OUTPUT: Mutex<Option<Output>> = Mutex::new(None);

fn output() -> Option<Output> {
    *OUTPUT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The output's size: the title's at its first settings, then each it changes to at a frame
/// reset.
pub fn set_present_size(width: u32, height: u32) {
    if width != 0 && height != 0 {
        let now = (width, height);
        let mut output = OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
        let first = output.map_or(now, |o| o.first);
        *output = Some(Output { first, now });
    }
}

/// The size of the title's back buffers, which it makes once, at the output's size at its start;
/// `None` while the output is still of that size.
pub fn moved_from() -> Option<(u32, u32)> {
    output().filter(|o| o.now != o.first).map(|o| o.first)
}

pub(crate) fn for_planes(scene: Size, overlays: impl Iterator<Item = Size>) -> Size {
    resolve(output().map(|o| o.now), scene, overlays)
}

fn resolve(selected: Option<Size>, scene: Size, overlays: impl Iterator<Item = Size>) -> Size {
    selected.unwrap_or_else(|| overlays.fold(scene, |(w, h), (x, y)| (w.max(x), h.max(y))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_gameplay_and_hud_toggles_do_not_resize_an_explicit_output() {
        let hd = (1920, 1080);
        let uhd = (3840, 2160);
        for output in [hd, (2560, 1440), uhd] {
            for (scene, planes) in [(uhd, &[][..]), (hd, &[uhd][..]), (hd, &[][..])] {
                assert_eq!(resolve(Some(output), scene, planes.iter().copied()), output);
            }
        }
    }

    #[test]
    fn without_a_mode_the_title_still_sizes_the_display_with_all_its_planes() {
        assert_eq!(resolve(None, (1280, 720), [].into_iter()), (1280, 720));
        assert_eq!(
            resolve(None, (1920, 1080), [(3840, 2160)].into_iter()),
            (3840, 2160)
        );
        assert_eq!(
            resolve(None, (1920, 1200), [(2560, 1080)].into_iter()),
            (2560, 1200)
        );
    }
}
