//! System: what a player visits once in a while, in tabs. The shaders and
//! their caches (`super::shaders`), the vendors' runtimes
//! (`super::components`), this computer against what the layer needs
//! (`crate::system`), where tempo keeps its files (`super::folders`), tempo's updates
//! (`super::updates`), the launcher itself (its version, the desktop shortcut), and, where the
//! folder of replacement shaders holds any, the switch that turns them on
//! (`tempo_core::replacements`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::RichText;
use tempo_core::replacements;
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::pages::{caption, card, dim, switch, tabs, title};

/// A tab of the page.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Shaders,
    Components,
    Computer,
    Folders,
    Updates,
    About,
    /// Shown only where the folder of replacement shaders holds any.
    Developer,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Shaders => tr("common.shaders"),
            Tab::Components => tr("launcher.system.components"),
            Tab::Computer => tr("launcher.system.this_computer"),
            Tab::Folders => tr("launcher.system.folders"),
            Tab::Updates => tr("common.updates"),
            Tab::About => tr("launcher.system.about"),
            Tab::Developer => tr("launcher.system.developer"),
        }
    }
}

#[derive(Default)]
pub struct SystemPage {
    /// `tempo nv-profile` run as administrator, while it runs
    /// (`crate::system::set_shader_heap`).
    shader_heap: Option<Arc<OnceLock<Result<(), String>>>>,
    /// Why the last one did not set the heap.
    shader_heap_failed: Option<String>,
    /// The replacement shaders' folder, found when the page is first shown.
    replacements: Option<Replacements>,
}

/// The replacement shaders' folder as `tempo.exe` finds it, and what it holds.
struct Replacements {
    /// The folder, if there is one.
    folder: Option<PathBuf>,
    /// Its replacements: the `.dxil` files.
    count: usize,
    /// Why the last turning on or off failed.
    failed: Option<String>,
}

impl Replacements {
    /// The folder for `tempo.exe` in `dir`.
    fn find(dir: &Path) -> Replacements {
        let folder = replacements::folder(dir).ok();
        let count = folder.as_ref().map_or(0, |f| {
            std::fs::read_dir(f).map_or(0, |entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "dxil"))
                    .count()
            })
        });
        Replacements {
            folder,
            count,
            failed: None,
        }
    }
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    title(ui, tr("common.system"), "");
    let dir = app.tempo.parent().unwrap_or(Path::new(".")).to_owned();
    let held = app
        .system_page
        .replacements
        .get_or_insert_with(|| Replacements::find(&dir))
        .count;
    let mut shown = vec![
        Tab::Shaders,
        Tab::Components,
        Tab::Computer,
        Tab::Folders,
        Tab::Updates,
        Tab::About,
    ];
    if held > 0 {
        shown.push(Tab::Developer);
    }
    let labels: Vec<&str> = shown.iter().map(|t| t.label()).collect();
    let mut at = shown.iter().position(|t| *t == app.system_tab).unwrap_or(0);
    let marked = shown.iter().position(|t| *t == Tab::Components);
    let marked = marked.filter(|_| !app.components.asking().is_empty());
    tabs(ui, &mut at, &labels, marked);
    app.system_tab = shown[at.min(shown.len() - 1)];
    ui.add_space(12.0);
    // Each under an id of its own, as the launcher's pages are.
    ui.push_id(app.system_tab, |ui| match app.system_tab {
        Tab::Shaders => super::shaders::ui(app, ui),
        Tab::Components => super::components::ui(app, ui),
        Tab::Computer => scrolled(ui, |ui| {
            card(ui, |ui| computer(app, ui, &ctx, false));
        }),
        Tab::Folders => scrolled(ui, |ui| super::folders::ui(app, ui)),
        Tab::Updates => scrolled(ui, |ui| super::updates::ui(app, ui)),
        Tab::About => scrolled(ui, |ui| about(app, ui)),
        Tab::Developer => scrolled(ui, |ui| card(ui, |ui| replacement_shaders(app, ui))),
    });
}

fn scrolled(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, add);
}

/// Whether the check of this computer found what blocks a run or lessens it,
/// or could not be made: what the Play page shows of it.
pub fn has_problems(app: &App) -> bool {
    use crate::system::Weight;
    match app.system.as_ref().and_then(|answer| answer.get()) {
        None => false,
        Some(Err(_)) => true,
        Some(Ok(system)) => system
            .findings()
            .iter()
            .any(|(weight, _)| *weight != Weight::Notes),
    }
}

/// This computer against what the layer needs (`crate::system`): its card,
/// its processor and every finding; with `problems`, only what blocks a run
/// or lessens it.
pub fn computer(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, problems: bool) {
    use crate::system::Weight;
    caption(ui, tr("launcher.system.this_computer"));
    ui.add_space(8.0);
    let Some(answer) = app.system.as_ref() else {
        return;
    };
    let system = match answer.get() {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("common.checking"));
            });
            return;
        }
        Some(Err(why)) => {
            ui.colored_label(colour::AMBER, trf("common.not_checked", &[why]));
            return;
        }
        Some(Ok(system)) => system,
    };
    if !problems {
        let facts = [
            (tr("launcher.system.graphics_card"), system.card()),
            (tr("launcher.system.processor"), system.processor()),
        ];
        for (label, value) in facts {
            ui.label(RichText::new(label).size(12.5).color(colour::DIM));
            ui.label(RichText::new(value).color(colour::IVORY));
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
    }
    let findings: Vec<(Weight, String)> = system
        .findings()
        .into_iter()
        .filter(|(weight, _)| !problems || *weight != Weight::Notes)
        .collect();
    let small = system.shader_heap_small();
    if findings.is_empty() {
        ui.colored_label(
            colour::OK,
            tr("launcher.system.everything_tempo_needs_is_here"),
        );
    }
    for (weight, text) in findings {
        let tone = match weight {
            Weight::Blocks => colour::ERROR,
            Weight::Warns => colour::AMBER,
            Weight::Notes => colour::DIM,
        };
        ui.add(egui::Label::new(RichText::new(text).color(tone)).wrap());
    }
    if small || app.system_page.shader_heap.is_some() {
        shader_heap(app, ui, ctx);
    }
}

/// The button that raises NVIDIA's heap for shaders in the driver's
/// profile for `tempo.exe` (`crate::system::set_shader_heap`), and what
/// came of it: once set, `tempo check` is asked again.
fn shader_heap(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let page = &mut app.system_page;
    let done = page.shader_heap.as_ref().and_then(|d| d.get()).cloned();
    if let Some(done) = done {
        page.shader_heap = None;
        match done {
            Ok(()) => app.system = None,
            Err(why) => page.shader_heap_failed = Some(why),
        }
    }
    ui.horizontal_wrapped(|ui| {
        if page.shader_heap.is_some() {
            ui.spinner();
            ui.weak(tr("launcher.system.setting_the_shader_heap"));
        } else if ui
            .button(tr("launcher.system.set_shader_heap"))
            .on_hover_text(tr("launcher.system.runs_tempo_nv_profile_as_administrator"))
            .clicked()
        {
            page.shader_heap_failed = None;
            page.shader_heap = Some(crate::system::set_shader_heap(&app.tempo, ctx));
        }
    });
    if let Some(why) = &page.shader_heap_failed {
        ui.colored_label(colour::AMBER, why);
    }
}

/// The launcher itself: its version and licence, and the desktop shortcut.
fn about(app: &mut App, ui: &mut egui::Ui) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let (mark, _) = ui.allocate_exact_size(egui::vec2(26.0, 31.0), egui::Sense::hover());
            tempo_theme::mark(ui.painter(), mark);
            ui.add_space(6.0);
            ui.label(
                RichText::new("tempo")
                    .font(tempo_theme::bold(26.0))
                    .color(colour::IVORY),
            );
            ui.label(RichText::new(crate::VERSION).color(colour::TEXT));
        });
        ui.add_space(6.0);
        dim(ui, tr("launcher.system.a_compatibility_layer_it_runs_the"));
        ui.add_space(4.0);
        dim(
            ui,
            tr("launcher.system.free_software_under_the_gnu_general"),
        );
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("common.open_its_folder")).clicked()
                && let Some(dir) = app.tempo.parent()
            {
                crate::open_folder(dir);
            }
            ui.hyperlink_to(
                "github.com/sethwololo/tempo",
                "https://github.com/sethwololo/tempo",
            );
        });
    });
    ui.add_space(16.0);
    card(ui, |ui| {
        caption(ui, tr("launcher.system.desktop_shortcut"));
        ui.add_space(8.0);
        shortcut(app, ui);
    });
    ui.add_space(16.0);
    card(ui, |ui| {
        caption(ui, tr("launcher.system.first_steps"));
        ui.add_space(4.0);
        dim(ui, tr("launcher.system.first_steps_about"));
        ui.add_space(8.0);
        if ui.button(tr("launcher.system.first_steps_again")).clicked() {
            super::welcome::again(app);
        }
    });
}

/// The button that puts a shortcut to the launcher on the desktop
/// (`crate::shortcut`), or makes it again where one is.
fn shortcut(app: &mut App, ui: &mut egui::Ui) {
    let there = crate::shortcut::exists();
    ui.horizontal_wrapped(|ui| {
        let label = if there {
            tr("launcher.system.make_the_desktop_shortcut_again")
        } else {
            tr("launcher.system.add_a_shortcut_to_the_desktop")
        };
        if ui.button(label).clicked() {
            let made = std::env::current_exe()
                .map_err(|e| format!("the launcher's own path: {e}"))
                .and_then(|exe| crate::shortcut::create(&exe));
            if let Err(e) = made {
                app.note = Some(trf("launcher.system.desktop_shortcut_not_made", &[&e]));
            }
        }
        if there {
            ui.label(RichText::new(tr("launcher.system.on_the_desktop")).color(colour::DIM));
        }
    });
}

/// Whether tempo uses the replacement shaders: a switch that writes or
/// removes the folder's `.enable` file, off by default, and the folder under
/// it.
fn replacement_shaders(app: &mut App, ui: &mut egui::Ui) {
    let Some(found) = app.system_page.replacements.as_mut() else {
        return;
    };
    let Some(folder) = found.folder.clone() else {
        return;
    };
    caption(ui, tr("launcher.system.replacement_shaders"));
    ui.add_space(4.0);
    dim(ui, tr("launcher.system.shaders_of_our_own_in_place"));
    ui.add_space(10.0);
    let mut on = replacements::enabled(&folder);
    ui.horizontal_wrapped(|ui| {
        let label = tr("launcher.system.replacement_shaders");
        if switch(ui, &mut on, false, label) {
            found.failed = replacements::set_enabled(&folder, on)
                .err()
                .map(|e| format!("{}: {e}", folder.join(replacements::ENABLE).display()));
        }
        ui.add_space(8.0);
        let held = trf(
            "launcher.system.replacements_in_the_folder",
            &[&found.count],
        );
        ui.label(RichText::new(held).color(colour::TEXT));
    });
    if let Some(why) = &found.failed {
        ui.colored_label(colour::ERROR, why);
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(folder.display().to_string())
                .monospace()
                .color(colour::DIM),
        );
        if ui.small_button(tr("common.open_its_folder")).clicked() {
            crate::open_folder(&folder);
        }
    });
}
