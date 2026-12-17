use crate::archive::{
    read_archive_entries, read_single_file_bytes, ArchiveKind,
};
use crate::i18n::Lang;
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

pub enum PreviewContent {
    Text(String),
    Image(egui::TextureHandle, egui::Vec2),
    Error(String),
}

pub struct NokLiteApp {
    pub current_dir: PathBuf,
    pub path_input: String,
    pub search_query: String,
    pub password: String,
    pub dark_mode: bool,
    pub lang: Lang,
    pub drives: Vec<PathBuf>,
    pub cached_items: Vec<DirItem>,
    pub selected: HashSet<PathBuf>,
    pub opened_archive: Option<(PathBuf, ArchiveKind)>,
    pub archive_entries: Vec<ArchiveEntry>,
    pub preview_title: Option<String>,
    pub preview: Option<PreviewContent>,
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

        let sys_dark = cc.egui_ctx.theme() == egui::Theme::Dark;
        let lang = Lang::detect();
        let start_dir = startup_arc
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("C:\\"));

        let drives = Self::detect_drives();
        let ready_msg = lang.t("NokLiteFMNG готов", "NokLiteFMNG ready").to_owned();
        let mut app = Self {
            path_input: start_dir.display().to_string(),
            current_dir: start_dir,
            search_query: String::new(),
            password: String::new(),
            dark_mode: sys_dark,
            lang,
            drives,
            cached_items: Vec::new(),
            selected: HashSet::new(),
            opened_archive: None,
            archive_entries: Vec::new(),
            preview_title: None,
            preview: None,
            status_message: ready_msg,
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

    pub fn clear_preview(&mut self) {
        self.preview_title = None;
        self.preview = None;
    }

    pub fn navigate_to(&mut self, new_dir: PathBuf) {
        if new_dir.is_dir() {
            self.current_dir = new_dir;
            self.path_input = self.current_dir.display().to_string();
            self.opened_archive = None;
            self.archive_entries.clear();
            self.selected.clear();
            self.search_query.clear();
            self.clear_preview();
            self.refresh_dir();
        } else {
            self.status_message = self.lang.t("Путь не существует", "Path does not exist").to_owned();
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
        self.clear_preview();
        self.search_query.clear();
        match read_archive_entries(path, kind, &self.password) {
            Ok(entries) => {
                self.archive_entries = entries;
                self.opened_archive = Some((path.to_path_buf(), kind));
                self.path_input = path.display().to_string();
                self.status_message = format!(
                    "{} {} ({})",
                    self.lang.t("Открыт", "Opened"),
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

    pub fn load_archive_preview(
        &mut self,
        ctx: &egui::Context,
        entry_name: &str,
    ) {
        let Some((arc_path, kind)) = self.opened_archive.clone() else {
            return;
        };
        self.preview_title = Some(entry_name.to_owned());

        let bytes = match read_single_file_bytes(
            &arc_path,
            kind,
            entry_name,
            &self.password,
        ) {
            Ok(b) => b,
            Err(e) => {
                self.preview = Some(PreviewContent::Error(e));
                return;
            }
        };

        let ext = Path::new(entry_name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let is_img = matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "ico"
        );

        if is_img {
            match image::load_from_memory(&bytes) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color_img =
                        egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                    let tex = ctx.load_texture(
                        entry_name,
                        color_img,
                        egui::TextureOptions::LINEAR,
                    );
                    let vec = egui::vec2(size[0] as f32, size[1] as f32);
                    self.preview = Some(PreviewContent::Image(tex, vec));
                }
                Err(e) => {
                    self.preview = Some(PreviewContent::Error(format!(
                        "{}: {e}",
                        self.lang.t("Ошибка картинки", "Image decode error")
                    )));
                }
            }
        } else {
            let max_bytes = bytes.len().min(65_536);
            let mut text =
                String::from_utf8_lossy(&bytes[..max_bytes]).to_string();
            if bytes.len() > max_bytes {
                text.push_str(self.lang.t("\n\n--- Показаны первые 64 КБ ---", "\n\n--- First 64 KB shown ---"));
            }
            self.preview = Some(PreviewContent::Text(text));
        }
    }
}
