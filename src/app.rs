use crate::archive::{read_archive_entries, ArchiveKind};
use crate::nfmng::{ArchiveEntry, WorkerEvent};
use eframe::egui;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

pub struct DirItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub archive_kind: Option<ArchiveKind>,
    pub size: u64,
}

pub struct NokLiteApp {
    pub current_dir: PathBuf,
    pub path_input: String,
    pub password: String,
    pub dark_mode: bool,
    pub drives: Vec<PathBuf>,
    pub cached_items: Vec<DirItem>,
    pub selected: HashSet<PathBuf>,
    pub opened_archive: Option<(PathBuf, ArchiveKind)>,
    pub archive_entries: Vec<ArchiveEntry>,
    pub status_message: String,
    pub progress: f32,
    pub is_busy: bool,
    pub worker_rx: Option<Receiver<WorkerEvent>>,
}

impl NokLiteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        startup_arc: Option<PathBuf>,
    ) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(font_data) = fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts.font_data.insert(
                "segoe_ui".to_owned(),
                egui::FontData::from_owned(font_data).into(),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        cc.egui_ctx.set_fonts(fonts);

        // Определяем стандартную тему Windows при запуске
        let sys_dark = cc.egui_ctx.theme() == egui::Theme::Dark;

        let start_dir = startup_arc
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("C:\\"));

        let drives = Self::detect_drives();
        let mut app = Self {
            path_input: start_dir.display().to_string(),
            current_dir: start_dir,
            password: String::new(),
            dark_mode: sys_dark,
            drives,
            cached_items: Vec::new(),
            selected: HashSet::new(),
            opened_archive: None,
            archive_entries: Vec::new(),
            status_message: "NokLiteFMNG готов".to_owned(),
            progress: 0.0,
            is_busy: false,
            worker_rx: None,
        };
        app.refresh_dir();

        if let Some(arc) = startup_arc {
            if let Some(kind) = ArchiveKind::from_path(&arc) {
                app.open_archive(&arc, kind);
            }
        }
        app
    }

    pub fn detect_drives() -> Vec<PathBuf> {
        (b'A'..=b'Z')
            .map(|c| PathBuf::from(format!("{}:\\", c as char)))
            .filter(|p| p.exists())
            .collect()
    }

    pub fn navigate_to(&mut self, new_dir: PathBuf) {
        if new_dir.is_dir() {
            self.current_dir = new_dir;
            self.path_input = self.current_dir.display().to_string();
            self.opened_archive = None;
            self.archive_entries.clear();
            self.selected.clear();
            self.refresh_dir();
        } else {
            self.status_message = "Путь не существует".to_owned();
        }
    }

    pub fn refresh_dir(&mut self) {
        self.cached_items.clear();
        self.selected.clear();
        if let Ok(entries) = fs::read_dir(&self.current_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                let meta = entry.metadata().ok();
                let is_dir =
                    meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let archive_kind = if is_dir {
                    None
                } else {
                    ArchiveKind::from_path(&path)
                };

                self.cached_items.push(DirItem {
                    name,
                    path,
                    is_dir,
                    archive_kind,
                    size,
                });
            }
            self.cached_items.sort_by(|a, b| {
                b.is_dir.cmp(&a.is_dir).then_with(|| {
                    a.name.to_lowercase().cmp(&b.name.to_lowercase())
                })
            });
        }
    }

    pub fn open_archive(&mut self, path: &Path, kind: ArchiveKind) {
        match read_archive_entries(path, kind, &self.password) {
            Ok(entries) => {
                self.archive_entries = entries;
                self.opened_archive = Some((path.to_path_buf(), kind));
                self.path_input = path.display().to_string();
                self.status_message = format!(
                    "Открыт {} ({} шт.)",
                    kind.tag(),
                    self.archive_entries.len()
                );
            }
            Err(err) => {
                self.opened_archive = Some((path.to_path_buf(), kind));
                self.archive_entries.clear();
                self.status_message = err;
            }
        }
    }
}
