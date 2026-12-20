//! Where a design would hit a station when a shipyard loads it.
//!     cargo run -q --release -p yard-core --example yardfit -- <station DATA dir> <stem> <design.sment> <ax> <ay> <az> [orientation]
//! The anchor position counts from the station's core.
use std::collections::BTreeMap;
use yard_core::dock::{Dock, Piece, Placement, NO_TURN};
use yard_core::{smd3, Blueprint, Entity, Pos};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut station = Entity::new();
    for f in std::fs::read_dir(&a[0]).unwrap().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix(&format!("{}.", a[1])).and_then(|r| r.strip_suffix(".smd3")) else { continue };
        let n: Vec<i32> = rest.split('.').map(|v| v.parse().unwrap()).collect();
        smd3::read_region(&std::fs::read(f.path()).unwrap(), (n[0], n[1], n[2]), &mut station, None).unwrap();
    }
    println!("station: {} blocks, bounds {:?}", station.block_count(), station.bounds().map(|b| (b.min, b.max)));
    let at = Pos::new(a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
    let anchor = station.get(at);
    println!("at the anchor: type {} orientation {}", anchor.ty(), anchor.orientation());
    // A design as the game holds it: "<DATA dir>:<stem>" in place of a .sment file.
    let mut loose = Entity::new();
    let bp = if let Some((dir, stem)) = a[2].split_once(':') {
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix(&format!("{stem}.")).and_then(|r| r.strip_suffix(".smd3")) else { continue };
            let n: Vec<i32> = rest.split('.').map(|v| v.parse().unwrap()).collect();
            smd3::read_region(&std::fs::read(f.path()).unwrap(), (n[0], n[1], n[2]), &mut loose, None).unwrap();
        }
        None
    } else {
        Some(Blueprint::from_sment(&std::fs::read(&a[2]).unwrap()).unwrap())
    };
    let design = bp.as_ref().map_or(&loose, |bp| &bp.entity("").unwrap().entity);
    println!("design: {} blocks, bounds {:?}", design.block_count(), design.bounds().map(|b| (b.min.to_array(), b.max.to_array())));
    let given: Option<u8> = a.get(6).map(|v| v.parse().unwrap());
    for o in 0..24u8 {
        if given.is_some_and(|g| g != o) || (given.is_none() && o != anchor.orientation()) {
            continue;
        }
        let dock = Dock {
            rail: Piece { pos: at, ty: 679, orientation: o },
            docker: Piece { pos: Pos::new(0, 0, 0), ty: 1, orientation: 0 },
            turret: NO_TURN,
            moved: Placement::SAME,
            rotated: false,
        };
        let placed = dock.at_rest();
        let (mut hits, mut lo, mut hi) = (0u32, [i32::MAX; 3], [i32::MIN; 3]);
        let mut by_type: BTreeMap<u16, u32> = BTreeMap::new();
        let mut sample = Vec::new();
        design.for_each(|p, _| {
            let Some(cell) = placed.cell(p) else { return };
            let there = station.get(cell);
            if there.is_air() || cell == at {
                return;
            }
            hits += 1;
            *by_type.entry(there.ty()).or_default() += 1;
            let q = p.to_array();
            for i in 0..3 {
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
            if sample.len() < 12 {
                sample.push((q, cell.to_array(), there.ty()));
            }
        });
        println!("orientation {o}: core at {:?}, {hits} design blocks inside station blocks, design cells {lo:?}..{hi:?}, station types {by_type:?}", placed.cell(Pos::new(0, 0, 0)).map(Pos::to_array));
        for s in &sample {
            println!("   design {:?} -> station {:?} type {}", s.0, s.1, s.2);
        }
        // Docked parts, and how close the nearest station blocks come.
        if let (Some(cfg), Some(bp)) = (a.get(7), bp.as_ref()) {
            use yard_core::catalog::Catalog;
            use yard_core::collide::CatalogShapes;
            use yard_core::links::{Kind, Rules};
            let cfg = std::path::PathBuf::from(cfg);
            let catalog = Catalog::parse(&std::fs::read_to_string(cfg.join("BlockConfig.xml")).unwrap(), &std::fs::read_to_string(cfg.join("BlockTypes.properties")).unwrap()).unwrap();
            let rules = Rules::new(&catalog, Kind::Ship);
            let shapes = CatalogShapes::new(&catalog);
            let rig = yard_core::rig::Rig::new(bp, |ty| rules.is_track(ty), &shapes);
            let entities = rig.entities(bp);
            for part in rig.parts.iter() {
                let into = placed.then(&part.placed);
                let (mut inside, mut off, mut near, mut shown) = (0, 0, [0u32; 4], Vec::new());
                entities[part.entity].for_each(|p, _| {
                    let Some(cell) = into.cell(p) else { off += 1; return };
                    if cell == at { return; }
                    if !station.get(cell).is_air() {
                        inside += 1;
                        if shown.len() < 5 { shown.push((p.to_array(), cell.to_array(), catalog.name(station.get(cell).ty()).to_string())); }
                        return;
                    }
                    for r in 1..=3i32 {
                        let mut found = false;
                        'scan: for dx in -r..=r { for dy in -r..=r { for dz in -r..=r {
                            let c = cell.offset(dx, dy, dz);
                            if c != at && !station.get(c).is_air() { found = true; break 'scan; }
                        }}}
                        if found {
                            near[r as usize] += 1;
                            if r == 1 && shown.len() < 5 { shown.push((p.to_array(), cell.to_array(), "next to a station block".to_string())); }
                            break;
                        }
                    }
                });
                println!("   part [{}]: {inside} inside station blocks, {off} off grid, within 1/2/3 cells of one: {}/{}/{} {:?}", part.path, near[1], near[2], near[3], shown);
            }
        }
    }
}
