use image::{imageops::FilterType, GenericImageView, ImageBuffer, Rgba};
use std::fs;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logo.png");
    let _ = fs::create_dir_all("assets");

    if let Ok(img) = image::open("assets/logo.png") {
        let (w, h) = img.dimensions();
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0;
        let mut max_y = 0;
        let mut rgba = img.to_rgba8();

        for (x, y, px) in rgba.enumerate_pixels_mut() {
            if px[0] > 230 && px[1] > 230 && px[2] > 230 {
                px[3] = 0;
            } else {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }

        if max_x > min_x && max_y > min_y {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let side = cw.max(ch);
            let mut sq = ImageBuffer::from_pixel(side, side, Rgba([0, 0, 0, 0]));
            let ox = (side - cw) / 2;
            let oy = (side - ch) / 2;

            for y in 0..ch {
                for x in 0..cw {
                    sq.put_pixel(ox + x, oy + y, *rgba.get_pixel(min_x + x, min_y + y));
                }
            }
            let final_img = image::imageops::resize(&sq, 256, 256, FilterType::Lanczos3);
            let _ = final_img.save("assets/icon.png");
            let _ = final_img.save("assets/icon.ico");
        }
    }

    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        let _ = res.compile();
    }
}
