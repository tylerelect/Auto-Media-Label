//! Compact status history. The caller supplies actual processing events.
use eframe::egui;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct StatusHistory {
    entries: Vec<String>,
    selected: Option<usize>,
    selected_at: Option<Instant>,
    pinned: bool,
}

impl StatusHistory {
    pub fn push(&mut self, message: String) {
        // shortcut: retain 500 recent entries; full logs remain in the processing log.
        if self.entries.len() == 500 {
            self.entries.remove(0);
            self.selected = self.selected.and_then(|index| index.checked_sub(1));
        }
        self.entries.push(message);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if !self.pinned
            && self
                .selected_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(10))
        {
            self.selected = None;
            self.selected_at = None;
        }
        let current = self
            .selected
            .and_then(|index| self.entries.get(index))
            .or_else(|| self.entries.last())
            .map(String::as_str)
            .unwrap_or("Ready");
        ui.horizontal(|ui| {
            ui.label(current);
            if ui.button("History").clicked() {
                ui.memory_mut(|memory| memory.toggle_popup(ui.id().with("status-history")));
            }
            if ui.selectable_label(self.pinned, "Pin").clicked() {
                self.pinned = !self.pinned;
                if self.pinned && self.selected.is_none() {
                    self.selected = self.entries.len().checked_sub(1);
                }
                self.selected_at = Some(Instant::now());
            }
            if self.selected.is_some() && ui.button("Live").clicked() {
                self.selected = None;
                self.selected_at = None;
                self.pinned = false;
            }
        });
        let id = ui.id().with("status-history");
        if ui.memory(|memory| memory.is_popup_open(id)) {
            egui::Window::new("Status history")
                .id(id)
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(240.)
                        .show(ui, |ui| {
                            for (index, message) in self.entries.iter().enumerate().rev() {
                                if ui
                                    .selectable_label(self.selected == Some(index), message)
                                    .clicked()
                                {
                                    self.selected = Some(index);
                                    self.selected_at = Some(Instant::now());
                                }
                            }
                        });
                    if ui.button("Close").clicked() {
                        ui.memory_mut(|memory| memory.close_popup());
                    }
                });
        }
        if !self.pinned && self.selected.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(10));
        }
    }
}
