//! Turns an uploaded 3D model into a new design: the model is read and cut
//! into blocks, and each block gets the hull block whose colour is nearest.

use std::collections::HashMap;
use yard_core::catalog::{Catalog, Shape};
use yard_core::{Block, Blueprint, Pos};
use yard_import::{Options, Up};

/// The hull block used where the model has no colour.
const PLAIN: &str = "Grey Basic Armor";

/// The blocks a model can be made of: one plain cube of every basic hull
/// colour, with the average colour of its textures.
pub fn hull_palette(catalog: &Catalog, colours: &HashMap<u16, [u8; 3]>) -> Vec<(u16, [u8; 3])> {
    catalog
        .all()
        .filter(|d| d.shape == Shape::Cube && d.slab == 0 && d.placeable && !d.deprecated && !d.transparent)
        .filter(|d| d.category.starts_with("General/Hulls/Basic/") && !d.category.ends_with("/Glass"))
        .filter_map(|d| colours.get(&d.id).map(|c| (d.id, *c)))
        .collect()
}

/// What the player chose in the import dialog.
#[derive(Clone, Debug)]
pub struct Choices {
    pub longest: u32,
    pub solid: bool,
    /// How thick the shell of a hollow result is, in blocks.
    pub shell: u8,
    /// None takes the file format's own habit.
    pub up: Option<Up>,
    pub turn: u8,
    pub mirror: bool,
    /// Wedges and corners where the model slants.
    pub smooth: bool,
    /// With smoothing: the edges of steps up to this many blocks high are
    /// beveled with wedges, where the model's own slope fits none. 0 for none.
    pub step: u8,
    /// With smoothing: slabs too, where the model lies nearly flat part of
    /// the way up a block.
    pub slabs: bool,
    /// With smoothing: after the model's own slopes are shaped, a pass of
    /// the Smooth tool's smoothing over each entity, for the steps left.
    pub finish: bool,
    /// Lay nearly flat faces flat before cutting (see `yard_import::Options::straighten`).
    pub straighten: bool,
    /// Make the turrets the file names docked entities of their own, their
    /// barrels docked to them in turn (see `yard_import::find_turrets`).
    pub turrets: bool,
}

/// What [`ship_from_model`] gives back when the progress callback asked it to stop.
pub const STOPPED: &str = "Stopped. No design was made.";

/// How many steps [`ship_from_model`] tells its progress callback about.
pub const STEPS: u32 = 3;

/// Reads a model file and builds a ship from it. Returns the blueprint and
/// the notes to show the player. `step` hears of each of the [`STEPS`] steps
/// as it starts (its number from 1, and what it is) and stops the work by
/// answering false.
#[allow(clippy::too_many_arguments)]
pub fn ship_from_model(
    catalog: &Catalog,
    shaper: &yard_core::smooth::Shaper,
    palette: &[(u16, [u8; 3])],
    game_version: &str,
    name: &str,
    file_name: &str,
    bytes: &[u8],
    choices: &Choices,
    step: &dyn Fn(u32, &str) -> bool,
) -> Result<(Blueprint, Vec<String>), String> {
    build(catalog, shaper, palette, game_version, name, file_name, bytes, choices, step).map(|(bp, notes, _, _)| (bp, notes))
}

/// The ship [`ship_from_model`] makes, for showing before it is made, and
/// the size the model has in its file: along the ship's width, height and
/// length, in the file's own units.
pub fn preview_from_model(
    catalog: &Catalog,
    shaper: &yard_core::smooth::Shaper,
    palette: &[(u16, [u8; 3])],
    game_version: &str,
    file_name: &str,
    bytes: &[u8],
    choices: &Choices,
) -> Result<(Blueprint, Option<[f64; 3]>), String> {
    build(catalog, shaper, palette, game_version, "Preview", file_name, bytes, choices, &|_, _| true).map(|(bp, _, _, own)| (bp, own))
}

/// The blocks of a model as a piece to fit into another design: what
/// [`ship_from_model`] makes, but with the model's own block in the cell
/// where a ship has its core. Its origin is that cell, near its middle.
#[allow(clippy::too_many_arguments)]
pub fn piece_from_model(
    catalog: &Catalog,
    shaper: &yard_core::smooth::Shaper,
    palette: &[(u16, [u8; 3])],
    game_version: &str,
    name: &str,
    file_name: &str,
    bytes: &[u8],
    choices: &Choices,
    step: &dyn Fn(u32, &str) -> bool,
) -> Result<(Blueprint, Vec<String>), String> {
    // A piece is hull to place: its turrets stay part of it.
    let choices = &Choices { turrets: false, ..choices.clone() };
    let (mut bp, notes, middle, _) = build(catalog, shaper, palette, game_version, name, file_name, bytes, choices, step)?;
    let root = &mut bp.root;
    root.entity.set(Pos::new(0, 0, 0), middle);
    root.header.refresh(&root.entity);
    Ok((bp, notes))
}

/// Makes the ship, and gives the block the model has in the core's cell.
#[allow(clippy::too_many_arguments)]
fn build(
    catalog: &Catalog,
    shaper: &yard_core::smooth::Shaper,
    palette: &[(u16, [u8; 3])],
    game_version: &str,
    name: &str,
    file_name: &str,
    bytes: &[u8],
    choices: &Choices,
    step: &dyn Fn(u32, &str) -> bool,
) -> Result<(Blueprint, Vec<String>, Block, Option<[f64; 3]>), String> {
    if !step(1, "Reading the model file") {
        return Err(STOPPED.into());
    }
    let model = yard_import::read(file_name, bytes).map_err(|e| e.to_string())?;
    let options = Options { longest: choices.longest, solid: choices.solid, shell: choices.shell, up: choices.up, turn: choices.turn % 4, mirror: choices.mirror, smooth: choices.smooth, straighten: choices.straighten };
    let own = yard_import::measure(&model, &options);
    if !step(2, &format!("Cutting {} triangles into blocks", model.triangles.len())) {
        return Err(STOPPED.into());
    }
    // With turrets, the hull, each turret's body and its barrels are cut
    // apart, so each comes out whole where they run into each other; then
    // they are laid into one grid again, each cell knowing whose it is.
    let turrets = if choices.turrets && model.blocks.is_none() { yard_import::find_turrets(&model) } else { Vec::new() };
    let mut owner: HashMap<[u16; 3], u32> = HashMap::new();
    let mut voxels = None;
    if !turrets.is_empty() {
        let group_of = yard_import::turret_groups(&model, &turrets);
        let mut cut = yard_import::voxelize_groups(&model, &options, &group_of, 1 + 2 * turrets.len() as u32).map_err(|e| e.to_string())?;
        if let Some(mut hull) = cut[0].take() {
            // The hull keeps a cell a turret shares with it, and barrels one the body shares with them.
            let mut taken: std::collections::HashSet<[u16; 3]> = hull.cells.iter().map(|c| c.pos).collect();
            for t in 0..turrets.len() as u32 {
                for group in [2 + 2 * t, 1 + 2 * t] {
                    let Some(part) = cut[group as usize].take() else { continue };
                    for cell in part.cells {
                        if taken.insert(cell.pos) {
                            owner.insert(cell.pos, group);
                            hull.cells.push(cell);
                        }
                    }
                }
            }
            voxels = Some(hull);
        }
    }
    let voxels = match voxels {
        Some(voxels) => voxels,
        None => yard_import::voxelize(&model, &options).map_err(|e| e.to_string())?,
    };
    if !step(3, &format!("Colouring and shaping {} blocks", voxels.cells.len())) {
        return Err(STOPPED.into());
    }
    if voxels.cells.is_empty() {
        return Err("The model came out with no blocks.".to_string());
    }
    let plain = catalog.by_name(PLAIN).map(|d| d.id).or_else(|| palette.first().map(|p| p.0)).ok_or("The server has no hull blocks to build with.")?;
    let matcher = yard_import::Matcher::new(palette);
    // The ship core goes in the filled cell nearest the middle of the grid,
    // so it sits inside the hull; its cell is the origin of the design.
    let middle = voxels.size.map(|n| (n as f32 - 1.0) / 2.0);
    let core = voxels
        .cells
        .iter()
        .filter(|c| c.partial.is_none() && !owner.contains_key(&c.pos))
        .min_by(|a, b| {
            let d = |c: &yard_import::Cell| (0..3).map(|i| (c.pos[i] as f32 - middle[i]).powi(2)).sum::<f32>();
            d(a).total_cmp(&d(b))
        })
        .map(|c| c.pos.map(|v| v as i32))
        .expect("there are cells");
    let mut bp = Blueprint::new_ship(name, game_version);
    let entity = &mut bp.root.entity;
    let mut by_colour: HashMap<[u8; 3], u16> = HashMap::new();
    let families = crate::smoothing::families(catalog);
    // How many blocks of each shape there are, for the note.
    let mut shaped = 0usize;
    let present: std::collections::HashSet<[i32; 3]> = if choices.smooth { voxels.cells.iter().map(|c| c.pos.map(i32::from)).collect() } else { Default::default() };
    // First the shape of every block on its own: what the model's slope fits,
    // or the bevel of a step's edge.
    let mut shapes: Vec<Option<yard_core::smooth::Form>> = Vec::with_capacity(voxels.cells.len());
    for cell in &voxels.cells {
        let open = |side: usize| {
            let d = yard_core::shape::SIDE_DIRS[side];
            !present.contains(&[cell.pos[0] as i32 + d[0], cell.pos[1] as i32 + d[1], cell.pos[2] as i32 + d[2]])
        };
        let planned = cell.partial.and_then(|samples| yard_core::smooth::best_form_with(samples, open, choices.slabs));
        // Where the model's own slope fits no wedge (a gentle one), bevel the edge of the step.
        let planned = planned.or_else(|| {
            if cell.air == 0 || choices.step == 0 || choices.finish {
                return None;
            }
            let near = |d: [i32; 3]| present.contains(&[cell.pos[0] as i32 + d[0], cell.pos[1] as i32 + d[1], cell.pos[2] as i32 + d[2]]);
            yard_core::smooth::bevel(cell.air, near, choices.step).and_then(|mask| yard_core::smooth::best_form(mask, open))
        });
        shapes.push(planned);
    }
    // Then the inside corners, where two beveled rows meet and the block
    // between them stands up: decided by what the rows became.
    if choices.smooth && choices.step > 0 && !choices.finish {
        let shaped_at: HashMap<[i32; 3], u64> =
            voxels.cells.iter().zip(&shapes).filter_map(|(c, f)| f.map(|f| (c.pos.map(i32::from), f.samples))).collect();
        for (cell, shape) in voxels.cells.iter().zip(shapes.iter_mut()) {
            if shape.is_some() || cell.air == 0 {
                continue;
            }
            let at = |d: [i32; 3]| [cell.pos[0] as i32 + d[0], cell.pos[1] as i32 + d[1], cell.pos[2] as i32 + d[2]];
            let neighbour = |d: [i32; 3]| shaped_at.get(&at(d)).copied().or_else(|| present.contains(&at(d)).then_some(u64::MAX));
            let open = |side: usize| !present.contains(&at(yard_core::shape::SIDE_DIRS[side]));
            *shape = yard_core::smooth::inside_corner(cell.air, neighbour).and_then(|mask| yard_core::smooth::best_form(mask, open));
        }
    }
    let mut middle = Block::new(plain, 0, false);
    for (cell, planned) in voxels.cells.iter().zip(shapes) {
        let ty = match cell.colour {
            Some(colour) => *by_colour.entry(colour).or_insert_with(|| matcher.nearest(colour).unwrap_or(plain)),
            None => plain,
        };
        let at = Pos::new(cell.pos[0] as i32 - core[0], cell.pos[1] as i32 - core[1], cell.pos[2] as i32 - core[2]);
        let mut block = Block::new(ty, 0, false);
        if let Some(form) = planned {
            // A block of the shape in the colour's own family, or the whole block.
            if let Some(&shaped_ty) = families.get(&ty).and_then(|family| family.get(&(form.shape, form.slab))) {
                block = Block::new(shaped_ty, form.orientation, false);
                shaped += 1;
            }
        }
        if at == Pos::new(0, 0, 0) {
            // The core's cell: the ship keeps its core there.
            middle = block;
            continue;
        }
        entity.set(at, block);
    }
    let header_entity = &bp.root.entity;
    let mut header = bp.root.header.clone();
    header.refresh(header_entity);
    bp.root.header = header;
    let mut notes = voxels.notes;
    // The model's own notes are in there already.
    notes.extend(model.notes.iter().filter(|n| !notes.contains(n)).cloned().collect::<Vec<_>>());
    // Per turret made, the cells its barrels lift through: nothing is put there later.
    let mut keep_clear: HashMap<String, std::collections::BTreeSet<Pos>> = HashMap::new();
    if !turrets.is_empty() && !owner.is_empty() {
        let at = |pos: [u16; 3]| Pos::new(pos[0] as i32 - core[0], pos[1] as i32 - core[1], pos[2] as i32 - core[2]);
        let (mut made, mut with_barrels, mut cleared, mut failed, mut stayed) = (0, 0, 0usize, Vec::new(), Vec::new());
        for t in 0..turrets.len() as u32 {
            let cells_of = |group: u32| -> std::collections::BTreeSet<Pos> { owner.iter().filter(|(_, g)| **g == group).map(|(p, _)| at(*p)).collect() };
            let (body, barrels) = (cells_of(1 + 2 * t), cells_of(2 + 2 * t));
            match dock_turret(&mut bp, catalog, &body, &barrels) {
                Ok(Barrels::Docked(cut, turret, swept)) => {
                    made += 1;
                    with_barrels += 1;
                    cleared += cut;
                    keep_clear.entry(turret).or_default().extend(swept);
                }
                Ok(Barrels::None) => made += 1,
                Ok(Barrels::Stayed(why)) => {
                    made += 1;
                    stayed.push(why);
                }
                Err(why) => failed.push(why),
            }
        }
        if made > 0 {
            notes.push(format!(
                "Found {made} turret{} in the file and docked {} to the ship on a turret axis{}. {} no AI settings yet; set them in the game.",
                if made == 1 { "" } else { "s" },
                if made == 1 { "it" } else { "them" },
                match with_barrels {
                    0 => String::new(),
                    n if n == made => ", the barrels docked to the turret in turn so they can tilt".to_string(),
                    n => format!(", {n} with barrels docked to the turret in turn so they can tilt"),
                },
                if made == 1 { "It has" } else { "They have" }
            ));
        }
        if cleared > 0 {
            notes.push(format!("{cleared} blocks of the turrets were taken out of the way of their barrels, so the barrels can lift up to {LIFT_DEGREES} degrees."));
        }
        if let Some(why) = stayed.first() {
            notes.push(format!("The barrels of {} turret{} stayed part of the turret ({why}).", stayed.len(), if stayed.len() == 1 { "" } else { "s" }));
        }
        if let Some(why) = failed.first() {
            notes.push(format!("{} turret{} the file names stayed part of the hull ({why}).", failed.len(), if failed.len() == 1 { "" } else { "s" }));
        }
    }
    if choices.smooth && choices.finish {
        // The steps the model's own slopes left: what the Smooth tool does, over each entity.
        let opts = yard_core::smooth::Smoothing { step: choices.step.max(1), inside: true, sharpen: false, slabs: choices.slabs };
        let paths: Vec<String> = bp.entities().into_iter().map(|(path, _)| path).collect();
        // Where each entity sits, so that a block added to one is never put
        // where a block of another already is: each is smoothed by itself and
        // knows nothing of the turret its barrel rests against.
        let rules = yard_core::links::Rules::new(catalog, yard_core::links::Kind::Ship);
        let shapes = yard_core::collide::CatalogShapes::new(catalog);
        let placed: HashMap<String, yard_core::dock::Placement> =
            yard_core::rig::Rig::new(&bp, |ty| rules.is_track(ty), &shapes).parts.into_iter().map(|p| (p.path, p.placed)).collect();
        for path in paths {
            let Some(part) = bp.entity(&path) else { continue };
            let mut planned = yard_core::smooth::smooth_entity_opts(&part.entity, &opts, |b| shaper.whole(b), |b, f| shaper.reshape(b, f), |b| shaper.samples(b));
            if let Some(mine) = placed.get(&path) {
                let others: Vec<(yard_core::dock::Placement, &yard_core::Entity)> = bp
                    .entities()
                    .into_iter()
                    .filter(|(other, _)| *other != path)
                    .filter_map(|(other, e)| Some((placed.get(&other)?.back().then(mine), &e.entity)))
                    .collect();
                let clear = keep_clear.get(&path);
                planned.retain(|(at, _)| {
                    // A block that only changes shape takes up no new place.
                    if !part.entity.get(*at).is_air() {
                        return true;
                    }
                    !clear.is_some_and(|cells| cells.contains(at)) && !others.iter().any(|(into, entity)| into.cell(*at).is_some_and(|there| !entity.get(there).is_air()))
                });
            }
            let Some(part) = bp.entity_mut(&path) else { continue };
            for (at, block) in planned {
                part.entity.set(at, block);
            }
            part.header.refresh(&part.entity);
        }
        // The core's cell stays as the model had it.
        shaped = 0;
        for (_, part) in bp.entities() {
            part.entity.for_each(|_, b| shaped += usize::from(shaper.samples(b).is_some_and(|s| s != u64::MAX) && shaper.reshape(b, &yard_core::smooth::forms()[0]).is_some()));
        }
    }
    if choices.smooth {
        notes.push(format!("Shaped: {shaped} blocks are wedges, corners, tetras, heptas{}.", if choices.slabs { " and slabs" } else { "" }));
    }
    notes.push(format!("Made of {} blocks, {} by {} by {}.", voxels.cells.len(), voxels.size[0], voxels.size[1], voxels.size[2]));
    Ok((bp, notes, middle, own))
}

/// Cuts a turret out of the main entity and docks it back on a turret axis,
/// then cuts its barrels out of the turret and docks them to it the same
/// way, on an axis across the barrels so they tilt. `body` and `barrels`
/// are the cells of each, in the main entity's coordinates. Says whether
/// the barrels were docked too; an error is why the turret stayed where it
/// was, in words.
fn dock_turret(bp: &mut Blueprint, catalog: &Catalog, body: &std::collections::BTreeSet<Pos>, barrels: &std::collections::BTreeSet<Pos>) -> Result<Barrels, String> {
    use yard_core::shape::SIDE_DIRS;
    if body.is_empty() {
        return Err("nothing of its body is outside the hull".into());
    }
    let all: std::collections::BTreeSet<Pos> = body.union(barrels).copied().collect();
    let (lo, hi) = bounds(&all);
    // The side that rests on the ship: the one with most of the hull right behind it.
    let root = &bp.root.entity;
    let behind = |side: usize| {
        let d = SIDE_DIRS[side];
        all.iter().filter(|p| (1..=2).any(|k| {
            let q = p.offset(d[0] * k, d[1] * k, d[2] * k);
            !all.contains(&q) && !root.get(q).is_air()
        })).count()
    };
    let base = (0..6).max_by_key(|side| (behind(*side), std::cmp::Reverse(*side))).expect("six sides");
    if behind(base) == 0 {
        return Err("it does not touch the hull".into());
    }
    // The turret turns about the middle of its body.
    let (body_lo, body_hi) = bounds(body);
    let body_middle = Pos::new((body_lo.x + body_hi.x).div_euclid(2), (body_lo.y + body_hi.y).div_euclid(2), (body_lo.z + body_hi.z).div_euclid(2));
    let (child, core) = cut_out(bp, catalog, "", &all, lo, hi, base, body_middle, None)?;
    if barrels.is_empty() {
        return Ok(Barrels::None);
    }
    // The barrels, in the new turret's own coordinates.
    let moved = |p: &Pos| Pos::new(p.x - core.x, p.y - core.y, p.z - core.z);
    let barrels: std::collections::BTreeSet<Pos> = barrels.iter().map(moved).collect();
    let (lo, hi) = bounds(&barrels);
    let size = [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z];
    // They tilt about the direction that is neither the turret's own axis
    // nor the way they point.
    let turns = base / 2;
    let points = (0..3).filter(|a| *a != [2, 1, 0][turns]).max_by_key(|a| size[*a]).expect("two directions");
    let across = (0..3).find(|a| *a != [2, 1, 0][turns] && *a != points).expect("a third direction");
    // SIDE_DIRS goes z, y, x in pairs: the positive side across.
    let side = [4, 2, 0][across];
    // The pivot goes at the end of the barrels nearer the middle of the turret.
    let body_middle = moved(&body_middle);
    let mut pivot = middle_of(&barrels).to_array();
    let (low, high) = (lo.to_array()[points], hi.to_array()[points]);
    pivot[points] = if (body_middle.to_array()[points] - low).abs() <= (body_middle.to_array()[points] - high).abs() { low + (high - low) / 4 } else { high - (high - low) / 4 };
    let pivot = Pos::new(pivot[0], pivot[1], pivot[2]);
    // The barrels' turret axis is best a block of the turret itself: of the
    // barrels' cells on either side across, one with the turret right beside
    // it, or else one whose axis would touch the turret, the nearest to the
    // pivot. Where the barrels stand clear of the turret, the axis is a new
    // block beside them, on its own.
    // Of those, the one about which the barrels lift through the least of the turret.
    let parent = &bp.entity(&child).ok_or("the turret just made is missing")?.entity;
    let up_axis = [2, 1, 0][turns];
    let up = -SIDE_DIRS[base][up_axis];
    let forward = if pivot.to_array()[points] - low <= high - pivot.to_array()[points] { 1 } else { -1 };
    let in_the_way = |about: Pos| swept(&barrels, about, points, forward, up_axis, up).into_iter().filter(|p| !barrels.contains(p) && !parent.get(*p).is_air()).count();
    let mut found: Vec<((u8, i64), usize, Pos)> = Vec::new();
    for side in [side, side + 1] {
        let dir = SIDE_DIRS[side];
        let face = if side % 2 == 0 { hi.to_array()[across] } else { lo.to_array()[across] };
        for cell in barrels.iter().filter(|p| p.to_array()[across] == face) {
            let rail = cell.offset(dir[0], dir[1], dir[2]);
            let behind = cell.offset(-dir[0], -dir[1], -dir[2]);
            if barrels.contains(&rail) || !(barrels.contains(&behind) || parent.get(behind).is_air()) {
                continue;
            }
            // Best the axis takes the place of a block of the turret; next best it touches one.
            let of_turret = |p: Pos| !parent.get(p).is_air() && !barrels.contains(&p);
            let touches = SIDE_DIRS.iter().any(|d| of_turret(rail.offset(d[0], d[1], d[2])));
            let rank = if of_turret(rail) { 0 } else if touches { 1 } else { continue };
            let far = (0..3).map(|a| i64::from(cell.to_array()[a] - pivot.to_array()[a]).pow(2)).sum::<i64>();
            found.push(((rank, far), side, *cell));
        }
    }
    found.sort();
    // Where it lies across the barrels makes no difference to the lift.
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|(_, _, cell)| seen.insert((cell.to_array()[points], cell.to_array()[up_axis])));
    found.truncate(PIVOTS_TRIED);
    let best = found.into_iter().min_by_key(|((rank, far), _, cell)| (*rank, in_the_way(*cell), *far));
    let cut = match best {
        Some((_, side, cell)) => cut_out(bp, catalog, &child, &barrels, lo, hi, side, pivot, Some(cell)).map(|made| (made, side)),
        None => cut_out(bp, catalog, &child, &barrels, lo, hi, side, pivot, None).map(|made| (made, side)),
    };
    let (barrel_core, side) = match cut {
        Ok(((_, core), side)) => (core, side),
        // The turret is made; its barrels just stay part of it.
        Err(why) => return Ok(Barrels::Stayed(why)),
    };
    // What of the turret the barrels would hit as they lift is taken out:
    // all but the axis they turn on, and the turret's own core and docker.
    let dir = SIDE_DIRS[side];
    let docker = barrel_core.offset(dir[0], dir[1], dir[2]);
    let rail = docker.offset(dir[0], dir[1], dir[2]);
    let down = SIDE_DIRS[base];
    let kept = [rail, Pos::new(0, 0, 0), Pos::new(down[0], down[1], down[2])];
    let turret = bp.entity_mut(&child).ok_or("the turret just made is missing")?;
    let mut cleared = 0;
    let through = swept(&barrels, docker, points, forward, up_axis, up);
    for p in &through {
        if !kept.contains(p) && !turret.entity.get(*p).is_air() {
            turret.entity.set(*p, yard_core::Block::AIR);
            cleared += 1;
        }
    }
    turret.header.refresh(&turret.entity);
    Ok(Barrels::Docked(cleared, child, through))
}

/// How far up the barrels of a turret made here can lift, in degrees.
const LIFT_DEGREES: u32 = 60;
/// How many places for the barrels' axis are tried for the one that needs
/// least of the turret taken out.
const PIVOTS_TRIED: usize = 48;

/// The cells that blocks in `barrels` pass through as they lift from where
/// they lie up to [`LIFT_DEGREES`], turning about the line across them
/// through `about`. `points` is the axis they lie along and `forward` the
/// way along it they point; `up_axis` and `up` the way they lift.
fn swept(barrels: &std::collections::BTreeSet<Pos>, about: Pos, points: usize, forward: i32, up_axis: usize, up: i32) -> std::collections::BTreeSet<Pos> {
    let mut out = std::collections::BTreeSet::new();
    let about = about.to_array();
    let lift = f64::from(LIFT_DEGREES).to_radians();
    for cell in barrels {
        let cell = cell.to_array();
        let (a, b) = (f64::from(forward * (cell[points] - about[points])), f64::from(up * (cell[up_axis] - about[up_axis])));
        // Steps a quarter of a block long, at the cell's far corner.
        let steps = (lift * (a.hypot(b) + 1.0) * 4.0).ceil().max(1.0) as u32;
        for step in 1..=steps {
            let (sin, cos) = (lift * f64::from(step) / f64::from(steps)).sin_cos();
            for (da, db) in [(-0.45, -0.45), (-0.45, 0.0), (-0.45, 0.45), (0.0, -0.45), (0.0, 0.0), (0.0, 0.45), (0.45, -0.45), (0.45, 0.0), (0.45, 0.45)] {
                let (a, b) = (a + da, b + db);
                let mut at = cell;
                at[points] = about[points] + forward * (a * cos - b * sin).round() as i32;
                at[up_axis] = about[up_axis] + up * (a * sin + b * cos).round() as i32;
                out.insert(Pos::new(at[0], at[1], at[2]));
            }
        }
    }
    out
}

/// What became of a turret's barrels.
enum Barrels {
    /// It has none.
    None,
    /// And how many blocks of the turret were taken out of their way, the
    /// turret's path, and the cells of it the barrels lift through.
    Docked(usize, String, std::collections::BTreeSet<Pos>),
    /// They are part of the turret, and why.
    Stayed(String),
}

fn bounds(cells: &std::collections::BTreeSet<Pos>) -> (Pos, Pos) {
    let first = *cells.iter().next().expect("some cells");
    cells.iter().fold((first, first), |(lo, hi), p| (lo.lo(*p), hi.hi(*p)))
}

fn middle_of(cells: &std::collections::BTreeSet<Pos>) -> Pos {
    let n = cells.len().max(1) as i64;
    let sum = cells.iter().fold([0i64; 3], |s, p| [s[0] + i64::from(p.x), s[1] + i64::from(p.y), s[2] + i64::from(p.z)]);
    Pos::new((sum[0] / n) as i32, (sum[1] / n) as i32, (sum[2] / n) as i32)
}

/// Cuts `cells` of the entity at `path` out as a turret resting on `base`,
/// with its rail docker in the cell of the base face nearest `near` that the
/// cut may take, or in `docker` where that is given. Gives the new
/// entity's path and the cell its core took.
#[allow(clippy::too_many_arguments)]
fn cut_out(bp: &mut Blueprint, catalog: &Catalog, path: &str, cells: &std::collections::BTreeSet<Pos>, lo: Pos, hi: Pos, base: usize, near: Pos, docker: Option<Pos>) -> Result<(String, Pos), String> {
    let dir = yard_core::shape::SIDE_DIRS[base];
    let axis = dir.iter().position(|d| *d != 0).expect("a side has a direction");
    let entity = &bp.entity(path).ok_or("the entity it was to be cut from is missing")?.entity;
    // Everything else in the box stays where it is.
    let mut exclude = std::collections::BTreeSet::new();
    entity.for_each(|p, _| {
        if p.lo(lo) == lo && p.hi(hi) == hi && !cells.contains(&p) {
            exclude.insert(p);
        }
    });
    // The docker and the core behind it take cells of the turret itself.
    let inward = |p: Pos| p.offset(-dir[0], -dir[1], -dir[2]);
    if let Some(docker) = docker {
        let made = yard_core::turret::make_turret_at(bp, catalog, path, lo, hi, base, Some(docker), &exclude).map_err(|e| e.to_string())?;
        return Ok((made.child, inward(docker)));
    }
    // Best is the docker right at `near`, so the turret turns about its
    // middle: the box starts at the first layer, going in from the ship,
    // where that cell and the one behind it are free or the turret's own.
    // What the turret has before that layer (a rim sunk into the hull)
    // stays on the ship.
    let (mut lo, mut hi) = (lo, hi);
    let depth = hi.to_array()[axis] - lo.to_array()[axis] + 1;
    for sunk in 0..(depth - 2).min(depth / 2).max(0) {
        let mut cell = near.to_array();
        cell[axis] = if dir[axis] > 0 { hi.to_array()[axis] - sunk } else { lo.to_array()[axis] + sunk };
        let cell = Pos::new(cell[0], cell[1], cell[2]);
        if exclude.contains(&cell) || exclude.contains(&inward(cell)) {
            continue;
        }
        let mut edge = if dir[axis] > 0 { hi.to_array() } else { lo.to_array() };
        edge[axis] = cell.to_array()[axis];
        if dir[axis] > 0 { hi = Pos::new(edge[0], edge[1], edge[2]) } else { lo = Pos::new(edge[0], edge[1], edge[2]) }
        exclude.retain(|p| p.lo(lo) == lo && p.hi(hi) == hi);
        let made = yard_core::turret::make_turret_at(bp, catalog, path, lo, hi, base, Some(cell), &exclude).map_err(|e| e.to_string())?;
        return Ok((made.child, inward(cell)));
    }
    let face = if dir[axis] > 0 { hi.to_array()[axis] } else { lo.to_array()[axis] };
    let far = |p: &Pos| (0..3).filter(|a| *a != axis).map(|a| i64::from(p.to_array()[a] - near.to_array()[a]).pow(2)).sum::<i64>();
    let docker = cells
        .iter()
        .filter(|p| p.to_array()[axis] == face && !exclude.contains(&inward(**p)))
        .min_by_key(|p| far(p))
        .copied()
        .ok_or("no block of it lies on the side that rests on the ship")?;
    let made = yard_core::turret::make_turret_at(bp, catalog, path, lo, hi, base, Some(docker), &exclude).map_err(|e| e.to_string())?;
    Ok((made.child, inward(docker)))
}
