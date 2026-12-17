use crate::nfmng::{sanitize_rel_path, smart_target_dir, ArchiveEntry, WorkerEvent};
use eframe::egui;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

struct IsoRecord {
    name: String,
    extent: u32,
    size: u32,
    is_dir: bool,
}

fn decode_iso_name(raw: &[u8], joliet: bool) -> String {
    let s = if joliet {
        let mut u16s = Vec::with_capacity(raw.len() / 2);
        for chunk in raw.chunks_exact(2) {
            u16s.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(raw).to_string()
    };
    let clean = s.split(';').next().unwrap_or(&s);
    clean.trim_end_matches('.').to_owned()
}

fn scan_iso(path: &Path) -> Result<Vec<IsoRecord>, String> {
    let mut f = File::open(path).map_err(|e| format!("Ошибка ISO: {e}"))?;
    let mut pvd_extent = None;
    let mut svd_extent = None;

    for sec in 16..64u64 {
        if f.seek(SeekFrom::Start(sec * 2048)).is_err() {
            break;
        }
        let mut buf = [0u8; 2048];
        if f.read_exact(&mut buf).is_err() {
            break;
        }
        if &buf[1..6] != b"CD001" {
            continue;
        }
        match buf[0] {
            1 => {
                let ext = u32::from_le_bytes([buf[158], buf[159], buf[160], buf[161]]);
                pvd_extent = Some(ext);
            }
            2 => {
                let esc = &buf[88..91];
                if esc == b"%/@" || esc == b"%/C" || esc == b"%/E" {
                    let ext = u32::from_le_bytes([buf[158], buf[159], buf[160], buf[161]]);
                    svd_extent = Some(ext);
                }
            }
            255 => break,
            _ => {}
        }
    }

    let (root_ext, joliet) = if let Some(ext) = svd_extent {
        (ext, true)
    } else if let Some(ext) = pvd_extent {
        (ext, false)
    } else {
        return Err("Файл не является образом ISO-9660".to_owned());
    };

    let mut out = Vec::new();
    let mut stack = vec![(root_ext, String::new())];

    while let Some((dir_ext, prefix)) = stack.pop() {
        let mut cur_sec = dir_ext as u64;
        let mut dir_end = None;

        while dir_end.map(|end| cur_sec * 2048 < end).unwrap_or(true) {
            if f.seek(SeekFrom::Start(cur_sec * 2048)).is_err() {
                break;
            }
            let mut sec_buf = [0u8; 2048];
            if f.read_exact(&mut sec_buf).is_err() {
                break;
            }
            let mut off = 0usize;
            while off < 2048 {
                let len = sec_buf[off] as usize;
                if len == 0 {
                    break;
                }
                if off + len > 2048 {
                    break;
                }
                let rec = &sec_buf[off..off + len];
                let ext = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
                let size = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
                let flags = rec[25];
                let is_dir = (flags & 0x02) != 0;
                let id_len = rec[32] as usize;

                if dir_end.is_none() {
                    dir_end = Some(dir_ext as u64 * 2048 + size as u64);
                }

                let is_dot = id_len == 1 && (rec[33] == 0 || rec[33] == 1);
                if !is_dot && 33 + id_len <= len {
                    let name = decode_iso_name(&rec[33..33 + id_len], joliet);
                    if !name.is_empty() {
                        let full = if prefix.is_empty() {
                            name
                        } else {
                            format!("{prefix}/{name}")
                        };
                        if is_dir && ext != dir_ext {
                            stack.push((ext, full.clone()));
                        }
                        out.push(IsoRecord {
                            name: full,
                            extent: ext,
                            size,
                            is_dir,
                        });
                    }
                }
                off += len;
            }
            cur_sec += 1;
        }
    }
    Ok(out)
}

pub fn read_iso_entries(path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let records = scan_iso(path)?;
    Ok(records
        .into_iter()
        .map(|r| ArchiveEntry {
            name: r.name,
            size: r.size as u64,
            is_dir: r.is_dir,
        })
        .collect())
}

pub fn read_iso_single_file(path: &Path, entry_name: &str) -> Result<Vec<u8>, String> {
    let records = scan_iso(path)?;
    let rec = records
        .into_iter()
        .find(|r| !r.is_dir && r.name == entry_name)
        .ok_or_else(|| "Файл не найден в ISO".to_owned())?;

    let mut f = File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(rec.extent as u64 * 2048))
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; rec.size as usize];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

pub fn extract_iso_smart(
    iso_path: &Path,
    cur_dir: &Path,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    let records = scan_iso(iso_path)?;
    let names: Vec<String> = records.iter().map(|r| r.name.clone()).collect();
    let target = smart_target_dir(iso_path, cur_dir, &names);
    let _ = fs::create_dir_all(&target);

    let mut f = File::open(iso_path).map_err(|e| e.to_string())?;
    let total = records.len().max(1);

    for (idx, rec) in records.into_iter().enumerate() {
        if idx % 10 == 0 {
            let pct = idx as f32 / total as f32;
            let _ = tx.send(WorkerEvent::Progress(pct, format!("ISO: {idx}/{total}")));
            ctx.request_repaint();
        }
        let Some(safe) = sanitize_rel_path(&rec.name) else {
            continue;
        };
        let out_path = target.join(safe);
        if rec.is_dir {
            let _ = fs::create_dir_all(&out_path);
        } else {
            if let Some(p) = out_path.parent() {
                let _ = fs::create_dir_all(p);
            }
            f.seek(SeekFrom::Start(rec.extent as u64 * 2048))
                .map_err(|e| e.to_string())?;
            let mut out_f = File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut f.by_ref().take(rec.size as u64), &mut out_f)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(target)
}
