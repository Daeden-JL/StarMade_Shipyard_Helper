//! Prints the parts a model file names and the turrets found among them:
//!
//!     cargo run -p yard-import --release --example turrets -- <file>
use yard_import::{find_turrets, read};

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let model = read(&path, &std::fs::read(&path).expect("readable file")).expect("a model");
    for (i, (part, range)) in model.parts.iter().zip(model.part_ranges()).enumerate() {
        println!("part {i:3}  {:6} triangles  {}", range.len(), part.name);
    }
    for (i, turret) in find_turrets(&model).iter().enumerate() {
        println!("turret {i}: body {:?}, barrels {:?}", turret.body, turret.barrels);
    }
}
