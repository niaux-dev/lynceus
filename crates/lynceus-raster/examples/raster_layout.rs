//! Debug: read a PNG, print what the raster front-end found and the layout of the scene.
//! cargo run -p lynceus-raster --example raster_layout -- fig.png [dpi]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&a[1]).unwrap();
    let opts = lynceus_raster::RasterOptions {
        dpi: a.get(2).and_then(|s| s.parse().ok()),
    };
    let g = lynceus_raster::decode_png(&bytes).unwrap();
    let f = lynceus_raster::analyse(&g, &opts);
    eprintln!("dpi {:.1} frames {}", f.dpi, f.frames.len());
    for (fr, ts) in f.frames.iter().zip(&f.ticks) {
        eprintln!("  frame px {:?} ticks {}", fr.bbox(), ts.len());
        if std::env::var_os("LYNCEUS_RASTER_DEBUG").is_some() {
            for t in ts {
                eprintln!(
                    "    tick side {} pos {:.2} len {:.2} out {}",
                    t.side, t.pos, t.len, t.outward
                );
            }
        }
    }
    for l in &f.labels {
        eprintln!(
            "  label {:?} at {:.1},{:.1}",
            l.text(),
            l.chars[0].x0,
            l.chars[0].baseline
        );
    }
    let scene = lynceus_raster::to_scene(&g, &f, String::new());
    if a.iter().any(|s| s == "--scene") {
        print!("{}", scene.to_text());
    }
    let lay = lynceus_layout::layout(&scene);
    if a.iter().any(|s| s == "--json") {
        println!("{}", lay.to_json());
    } else {
        print!("{}", lay.to_text());
    }
}
