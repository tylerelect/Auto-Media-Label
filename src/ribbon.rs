use eframe::egui;

const MENUS: [(&str, &str, &[u8]); 8] = [
    (
        "System Diagnostics",
        "Diagnostics",
        include_bytes!("../assets/lucide/activity.png"),
    ),
    (
        "Media Library",
        "Media Library",
        include_bytes!("../assets/lucide/layout-grid.png"),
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
        "Activity & Logs",
        "Activity & Logs",
        include_bytes!("../assets/lucide/list-filter.png"),
    ),
    (
        "Classification Review",
        "Review",
        include_bytes!("../assets/lucide/list-checks.png"),
    ),
    (
        "PhotoPrism Integration",
        "PhotoPrism",
        include_bytes!("../assets/lucide/network.png"),
    ),
    (
        "Stages",
        "Stages",
        include_bytes!("../assets/lucide/layers.png"),
    ),
];

pub fn navigation(ui: &mut egui::Ui, current: &mut usize) {
    let cache_key = egui::Id::new("lucide-ribbon-icons");
    let icons = ui
        .ctx()
        .data(|data| data.get_temp::<Vec<egui::TextureHandle>>(cache_key))
        .unwrap_or_else(|| {
            let icons: Vec<_> = MENUS
                .iter()
                .map(|(name, _, bytes)| {
                    let pixels =
                        image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                            .expect("embedded Lucide icon must decode")
                            .into_rgba8();
                    let white_mask: Vec<_> = pixels
                        .pixels()
                        .flat_map(|pixel| [255, 255, 255, pixel.0[3]])
                        .collect();
                    let icon = egui::ColorImage::from_rgba_unmultiplied(
                        [pixels.width() as usize, pixels.height() as usize],
                        &white_mask,
                    );
                    ui.ctx()
                        .load_texture(*name, icon, egui::TextureOptions::LINEAR)
                })
                .collect();
            ui.ctx()
                .data_mut(|data| data.insert_temp(cache_key, icons.clone()));
            icons
        });
    ui.horizontal_wrapped(|ui| {
        for (index, ((name, caption, _), icon)) in MENUS.iter().zip(&icons).enumerate() {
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
