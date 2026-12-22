pub mod commands;
pub mod icons;
#[cfg(target_os = "macos")]
pub mod native_menu;
pub mod processing_status;
pub mod settings;

pub fn apply_style(ctx: &eframe::egui::Context) {
    use eframe::egui::{FontFamily, FontId, TextStyle};
    ctx.style_mut(|style| {
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(22., FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13., FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13., FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Small, FontId::new(11., FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12., FontFamily::Monospace),
        );
        style.spacing.item_spacing = eframe::egui::vec2(8., 5.);
        style.spacing.button_padding = eframe::egui::vec2(8., 4.);
        style.spacing.interact_size.y = 24.;
    });
}
