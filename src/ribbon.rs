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

fn texture(ui: &egui::Ui, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let key = egui::Id::new(("lucide", name));
    if let Some(icon) = ui.ctx().data(|data| data.get_temp(key)) {
        return icon;
    }
    let pixels = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("embedded Lucide icon must decode")
        .into_rgba8();
    let mask: Vec<_> = pixels
        .pixels()
        .flat_map(|pixel| [255, 255, 255, pixel.0[3]])
        .collect();
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        &mask,
    );
    let icon = ui
        .ctx()
        .load_texture(name, image, egui::TextureOptions::LINEAR);
    ui.ctx()
        .data_mut(|data| data.insert_temp(key, icon.clone()));
    icon
}

pub fn appearance_toggle(ui: &mut egui::Ui) {
    let icon = texture(
        ui,
        "Appearance",
        include_bytes!("../assets/lucide/moon.png"),
    );
    let image =
        egui::Image::new((icon.id(), egui::Vec2::splat(16.))).tint(ui.visuals().text_color());
    let dark = ui.visuals().dark_mode;
    let label = if dark { "Dark mode" } else { "Light mode" };
    if ui
        .add(egui::Button::image_and_text(image, label).selected(dark))
        .clicked()
    {
        ui.ctx().set_visuals(if dark {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        });
    }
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
    let width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, ui.visuals().text_color())
        .size()
        .x
        + 30.;
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(width.max(106.), 56.), egui::Sense::click());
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
    let tint = if saved {
        ui.visuals().weak_text_color()
    } else {
        style.text_color()
    };
    let center = rect.center_top() + egui::vec2(0., 17.);
    ui.painter().image(
        icon.id(),
        egui::Rect::from_center_size(center, egui::Vec2::splat(22.)),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        tint,
    );
    let font = egui::TextStyle::Button.resolve(ui.style());
    let caption = ui.painter().layout_no_wrap(label.to_owned(), font, tint);
    let start = rect.center().x - (caption.size().x + 18.) / 2.;
    let line_y = rect.bottom() - 13.;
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
    if stage == Stage::Ocr {
        response.on_hover_text("Apple Vision OCR at the configured sampling interval. Direct WebDAV streaming requires a strong ETag and byte ranges.");
    } else if stage == Stage::Vision {
        response.on_hover_text("Analyze a small selection of frames for objects and text; optional local vision model.");
    }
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
