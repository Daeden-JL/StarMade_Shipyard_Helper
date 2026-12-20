//! A docking bay laid out for the builder: rail track that takes a ship
//! from where it is picked up to where it rests, and from there to where it
//! is shot out, with the logic that sends it off.
//!
//! The rules are the game's own (`RailController`, `RailPickupUnit`):
//!
//! - A docked ship moves along the arrow of the rail under it for as long
//!   as the next block is track facing the same side. So the track to the
//!   resting place is a chain of arrows, and the resting place is a rail
//!   whose arrow points at something that is not track.
//! - An active pickup point docks a ship whose rail docker comes within
//!   three blocks of it to the track beside it.
//! - A logic block switched on with a rail beside it makes every rail it
//!   controls a copy of that rail. That is how the resting place is turned
//!   to point down the launch track, and back.
//! - A rail tells the logic linked from it "on" when a ship arrives over it
//!   and "off" when it leaves; with nothing linked, it tells the activation
//!   modules and buttons beside it. So the logic here keeps two blocks away
//!   from the track, behind a block that says nothing.
//! - A ship on a shootout rail whose arrow does not lead on to another the
//!   same is let go, flying the way the arrow points.
//!
//! What is built, with `T` the resting place and `L1` the first block of
//! the launch track:
//!
//! - the track, a pickup point behind its first block;
//! - behind T, two blocks down, an activation module that T is linked to:
//!   on while a ship rests there;
//! - beside that, under L1, an AND gate fed by that module and by a button,
//!   with a rail behind it that points down the launch track: with a ship
//!   at rest, the button turns T that way and the ship leaves;
//! - on the other side an activation module that L1 is linked to, with a
//!   rail behind it that points as T does at rest: the ship passing over L1
//!   turns T back, ready for the next.

use crate::edit::{Op, When};
use crate::entity::Pos;
use crate::shape::turned_axes;
use crate::Block;

pub const RAIL: u16 = 662;
pub const SHOOTOUT: u16 = 939;
pub const PICKUP_POINT: u16 = 937;
pub const ACTIVATION: u16 = 405;
pub const AND: u16 = 408;
pub const BUTTON: u16 = 666;

/// The longest run of shootout rail at the end of the launch track.
pub const SHOOTOUT_RUN: usize = 3;
/// How far from the resting place the button may be put.
const BUTTON_REACH: i32 = 3;

/// What the builder chose. The three cells lie in one layer of blocks, the
/// one the track is laid in, and `facing` is the side of it ships dock on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bay {
    pub facing: [i32; 3],
    /// Where a ship is picked up: the first block of the track in.
    pub start: Pos,
    /// Where it rests.
    pub target: Pos,
    /// Where it is let go: the last block of the track out.
    pub launch: Pos,
    /// Each track runs along one direction and then the other; these swap which comes first.
    pub dock_bend: bool,
    pub launch_bend: bool,
    /// A pickup point behind the first block, so ships dock by flying up to it.
    pub pickup: bool,
    /// A button in the floor near the resting place.
    pub button: bool,
}

/// A bay worked out: every block and link of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The track in, from the pickup to the resting place, both included.
    pub dock: Vec<Pos>,
    /// The track out, from beside the resting place to the launch point.
    pub launch: Vec<Pos>,
    pub blocks: Vec<(Pos, Block)>,
    /// (controller, what it controls)
    pub links: Vec<(Pos, Pos)>,
    /// What sends the ship off: the button, or without one the AND gate.
    pub trigger: Pos,
    pub button: Option<Pos>,
    pub pickup: Option<Pos>,
    /// The module that is on while a ship rests in the bay.
    pub occupied: Pos,
    /// The way a ship flies off.
    pub heading: [i32; 3],
}

impl Layout {
    /// The bay as one step of editing.
    pub fn ops(&self) -> Vec<Op> {
        let mut ops = vec![Op::Set { cells: self.blocks.clone(), when: When::Always }];
        let mut by_controller: Vec<(Pos, Vec<Pos>)> = Vec::new();
        for (controller, target) in &self.links {
            match by_controller.iter_mut().find(|(c, _)| c == controller) {
                Some((_, targets)) => targets.push(*target),
                None => by_controller.push((*controller, vec![*target])),
            }
        }
        ops.extend(by_controller.into_iter().map(|(controller, targets)| Op::Link { controller, targets }));
        ops
    }
}

fn step(p: Pos, d: [i32; 3], by: i32) -> Pos {
    p.offset(d[0] * by, d[1] * by, d[2] * by)
}

fn along(p: Pos, axis: usize) -> i32 {
    p.to_array()[axis]
}

/// The orientation of a rail that faces `facing` with its arrow along 'arrow'.
pub fn rail_turn(facing: [i32; 3], arrow: [i32; 3]) -> Option<u8> {
    (0..24).find(|o| turned_axes(*o) == (facing, arrow))
}

/// The cells from `from` to `to`, both included, in the layer across
/// `normal`: along one of its two directions and then the other.
fn route(from: Pos, to: Pos, normal: usize, swap: bool) -> Vec<Pos> {
    let mut axes: Vec<usize> = (0..3).filter(|a| *a != normal).collect();
    // The longer leg first, unless the other is asked for.
    let longer_first = (along(to, axes[0]) - along(from, axes[0])).abs() >= (along(to, axes[1]) - along(from, axes[1])).abs();
    if longer_first == swap {
        axes.reverse();
    }
    let mut out = vec![from];
    let mut at = from.to_array();
    for axis in axes {
        while at[axis] != along(to, axis) {
            at[axis] += (along(to, axis) - at[axis]).signum();
            out.push(Pos::new(at[0], at[1], at[2]));
        }
    }
    out
}

/// The two tracks of a bay: in (pickup to resting place, both included) and
/// out (from beside the resting place to the launch point), bent the other
/// way than asked where they would otherwise run over each other. An error
/// says in words what is wrong with the choice.
pub fn tracks(bay: &Bay) -> Result<(Vec<Pos>, Vec<Pos>), String> {
    let normal = bay.facing.iter().position(|c| *c != 0).filter(|_| bay.facing.iter().map(|c| c.abs()).sum::<i32>() == 1).ok_or("The track has to face one side of the blocks.")?;
    if along(bay.start, normal) != along(bay.target, normal) || along(bay.launch, normal) != along(bay.target, normal) {
        return Err("The pickup, the resting place and the launch point have to lie in one flat layer of blocks: the floor the track is laid in.".into());
    }
    if bay.start == bay.target {
        return Err("The pickup and the resting place are the same block. Choose them apart.".into());
    }
    if bay.launch == bay.target {
        return Err("The launch point and the resting place are the same block. Choose them apart.".into());
    }
    // The bends as asked for, or where the two tracks would cross that way,
    // the nearest choice of bends that keeps them apart.
    for (swap_in, swap_out) in [(false, false), (false, true), (true, false), (true, true)] {
        let dock = route(bay.start, bay.target, normal, bay.dock_bend != swap_in);
        let launch: Vec<Pos> = route(bay.target, bay.launch, normal, bay.launch_bend != swap_out).into_iter().skip(1).collect();
        if !launch.iter().any(|p| dock.contains(p)) {
            return Ok((dock, launch));
        }
    }
    Err("The track out runs over the track in whichever way they bend. Move the launch point or the pickup.".into())
}

/// Works a bay out. `block_at` gives what the entity holds now; `is_track`
/// and `by_rail` say whether a block type is rail track, and whether it is
/// one that track beside it speaks to (activation modules and buttons).
pub fn layout(bay: &Bay, block_at: &dyn Fn(Pos) -> Block, is_track: &dyn Fn(u16) -> bool, by_rail: &dyn Fn(u16) -> bool) -> Result<Layout, String> {
    let (dock, launch) = tracks(bay)?;
    let (facing, behind) = (bay.facing, bay.facing.map(|c| -c));
    let dir = |a: Pos, b: Pos| [b.x - a.x, b.y - a.y, b.z - a.z];
    let rail = |ty: u16, arrow: [i32; 3]| rail_turn(facing, arrow).map(|turn| Block::new(ty, turn, false)).ok_or("No rail turns that way.".to_string());
    let target = bay.target;
    let first_out = launch[0];
    let on_track = |p: Pos| dock.contains(&p) || launch.contains(&p);
    let track_there = |p: Pos| is_track(block_at(p).ty());
    let in_layer: Vec<[i32; 3]> = crate::shape::SIDE_DIRS.iter().copied().filter(|d| *d != facing && *d != behind).collect();

    // At rest the arrow points at something that is not track: straight on
    // from the way in where it can.
    let way_in = dir(dock[dock.len() - 2], target);
    let rest = std::iter::once(way_in)
        .chain(in_layer.iter().copied())
        .find(|d| {
            let p = step(target, *d, 1);
            !on_track(p) && !track_there(p)
        })
        .ok_or("The resting place has track on every side, so a ship would not stop there. Move it, or take the other track away first.")?;

    let mut blocks: Vec<(Pos, Block)> = Vec::new();
    for pair in dock.windows(2) {
        blocks.push((pair[0], rail(RAIL, dir(pair[0], pair[1]))?));
    }
    blocks.push((target, rail(RAIL, rest)?));
    // The way out: its last straight stretch, up to three blocks, is shootout rail.
    let heading = match launch.len() {
        1 => dir(target, launch[0]),
        n => dir(launch[n - 2], launch[n - 1]),
    };
    let arrow_at = |i: usize| launch.get(i + 1).map_or(heading, |next| dir(launch[i], *next));
    let straight = (0..launch.len()).rev().take_while(|i| arrow_at(*i) == heading).count().min(SHOOTOUT_RUN);
    for (i, at) in launch.iter().enumerate() {
        let arrow = arrow_at(i);
        let ty = if i + straight >= launch.len() { SHOOTOUT } else { RAIL };
        blocks.push((*at, rail(ty, arrow)?));
    }

    // The logic, two blocks behind the floor so the track does not speak to it.
    let side = dir(target, first_out);
    let occupied = step(target, behind, 2);
    let gate = step(first_out, behind, 2);
    let go_rail = step(gate, behind, 1);
    let reset = step(occupied, side, -1);
    let rest_rail = step(reset, behind, 1);
    blocks.push((occupied, Block::new(ACTIVATION, 0, false)));
    blocks.push((gate, Block::new(AND, 0, false)));
    blocks.push((go_rail, rail(RAIL, side)?));
    blocks.push((reset, Block::new(ACTIVATION, 0, false)));
    blocks.push((rest_rail, rail(RAIL, rest)?));
    let mut links = vec![(target, occupied), (occupied, gate), (gate, target), (first_out, reset), (reset, target)];

    let pickup = bay.pickup.then(|| step(bay.start, behind, 1));
    if let Some(at) = pickup {
        blocks.push((at, Block::new(PICKUP_POINT, 0, true)));
    }

    // The button: in the floor, the nearest cell to the resting place that
    // no track lies beside (track tells a button beside it what it tells an
    // activation module).
    let mut button = None;
    if bay.button {
        let (u, v) = (in_layer[0], in_layer[2]);
        let mut cells: Vec<(i32, Pos)> = Vec::new();
        for a in -BUTTON_REACH..=BUTTON_REACH {
            for b in -BUTTON_REACH..=BUTTON_REACH {
                cells.push((a * a + b * b, step(step(target, u, a), v, b)));
            }
        }
        cells.sort_by_key(|(far, p)| (*far, p.to_array()));
        button = cells.into_iter().map(|(_, p)| p).find(|p| {
            !on_track(*p) && block_at(*p).ty() != crate::edit::CORE_TYPE && !track_there(*p) && in_layer.iter().all(|d| {
                let q = step(*p, *d, 1);
                !on_track(q) && !track_there(q)
            })
        });
        match button {
            Some(at) => {
                blocks.push((at, Block::new(BUTTON, 0, false)));
                links.push((at, gate));
            }
            None => return Err("There is no place for the button near the resting place that is clear of track. Build the bay without the button and link your own logic to the AND gate.".into()),
        }
    }

    // What is in the way.
    if blocks.iter().any(|(p, _)| block_at(*p).ty() == crate::edit::CORE_TYPE) {
        return Err("The bay would take the place of the ship's core. Move it.".into());
    }
    let placed = |p: Pos| blocks.iter().find(|(at, _)| *at == p).map(|(_, b)| *b);
    let holds = |p: Pos| placed(p).unwrap_or_else(|| block_at(p));
    // Each of the two that turn the resting place has one rail beside it: its own.
    for (logic, own) in [(gate, go_rail), (reset, rest_rail)] {
        if crate::shape::SIDE_DIRS.iter().any(|d| step(logic, *d, 1) != own && is_track(holds(step(logic, *d, 1)).ty())) {
            return Err("There is rail track inside the hull right behind the bay, which would get in the way of its logic. Move the bay, or take that track away first.".into());
        }
    }
    // Nothing the track speaks to lies right behind it, and no track beside the module that tells whether the bay is taken.
    if crate::shape::SIDE_DIRS.iter().any(|d| is_track(holds(step(occupied, *d, 1)).ty())) {
        return Err("There is rail track inside the hull right behind the resting place, which would get in the way of the bay's logic. Move the bay, or take that track away first.".into());
    }
    for at in dock.iter().chain(&launch) {
        for d in crate::shape::SIDE_DIRS {
            let q = step(*at, d, 1);
            if Some(q) != button && placed(q).is_none() && by_rail(block_at(q).ty()) && *at != target && *at != first_out {
                return Err("An activation module or a button lies right beside the track, and the track would switch it each time a ship passes. Move the bay, or that block.".into());
            }
        }
    }
    Ok(Layout { dock, launch, blocks, links, trigger: button.unwrap_or(gate), button, pickup, occupied, heading })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bay() -> Bay {
        Bay { facing: [0, 1, 0], start: Pos::new(0, 0, 0), target: Pos::new(0, 0, 4), launch: Pos::new(5, 0, 4), dock_bend: false, launch_bend: false, pickup: true, button: true }
    }

    fn empty(bay: &Bay) -> Result<Layout, String> {
        layout(bay, &|_| Block::AIR, &|ty| ty == RAIL || ty == SHOOTOUT, &|ty| ty == ACTIVATION || ty == BUTTON)
    }

    #[test]
    fn the_track_runs_in_to_the_resting_place_and_out_to_shootout_rail() {
        let b = Bay { start: Pos::new(0, 0, 1), ..bay() };
        let made = empty(&b).unwrap();
        assert_eq!(made.dock, (1..=4).map(|z| Pos::new(0, 0, z)).collect::<Vec<_>>());
        assert_eq!(made.launch, (1..=5).map(|x| Pos::new(x, 0, 4)).collect::<Vec<_>>());
        let at = |p: Pos| made.blocks.iter().find(|(q, _)| *q == p).map(|(_, b)| *b).unwrap();
        let arrow = |p: Pos| turned_axes(at(p).orientation());
        // In: arrows along +z. At rest: straight on, at nothing.
        for z in 1..=4 {
            assert_eq!((at(Pos::new(0, 0, z)).ty(), arrow(Pos::new(0, 0, z))), (RAIL, ([0, 1, 0], [0, 0, 1])));
        }
        // Out: arrows along +x, the last three shootout rail.
        for x in 1..=5 {
            assert_eq!((at(Pos::new(x, 0, 4)).ty(), arrow(Pos::new(x, 0, 4))), (if x >= 3 { SHOOTOUT } else { RAIL }, ([0, 1, 0], [1, 0, 0])));
        }
        assert_eq!(made.heading, [1, 0, 0]);
        assert_eq!(at(Pos::new(0, -1, 1)), Block::new(PICKUP_POINT, 0, true));
        // No logic right behind the track, and the button clear of it.
        let button = made.button.unwrap();
        assert!(made.dock.iter().chain(&made.launch).all(|p| (p.x - button.x).abs() + (p.z - button.z).abs() > 1));
        assert!(made.blocks.iter().all(|(p, b)| p.y != -1 || b.ty() == PICKUP_POINT));
    }

    #[test]
    fn a_bend_is_taken_the_other_way_when_asked() {
        let b = Bay { launch: Pos::new(3, 0, 8), start: Pos::new(0, 0, 1), ..bay() };
        let (_, out) = tracks(&b).unwrap();
        assert_eq!(out[0], Pos::new(0, 0, 5), "the longer leg first");
        let (_, out) = tracks(&Bay { launch_bend: true, ..b }).unwrap();
        assert_eq!(out[0], Pos::new(1, 0, 4));
        // Straight on from the way in, the resting place has to point aside.
        let made = empty(&b).unwrap();
        let rest = made.blocks.iter().find(|(p, _)| *p == b.target).unwrap().1;
        assert_ne!(turned_axes(rest.orientation()).1, [0, 0, 1]);
        assert_ne!(turned_axes(rest.orientation()).1, [0, 0, -1]);
    }

    #[test]
    fn what_cannot_be_built_is_said_in_words() {
        assert!(tracks(&Bay { launch: Pos::new(5, 1, 4), ..bay() }).unwrap_err().contains("one flat layer"));
        assert!(tracks(&Bay { launch: Pos::new(0, 0, 2), ..bay() }).unwrap_err().contains("over the track in"));
        // Where only one way of bending keeps the tracks apart, that way is taken.
        let (dock, out) = tracks(&Bay { start: Pos::new(0, 0, 0), target: Pos::new(6, 0, 2), launch: Pos::new(4, 0, 0), ..bay() }).unwrap();
        assert!(!out.iter().any(|p| dock.contains(p)), "{dock:?} {out:?}");
        assert!(tracks(&Bay { start: Pos::new(0, 0, 4), ..bay() }).unwrap_err().contains("same block"));
        // The core in the way.
        let core = |p: Pos| if p == Pos::new(0, 0, 0) { Block::new(crate::edit::CORE_TYPE, 0, false) } else { Block::AIR };
        assert!(layout(&bay(), &core, &|ty| ty == RAIL, &|_| false).unwrap_err().contains("core"));
    }
}
