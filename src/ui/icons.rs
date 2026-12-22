//! Cached, theme-tinted bundled Lucide icons.
use eframe::egui;

pub fn texture(ui: &egui::Ui, name: &str, bytes: &[u8]) -> egui::TextureHandle {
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

use super::commands::Command;

pub fn command_image(ui: &egui::Ui, command: Command) -> egui::Image<'static> {
    use Command::*;
    let (name, bytes): (&str, &[u8]) = match command {
        Library | Overview => (
            "layout-grid",
            include_bytes!("../../assets/lucide/layout-grid.png"),
        ),
        Processing | RunSelected | RunAll | Retry | Pause | Cancel => (
            "list-checks",
            include_bytes!("../../assets/lucide/list-checks.png"),
        ),
        Review | Timeline | Search => ("tags", include_bytes!("../../assets/lucide/tags.png")),
        Examples => (
            "scan-eye",
            include_bytes!("../../assets/lucide/scan-eye.png"),
        ),
        Ocr => (
            "captions",
            include_bytes!("../../assets/lucide/captions.png"),
        ),
        Whisper => (
            "audio-lines",
            include_bytes!("../../assets/lucide/audio-lines.png"),
        ),
        Settings => (
            "sliders-vertical",
            include_bytes!("../../assets/lucide/sliders-vertical.png"),
        ),
        Storage | ChooseSource | ChooseOutput => {
            ("layers", include_bytes!("../../assets/lucide/layers.png"))
        }
        Qwen => (
            "scan-eye",
            include_bytes!("../../assets/lucide/scan-eye.png"),
        ),
        Thermal | Diagnostics | RunDiagnostics => (
            "activity",
            include_bytes!("../../assets/lucide/activity.png"),
        ),
        PhotoPrism => ("network", include_bytes!("../../assets/lucide/network.png")),
        RefreshLibrary | RefreshResults => (
            "refresh-cw",
            include_bytes!("../../assets/lucide/refresh-cw.png"),
        ),
    };
    let icon = texture(ui, name, bytes);
    egui::Image::new((icon.id(), egui::Vec2::splat(20.))).tint(ui.visuals().text_color())
}
