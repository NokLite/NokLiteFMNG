use crate::iso::{extract_iso_smart, read_iso_entries, read_iso_single_file};
use crate::nfmng::{
    extract_nfmng_single_file, extract_nfmng_smart, read_nfmng_entries,
    sanitize_rel_path, smart_target_dir, ArchiveEntry, WorkerEvent,
};
use eframe::egui;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use zip::ZipArchive;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Nfmng,
    Zip,
    SevenZ,
    Rar,
    Iso,
}

impl ArchiveKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "nfmng" => Some(Self::Nfmng),
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZ),
            "rar" => Some(Self::Rar),
            "iso" => Some(Self::Iso),
            _ => None,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Nfmng => "[NFMNG]",
            Self::Zip => "[ZIP]",
            Self::SevenZ => "[7Z]",
            Self::Rar => "[RAR]",
            Self::Iso => "[ISO]",
        }
    }
}

pub fn read_archive_entries(
    path: &Path,
    kind: ArchiveKind,
    password: &str,
) -> Result<Vec<ArchiveEntry>, String> {
    match kind {
        ArchiveKind::Nfmng => read_nfmng_entries(path, password),
        ArchiveKind::Iso => read_iso_entries(path),
        ArchiveKind::Zip => {
            let f = File::open(path).map_err(|e| e.to_string())?;
            let mut arc = ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(arc.len());
            for i in 0..arc.len() {
                if let Ok(item) = arc.by_index(i) {
                    let name = item
                        .name()
                        .map(|n| n.into_owned())
                        .unwrap_or_else(|_| format!("File #{i}"));
                    out.push(ArchiveEntry {
                        name,
                        size: item.size(),
                        is_dir: item.is_dir(),
                    });
                }
            }
            Ok(out)
        }
        ArchiveKind::SevenZ => {
            let mut out = Vec::new();
            let reader = sevenz_rust::SevenZReader::open(path, "".into())
                .map_err(|e| format!("7z error: {e}"))?;
            for entry in &reader.archive().files {
                out.push(ArchiveEntry {
                    name: entry.name().to_owned(),
                    size: entry.size(),
                    is_dir: entry.is_directory(),
                });
            }
            Ok(out)
        }
        ArchiveKind::Rar => {
            let mut out = Vec::new();
            let arc = unrar::Archive::new(path)
                .open_for_listing()
                .map_err(|e| format!("RAR error: {e:?}"))?;
            for item in arc {
                let header = item.map_err(|e| format!("RAR error: {e:?}"))?;
                out.push(ArchiveEntry {
                    name: header.filename.to_string_lossy().to_string(),
                    size: header.unpacked_size,
                    is_dir: header.is_directory(),
                });
            }
            Ok(out)
        }
    }
}

pub fn read_single_file_bytes(
    arc_path: &Path,
    kind: ArchiveKind,
    entry_name: &str,
    password: &str,
) -> Result<Vec<u8>, String> {
    match kind {
        ArchiveKind::Nfmng => {
            extract_nfmng_single_file(arc_path, entry_name, password)
        }
        ArchiveKind::Iso => read_iso_single_file(arc_path, entry_name),
        ArchiveKind::Zip => {
            let f = File::open(arc_path).map_err(|e| e.to_string())?;
            let mut arc = ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut file = arc
                .by_name(entry_name)
                .map_err(|e| format!("ZIP error: {e}"))?;
            let mut buf = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            Ok(buf)
        }
        ArchiveKind::SevenZ => {
            let mut reader =
                sevenz_rust::SevenZReader::open(arc_path, "".into())
                    .map_err(|e| format!("7z error: {e}"))?;
            let mut found = None;
            reader
                .for_each_entries(|entry, r| {
                    if !entry.is_directory() && entry.name() == entry_name {
                        let mut buf = Vec::new();
                        let _ = r.read_to_end(&mut buf);
                        found = Some(buf);
                        Ok(false)
                    } else {
                        Ok(true)
                    }
                })
                .map_err(|e| format!("7z read error: {e}"))?;
            found.ok_or_else(|| "File not found in 7z".to_owned())
        }
        ArchiveKind::Rar => {
            let mut arc = unrar::Archive::new(arc_path)
                .open_for_processing()
                .map_err(|e| format!("RAR error: {e:?}"))?;
            while let Some(header) =
                arc.read_header().map_err(|e| format!("{e:?}"))?
            {
                let name = header.entry().filename.to_string_lossy().to_string();
                if !header.entry().is_directory() && name == entry_name {
                    let (data, _) =
                        header.read().map_err(|e| format!("{e:?}"))?;
                    return Ok(data);
                } else {
                    arc = header.skip().map_err(|e| format!("{e:?}"))?;
                }
            }
            Err("File not found in RAR".to_owned())
        }
    }
}

pub fn extract_any_smart(
    arc_path: PathBuf,
    kind: ArchiveKind,
    cur_dir: PathBuf,
    password: String,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    let entries = match read_archive_entries(&arc_path, kind, &password) {
        Ok(list) => list,
        Err(e) => {
            let _ = tx.send(WorkerEvent::Finished(e));
            ctx.request_repaint();
            return;
        }
    };
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let total_files = entries.len().max(1);
    let target = smart_target_dir(&arc_path, &cur_dir, &names);

    let res: Result<PathBuf, String> = match kind {
        ArchiveKind::Nfmng => {
            extract_nfmng_smart(&arc_path, &cur_dir, &password, &tx, &ctx)
        }
        ArchiveKind::Iso => extract_iso_smart(&arc_path, &cur_dir, &tx, &ctx),
        ArchiveKind::Zip => extract_zip(&arc_path, &target, &tx, &ctx),
        ArchiveKind::SevenZ => {
            let _ = tx.send(WorkerEvent::Progress(0.4, "Extracting 7z...".into()));
            ctx.request_repaint();
            sevenz_rust::decompress_file(&arc_path, &target)
                .map(|_| target)
                .map_err(|e| format!("7z error: {e}"))
        }
        ArchiveKind::Rar => extract_rar(&arc_path, &target, total_files, &tx, &ctx),
    };

    let msg = match res {
        Ok(dir) => format!("Extracted -> {}", dir.display()),
        Err(err) => err,
    };
    let _ = tx.send(WorkerEvent::Finished(msg));
    ctx.request_repaint();
}

fn extract_zip(
    path: &Path,
    target: &Path,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut arc = ZipArchive::new(f).map_err(|e| e.to_string())?;
    let total = arc.len();
    for i in 0..total {
        if i % 15 == 0 {
            let pct = (i as f32) / (total.max(1) as f32);
            let _ = tx.send(WorkerEvent::Progress(pct, format!("ZIP: {i}/{total}")));
            ctx.request_repaint();
        }
        let mut entry = match arc.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let Some(safe) = entry.enclosed_name() else { continue };
        let out = target.join(safe);
        if entry.is_dir() {
            let _ = fs::create_dir_all(&out);
        } else {
            if let Some(p) = out.parent() {
                let _ = fs::create_dir_all(p);
            }
            if let Ok(mut wf) = File::create(&out) {
                let _ = io::copy(&mut entry, &mut wf);
            }
        }
    }
    Ok(target.to_path_buf())
}

fn extract_rar(
    path: &Path,
    target: &Path,
    total_files: usize,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    let _ = fs::create_dir_all(target);
    let mut arc = unrar::Archive::new(path)
        .open_for_processing()
        .map_err(|e| format!("RAR error: {e:?}"))?;
    let mut count = 0usize;

    while let Some(header) = arc.read_header().map_err(|e| format!("{e:?}"))? {
        let raw = header.entry().filename.to_string_lossy().to_string();
        arc = if let Some(safe) = sanitize_rel_path(&raw) {
            let dest = target.join(safe);
            if header.entry().is_directory() {
                let _ = fs::create_dir_all(&dest);
                header.skip().map_err(|e| format!("{e:?}"))?
            } else {
                if let Some(p) = dest.parent() {
                    let _ = fs::create_dir_all(p);
                }
                header.extract_to(&dest).map_err(|e| format!("{e:?}"))?
            }
        } else {
            header.skip().map_err(|e| format!("{e:?}"))?
        };
        count += 1;
        if count % 10 == 0 {
            let pct = (count as f32 / total_files as f32).min(0.99);
            let _ = tx.send(WorkerEvent::Progress(pct, format!("RAR: {count}")));
            ctx.request_repaint();
        }
    }
    Ok(target.to_path_buf())
}
