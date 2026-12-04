//! Render a model on the Bambu Lab A1 plate in the official app's look.
//!
//! cargo run -p bambu-render --example render_png -- <model.stl> <out.png> [view]
//!   view: default|top|bottom|front|rear|left|right|iso (default: default)
//!   options: --selected  --hovered  --light  --size WxH  --scale S  --plates N
//!            --color RRGGBB  --printer "Bambu Lab A1"  --wireframe  --ortho
//!            --offset X,Y (move the model, mm)  --thumbnail

use bambu_render::*;
use glam::{Mat4, Vec3};
use std::sync::Arc;

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut pos = vec![];
    let (mut selected, mut hovered, mut theme, mut size, mut scale, mut plates, mut wire, mut ortho, mut thumb) =
        (false, false, Theme::Dark, (1600u32, 1000u32), 1.0f32, 1usize, false, false, false);
    let mut color = [0.0, 0xae as f32 / 255.0, 0x42 as f32 / 255.0, 1.0];
    let mut printer = "Bambu Lab A1".to_string();
    let mut offset = (0.0f32, 0.0f32);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--selected" => selected = true,
            "--hovered" => hovered = true,
            "--light" => theme = Theme::Light,
            "--wireframe" => wire = true,
            "--ortho" => ortho = true,
            "--thumbnail" => thumb = true,
            "--size" => {
                let v = it.next().expect("--size WxH");
                let (w, h) = v.split_once('x').expect("WxH");
                size = (w.parse().unwrap(), h.parse().unwrap());
            }
            "--scale" => scale = it.next().unwrap().parse().unwrap(),
            "--plates" => plates = it.next().unwrap().parse().unwrap(),
            "--printer" => printer = it.next().unwrap().clone(),
            "--offset" => {
                let v = it.next().unwrap();
                let (x, y) = v.split_once(',').unwrap();
                offset = (x.parse().unwrap(), y.parse().unwrap());
            }
            "--color" => {
                let h = it.next().unwrap();
                let v = u32::from_str_radix(h.trim_start_matches('#'), 16).unwrap();
                color = [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0];
            }
            _ => pos.push(a.clone()),
        }
    }
    if pos.len() < 2 {
        eprintln!("usage: render_png <model.stl> <out.png> [view] [--selected] [--light] [--size WxH] [--scale S] [--plates N]");
        std::process::exit(2);
    }
    let view = pos.get(2).map(|v| StandardView::from_name(v).expect("unknown view")).unwrap_or(StandardView::Default);

    let bed = Arc::new(BedSpec::bambu(&printer).unwrap_or_else(|e| {
        eprintln!("bed: {e}; using a plain 256 mm bed");
        BedSpec::rect(256.0, 256.0, 256.0)
    }));
    let pb = bed.printable_box();
    // "none": an empty plate.
    let empty = pos[0] == "none";
    let mesh = Arc::new(if empty { bambu_core::Mesh::default() } else { assets::load_stl(std::path::Path::new(&pos[0])).expect("model") });
    let mb = if empty { bambu_core::Aabb { min: [0.0; 3], max: [0.0; 3] } } else { mesh.aabb() };
    // Lay the model on the plate centre.
    let t = Mat4::from_translation(Vec3::new(
        pb.center().x - mb.center().x + offset.0,
        pb.center().y - mb.center().y + offset.1,
        -mb.min[2],
    ));

    let mut scene = Scene::new(theme);
    scene.bed = Some(bed.clone());
    let size_xy = pb.size();
    for (i, o) in plate_origins(plates, size_xy.x, size_xy.y).into_iter().enumerate() {
        let mut p = Plate::new(i as u32, o, i == 0);
        p.delete_disabled = plates == 1;
        scene.plates.push(p);
    }
    let mut obj = SceneObject::new(MeshRef::new(1, mesh.clone()), t, color);
    obj.state.selected = selected;
    obj.state.hovered = hovered;
    obj.object_id = 0;
    obj.plate_index = 0;
    obj.print_volume = scene.plate_volume(&scene.plates[0]);
    let obj_box = obj.world_aabb();
    if !empty {
        scene.objects.push(obj);
    }
    if selected && !empty {
        scene.selection_box = Some(obj_box);
    }
    scene.wireframe = wire;

    let mut r = Renderer::new().expect("renderer");
    println!("GPU: {}", Renderer::adapter_name().unwrap_or_default());
    let t0 = std::time::Instant::now();
    if thumb {
        let (s, cam) = thumbnail::plate_thumbnail(&scene, 0, size.0, size.1);
        let png = r.render_png(&s, &cam, size.0, size.1).expect("render");
        std::fs::write(&pos[1], png).expect("write");
        println!("thumbnail written to {} in {:.1} ms", pos[1], t0.elapsed().as_secs_f64() * 1e3);
        return;
    }
    let plate_vol = scene.plate_volume(&scene.plates[0]).unwrap();
    let logical = [size.0 as f64 / scale as f64, size.1 as f64 / scale as f64];
    let mut cam = Camera::for_plate(&plate_vol, logical);
    if ortho {
        cam.projection = Projection::Orthographic;
    }
    if view != StandardView::Default {
        cam.select_view(view);
        cam.zoom_to_plate(&plate_vol);
    }
    let scene = Arc::new(scene);
    let frame = r.render(&scene, &cam, size.0, size.1, scale).expect("render");
    println!("first frame {:.1} ms (includes uploads)", t0.elapsed().as_secs_f64() * 1e3);
    let frame2 = r.render(&scene, &cam, size.0, size.1, scale).expect("render");
    println!("steady frame: {:?}", frame2.stats);
    std::fs::write(&pos[1], frame.to_png().unwrap()).expect("write");
    println!("wrote {} ({}x{})", pos[1], frame.width, frame.height);
}
