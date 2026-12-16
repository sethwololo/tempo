//! What the layer's dialogs over the game (the settings menu,
//! `crate::settings`, and the profile picker, `crate::picker`) share with
//! the launcher's look (`tempo_theme`): the device the player is using, and
//! the prompts drawn for it. A pad's buttons are drawn as the pad has them
//! (a circle around a face button's letter or shape, a rounded bar for a
//! shoulder, a cross for the d-pad); a keyboard's keys as key caps,
//! rounded squares. The device is the one last used, read at each poll of
//! the input, so the prompts change as the player puts one down and takes
//! up the other.

use std::sync::atomic::{AtomicU8, Ordering};

use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, pos2, vec2};
use tempo_theme::colour;

/// The pad's face buttons as their marks are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marks {
    /// A, B, X, Y.
    Xbox,
    /// Cross, circle, square, triangle.
    PlayStation,
}

/// What the player is using.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Device {
    Pad(Marks),
    #[default]
    Keys,
}

/// Which marks a pad's prompts take: 0 not known yet, 1 Xbox, 2 PlayStation.
static MARKS: AtomicU8 = AtomicU8::new(0);

/// Reads again which marks a pad's prompts take: `TEMPO_PROMPTS` (the
/// launcher's Button prompts) when it names a pad, else PlayStation's while
/// a PlayStation pad is connected. Called as a dialog opens: it reads the
/// HID devices' paths, too slow for every poll.
pub(crate) fn refresh() {
    let marks = match std::env::var("TEMPO_PROMPTS").ok().as_deref() {
        Some("playstation") => Marks::PlayStation,
        Some("xbox") => Marks::Xbox,
        _ if crate::modules::gameinput::playstation_pad_present() => Marks::PlayStation,
        _ => Marks::Xbox,
    };
    MARKS.store(
        match marks {
            Marks::Xbox => 1,
            Marks::PlayStation => 2,
        },
        Ordering::Relaxed,
    );
}

/// The device last used: a pad, once one presses something, until a key or
/// a mouse button is pressed (`modules::gameinput`).
pub(crate) fn device() -> Device {
    if !crate::modules::gameinput::pad_in_use() {
        return Device::Keys;
    }
    if MARKS.load(Ordering::Relaxed) == 0 {
        refresh();
    }
    Device::Pad(if MARKS.load(Ordering::Relaxed) == 2 {
        Marks::PlayStation
    } else {
        Marks::Xbox
    })
}

/// A pad's button, as a prompt shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    A,
    B,
    X,
    Y,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    View,
    Menu,
    /// The d-pad, its up and down arms lit.
    UpDown,
    /// The d-pad, its left and right arms lit.
    LeftRight,
}

/// A key of the keyboard, as a prompt shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    /// A key with its name written on it: `Enter`, `Esc`, `Q`.
    Named(&'static str),
    Up,
    Down,
    Left,
    Right,
}

/// What a prompt says and the buttons or keys it is pressed with.
pub(crate) struct Hint {
    pub pad: &'static [Button],
    pub keys: &'static [Key],
    /// What it does, in English: shown in the language in use (`tempo_theme::text`).
    pub what: &'static str,
}

/// A prompt's mark's height, in points.
pub(crate) const MARK: f32 = 24.0;
/// The mark's lines.
const INK: Color32 = colour::IVORY;
const EDGE: Color32 = colour::TEXT;

/// The prompts `hints` for `device` in a row from `left`, their middle at
/// `middle`: each one's marks, then what it does. Each one's extent, which
/// a click on presses it.
pub(crate) fn hints(
    painter: &egui::Painter,
    left: f32,
    middle: f32,
    hints: &[Hint],
    device: Device,
) -> Vec<Rect> {
    let mut x = left;
    let mut extents = Vec::with_capacity(hints.len());
    for hint in hints {
        let start = x;
        x = marks(painter, x, middle, hint, device) + 7.0;
        let label = painter.text(
            pos2(x, middle),
            Align2::LEFT_CENTER,
            tempo_theme::text::tr(hint.what),
            FontId::proportional(16.0),
            colour::DIM,
        );
        extents.push(Rect::from_min_max(
            pos2(start - 4.0, middle - MARK / 2.0 - 4.0),
            pos2(label.right() + 4.0, middle + MARK / 2.0 + 4.0),
        ));
        x = label.right() + 20.0;
    }
    extents
}

/// The marks of one prompt for `device` from `left`; where they end.
pub(crate) fn marks(
    painter: &egui::Painter,
    left: f32,
    middle: f32,
    hint: &Hint,
    device: Device,
) -> f32 {
    let mut x = left;
    match device {
        Device::Pad(marks) => {
            for &b in hint.pad {
                x = button(painter, pos2(x, middle), b, marks) + 4.0;
            }
        }
        Device::Keys => {
            for &k in hint.keys {
                x = key(painter, pos2(x, middle), k) + 4.0;
            }
        }
    }
    x - 4.0
}

/// A key cap whose left side's middle is `at`: a rounded square, wider for
/// a name longer than a letter. Where it ends.
pub(crate) fn key(painter: &egui::Painter, at: Pos2, key: Key) -> f32 {
    let text = match key {
        Key::Named(name) => {
            Some(painter.layout_no_wrap(name.to_owned(), tempo_theme::semibold(13.0), INK))
        }
        _ => None,
    };
    let width = text
        .as_ref()
        .map_or(MARK, |t| (t.size().x + 14.0).max(MARK));
    let cap = Rect::from_min_size(pos2(at.x, at.y - MARK / 2.0), vec2(width, MARK));
    painter.rect_filled(cap, 5.0, colour::RAISED);
    painter.rect_stroke(
        cap,
        5.0,
        Stroke::new(1.0_f32, colour::LINE_STRONG),
        egui::StrokeKind::Inside,
    );
    // The cap's lower lip, as a key stands out of the board.
    painter.hline(
        cap.left() + 3.0..=cap.right() - 3.0,
        cap.bottom() - 1.5,
        Stroke::new(1.0_f32, colour::LINE),
    );
    match (key, text) {
        (Key::Named(_), Some(text)) => {
            painter.galley(cap.center() - text.size() / 2.0, text, INK);
        }
        (Key::Up, _) => arrow(painter, cap.center(), vec2(0.0, -1.0), 4.5, INK),
        (Key::Down, _) => arrow(painter, cap.center(), vec2(0.0, 1.0), 4.5, INK),
        (Key::Left, _) => arrow(painter, cap.center(), vec2(-1.0, 0.0), 4.5, INK),
        (Key::Right, _) => arrow(painter, cap.center(), vec2(1.0, 0.0), 4.5, INK),
        _ => {}
    }
    cap.right()
}

/// A pad's button whose left side's middle is `at`. Where it ends.
pub(crate) fn button(painter: &egui::Painter, at: Pos2, button: Button, marks: Marks) -> f32 {
    let r = MARK / 2.0;
    let round = Stroke::new(1.5_f32, EDGE);
    match button {
        Button::A | Button::B | Button::X | Button::Y => {
            let c = pos2(at.x + r, at.y);
            painter.circle_stroke(c, r - 0.75, round);
            match marks {
                Marks::Xbox => {
                    let letter = match button {
                        Button::A => "A",
                        Button::B => "B",
                        Button::X => "X",
                        _ => "Y",
                    };
                    painter.text(
                        c,
                        Align2::CENTER_CENTER,
                        letter,
                        tempo_theme::bold(14.0),
                        INK,
                    );
                }
                Marks::PlayStation => shape(painter, c, button),
            }
            at.x + MARK
        }
        Button::LeftShoulder | Button::RightShoulder => {
            let name = match (button, marks) {
                (Button::LeftShoulder, Marks::Xbox) => "LB",
                (Button::RightShoulder, Marks::Xbox) => "RB",
                (Button::LeftShoulder, Marks::PlayStation) => "L1",
                _ => "R1",
            };
            let text = painter.layout_no_wrap(name.to_owned(), tempo_theme::bold(12.0), INK);
            let bar = Rect::from_min_size(
                pos2(at.x, at.y - MARK / 2.0 + 3.0),
                vec2(text.size().x + 16.0, MARK - 6.0),
            );
            // A shoulder: rounded on its outer top corner.
            let outer = if button == Button::LeftShoulder {
                egui::CornerRadius {
                    nw: 9,
                    ne: 3,
                    sw: 3,
                    se: 3,
                }
            } else {
                egui::CornerRadius {
                    nw: 3,
                    ne: 9,
                    sw: 3,
                    se: 3,
                }
            };
            painter.rect_stroke(bar, outer, round, egui::StrokeKind::Inside);
            painter.galley(bar.center() - text.size() / 2.0, text, INK);
            bar.right()
        }
        Button::LeftTrigger | Button::RightTrigger => {
            let name = match (button, marks) {
                (Button::LeftTrigger, Marks::Xbox) => "LT",
                (Button::RightTrigger, Marks::Xbox) => "RT",
                (Button::LeftTrigger, Marks::PlayStation) => "L2",
                _ => "R2",
            };
            let text = painter.layout_no_wrap(name.to_owned(), tempo_theme::bold(12.0), INK);
            let body = Rect::from_min_size(
                pos2(at.x, at.y - MARK / 2.0),
                vec2(text.size().x + 14.0, MARK),
            );
            // A trigger: taller than a shoulder, swept on its outer top
            // corner.
            let outer = if button == Button::LeftTrigger {
                egui::CornerRadius {
                    nw: 11,
                    ne: 4,
                    sw: 4,
                    se: 4,
                }
            } else {
                egui::CornerRadius {
                    nw: 4,
                    ne: 11,
                    sw: 4,
                    se: 4,
                }
            };
            painter.rect_stroke(body, outer, round, egui::StrokeKind::Inside);
            painter.galley(
                body.center() - text.size() / 2.0 + vec2(0.0, 1.0),
                text,
                INK,
            );
            body.right()
        }
        Button::View | Button::Menu => match marks {
            Marks::Xbox => {
                let c = pos2(at.x + r, at.y);
                painter.circle_stroke(c, r - 0.75, round);
                let line = Stroke::new(1.25_f32, INK);
                if button == Button::View {
                    // Two windows, one over the other.
                    let back = Rect::from_center_size(c + vec2(1.5, -1.5), vec2(7.0, 6.0));
                    let front = Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(7.0, 6.0));
                    painter.rect_stroke(back, 1.0, line, egui::StrokeKind::Middle);
                    painter.rect_filled(front, 1.0, colour::BODY);
                    painter.rect_stroke(front, 1.0, line, egui::StrokeKind::Middle);
                } else {
                    // Three lines.
                    for dy in [-3.0, 0.0, 3.0] {
                        painter.hline(c.x - 4.0..=c.x + 4.0, c.y + dy, line);
                    }
                }
                at.x + MARK
            }
            Marks::PlayStation => {
                let name = if button == Button::View {
                    "Create"
                } else {
                    "Options"
                };
                let text = painter.layout_no_wrap(name.to_owned(), tempo_theme::bold(11.0), INK);
                let pill = Rect::from_min_size(
                    pos2(at.x, at.y - MARK / 2.0 + 3.0),
                    vec2(text.size().x + 14.0, MARK - 6.0),
                );
                painter.rect_stroke(pill, (MARK - 6.0) / 2.0, round, egui::StrokeKind::Inside);
                painter.galley(pill.center() - text.size() / 2.0, text, INK);
                pill.right()
            }
        },
        Button::UpDown | Button::LeftRight => {
            let c = pos2(at.x + r, at.y);
            let arm = MARK / 3.0;
            let lit = |vertical: bool| {
                if (button == Button::UpDown) == vertical {
                    colour::AMBER
                } else {
                    colour::LINE_STRONG
                }
            };
            // The cross's four arms around its middle, the two that move
            // this way lit.
            for (d, vertical) in [
                (vec2(0.0, -1.0), true),
                (vec2(0.0, 1.0), true),
                (vec2(-1.0, 0.0), false),
                (vec2(1.0, 0.0), false),
            ] {
                let middle = c + d * arm;
                let size = if vertical {
                    vec2(arm - 1.0, arm)
                } else {
                    vec2(arm, arm - 1.0)
                };
                painter.rect_filled(Rect::from_center_size(middle, size), 1.5, lit(vertical));
            }
            painter.rect_filled(
                Rect::from_center_size(c, vec2(arm - 1.0, arm - 1.0)),
                0.0,
                colour::LINE_STRONG,
            );
            at.x + MARK
        }
    }
}

/// A PlayStation face button's shape in its circle, around `c`.
fn shape(painter: &egui::Painter, c: Pos2, button: Button) {
    let line = Stroke::new(1.5_f32, INK);
    let s = 4.5;
    match button {
        Button::A => {
            painter.line_segment([c + vec2(-s, -s), c + vec2(s, s)], line);
            painter.line_segment([c + vec2(-s, s), c + vec2(s, -s)], line);
        }
        Button::B => {
            painter.circle_stroke(c, s, line);
        }
        Button::X => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(2.0 * s - 1.0, 2.0 * s - 1.0)),
                0.0,
                line,
                egui::StrokeKind::Middle,
            );
        }
        _ => {
            let h = s * 1.1;
            let points = vec![
                c + vec2(0.0, -h),
                c + vec2(h, h * 0.75),
                c + vec2(-h, h * 0.75),
            ];
            painter.add(Shape::closed_line(points, line));
        }
    }
}

/// A small filled triangle pointing along `d` (a unit vector) around `c`.
pub(crate) fn arrow(painter: &egui::Painter, c: Pos2, d: egui::Vec2, size: f32, fill: Color32) {
    let across = vec2(-d.y, d.x);
    let tip = c + d * size;
    let base = c - d * (size * 0.6);
    painter.add(Shape::convex_polygon(
        vec![tip, base + across * size, base - across * size],
        fill,
        Stroke::NONE,
    ));
}

/// The row the cursor is on, as the device has it: raised, with an amber
/// edge on its left for the keyboard, an amber line around it for a pad
/// (whose player looks from further off).
pub(crate) fn selected(painter: &egui::Painter, row: Rect, device: Device) {
    let radius = tempo_theme::RADIUS as f32;
    painter.rect_filled(row, radius, colour::RAISED);
    match device {
        Device::Pad(_) => {
            painter.rect_stroke(
                row,
                radius + 1.0,
                Stroke::new(2.0_f32, colour::AMBER),
                egui::StrokeKind::Inside,
            );
        }
        Device::Keys => {
            painter.rect_filled(
                Rect::from_min_size(row.min, vec2(3.0, row.height())),
                egui::CornerRadius {
                    nw: tempo_theme::RADIUS,
                    sw: tempo_theme::RADIUS,
                    ne: 0,
                    se: 0,
                },
                colour::AMBER,
            );
        }
    }
}

/// Tabs across `row`, as the launcher's, each as wide as the others: the
/// one shown on ivory, the others outlined. Each one's extent.
pub(crate) fn tabs(painter: &egui::Painter, row: Rect, names: &[(&str, bool)]) -> Vec<Rect> {
    const GAP: f32 = 6.0;
    let radius = tempo_theme::RADIUS as f32;
    let n = names.len().max(1) as f32;
    let width = (row.width() - GAP * (n - 1.0)) / n;
    names
        .iter()
        .enumerate()
        .map(|(i, &(name, shown))| {
            let tab = Rect::from_min_size(
                pos2(row.left() + i as f32 * (width + GAP), row.top()),
                vec2(width, row.height()),
            );
            if shown {
                painter.rect_filled(tab, radius, colour::IVORY);
            } else {
                painter.rect_stroke(
                    tab,
                    radius,
                    Stroke::new(1.0_f32, colour::LINE_STRONG),
                    egui::StrokeKind::Inside,
                );
            }
            painter.text(
                tab.center(),
                Align2::CENTER_CENTER,
                name,
                tempo_theme::semibold(15.0),
                if shown { colour::BLACK } else { colour::TEXT },
            );
            tab
        })
        .collect()
}

/// A tab's height, in points.
pub(crate) const TAB: f32 = 30.0;

/// A button of a row of them, as the launcher's: lit in amber when it is
/// the one chosen, outlined in amber (`aimed`) when a pad or the keys are
/// on it, else outlined. Its left side's middle at `at`; where it ends.
pub(crate) fn segment(
    painter: &egui::Painter,
    at: Pos2,
    label: &str,
    lit: bool,
    aimed: bool,
) -> f32 {
    let radius = tempo_theme::RADIUS as f32;
    let text = painter.layout_no_wrap(
        label.to_owned(),
        FontId::proportional(15.0),
        if lit || aimed {
            colour::AMBER
        } else {
            colour::TEXT
        },
    );
    let button = Rect::from_min_size(
        pos2(at.x, at.y - SEGMENT / 2.0),
        vec2(text.size().x + 18.0, SEGMENT),
    );
    if lit {
        painter.rect_filled(button, radius, colour::RAISED);
    }
    let edge = match (lit, aimed) {
        (_, true) => Stroke::new(2.0_f32, colour::AMBER),
        (true, false) => Stroke::new(1.0_f32, colour::AMBER),
        (false, false) => Stroke::new(1.0_f32, colour::LINE_STRONG),
    };
    painter.rect_stroke(button, radius, edge, egui::StrokeKind::Inside);
    painter.galley(button.center() - text.size() / 2.0, text, Color32::WHITE);
    button.right()
}

/// A segment's height, in points.
pub(crate) const SEGMENT: f32 = 28.0;
