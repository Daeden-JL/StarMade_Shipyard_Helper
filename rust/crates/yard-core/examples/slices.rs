//! Prints an entity of a design level by level, seen from above, with a
//! letter for each block's shape: `#` whole block, `w` wedge, `c` corner,
//! `t` tetra, `h` hepta, `s` slab, `o` anything else.
//!
//!     cargo run -q --release -p yard-core --example slices -- <file.sment> <starmade config dir> <entity or -> [x0 y0 z0 x1 y1 z1]
//!
//! Rows run along z (the nose, +z, at the top), columns along x.
use yard_core::catalog::{Catalog, Shape};
use yard_core::{Blueprint, Pos};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cfg = std::path::PathBuf::from(&a[1]);
    let xml = std::fs::read_to_string(cfg.join("BlockConfig.xml")).expect("BlockConfig.xml");
    let props = std::fs::read_to_string(cfg.join("BlockTypes.properties")).expect("BlockTypes.properties");
    let catalog = Catalog::parse(&xml, &props).expect("catalog");
    let bp = Blueprint::from_sment(&std::fs::read(&a[0]).expect("readable file")).expect("a blueprint");
    let path = if a[2] == "-" { "" } else { a[2].as_str() };
    let e = &bp.entity(path).expect("entity").entity;
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    e.for_each(|p, b| {
        if !b.is_air() {
            for (i, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[i] = lo[i].min(v);
                hi[i] = hi[i].max(v);
            }
        }
    });
    if a.len() >= 9 {
        let n: Vec<i32> = a[3..9].iter().map(|v| v.parse().expect("a number")).collect();
        lo = [n[0], n[1], n[2]];
        hi = [n[3], n[4], n[5]];
    }
    println!("x {}..{}, y {}..{}, z {}..{}", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
    for y in (lo[1]..=hi[1]).rev() {
        println!("\nlevel y = {y}");
        for z in (lo[2]..=hi[2]).rev() {
            let row: String = (lo[0]..=hi[0])
                .map(|x| {
                    let b = e.get(Pos::new(x, y, z));
                    if b.is_air() {
                        return ' ';
                    }
                    match catalog.get(b.ty()).map(|d| (d.shape, d.slab)) {
                        Some((Shape::Cube, 0)) => '#',
                        Some((Shape::Cube, _)) => 's',
                        Some((Shape::Wedge, _)) => 'w',
                        Some((Shape::Corner, _)) => 'c',
                        Some((Shape::Tetra, _)) => 't',
                        Some((Shape::Hepta, _)) => 'h',
                        _ => 'o',
                    }
                })
                .collect();
            println!("z{z:5} |{}", row.trim_end());
        }
    }
}
