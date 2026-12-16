use crate::app::NokLiteApp;
use crate::archive::extract_any_smart;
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

        egui::CentralPanel::default().show(ui, |ui| self.draw_file_list(ui));
    }
}

impl NokLiteApp {
    fn draw_theme_button(&mut self, ui: &mut egui::Ui) {
        let tip = if self.dark_mode { "Светлая тема" } else { "Тёмная тема" };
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
        ui.horizontal(|ui| {
            self.draw_theme_button(ui);
            ui.separator();

            if ui.button("< Назад").clicked() {
                if self.opened_archive.is_some() {
                    self.opened_archive = None;
                    self.archive_entries.clear();
                    self.path_input = self.current_dir.display().to_string();
                } else if let Some(p) = self.current_dir.parent() {
                    self.navigate_to(p.to_path_buf());
                }
            }
            if ui.button("Обновить").clicked() {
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
            if ui.button("Встроить в Windows").clicked() {
                match win_menu::register_system_integration() {
                    Ok(()) => self.status_message = "Ассоциация и меню ПКМ готовы!".into(),
                    Err(e) => self.status_message = format!("Ошибка: {e}"),
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("Пароль:");
            let pw_edit = egui::TextEdit::singleline(&mut self.password)
                .password(true)
                .desired_width(110.0);
            ui.add(pw_edit);

            if let Some((p, k)) = self.opened_archive.clone() {
                if ui.button("Открыть с паролем").clicked() {
                    self.open_archive(&p, k);
                }
            }
            ui.separator();
            self.draw_action_button(ui);
        });

        ui.horizontal(|ui| {
            ui.label("Путь:");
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
        if let Some((arc, kind)) = self.opened_archive.clone() {
            let btn = egui::Button::new("Умная распаковка");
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
            format!("Сжать выбранное ({cnt}) в .nfmng")
        } else {
            "Сжать папку в .nfmng".into()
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
                self.status_message = "Нельзя сжать весь диск".into();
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

    fn draw_file_list(&mut self, ui: &mut egui::Ui) {
        let row_h = 22.0;
        if self.opened_archive.is_some() {
            let total = self.archive_entries.len();
            egui::ScrollArea::vertical().show_rows(ui, row_h, total, |ui, r| {
                for i in r {
                    let e = &self.archive_entries[i];
                    let tag = if e.is_dir { "[DIR]" } else { "[FILE]" };
                    let sz = if e.is_dir { String::new() } else { format!(" ({} КБ)", e.size.div_ceil(1024)) };
                    ui.label(format!("{tag} {}{sz}", e.name));
                }
            });
            return;
        }

        let total = self.cached_items.len();
        let mut next_dir = None;
        let mut next_arc = None;

        egui::ScrollArea::vertical().show_rows(ui, row_h, total, |ui, r| {
            for i in r {
                let path = self.cached_items[i].path.clone();
                let name = self.cached_items[i].name.clone();
                let is_dir = self.cached_items[i].is_dir;
                let kind = self.cached_items[i].archive_kind;
                let size = self.cached_items[i].size;
                let mut chk = self.selected.contains(&path);

                ui.horizontal(|ui| {
                    if ui.checkbox(&mut chk, "").changed() {
                        if chk { self.selected.insert(path.clone()); } else { self.selected.remove(&path); }
                    }
                    let tag = if is_dir { "[DIR]" } else if let Some(k) = kind { k.tag() } else { "[FILE]" };
                    let sz = if is_dir { String::new() } else { format!(" ({} КБ)", size.div_ceil(1024)) };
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