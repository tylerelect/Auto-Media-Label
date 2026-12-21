//! Shared egui stage and navigation controls. Presentation controls change selection, not media or artifacts.

use eframe::egui;

const MENUS: [(&str, &str, &[u8]); 8] = [
    (
        "System Diagnostics",
        "Diagnostics",
        include_bytes!("../assets/lucide/activity.png"),
    ),
    (
        "Whisper Configuration",
        "Whisper",
        include_bytes!("../assets/lucide/audio-lines.png"),
    ),
    (
        "Application Settings",
        "Settings",
        include_bytes!("../assets/lucide/sliders-vertical.png"),
    ),
    (
        "PhotoPrism Integration",
        "PhotoPrism",
        include_bytes!("../assets/lucide/network.png"),
    ),
    (
        "Storage",
        "Storage",
        include_bytes!("../assets/lucide/layers.png"),
    ),
    (
        "Qwen",
        "Qwen",
        include_bytes!("../assets/lucide/scan-eye.png"),
    ),
    (
        "OCR",
        "OCR",
        include_bytes!("../assets/lucide/captions.png"),
    ),
    (
        "Thermal & GPU",
        "Thermal & GPU",
        include_bytes!("../assets/lucide/activity.png"),
    ),
];

use crate::ui::icons::texture;

pub fn appearance_toggle(ui: &mut egui::Ui) {
    let mut preference = ui.ctx().options(|options| options.theme_preference);
    let label = match preference {
        egui::ThemePreference::System => "System",
        egui::ThemePreference::Light => "Light",
        egui::ThemePreference::Dark => "Dark",
    };
    egui::ComboBox::from_id_salt("appearance")
        .selected_text(format!("Appearance: {label}"))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut preference, egui::ThemePreference::System, "System");
            ui.selectable_value(&mut preference, egui::ThemePreference::Light, "Light");
            ui.selectable_value(&mut preference, egui::ThemePreference::Dark, "Dark");
        });
    ui.ctx().set_theme(preference);
}

pub fn stages_tab(ui: &mut egui::Ui, selected: bool) -> egui::Response {
    let icon = texture(
        ui,
        "Media Library",
        include_bytes!("../assets/lucide/layout-grid.png"),
    );
    let image =
        egui::Image::new((icon.id(), egui::Vec2::splat(16.))).tint(ui.visuals().text_color());
    ui.add(egui::Button::image_and_text(image, "Stages").selected(selected))
}

pub fn stage_checkbox(
    ui: &mut egui::Ui,
    stage: crate::pipeline::Stage,
    label: &str,
    checked: &mut bool,
) {
    stage_checkbox_saved(ui, stage, label, checked, false);
}

pub fn stage_checkbox_saved(
    ui: &mut egui::Ui,
    stage: crate::pipeline::Stage,
    label: &str,
    checked: &mut bool,
    saved: bool,
) {
    use crate::pipeline::Stage;
    let bytes: &[u8] = match stage {
        Stage::Audio => include_bytes!("../assets/lucide/audio-lines.png"),
        Stage::Transcript => include_bytes!("../assets/lucide/captions.png"),
        Stage::Vision => include_bytes!("../assets/lucide/scan-eye.png"),
        Stage::Ocr => include_bytes!("../assets/lucide/captions.png"),
        Stage::Classification => include_bytes!("../assets/lucide/tags.png"),
    };
    let icon = texture(ui, label, bytes);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let caption_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, ui.visuals().text_color())
        .size()
        .x;
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(caption_width + 56., 30.), egui::Sense::click());
    if ui.is_enabled()
        && (response.clicked()
            || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Space))))
    {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *checked, label)
    });
    let style = ui.style().interact_selectable(&response, *checked);
    ui.painter().rect(
        rect,
        style.corner_radius,
        style.weak_bg_fill,
        style.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let tint = style.text_color();
    let center = egui::pos2(rect.left() + 14., rect.center().y);
    ui.painter().image(
        icon.id(),
        egui::Rect::from_center_size(center, egui::Vec2::splat(18.)),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        tint,
    );
    let font = egui::TextStyle::Button.resolve(ui.style());
    let caption = ui.painter().layout_no_wrap(label.to_owned(), font, tint);
    let start = rect.left() + 29.;
    let line_y = rect.center().y;
    let check =
        egui::Rect::from_center_size(egui::pos2(start + 7., line_y), egui::Vec2::splat(13.));
    ui.painter().rect_stroke(
        check,
        2.,
        egui::Stroke::new(1.0_f32, tint),
        egui::StrokeKind::Inside,
    );
    if *checked {
        ui.painter().add(egui::Shape::line(
            vec![
                check.center() + egui::vec2(-4., 0.),
                check.center() + egui::vec2(-1., 3.),
                check.center() + egui::vec2(4., -3.),
            ],
            egui::Stroke::new(1.6_f32, tint),
        ));
    }
    ui.painter().galley(
        egui::pos2(start + 18., line_y - caption.size().y / 2.),
        caption,
        tint,
    );
    if saved {
        let badge = center + egui::vec2(8., 8.);
        let radius = 6.;
        let fill = if ui.visuals().dark_mode {
            egui::Color32::from_rgb(30, 110, 65)
        } else {
            egui::Color32::from_rgb(15, 100, 53)
        };
        ui.painter().circle_filled(badge, radius, fill);
        ui.painter().add(egui::Shape::line(
            vec![
                badge + egui::vec2(-3., 0.),
                badge + egui::vec2(-1., 2.),
                badge + egui::vec2(3., -2.),
            ],
            egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
        ));
    }
    let detail = match stage {
        Stage::Ocr => "Apple Vision OCR at the configured sampling interval. Direct WebDAV streaming requires a strong ETag and byte ranges.",
        Stage::Vision => "Analyze a small selection of frames for objects and text; optional local vision model.",
        Stage::Audio => "Extract or reuse WAV audio.",
        Stage::Transcript => "Transcribe speech with Whisper.",
        Stage::Classification => "Classify available media evidence.",
    };
    response.on_hover_text(if saved {
        format!("Saved or not applicable for all targets. {detail}")
    } else {
        detail.to_owned()
    });
}

pub fn navigation(ui: &mut egui::Ui, current: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        for index in [2, 4, 1, 5, 6, 7, 3, 0] {
            let (name, caption, bytes) = &MENUS[index];
            let icon = texture(ui, name, bytes);
            let selected = *current == index;
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(92.0, 58.0), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, *name)
            });
            let visuals = ui.style().interact_selectable(&response, selected);
            if selected || response.hovered() || response.highlighted() || response.has_focus() {
                ui.painter().rect(
                    rect,
                    visuals.corner_radius,
                    visuals.weak_bg_fill,
                    visuals.bg_stroke,
                    egui::StrokeKind::Inside,
                );
            }
            let tint = visuals.text_color();
            ui.painter().image(
                icon.id(),
                egui::Rect::from_center_size(
                    egui::pos2(rect.center().x, rect.top() + 19.0),
                    egui::Vec2::splat(24.0),
                ),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                tint,
            );
            ui.painter().text(
                egui::pos2(rect.center().x, rect.top() + 43.0),
                egui::Align2::CENTER_CENTER,
                *caption,
                egui::TextStyle::Button.resolve(ui.style()),
                tint,
            );
            if response.on_hover_text(*name).clicked() {
                *current = index;
            }
        }
    });
}

pub fn refresh(ui: &mut egui::Ui, enabled: bool, label: &str) -> egui::Response {
    let icon = texture(
        ui,
        "Refresh",
        include_bytes!("../assets/lucide/refresh-cw.png"),
    );
    let image =
        egui::Image::new((icon.id(), egui::Vec2::splat(16.))).tint(ui.visuals().text_color());
    ui.add_enabled(enabled, egui::Button::image_and_text(image, label))
}
