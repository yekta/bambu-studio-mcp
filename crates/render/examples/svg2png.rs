//! Rasterize an SVG with the renderer's SVG path (debugging plate textures).
//! cargo run -p bambu-render --example svg2png -- <in.svg> <out.png> [max_px]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let px = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let img = bambu_render::assets::rasterize_svg(std::path::Path::new(&a[0]), px).expect("svg");
    image::save_buffer(&a[1], &img.rgba, img.width, img.height, image::ExtendedColorType::Rgba8).expect("png");
    println!("{}x{}", img.width, img.height);
}
