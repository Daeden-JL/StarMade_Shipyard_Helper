//! Making an entity larger or smaller: the same shape cut into blocks again
//! at another size.
//!
//! The entity is taken as the solid its blocks fill (a wedge fills half its
//! cell, and so on) and laid over a grid whose cells are `den / num` of the
//! old ones on a side, the corner of the core's cell staying where it is.
//! Each new cell is measured at the same 4 by 4 by 4 points smoothing uses.
//! A cell filled at all of them is a whole block; one filled at some gets
//! the wedge, corner, hepta or tetra that fits, where one clearly does and
//! would not dig a pit against a neighbour (the rules of
//! [`crate::smooth::best_form`]; never where the filled points are a plain
//! box, the end of a flat face), and otherwise a whole block if at least
//! half its points are filled and nothing if fewer are. The material is that
//! of the block that fills most of the cell.
//!
//! Hull is what this is for. Any other block (a computer, a light) is
//! carried over as it is into every cell it fills at least half of, so
//! scaling up multiplies it; links are not carried over. The core is put
//! back in its cell at the origin.

use crate::edit::CORE_TYPE;
use crate::shape::SIDE_DIRS;
use crate::smooth::{best_form, Shaper};
use crate::{Block, Entity, Pos};
use std::collections::HashSet;

/// The largest and smallest scale: four times and a quarter. Beyond a
/// quarter the 4 by 4 by 4 points would skip whole blocks.
pub const MOST: u32 = 4;

/// What came of scaling an entity.
pub struct Scaled {
    pub entity: Entity,
    /// How many blocks it has, the core included.
    pub blocks: u64,
    /// How many of them are wedges, corners, heptas or tetras.
    pub shaped: u64,
    /// How many are blocks other than hull, carried over as they were.
    pub other: u64,
}

/// The entity at `num / den` of its size. `most` is the most blocks the
/// result may have. `progress` hears how many of the blocks to go through
/// are done and stops the work by answering false. An error is a sentence
/// for the player.
pub fn scale_entity(entity: &Entity, num: u32, den: u32, shaper: &Shaper, most: u64, progress: impl Fn(u64, u64) -> bool) -> Result<Scaled, String> {
    if num == 0 || den == 0 || num > MOST * den || den > MOST * num {
        return Err(format!("The scale must be between a quarter and {MOST} times."));
    }
    if num == den {
        return Err("That is the size it has already.".into());
    }
    let (num, den) = (i64::from(num), i64::from(den));
    let total = entity.block_count();
    // The hull block used where only the core fills a cell: the commonest.
    let mut counts: std::collections::HashMap<u16, u64> = std::collections::HashMap::new();
    entity.for_each(|_, b| {
        if shaper.whole(b) {
            *counts.entry(b.ty()).or_default() += 1;
        }
    });
    let fallback = counts.into_iter().max_by_key(|(ty, n)| (*n, std::cmp::Reverse(*ty))).map(|(ty, _)| Block::new(ty, 0, false));

    // The points a new cell is measured at, as old cells and the point
    // within each, along one axis.
    let along = |c: i32| -> [(i32, usize); 4] {
        [0, 1, 2, 3].map(|i| {
            let at = (8 * i64::from(c) + 2 * i + 1) * den;
            let cell = at.div_euclid(8 * num);
            (cell as i32, ((at.rem_euclid(8 * num) * 4) / (8 * num)).min(3) as usize)
        })
    };
    // The points of a new cell the old blocks fill, and the block that fills most.
    let measure = |c: Pos| -> (u64, Option<Block>) {
        let (xs, ys, zs) = (along(c.x), along(c.y), along(c.z));
        let mut mask = 0u64;
        let mut by: Vec<(Block, u32)> = Vec::new();
        let mut last: Option<(Pos, Block, u64)> = None;
        for (k, (z, sz)) in zs.iter().enumerate() {
            for (j, (y, sy)) in ys.iter().enumerate() {
                for (i, (x, sx)) in xs.iter().enumerate() {
                    let p = Pos::new(*x, *y, *z);
                    let (block, filled) = match last {
                        Some((at, block, filled)) if at == p => (block, filled),
                        _ => {
                            let block = entity.get(p);
                            let filled = if block.is_air() { 0 } else { shaper.samples(block).unwrap_or(u64::MAX) };
                            last = Some((p, block, filled));
                            (block, filled)
                        }
                    };
                    if filled >> (sx + 4 * sy + 16 * sz) & 1 == 0 {
                        continue;
                    }
                    mask |= 1 << (i + 4 * j + 16 * k);
                    if block.ty() == CORE_TYPE {
                        continue;
                    }
                    let plain = shaper.unshape(block).unwrap_or(block);
                    match by.iter_mut().find(|(b, _)| *b == plain) {
                        Some((_, n)) => *n += 1,
                        None => by.push((plain, 1)),
                    }
                }
            }
        }
        let most = by.iter().map(|(_, n)| *n).max();
        (mask, by.into_iter().find(|(_, n)| Some(*n) == most).map(|(b, _)| b))
    };
    let half = |mask: u64| mask.count_ones() >= 32;
    let (mut shaped, mut other) = (0u64, 0u64);
    let mut decide = |c: Pos| -> Option<Block> {
        let (mask, block) = measure(c);
        if mask == 0 {
            return None;
        }
        let block = block.or(fallback)?;
        if !shaper.whole(block) {
            return half(mask).then(|| {
                other += 1;
                block
            });
        }
        if mask == u64::MAX {
            return Some(block);
        }
        let open = |side: usize| {
            let d = SIDE_DIRS[side];
            !half(measure(c.offset(d[0], d[1], d[2])).0)
        };
        // A flat face that ends partway into the cell fills a box of its
        // points: that is no slope, however near some corner piece comes to it.
        // And a shape must fit closely for its size: a face that leans a
        // little fills a few points that some small corner piece nearly matches.
        let form = if boxed(mask) { None } else { best_form(mask, open).filter(|f| (f.samples ^ mask).count_ones() * 4 <= f.samples.count_ones()) };
        if let Some(new) = form.and_then(|form| shaper.reshape(block, &form)) {
            shaped += 1;
            return Some(new);
        }
        half(mask).then_some(block)
    };

    // The new cells an old one reaches into, along one axis.
    let reach = |p: i32| ((i64::from(p) * num).div_euclid(den) as i32, ((i64::from(p) + 1) * num + den - 1).div_euclid(den) as i32 - 1);
    let mut out = Entity::new();
    let (mut blocks, mut done) = (0u64, 0u64);
    let mut stopped = false;
    let mut place = |out: &mut Entity, c: Pos, blocks: &mut u64| {
        if let Some(block) = decide(c) {
            out.set(c, block);
            *blocks += 1;
        }
    };
    if num >= den {
        // Growing: each new cell is settled from the old cell its middle lies in.
        let owner = |c: i32| ((2 * i64::from(c) + 1) * den).div_euclid(2 * num) as i32;
        entity.for_each(|p, _| {
            if stopped || blocks > most {
                return;
            }
            done += 1;
            if done % 4096 == 0 && !progress(done, total) {
                stopped = true;
                return;
            }
            let (xs, ys, zs) = (reach(p.x), reach(p.y), reach(p.z));
            for z in zs.0..=zs.1 {
                for y in ys.0..=ys.1 {
                    for x in xs.0..=xs.1 {
                        if owner(x) == p.x && owner(y) == p.y && owner(z) == p.z {
                            place(&mut out, Pos::new(x, y, z), &mut blocks);
                        }
                    }
                }
            }
        });
    } else {
        let mut cells: HashSet<Pos> = HashSet::new();
        entity.for_each(|p, _| {
            let (xs, ys, zs) = (reach(p.x), reach(p.y), reach(p.z));
            for z in zs.0..=zs.1 {
                for y in ys.0..=ys.1 {
                    for x in xs.0..=xs.1 {
                        cells.insert(Pos::new(x, y, z));
                    }
                }
            }
        });
        let total = cells.len() as u64;
        for c in cells {
            done += 1;
            if done % 4096 == 0 && !progress(done, total) {
                stopped = true;
                break;
            }
            place(&mut out, c, &mut blocks);
        }
    }
    if stopped {
        return Err(STOPPED.into());
    }
    if blocks > most {
        return Err(format!("At that size it would have more than {most} blocks. Choose a smaller scale."));
    }
    let origin = Pos::new(0, 0, 0);
    if !entity.get(origin).is_air() && entity.get(origin).ty() == CORE_TYPE {
        if out.get(origin).is_air() {
            blocks += 1;
        }
        out.set(origin, Block::new(CORE_TYPE, 0, false));
    }
    if blocks == 0 {
        return Err("Nothing would be left of it at that size.".into());
    }
    Ok(Scaled { entity: out, blocks, shaped, other })
}

/// Whether the filled points are a box, give or take a few: every point
/// whose x, y and z each have a filled point somewhere.
fn boxed(mask: u64) -> bool {
    let (mut xs, mut ys, mut zs) = (0u8, 0u8, 0u8);
    for bit in 0..64 {
        if mask >> bit & 1 == 1 {
            xs |= 1 << (bit & 3);
            ys |= 1 << (bit >> 2 & 3);
            zs |= 1 << (bit >> 4);
        }
    }
    let mut full = 0u64;
    for bit in 0..64 {
        if xs >> (bit & 3) & 1 == 1 && ys >> (bit >> 2 & 3) & 1 == 1 && zs >> (bit >> 4) & 1 == 1 {
            full |= 1 << bit;
        }
    }
    (full ^ mask).count_ones() <= 4
}

/// The error [`scale_entity`] gives when `progress` stopped it.
pub const STOPPED: &str = "Stopped. No design was made.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Shape;
    use crate::smooth::{forms, samples_of};

    const HULL: u16 = 5;
    const WEDGE: u16 = 6;
    const LAMP: u16 = 9;

    fn shaper() -> Shaper {
        let mut s = Shaper::default();
        s.add(HULL, Shape::Cube, 0, 0, 1);
        s.add(WEDGE, Shape::Wedge, 0, HULL, 1);
        s
    }

    fn scaled(e: &Entity, num: u32, den: u32) -> Scaled {
        scale_entity(e, num, den, &shaper(), 1_000_000, |_, _| true).unwrap()
    }

    fn cube(side: i32) -> Entity {
        let mut e = Entity::new();
        for z in 0..side {
            for y in 0..side {
                for x in 0..side {
                    e.set(Pos::new(x, y, z), Block::new(if (x, y, z) == (0, 0, 0) { CORE_TYPE } else { HULL }, 0, false));
                }
            }
        }
        e
    }

    #[test]
    fn a_cube_grows_and_shrinks_to_a_cube_with_its_core_in_place() {
        for (num, den, side) in [(2, 1, 8), (3, 1, 12), (1, 2, 2), (1, 4, 1), (3, 2, 6), (3, 4, 3)] {
            let out = scaled(&cube(4), num, den);
            assert_eq!(out.blocks, (side * side * side) as u64, "{num}/{den}");
            assert_eq!(out.entity.get(Pos::new(0, 0, 0)).ty(), CORE_TYPE);
            if side > 1 {
                assert_eq!(out.entity.get(Pos::new(side - 1, side - 1, side - 1)).ty(), HULL);
            }
            assert!(out.entity.get(Pos::new(side, 0, 0)).is_air() && out.entity.get(Pos::new(-1, 0, 0)).is_air());
            assert_eq!((out.shaped, out.other), (0, 0));
        }
    }

    #[test]
    fn a_wedge_twice_the_size_is_two_wedges_on_a_whole_block() {
        let wedge = forms().iter().find(|f| f.shape == Shape::Wedge).unwrap();
        let mut e = Entity::new();
        e.set(Pos::new(0, 0, 0), Block::new(CORE_TYPE, 0, false));
        e.set(Pos::new(3, 0, 0), Block::new(WEDGE, wedge.orientation, false));
        let out = scaled(&e, 2, 1);
        let (mut wedges, mut whole) = (0, 0);
        for z in 0..2 {
            for y in 0..2 {
                for x in 6..8 {
                    let b = out.entity.get(Pos::new(x, y, z));
                    if b.is_air() {
                        continue;
                    }
                    if b.ty() == WEDGE {
                        assert_eq!(samples_of(Shape::Wedge, 0, b.orientation()), wedge.samples);
                        wedges += 1;
                    } else {
                        whole += 1;
                    }
                }
            }
        }
        // A wedge is a slope across two of its three directions: doubled, the
        // slope is two wedges long and two blocks deep, over one row of whole blocks.
        assert_eq!((wedges, whole), (4, 2));
    }

    #[test]
    fn a_stair_of_small_steps_shrinks_to_a_slope_of_wedges() {
        // A 45 degree stair of one-block steps, 16 long, 4 deep, standing on a floor.
        let mut e = Entity::new();
        e.set(Pos::new(0, 0, 0), Block::new(CORE_TYPE, 0, false));
        for x in 0..16 {
            for y in 0..=x {
                for z in 4..8 {
                    e.set(Pos::new(x, y + 4, z), Block::new(HULL, 0, false));
                }
            }
        }
        let out = scaled(&e, 1, 4);
        // A quarter the size: four steps, each with a wedge on top.
        assert_eq!(out.shaped, 4);
        for x in 0..4 {
            assert_eq!(out.entity.get(Pos::new(x, x + 1, 1)).ty(), WEDGE, "step {x}");
        }
    }

    #[test]
    fn other_blocks_are_carried_over_and_a_thin_wall_can_vanish() {
        let mut e = Entity::new();
        e.set(Pos::new(0, 0, 0), Block::new(CORE_TYPE, 0, false));
        e.set(Pos::new(2, 0, 0), Block::new(LAMP, 3, false));
        let out = scaled(&e, 2, 1);
        assert_eq!(out.other, 8);
        assert_eq!(out.entity.get(Pos::new(5, 1, 1)), Block::new(LAMP, 3, false));
        // One block is a quarter of a cell at half the size: gone, and only the core is left.
        let out = scaled(&e, 1, 2);
        assert_eq!(out.blocks, 1);
    }

    #[test]
    fn a_scale_out_of_range_and_too_many_blocks_are_refused() {
        assert!(scale_entity(&cube(2), 5, 1, &shaper(), 1000, |_, _| true).is_err());
        assert!(scale_entity(&cube(2), 1, 1, &shaper(), 1000, |_, _| true).is_err());
        assert!(scale_entity(&cube(4), 4, 1, &shaper(), 1000, |_, _| true).is_err());
        assert_eq!(scale_entity(&cube(20), 2, 1, &shaper(), 1_000_000, |_, _| false).err().as_deref(), Some(STOPPED));
    }
}
