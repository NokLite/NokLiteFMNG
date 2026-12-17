use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use eframe::egui;
use rand::Rng;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::Sender;

const MAGIC: &[u8; 6] = b"NFMNG\x02";

pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

pub enum WorkerEvent {
    Progress(f32, String),
    Finished(String),
}

fn derive_key(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(password.as_bytes());
    let mut key: [u8; 32] = hasher.finalize().into();
    for _ in 0..10_000 {
        let mut h = Sha256::new();
        h.update(key);
        h.update(salt);
        key = h.finalize().into();
    }
    key
}

pub fn sanitize_rel_path(raw: &str) -> Option<PathBuf> {
    let clean = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in Path::new(&clean).components() {
        if let Component::Normal(os) = part {
            out.push(os);
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn smart_target_dir(
    arc_path: &Path,
    cur_dir: &Path,
    names: &[String],
) -> PathBuf {
    let mut roots = HashSet::new();
    for n in names {
        let norm = n.replace('\\', "/");
        if let Some(first) = norm.split('/').find(|s| !s.is_empty()) {
            roots.insert(first.to_owned());
        }
    }
    if roots.len() == 1 {
        cur_dir.to_path_buf()
    } else {
        let stem = arc_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Extracted");
        cur_dir.join(stem)
    }
}

fn decode_nfmng_payload(path: &Path, password: &str) -> Result<Vec<u8>, String> {
    let raw = fs::read(path).map_err(|e| format!("Ошибка чтения: {e}"))?;
    if raw.len() < 7 || &raw[..6] != MAGIC {
        return Err("Неверный формат или старая версия .nfmng".into());
    }
    let encrypted = raw[6] == 1;
    let compressed = if encrypted {
        if password.is_empty() {
            return Err("Введите пароль в поле сверху!".into());
        }
        if raw.len() < 35 {
            return Err("Повреждённый зашифрованный архив".into());
        }
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&raw[7..23]);
        let nonce = Nonce::from_slice(&raw[23..35]);
        let key = derive_key(password, &salt);
        let cipher = Aes256Gcm::new(&key.into());
        cipher
            .decrypt(nonce, &raw[35..])
            .map_err(|_| "Неверный пароль или битый архив!".to_owned())?
    } else {
        raw[7..].to_vec()
    };

    zstd::stream::decode_all(Cursor::new(compressed))
        .map_err(|e| format!("Ошибка Zstd: {e}"))
}

pub fn read_nfmng_entries(
    path: &Path,
    password: &str,
) -> Result<Vec<ArchiveEntry>, String> {
    let payload = decode_nfmng_payload(path, password)?;
    let mut cur = Cursor::new(payload);
    let mut count_buf = [0u8; 4];
    cur.read_exact(&mut count_buf).map_err(|e| e.to_string())?;
    let count = u32::from_le_bytes(count_buf) as usize;

    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let mut kind = [0u8; 1];
        cur.read_exact(&mut kind).map_err(|e| e.to_string())?;
        let is_dir = kind[0] == 1;

        let mut len_buf = [0u8; 2];
        cur.read_exact(&mut len_buf).map_err(|e| e.to_string())?;
        let mut nb = vec![0u8; u16::from_le_bytes(len_buf) as usize];
        cur.read_exact(&mut nb).map_err(|e| e.to_string())?;
        let name = String::from_utf8_lossy(&nb).to_string();

        let mut size_buf = [0u8; 8];
        cur.read_exact(&mut size_buf).map_err(|e| e.to_string())?;
        let size = u64::from_le_bytes(size_buf);
        if !is_dir {
            cur.set_position(cur.position() + size);
        }
        entries.push(ArchiveEntry { name, size, is_dir });
    }
    Ok(entries)
}

pub fn pack_paths_to_nfmng(
    paths: Vec<PathBuf>,
    out_path: PathBuf,
    password: String,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    let res = (|| -> Result<(), String> {
        let mut items = Vec::new();
        for root in paths {
            let base = root.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
            let is_dir = root.is_dir();
            items.push((root.clone(), base.clone(), is_dir));
            if is_dir {
                let mut stack = vec![root];
                while let Some(dir) = stack.pop() {
                    let Ok(rd) = fs::read_dir(&dir) else { continue };
                    for entry in rd.flatten() {
                        let p = entry.path();
                        let d = p.is_dir();
                        if d {
                            stack.push(p.clone());
                        }
                        items.push((p, base.clone(), d));
                    }
                }
            }
        }

        let mut raw_stream = Vec::new();
        let total = items.len() as u32;
        raw_stream.extend_from_slice(&total.to_le_bytes());

        for (idx, (path, base, is_dir)) in items.iter().enumerate() {
            let rel = path.strip_prefix(base).unwrap_or(path);
            let name = rel.to_string_lossy().replace('\\', "/");
            let nb = name.as_bytes();
            raw_stream.push(u8::from(*is_dir));
            raw_stream.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            raw_stream.extend_from_slice(nb);

            if *is_dir {
                raw_stream.extend_from_slice(&0u64.to_le_bytes());
            } else {
                let data = fs::read(path).map_err(|e| e.to_string())?;
                raw_stream.extend_from_slice(&(data.len() as u64).to_le_bytes());
                raw_stream.extend_from_slice(&data);
            }
            if idx % 10 == 0 {
                let pct = (idx as f32) / (total.max(1) as f32) * 0.85;
                let msg = format!("Упаковка: {idx}/{total}");
                let _ = tx.send(WorkerEvent::Progress(pct, msg));
                ctx.request_repaint();
            }
        }

        let _ = tx.send(WorkerEvent::Progress(
            0.90,
            "Сжатие Zstd и шифрование...".into(),
        ));
        ctx.request_repaint();
        let compressed = zstd::stream::encode_all(Cursor::new(raw_stream), 6)
            .map_err(|e| e.to_string())?;

        let mut out_file = File::create(&out_path).map_err(|e| e.to_string())?;
        out_file.write_all(MAGIC).map_err(|e| e.to_string())?;

        if password.is_empty() {
            out_file.write_all(&[0]).map_err(|e| e.to_string())?;
            out_file.write_all(&compressed).map_err(|e| e.to_string())?;
        } else {
            let mut salt = [0u8; 16];
            let mut nonce_bytes = [0u8; 12];
            rand::rng().fill_bytes(&mut salt);
            rand::rng().fill_bytes(&mut nonce_bytes);

            let key = derive_key(&password, &salt);
            let cipher = Aes256Gcm::new(&key.into());
            let encrypted = cipher
                .encrypt(Nonce::from_slice(&nonce_bytes), compressed.as_slice())
                .map_err(|_| "Ошибка шифрования AES-256".to_owned())?;

            out_file.write_all(&[1]).map_err(|e| e.to_string())?;
            out_file.write_all(&salt).map_err(|e| e.to_string())?;
            out_file.write_all(&nonce_bytes).map_err(|e| e.to_string())?;
            out_file.write_all(&encrypted).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();

    let msg = match res {
        Ok(()) => format!("Создан архив: {}", out_path.display()),
        Err(e) => format!("Ошибка: {e}"),
    };
    let _ = tx.send(WorkerEvent::Finished(msg));
    ctx.request_repaint();
}

pub fn extract_nfmng_smart(
    arc_path: &Path,
    cur_dir: &Path,
    password: &str,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    let payload = decode_nfmng_payload(arc_path, password)?;
    let entries = read_nfmng_entries(arc_path, password)?;
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let target_dir = smart_target_dir(arc_path, cur_dir, &names);

    let mut cur = Cursor::new(payload);
    let mut count_buf = [0u8; 4];
    cur.read_exact(&mut count_buf).map_err(|e| e.to_string())?;
    let count = u32::from_le_bytes(count_buf) as usize;

    for i in 0..count {
        if i % 10 == 0 {
            let pct = (i as f32) / (count.max(1) as f32);
            let _ = tx.send(WorkerEvent::Progress(
                pct,
                format!("Распаковка: {i}/{count}"),
            ));
            ctx.request_repaint();
        }
        let mut kind = [0u8; 1];
        cur.read_exact(&mut kind).map_err(|e| e.to_string())?;
        let is_dir = kind[0] == 1;

        let mut len_buf = [0u8; 2];
        cur.read_exact(&mut len_buf).map_err(|e| e.to_string())?;
        let mut nb = vec![0u8; u16::from_le_bytes(len_buf) as usize];
        cur.read_exact(&mut nb).map_err(|e| e.to_string())?;
        let raw_name = String::from_utf8_lossy(&nb);

        let mut size_buf = [0u8; 8];
        cur.read_exact(&mut size_buf).map_err(|e| e.to_string())?;
        let size = u64::from_le_bytes(size_buf) as usize;

        if is_dir {
            if let Some(safe) = sanitize_rel_path(&raw_name) {
                let _ = fs::create_dir_all(target_dir.join(safe));
            }
        } else {
            let mut data = vec![0u8; size];
            cur.read_exact(&mut data).map_err(|e| e.to_string())?;
            if let Some(safe) = sanitize_rel_path(&raw_name) {
                let out = target_dir.join(safe);
                if let Some(p) = out.parent() {
                    let _ = fs::create_dir_all(p);
                }
                fs::write(&out, &data).map_err(|e| e.to_string())?;
            }
        }
    }
Ok(target_dir)
}
pub fn extract_nfmng_single_file(
    arc_path: &Path,
    target_name: &str,
    password: &str,
) -> Result<Vec<u8>, String> {
    let payload = decode_nfmng_payload(arc_path, password)?;
    let mut cur = Cursor::new(payload);
    let mut count_buf = [0u8; 4];
    cur.read_exact(&mut count_buf).map_err(|e| e.to_string())?;
    let count = u32::from_le_bytes(count_buf) as usize;

    for _ in 0..count {
        let mut kind = [0u8; 1];
        cur.read_exact(&mut kind).map_err(|e| e.to_string())?;
        let is_dir = kind[0] == 1;

        let mut len_buf = [0u8; 2];
        cur.read_exact(&mut len_buf).map_err(|e| e.to_string())?;
        let mut nb = vec![0u8; u16::from_le_bytes(len_buf) as usize];
        cur.read_exact(&mut nb).map_err(|e| e.to_string())?;
        let raw_name = String::from_utf8_lossy(&nb);

        let mut size_buf = [0u8; 8];
        cur.read_exact(&mut size_buf).map_err(|e| e.to_string())?;
        let size = u64::from_le_bytes(size_buf) as usize;

        if !is_dir && raw_name == target_name {
            let mut data = vec![0u8; size];
            cur.read_exact(&mut data).map_err(|e| e.to_string())?;
            return Ok(data);
        } else if !is_dir {
            cur.set_position(cur.position() + size as u64);
        }
    }
    Err("Файл не найден в архиве".to_owned())
}
