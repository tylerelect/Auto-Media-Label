use super::*;

impl App {
    pub(super) fn queue_path(&self) -> PathBuf {
        let path = Path::new(&self.config_path);
        let mut name = path.as_os_str().to_owned();
        name.push(".waiting.json");
        PathBuf::from(name)
    }

    pub(super) fn processing_batch(&self) -> bool {
        self.rx.is_some() && matches!(self.active_job, Job::Stages(_) | Job::Resume)
    }

    pub(super) fn edit_queue(
        &mut self,
        edit: impl FnOnce(&mut waiting::Pending) -> Result<()>,
    ) -> bool {
        let mut next = self.pending.clone();
        match edit(&mut next).and_then(|_| next.save(&self.queue_path())) {
            Ok(()) => {
                self.pending = next;
                self.queue_notice.clear();
                true
            }
            Err(error) => {
                self.queue_notice = format!("Queue unchanged · {error:#}");
                false
            }
        }
    }

    pub(super) fn enqueue(&mut self, stages: [bool; 5]) {
        if !self.processing_batch() || !self.can_run_stages(stages) {
            self.queue_notice = "Check selection, stages and diagnostics.".into();
            return;
        }
        let plan = stage_plan::resolve(
            selected_stages(stages),
            self.config.include_required_wav,
            self.config.sound,
        );
        let media = self.rows.iter().map(|row| &row.media).filter(|m| {
            (self.selected.is_empty() || self.selected.contains(&m.key))
                && plan.iter().any(|stage| stage.applies_to(m.kind))
        });
        let request = match waiting::Request::new(&self.config, stages, self.force, media) {
            Ok(request) => request,
            Err(error) => {
                self.queue_notice = error.to_string();
                return;
            }
        };
        let keys = self.active_keys.clone();
        if self.edit_queue(|q| q.append(request, &keys)) {
            self.queue_running =
                self.queue_running || (self.pending.batches.len() == 1 && !self.pending.launching);
            self.confirm_library = false;
            self.selected.clear();
            self.stage_page = 1;
        }
    }

    pub(super) fn start_next(&mut self) {
        if self.rx.is_some() || self.folder_picker.is_some() || self.pending.launching {
            return;
        }
        let Some(request) = self.pending.batches.first().cloned() else {
            return;
        };
        if let Err(error) = request.validate(&self.config, self.rows.iter().map(|r| &r.media)) {
            self.queue_notice = format!("Queue held · {error}");
            return;
        }
        let plan = stage_plan::resolve(
            selected_stages(request.stages),
            request.wav,
            self.config.sound,
        );
        let mut video = false;
        let mut image = false;
        for row in self
            .rows
            .iter()
            .filter(|r| request.items.contains_key(&r.media.key))
        {
            video |= !row.media.is_still();
            image |= row.media.is_still();
        }
        if !self.ready
            || self
                .rows
                .iter()
                .any(|r| r.output_root.as_os_str().is_empty())
            || !stage_plan::blocked_stages(
                &plan,
                self.stage_ready,
                video,
                image,
                self.config.discover_still_images && !self.config.direct_stream,
            )
            .is_empty()
        {
            self.queue_notice = "Queue held · check output and run diagnostics.".into();
            return;
        }
        if self.edit_queue(|q| {
            q.launching = true;
            Ok(())
        }) {
            self.launch(Job::Stages(request.stages), Some(request));
        }
    }

    pub(super) fn show_waiting(&mut self, ui: &mut egui::Ui) {
        if self.pending.batches.is_empty() {
            return;
        }
        let idle = self.rx.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} waiting", self.pending.batches.len()));
            if idle && !self.pending.launching && ui.button("Start next").clicked() {
                self.start_next();
            }
            if self.processing_batch()
                && !self.pending.launching
                && !self.queue_running
                && ui.button("Continue after batch").clicked()
            {
                self.queue_running = true;
            }
            if self.queue_running && ui.button("Hold after batch").clicked() {
                self.queue_running = false;
            }
        });
        if self.pending.launching && idle {
            ui.label("Interrupted launch. Check Retry / resume before removing this entry or trying again.");
            if ui.button("Return first batch to waiting").clicked() {
                self.edit_queue(|q| {
                    q.launching = false;
                    Ok(())
                });
            }
        }
        let mut change = None;
        let count = self.pending.batches.len();
        let first = usize::from(self.pending.launching);
        for (index, batch) in self.pending.batches.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let names = RUNNABLE_STAGES
                        .iter()
                        .zip(batch.stages)
                        .filter_map(|((_, name), selected)| selected.then_some(*name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.label(format!(
                        "{} · {} files · {names}",
                        index + 1,
                        batch.items.len()
                    ));
                    if batch.wav
                        && !batch.stages[0]
                        && (batch.stages[1] || (batch.stages[4] && self.config.sound))
                    {
                        ui.label("Required WAV");
                    }
                    if batch.force {
                        ui.label("Reprocess");
                    }
                    if index < first {
                        ui.label("Starting");
                        return;
                    }
                    if ui
                        .add_enabled(index > first, egui::Button::new("Move up"))
                        .clicked()
                    {
                        change = Some((index, Some(index - 1)));
                    }
                    if ui
                        .add_enabled(index + 1 < count, egui::Button::new("Move down"))
                        .clicked()
                    {
                        change = Some((index, Some(index + 1)));
                    }
                    if ui.button("Remove from queue").clicked() {
                        change = Some((index, None));
                    }
                });
            });
        }
        if let Some((index, target)) = change {
            self.edit_queue(|q| {
                if let Some(other) = target {
                    q.batches.swap(index, other);
                } else {
                    q.batches.remove(index);
                }
                Ok(())
            });
        }
    }
}
