//! tempo's look, one for the launcher and for the panels the layer draws
//! over the game: three colours (black, ivory and amber) and the shades
//! between them, Work Sans for text and Nordwand Mono for figures and
//! code, corners rounded by three points, and the mark (a metronome,
//! `assets/tempo-logo.svg`), drawn with egui's shapes.
//!
//! The easter egg ([`easter_egg`]) is an animation shown while shaders are
//! being made, by the launcher and over the game, when the launcher's
//! toggle asks for it.
//!
//! The fonts are in `fonts/`, each with its licence (SIL Open Font
//! License 1.1). Behind them, for the characters they lack, are Windows'
//! own fonts for the scripts of the languages the texts are written in
//! ([`text`]: Cyrillic, Chinese, Japanese), read from Windows' folder and
//! not shipped, and then egui's.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect};
use egui::{Shape, Stroke, TextStyle, vec2};

/// The colours. The first three are the look's; the rest are shades
/// between black and ivory, and the colours of states.
pub mod easter_egg;
pub mod text;

pub mod colour {
    use egui::Color32;

    /// The background of what is drawn over the game, and the darkest.
    pub const BLACK: Color32 = Color32::from_rgb(0x08, 0x08, 0x08);
    /// Headings, values chosen, and text that matters most.
    pub const IVORY: Color32 = Color32::from_rgb(0xF3, 0xE8, 0xD0);
    /// The one accent: what to press, the value under the cursor, warnings.
    pub const AMBER: Color32 = Color32::from_rgb(0xEF, 0xB5, 0x20);

    /// The launcher's body, under its cards.
    pub const BODY: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x0C);
    /// A card, a title band.
    pub const SURFACE: Color32 = Color32::from_rgb(0x14, 0x13, 0x11);
    /// A chip, a button, the row under the cursor.
    pub const RAISED: Color32 = Color32::from_rgb(0x22, 0x20, 0x1C);
    /// Lines around cards and between parts.
    pub const LINE: Color32 = Color32::from_rgb(0x2B, 0x28, 0x23);
    /// Lines around what can be pressed.
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x3A, 0x36, 0x2F);
    /// Body text.
    pub const TEXT: Color32 = Color32::from_rgb(0xCF, 0xC5, 0xAE);
    /// What is said in passing: hints, paths, labels of values.
    pub const DIM: Color32 = Color32::from_rgb(0xA9, 0x9F, 0x8A);

    /// All is well; takes effect at once.
    pub const OK: Color32 = Color32::from_rgb(0x8F, 0xCB, 0x8A);
    /// Something is wrong.
    pub const ERROR: Color32 = Color32::from_rgb(0xE8, 0x73, 0x5A);
    /// Set elsewhere, or past what it should be.
    pub const ORANGE: Color32 = Color32::from_rgb(0xE8, 0x93, 0x4A);
    /// Takes effect later.
    pub const SAND: Color32 = Color32::from_rgb(0xD9, 0xC0, 0x8F);
}

/// Corners, in points.
pub const RADIUS: u8 = 3;

/// The mark on the launcher's body colour, 256 pixels square: the window's
/// icon (`assets/make-icons.py` draws it, and `assets/tempo.ico` for the
/// executable).
pub const ICON_PNG: &[u8] = include_bytes!("../assets/tempo-256.png");

/// The families besides egui's two: Work Sans at weights 600 and 700.
pub const SEMIBOLD: &str = "semibold";
pub const BOLD: &str = "bold";

/// Work Sans at weight 600, `size` points.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Work Sans at weight 700, `size` points.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

/// egui's fonts with ours in front: Work Sans for the proportional family
/// and the two named ones, Nordwand Mono for the monospaced; between ours
/// and egui's, Windows' fonts for the scripts ours lack, by the language in
/// use ([`text::language`]): made again when the language changes.
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let ours: [(&str, &'static [u8]); 4] = [
        (
            "WorkSans-Regular",
            include_bytes!("../fonts/WorkSans-Regular.ttf"),
        ),
        (
            "WorkSans-SemiBold",
            include_bytes!("../fonts/WorkSans-SemiBold.ttf"),
        ),
        (
            "WorkSans-Bold",
            include_bytes!("../fonts/WorkSans-Bold.ttf"),
        ),
        (
            "NordwandMono-Regular",
            include_bytes!("../fonts/NordwandMono-Regular.ttf"),
        ),
    ];
    for (name, bytes) in ours {
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
    }
    let proportional = fonts.families[&FontFamily::Proportional].clone();
    let mut monospace = fonts.families[&FontFamily::Monospace].clone();
    // Windows' fonts, where they are there: Segoe UI at each weight, then the Chinese and
    // Japanese characters (at the heavy weight too in those two languages). A collection's
    // second face is its UI one (Yu Gothic UI, Microsoft YaHei UI), whose lines are as high
    // as Segoe UI's; Yu Gothic's own are half as high again, and its text stands above ours.
    // egui centres a font's line in the first font's, which leaves these fonts' baselines
    // below Work Sans's by the part of the size `raise` holds (from the ascent, descent and
    // line gap of each: Work Sans 0.930, -0.243, 0; Segoe UI and Yu Gothic UI 1.079, -0.251,
    // 0; Microsoft YaHei UI 1.016, -0.254, 0), so each is raised by it.
    let raise = |file: &str| {
        if file.starts_with("msyh") {
            0.037
        } else {
            0.071
        }
    };
    let (cjk, cjk_bold): (&[&str], &[&str]) = match text::language() {
        text::Language::Ja => (&["YuGothM.ttc", "msyh.ttc"], &["YuGothB.ttc"]),
        text::Language::ZhCn => (&["msyh.ttc"], &["msyhbd.ttc"]),
        _ => (&["msyh.ttc"], &[]),
    };
    let mut system = |files: &[&str]| -> Vec<String> {
        files
            .iter()
            .filter(|file| {
                fonts.font_data.contains_key(**file)
                    || system_font(file).is_some_and(|bytes| {
                        let mut data = FontData::from_owned(bytes);
                        data.index = u32::from(file.ends_with(".ttc"));
                        data.tweak.y_offset_factor = -raise(file);
                        fonts.font_data.insert((**file).to_owned(), data.into());
                        true
                    })
            })
            .map(|file| (*file).to_owned())
            .collect()
    };
    let cjk = system(cjk);
    let cjk_bold = [system(cjk_bold), cjk.clone()].concat();
    let regular = [system(&["segoeui.ttf"]), cjk.clone()].concat();
    let semibold = [system(&["seguisb.ttf"]), cjk_bold.clone()].concat();
    let bold = [system(&["segoeuib.ttf"]), cjk_bold].concat();
    let with = |first: &str, system: &[String], behind: &[String]| {
        std::iter::once(first.to_owned())
            .chain(system.iter().cloned())
            .chain(behind.iter().cloned())
            .collect::<Vec<_>>()
    };
    fonts.families.insert(
        FontFamily::Proportional,
        with("WorkSans-Regular", &regular, &proportional),
    );
    fonts.families.insert(
        FontFamily::Name(SEMIBOLD.into()),
        with("WorkSans-SemiBold", &semibold, &proportional),
    );
    fonts.families.insert(
        FontFamily::Name(BOLD.into()),
        with("WorkSans-Bold", &bold, &proportional),
    );
    // A path's characters, in the log and beside a folder's button.
    monospace.extend(cjk);
    fonts.families.insert(
        FontFamily::Monospace,
        with("NordwandMono-Regular", &[], &monospace),
    );
    fonts
}

/// The bytes of `file` in Windows' folder of fonts, if it is there.
fn system_font(file: &str) -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"))?;
    std::fs::read(std::path::Path::new(&windows).join("Fonts").join(file)).ok()
}

/// The launcher's look: the fonts, their sizes, and egui's visuals in the
/// look's colours, dark whatever the system's theme.
pub fn install(ctx: &egui::Context) {
    use colour::*;
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::proportional(14.5)),
            (TextStyle::Heading, bold(22.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        let corner = CornerRadius::same(RADIUS);
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.weak_text_color = Some(DIM);
        v.hyperlink_color = AMBER;
        v.faint_bg_color = SURFACE;
        v.extreme_bg_color = BLACK;
        v.text_edit_bg_color = Some(BLACK);
        v.code_bg_color = RAISED;
        v.warn_fg_color = AMBER;
        v.error_fg_color = ERROR;
        v.window_corner_radius = corner;
        v.menu_corner_radius = corner;
        v.window_fill = SURFACE;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.panel_fill = BODY;
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0xEF, 0xB5, 0x20, 72);
        v.selection.stroke = Stroke::new(1.0_f32, IVORY);
        v.text_cursor.stroke = Stroke::new(2.0_f32, AMBER);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SURFACE;
        w.noninteractive.weak_bg_fill = SURFACE;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.inactive.bg_fill = RAISED;
        w.inactive.weak_bg_fill = RAISED;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, LINE_STRONG);
        w.inactive.fg_stroke = Stroke::new(1.0_f32, IVORY);
        w.hovered.bg_fill = LINE;
        w.hovered.weak_bg_fill = LINE;
        w.hovered.bg_stroke = Stroke::new(1.0_f32, DIM);
        w.hovered.fg_stroke = Stroke::new(1.5_f32, IVORY);
        w.active.bg_fill = LINE_STRONG;
        w.active.weak_bg_fill = LINE_STRONG;
        w.active.bg_stroke = Stroke::new(1.0_f32, AMBER);
        w.active.fg_stroke = Stroke::new(2.0_f32, IVORY);
        w.open = w.inactive;
        for each in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            each.corner_radius = corner;
            each.expansion = 0.0;
        }
        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 6.0);
        s.button_padding = vec2(10.0, 5.0);
        s.interact_size.y = 24.0;
    });
}

/// The part of the mark's drawing that is shown, in its own units: the
/// metronome without the empty square around it.
const MARK_VIEW: Rect = Rect {
    min: Pos2::new(38.0, 28.0),
    max: Pos2::new(162.0, 172.0),
};

/// Draws the mark as large as fits in `rect`, in the middle of it. Its
/// lines thicken as it shrinks, so that they stay seen at a few points
/// high (at 22 points or less they are twice and more as thick as drawn).
pub fn mark(painter: &egui::Painter, rect: Rect) {
    painter.extend(mark_shapes(rect));
}

fn mark_shapes(rect: Rect) -> Vec<Shape> {
    let scale = (rect.width() / MARK_VIEW.width()).min(rect.height() / MARK_VIEW.height());
    let origin = rect.center() - MARK_VIEW.size() * scale / 2.0;
    let at = |x: f32, y: f32| origin + (Pos2::new(x, y) - MARK_VIEW.min) * scale;
    // From the widths drawn (at 96 points high or more) to the small ones
    // (22 points or less).
    let high = MARK_VIEW.height() * scale;
    let t = ((96.0 - high) / (96.0 - 22.0)).clamp(0.0, 1.0);
    let width = |large: f32, small: f32| (large + (small - large) * t) * scale;
    let body = vec![
        at(46.0, 165.0),
        at(86.0, 35.0),
        at(114.0, 35.0),
        at(154.0, 165.0),
    ];
    vec![
        Shape::closed_line(body, Stroke::new(width(4.0, 9.0), colour::IVORY)),
        Shape::line_segment(
            [at(100.0, 46.0), at(100.0, 131.0)],
            Stroke::new(width(1.5, 4.0), colour::IVORY),
        ),
        Shape::line_segment(
            [at(100.0, 135.0), at(137.0, 39.0)],
            Stroke::new(width(5.0, 10.0), colour::AMBER),
        ),
        Shape::circle_filled(at(100.0, 135.0), 7.0 * scale, colour::AMBER),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_family_starts_with_ours_and_keeps_egui_s_behind() {
        let fonts = fonts();
        for (family, first) in [
            (FontFamily::Proportional, "WorkSans-Regular"),
            (FontFamily::Name(SEMIBOLD.into()), "WorkSans-SemiBold"),
            (FontFamily::Name(BOLD.into()), "WorkSans-Bold"),
            (FontFamily::Monospace, "NordwandMono-Regular"),
        ] {
            let list = &fonts.families[&family];
            assert_eq!(list[0], first, "{family:?}");
            assert!(list.len() > 1, "{family:?} has no fallback");
            assert!(list.iter().all(|f| fonts.font_data.contains_key(f)));
        }
    }

    #[test]
    fn the_mark_stands_in_the_middle_of_its_rect_at_its_height() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(40.0, 22.0));
        let drawn = mark_shapes(rect)
            .iter()
            .map(Shape::visual_bounding_rect)
            .fold(Rect::NOTHING, |a, b| a.union(b));
        // The lines' half widths stand past the drawing's own edges.
        assert!(rect.expand(1.5).contains_rect(drawn), "{drawn:?}");
        assert!(
            (drawn.center().x - rect.center().x).abs() < 0.5,
            "{drawn:?}"
        );
        assert!(drawn.height() > 20.0, "{drawn:?}");
    }
}
