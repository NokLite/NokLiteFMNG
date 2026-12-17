mod app;
mod archive;
mod i18n;
mod iso;
mod nfmng;
mod ui;
mod win_menu;

use app::NokLiteApp;
use archive::{extract_any_smart, ArchiveKind};
use eframe::egui;
use nfmng::pack_paths_to_nfmng;
use std::path::PathBuf;
use std::sync::mpsc;

fn load_app_icon() -> egui::IconData {
    if let Ok(img) = image::open("assets/icon.png") {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        return egui::IconData {
            rgba: rgba.into_raw(),
            width: w,
            height: h,
        };
    }
    egui::IconData::default()
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let mut startup_arc = None;

    if args.len() >= 3 {
        let target = PathBuf::from(&args[2]);
        let (tx, _rx) = mpsc::channel();
        let ctx = egui::Context::default();

        if args[1] == "--pack" && target.exists() {
            let parent = target.parent().unwrap_or(&target).to_path_buf();
            let stem = target
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("archive");
            let out = parent.join(format!("{stem}.nfmng"));
            pack_paths_to_nfmng(vec![target], out, String::new(), tx, ctx);
            return Ok(());
        } else if args[1] == "--extract" {
            if let Some(kind) = ArchiveKind::from_path(&target) {
                let parent = target.parent().unwrap_or(&target).to_path_buf();
                extract_any_smart(
                    target,
                    kind,
                    parent,
                    String::new(),
                    tx,
                    ctx,
                );
                return Ok(());
            }
        }
    } else if args.len() == 2 {
        startup_arc = Some(PathBuf::from(&args[1]));
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 620.0])
            .with_icon(load_app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "NokLiteFMNG",
        options,
        Box::new(move |cc| Ok(Box::new(NokLiteApp::new(cc, startup_arc)))),
    )
}
