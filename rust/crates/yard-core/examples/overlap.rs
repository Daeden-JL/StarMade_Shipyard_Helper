//! For every docked part of one design: how many of its blocks share a cell
//! with a block of the part it is docked to, as saved.
//!
//!     cargo run -q --release -p yard-core --example overlap -- <file.sment> <starmade config dir>

use yard_core::catalog::Catalog;
use yard_core::collide::CatalogShapes;
use yard_core::links::{Kind, Rules};
use yard_core::rig::Rig;
use yard_core::Blueprint;

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a .sment file");
    let cfg = std::path::PathBuf::from(args.next().expect("config directory"));
    let xml = std::fs::read_to_string(cfg.join("BlockConfig.xml")).expect("BlockConfig.xml");
    let props = std::fs::read_to_string(cfg.join("BlockTypes.properties")).expect("BlockTypes.properties");
    let catalog = Catalog::parse(&xml, &props).expect("catalog");
    let rules = Rules::new(&catalog, Kind::Ship);
    let shapes = CatalogShapes::new(&catalog);
    let bp = Blueprint::from_sment(&std::fs::read(&file).expect("readable")).expect("a blueprint");
    let rig = Rig::new(&bp, |ty| rules.is_track(ty), &shapes);
    let entities = rig.entities(&bp);
    for (i, part) in rig.parts.iter().enumerate().skip(1) {
        let parent = &rig.parts[part.parent];
        let into_parent = parent.placed.back().then(&part.placed);
        let (mut shared, mut off_grid, mut shown) = (0, 0, Vec::new());
        entities[part.entity].for_each(|pos, block| {
            let Some(cell) = into_parent.cell(pos) else {
                off_grid += 1;
                return;
            };
            let there = entities[parent.entity].get(cell);
            if there.ty() != 0 {
                shared += 1;
                if shown.len() < 6 {
                    shown.push(format!("{} {:?} on {} {:?}", catalog.name(block.ty()), pos.to_array(), catalog.name(there.ty()), cell.to_array()));
                }
            }
        });
        let dock = part.dock.as_ref().unwrap();
        println!("[{}] {:?} overlapping={} shares {shared} cells, {off_grid} off grid; docker {:?} on rail {:?} ({}); {}", part.path, part.motion(), part.overlapping, dock.docker.pos.to_array(), dock.rail.pos.to_array(), catalog.name(dock.rail.ty), shown.join("; "));
        let _ = i;
    }
}
