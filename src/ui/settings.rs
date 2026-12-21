//! Navigation for the existing settings pages; page contents retain their own validation.
use eframe::egui;

const PAGES: &[(&str, usize)] = &[
    ("Processing and application", 2),
    ("Whisper", 1),
    ("Qwen", 5),
    ("Video and image OCR", 6),
    ("Storage and WebDAV", 4),
    ("Thermal and GPU", 7),
    ("PhotoPrism", 3),
    ("Diagnostics", 0),
];

pub fn navigation(ui: &mut egui::Ui, page: &mut usize) {
    ui.heading("Settings");
    let id = ui.id().with("settings-page-search");
    let mut search: String = ui.ctx().data(|data| data.get_temp(id)).unwrap_or_default();
    ui.add(egui::TextEdit::singleline(&mut search).hint_text("Find settings"));
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, search.clone()));
    let query = search.trim().to_lowercase();
    for &(label, index) in PAGES {
        if query.is_empty()
            || label.to_lowercase().contains(&query)
            || (index == 1
                && crate::whisper_settings::FIELDS.iter().any(|field| {
                    field.label().to_lowercase().contains(&query)
                        || field.category.to_lowercase().contains(&query)
                }))
        {
            ui.selectable_value(page, index, label);
        }
    }
}
