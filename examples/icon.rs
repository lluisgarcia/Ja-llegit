//! Development only: makes `assets/icon.ico` from `assets/icon.svg`.
//! Run it again after changing the drawing.
//!
//!     cargo run --example icon

use image::{ExtendedColorType, codecs::ico::{IcoEncoder, IcoFrame}};
use resvg::{tiny_skia, usvg};
use std::fs;

fn main() {
    let svg = fs::read("assets/icon.svg").unwrap();
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    // Every size is drawn from the original, not shrunk from a larger one.
    let frames: Vec<IcoFrame> = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256]
        .into_iter()
        .map(|size| {
            let mut pixmap = tiny_skia::Pixmap::new(size, size).unwrap();
            let scale = size as f32 / tree.size().width();
            resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
            let pixels: Vec<u8> = pixmap
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                })
                .collect();
            IcoFrame::as_png(&pixels, size, size, ExtendedColorType::Rgba8).unwrap()
        })
        .collect();
    let file = fs::File::create("assets/icon.ico").unwrap();
    IcoEncoder::new(file).encode_images(&frames).unwrap();
}
