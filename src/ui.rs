use crate::app::{NokLiteApp, PreviewContent};
use crate::archive::extract_any_smart;
use crate::i18n::Lang;
use crate::nfmng::{pack_paths_to_nfmng, WorkerEvent};
use crate::win_menu;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

impl eframe::App for NokLiteApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.worker_rx {
            let mut done = false;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    WorkerEvent::Progress(p, m) => {
                        self.progress = p;
                        self.status_message = m;
                    }
                    WorkerEvent::Finished(m) => {
                        self.progress = 1.0;
                        self.status_message = m;
                        self.is_busy = false;
                        done = true;
                    }
                }
            }
            if done {
                self.worker_rx = None;
                self.refresh_dir();
            }
        }

        egui::Panel::top("toolbar").show(ui, |ui| self.draw_toolbar(ui));

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if self.is_busy {
                    let bar = egui::ProgressBar::new(self.progress)
                        .desired_width(220.0)
                        .show_percentage();
                    ui.add(bar);
                }
                ui.label(&self.status_message);
            });
        });

        if self.preview.is_some() {
            egui::Panel::right("preview_panel")
                .default_size(380.0)
                .resizable(true)
                .show(ui, |ui| self.draw_preview_panel(ui));
        }

        egui::CentralPanel::default().show(ui, |ui| self.draw_file_list(ui));
    }
}

impl NokLiteApp {
    fn draw_theme_button(&mut self, ui: &mut egui::Ui) {
        let tip = if self.dark_mode {
            self.lang.t("Светлая тема", "Light theme")
        } else {
            self.lang.t("Тёмная тема", "Dark theme")
        };
        let resp = ui.button("   ").on_hover_text(tip);
        let p = ui.painter();
        let c = resp.rect.center();
        let fg = ui.visuals().text_color();
        let bg = ui.visuals().widgets.inactive.bg_fill;

        if self.dark_mode {
            p.circle_filled(c, 3.6, fg);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let p1 = c + egui::vec2(a.cos() * 5.2, a.sin() * 5.2);
                let p2 = c + egui::vec2(a.cos() * 7.2, a.sin() * 7.2);
                p.line_segment([p1, p2], egui::Stroke::new(1.4, fg));
            }
        } else {
            p.circle_filled(c, 5.8, fg);
            p.circle_filled(c + egui::vec2(2.6, -2.0), 4.8, bg);
        }

        if resp.clicked() {
            self.dark_mode = !self.dark_mode;
            if self.dark_mode {
                ui.ctx().set_theme(egui::Theme::Dark);
                let mut v = egui::Visuals::dark();
                v.window_fill = egui::Color32::from_rgb(24, 26, 31);
                v.panel_fill = egui::Color32::from_rgb(30, 33, 40);
                v.selection.bg_fill = egui::Color32::from_rgb(0, 120, 215);
                ui.ctx().set_visuals(v);
            } else {
                ui.ctx().set_theme(egui::Theme::Light);
                ui.ctx().set_visuals(egui::Visuals::light());
            }
        }
    }

    fn draw_toolbar(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui.horizontal(|ui| {
            self.draw_theme_button(ui);
            if ui.button(l.code()).on_hover_text("Language / Язык").clicked() {
                self.lang = if self.lang == Lang::Ru { Lang::En } else { Lang::Ru };
            }
            ui.separator();

            if ui.button(l.t("< Назад", "< Back")).clicked() {
                if self.opened_archive.is_some() {
                    self.opened_archive = None;
                    self.archive_entries.clear();
                    self.clear_preview();
                    self.search_query.clear();
                    self.path_input = self.current_dir.display().to_string();
                } else if let Some(p) = self.current_dir.parent() {
                    self.navigate_to(p.to_path_buf());
                }
            }
            if ui.button(l.t("Обновить", "Refresh")).clicked() {
                self.drives = Self::detect_drives();
                self.refresh_dir();
            }
            ui.separator();
            for d in self.drives.clone() {
                let act = self.current_dir.starts_with(&d);
                if ui.selectable_label(act, d.display().to_string()).clicked() {
                    self.navigate_to(d);
                }
            }
            ui.separator();
            if ui.button(l.t("Встроить в Windows", "Integrate into Windows")).clicked() {
                match win_menu::register_system_integration() {
                    Ok(()) => {
                        self.status_message = l
                            .t("Ассоциация и меню ПКМ готовы!", "File association & context menu ready!")
                            .into();
                    }
                    Err(e) => self.status_message = format!("Error: {e}"),
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label(l.t("Пароль:", "Password:"));
            let pw_edit = egui::TextEdit::singleline(&mut self.password)
                .password(true)
                .desired_width(100.0);
            ui.add(pw_edit);

            if let Some((p, k)) = self.opened_archive.clone() {
                if ui.button(l.t("Открыть с паролем", "Unlock")).clicked() {
                    self.open_archive(&p, k);
                }
            }
            ui.separator();
            self.draw_action_button(ui);

            ui.separator();
            ui.label(l.t("Поиск:", "Search:"));
            let search = egui::TextEdit::singleline(&mut self.search_query)
                .hint_text(l.t("Фильтр...", "Filter..."))
                .desired_width(140.0);
            ui.add(search);
            if !self.search_query.is_empty() && ui.button("X").clicked() {
                self.search_query.clear();
            }
        });

        ui.horizontal(|ui| {
            ui.label(l.t("Путь:", "Path:"));
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.path_input)
                    .desired_width(f32::INFINITY),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.navigate_to(PathBuf::from(self.path_input.trim()));
            }
        });
    }

    fn draw_action_button(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        if let Some((arc, kind)) = self.opened_archive.clone() {
            let btn = egui::Button::new(l.t("Умная распаковка", "Smart Extract"));
            if ui.add_enabled(!self.is_busy, btn).clicked() {
                let (tx, rx) = mpsc::channel();
                self.worker_rx = Some(rx);
                self.progress = 0.0;
                self.is_busy = true;
                let dir = self.current_dir.clone();
                let pw = self.password.clone();
                let ctx = ui.ctx().clone();
                thread::spawn(move || extract_any_smart(arc, kind, dir, pw, tx, ctx));
            }
            return;
        }

        let cnt = self.selected.len();
        let text = if cnt > 0 {
            format!("{} ({cnt}) -> .nfmng", l.t("Сжать", "Pack"))
        } else {
            l.t("Сжать папку в .nfmng", "Pack folder to .nfmng").into()
        };
        if ui.add_enabled(!self.is_busy, egui::Button::new(text)).clicked() {
            let (paths, out) = if cnt > 0 {
                let list: Vec<PathBuf> = self.selected.iter().cloned().collect();
                let stem = if cnt == 1 {
                    list[0].file_stem().and_then(|s| s.to_str()).unwrap_or("arc").to_owned()
                } else {
                    "Selected_Files".to_owned()
                };
                (list, self.current_dir.join(format!("{stem}.nfmng")))
            } else if let Some(par) = self.current_dir.parent() {
                let stem = self.current_dir.file_name().and_then(|s| s.to_str()).unwrap_or("arc");
                (vec![self.current_dir.clone()], par.join(format!("{stem}.nfmng")))
            } else {
                self.status_message = l.t("Нельзя сжать весь диск", "Cannot pack root drive").into();
                return;
            };
            let (tx, rx) = mpsc::channel();
            self.worker_rx = Some(rx);
            self.progress = 0.0;
            self.is_busy = true;
            let pw = self.password.clone();
            let ctx = ui.ctx().clone();
            thread::spawn(move || pack_paths_to_nfmng(paths, out, pw, tx, ctx));
        }
    }

    fn draw_preview_panel(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui.horizontal(|ui| {
            if ui.button(l.t("Закрыть [X]", "Close [X]")).clicked() {
                self.clear_preview();
                return;
            }
            if let Some(title) = &self.preview_title {
                ui.strong(title);
            }
        });
        ui.separator();

        egui::ScrollArea::both().show(ui, |ui| {
            match &self.preview {
                Some(PreviewContent::Text(txt)) => {
                    ui.add(egui::Label::new(egui::RichText::new(txt).monospace()).wrap());
                }
                Some(PreviewContent::Image(tex, sz)) => {
                    let max_w = ui.available_width().max(120.0);
                    let scale = (max_w / sz.x).min(1.0);
                    ui.image((tex.id(), *sz * scale));
                }
                Some(PreviewContent::Error(err)) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }
                None => {}
            }
        });
    }

    fn draw_file_list(&mut self, ui: &mut egui::Ui) {
        let row_h = 22.0;
        let q = self.search_query.trim().to_lowercase();
        let unit = self.lang.t("КБ", "KB");

        if self.opened_archive.is_some() {
            let filtered: Vec<usize> = self
                .archive_entries
                .iter()
                .enumerate()
                .filter(|(_, e)| q.is_empty() || e.name.to_lowercase().contains(&q))
                .map(|(idx, _)| idx)
                .collect();

            let mut preview_target = None;
            egui::ScrollArea::vertical().show_rows(ui, row_h, filtered.len(), |ui, r| {
                for row in r {
                    let e = &self.archive_entries[filtered[row]];
                    let tag = if e.is_dir { "[DIR]" } else { "[FILE]" };
                    let sz = if e.is_dir {
                        String::new()
                    } else {
                        format!(" ({} {unit})", e.size.div_ceil(1024))
                    };
                    let active = self.preview_title.as_deref() == Some(e.name.as_str());
                    let resp = ui.selectable_label(active, format!("{tag} {}{sz}", e.name));
                    if resp.clicked() && !e.is_dir {
                        preview_target = Some(e.name.clone());
                    }
                }
            });
            if let Some(name) = preview_target {
                self.load_archive_preview(ui.ctx(), &name);
            }
            return;
        }

        let filtered: Vec<usize> = self
            .cached_items
            .iter()
            .enumerate()
            .filter(|(_, it)| q.is_empty() || it.name.to_lowercase().contains(&q))
            .map(|(idx, _)| idx)
            .collect();

        let mut next_dir = None;
        let mut next_arc = None;

        egui::ScrollArea::vertical().show_rows(ui, row_h, filtered.len(), |ui, r| {
            for row in r {
                let idx = filtered[row];
                let path = self.cached_items[idx].path.clone();
                let name = self.cached_items[idx].name.clone();
                let is_dir = self.cached_items[idx].is_dir;
                let kind = self.cached_items[idx].archive_kind;
                let size = self.cached_items[idx].size;
                let mut chk = self.selected.contains(&path);

                ui.horizontal(|ui| {
                    if ui.checkbox(&mut chk, "").changed() {
                        if chk { self.selected.insert(path.clone()); } else { self.selected.remove(&path); }
                    }
                    let tag = if is_dir { "[DIR]" } else if let Some(k) = kind { k.tag() } else { "[FILE]" };
                    let sz = if is_dir { String::new() } else { format!(" ({} {unit})", size.div_ceil(1024)) };
                    let resp = ui.selectable_label(chk, format!("{tag} {name}{sz}"));
                    if resp.clicked() {
                        let ctrl = ui.input(|inp| inp.modifiers.ctrl);
                        if !ctrl { self.selected.clear(); }
                        if !ctrl || !chk { self.selected.insert(path.clone()); } else { self.selected.remove(&path); }
                    }
                    if resp.double_clicked() {
                        if is_dir { next_dir = Some(path); } else if let Some(k) = kind { next_arc = Some((path, k)); }
                    }
                });
            }
        });

        if let Some(d) = next_dir {
            self.navigate_to(d);
        } else if let Some((p, k)) = next_arc {
            self.open_archive(&p, k);
        }
    }
}
