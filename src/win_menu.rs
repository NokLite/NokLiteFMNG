use std::env;
use std::process::Command;
use winreg::enums::*;
use winreg::RegKey;

pub fn register_system_integration() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.display().to_string();
    let icon_val = format!("\"{exe_str}\",0");
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    let (ext_key, _) = hkcu
        .create_subkey("Software\\Classes\\.nfmng")
        .map_err(|e| e.to_string())?;
    ext_key.set_value("", &"NokLiteFMNG.Archive").map_err(|e| e.to_string())?;

    let (prog_key, _) = hkcu
        .create_subkey("Software\\Classes\\NokLiteFMNG.Archive")
        .map_err(|e| e.to_string())?;
    prog_key.set_value("", &"Архив NokLiteFMNG").map_err(|e| e.to_string())?;

    let (p_icon, _) = prog_key.create_subkey("DefaultIcon").map_err(|e| e.to_string())?;
    p_icon.set_value("", &icon_val).map_err(|e| e.to_string())?;

    let (p_cmd, _) = prog_key
        .create_subkey("shell\\open\\command")
        .map_err(|e| e.to_string())?;
    p_cmd.set_value("", &format!("\"{exe_str}\" \"%1\"")).map_err(|e| e.to_string())?;

    let targets = [
        ("Software\\Classes\\*\\shell\\NokLitePack", "NokLiteFMNG: Сжать в .nfmng", "--pack"),
        ("Software\\Classes\\Directory\\shell\\NokLitePack", "NokLiteFMNG: Сжать в .nfmng", "--pack"),
        ("Software\\Classes\\*\\shell\\NokLiteExtract", "NokLiteFMNG: Умно распаковать", "--extract"),
    ];

    for (key_path, title, arg) in targets {
        let (key, _) = hkcu.create_subkey(key_path).map_err(|e| e.to_string())?;
        key.set_value("", &title).map_err(|e| e.to_string())?;
        key.set_value("Icon", &icon_val).map_err(|e| e.to_string())?;
        let (cmd_key, _) = key.create_subkey("command").map_err(|e| e.to_string())?;
        cmd_key.set_value("", &format!("\"{exe_str}\" {arg} \"%1\"")).map_err(|e| e.to_string())?;
    }

    let _ = Command::new("ie4uinit.exe").arg("-show").spawn();
    let _ = Command::new("ie4uinit.exe").arg("-ClearIconCache").spawn();
    Ok(())
}
