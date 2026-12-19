//! Writes the blocks a model file turns into, one "x y z" per line (with
//! "i" after an inside block), so two runs can be compared:
//!
//!     cargo run -p yard-import --release --example cells -- <file> <longest> <shell thickness, 0 for solid> <out file> [straighten]
use yard_import::{read, voxelize, Options};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).expect("readable file");
    let model = read(&a[0], &bytes).expect("a model");
    let shell: u8 = a[2].parse().expect("a thickness");
    let options = Options { longest: a[1].parse().expect("a size"), solid: shell == 0, shell: shell.max(1), straighten: a.get(4).is_some_and(|w| w == "straighten"), ..Options::default() };
    let voxels = voxelize(&model, &options).expect("blocks");
    let mut out = String::new();
    for c in &voxels.cells {
        out.push_str(&format!("{} {} {}{}\n", c.pos[0], c.pos[1], c.pos[2], if c.inside { " i" } else { "" }));
    }
    std::fs::write(&a[3], out).expect("writable file");
    println!("{} triangles, grid {:?}, {} blocks ({} inside)", model.triangles.len(), voxels.size, voxels.cells.len(), voxels.cells.iter().filter(|c| c.inside).count());
}
