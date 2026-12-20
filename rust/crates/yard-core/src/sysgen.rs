//! Lays systems out inside a ship or station: so many thrusters, a reactor
//! with its stabilizers and chambers, shields, weapons, each as one group of
//! blocks that touch, in the space the hull encloses (or, without a hull,
//! built onto what is there).
//!
//! Each system grows from a starting cell outward, nearest cells first, so
//! it comes out as one thick lump: the shape the game's integrity rule
//! likes, and one group by the game's rule that touching blocks belong
//! together. Where the lump starts is the system's alignment.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::edit::{Op, When};
use crate::entity::{Entity, Pos};
use crate::interior::Interior;
use crate::sysrules::{th, Rules, CONDUIT, CORE, MISSILE_CAPACITY, REACTOR, SHIELD_CAPACITOR, SHIELD_RECHARGER, STABILIZER, THRUSTER};
use crate::Block;

const SIDES: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];

/// The most cells of space the generator looks through.
pub const MAX_SPACE: u64 = 80_000_000;

/// Which side of the free space a system is packed against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    /// Where that kind of system usually goes: thrusters at the back,
    /// weapons at the front, the rest round the middle.
    #[default]
    Auto,
    Centre,
    /// +Z, the way a ship flies.
    Front,
    Back,
    Top,
    Bottom,
    /// +X.
    Right,
    Left,
}

impl Align {
    pub const ALL: [Align; 8] = [Align::Auto, Align::Centre, Align::Front, Align::Back, Align::Top, Align::Bottom, Align::Right, Align::Left];

    pub fn label(self) -> &'static str {
        match self {
            Align::Auto => "Automatic",
            Align::Centre => "Centre",
            Align::Front => "Front",
            Align::Back => "Back",
            Align::Top => "Top",
            Align::Bottom => "Bottom",
            Align::Right => "Right (+X)",
            Align::Left => "Left (-X)",
        }
    }

    /// The axis and the end of it (true the high end), or None for the middle.
    fn side(self) -> Option<(usize, bool)> {
        match self {
            Align::Auto | Align::Centre => None,
            Align::Front => Some((2, true)),
            Align::Back => Some((2, false)),
            Align::Top => Some((1, true)),
            Align::Bottom => Some((1, false)),
            Align::Right => Some((0, true)),
            Align::Left => Some((0, false)),
        }
    }
}

/// A system asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Want {
    Thrusters { blocks: u64 },
    /// A reactor; without a number of stabilizers, as many as it needs.
    /// `chambers` are chamber block ids, each at the level wanted;
    /// `chamber_extra` blocks are added to each chamber over the fewest it needs.
    Reactor { blocks: u64, stabilizers: Option<u64>, chambers: Vec<u16>, chamber_extra: u64 },
    Shields { rechargers: u64, capacitors: u64 },
    /// A weapon or tool of [`Rules::weapons`]: its modules in `outputs`
    /// groups, with a second weapon and an effect as shares of its size.
    Weapon { key: String, blocks: u64, outputs: u32, second: Option<(String, f64)>, effect: Option<(String, f64)> },
    /// Blocks of any other system, with the computer that runs them if it has one.
    Blocks { ty: u16, blocks: u64, computer: Option<u16> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub want: Want,
    #[serde(default)]
    pub align: Align,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Options {
    /// None builds the sizes asked for. A share of the free space (0 to 1)
    /// grows every system alike until together they fill that share; they
    /// are never made smaller than asked.
    pub fill: Option<f64>,
    /// Takes out the design's blocks of the systems asked for first, and
    /// builds in the room they leave as well.
    pub replace: bool,
    pub station: bool,
}

/// One lump of one block type.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// Which request it belongs to.
    pub request: usize,
    pub label: String,
    pub ty: u16,
    pub wanted: u64,
    pub cells: Vec<Pos>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub pieces: Vec<Piece>,
    /// Controller, and what it is linked to.
    pub links: Vec<(Pos, Vec<Pos>)>,
    /// Blocks taken out first.
    pub removed: Vec<Pos>,
    /// Empty cells there were to build in.
    pub free: u64,
    /// Whether that space is the inside of a hull.
    pub hull: bool,
    /// What the sizes were multiplied by to fill the space.
    pub scale: f64,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn blocks(&self) -> u64 {
        self.pieces.iter().map(|p| p.cells.len() as u64).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.iter().all(|p| p.cells.is_empty())
    }

    /// The edit that builds it.
    pub fn ops(&self) -> Vec<Op> {
        let mut ops = Vec::new();
        if !self.removed.is_empty() {
            ops.push(Op::Set { cells: self.removed.iter().map(|p| (*p, Block::AIR)).collect(), when: When::Always });
        }
        // Whole boxes where the cells make them, which says a large lump in few words.
        let mut singles: Vec<(Pos, Block)> = Vec::new();
        for piece in &self.pieces {
            let block = Block::new(piece.ty, 0, false);
            for (min, max) in crate::links::boxes(&piece.cells.iter().copied().collect()) {
                if min == max {
                    singles.push((min, block));
                } else {
                    ops.push(Op::Fill { min, max, block, mode: crate::edit::FillMode::Solid, when: When::Always, link: None });
                }
            }
        }
        if !singles.is_empty() {
            ops.push(Op::Set { cells: singles, when: When::Always });
        }
        ops.extend(self.links.iter().map(|(controller, targets)| Op::Link { controller: *controller, targets: targets.clone() }));
        ops
    }
}

/// The chambers to build for the ones picked: each with the chamber it has
/// to hang from, parents first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChamberTree {
    /// Chamber block id, and the index of the chamber it hangs from (None: the reactor).
    pub nodes: Vec<(u16, Option<usize>)>,
    /// Share of the reactor's chamber capacity they take (1 is all).
    pub capacity: f64,
    pub warnings: Vec<String>,
}

pub fn chamber_tree(rules: &Rules, picks: &[u16], station: bool) -> ChamberTree {
    let mut out = ChamberTree::default();
    // How many upgrades above its first level a chamber is.
    let level = |id: u16| {
        let (mut at, mut n) = (id, 0);
        while let Some(c) = rules.chamber(at).filter(|c| c.upgrade_of_parent && n < 16) {
            at = c.parent;
            n += 1;
        }
        n
    };
    // First level -> the level wanted.
    let mut chosen: BTreeMap<u16, u16> = BTreeMap::new();
    let mut todo: Vec<u16> = picks.to_vec();
    while let Some(id) = todo.pop() {
        let Some(chamber) = rules.chamber(id) else {
            out.warnings.push(format!("Block {id} is not a reactor chamber."));
            continue;
        };
        if chamber.general {
            continue;
        }
        let base = rules.chamber_base(id);
        let known = chosen.entry(base).or_insert(id);
        if level(id) > level(*known) {
            *known = id;
        }
        // The chamber its first level hangs from, if that is a chamber with a purpose.
        if let Some(parent) = rules.chamber(base).map(|c| c.parent).filter(|p| *p != 0).and_then(|p| rules.chamber(p)).filter(|p| !p.general) {
            let has = chosen.get(&rules.chamber_base(parent.id)).is_some_and(|have| level(*have) >= level(parent.id));
            if !has {
                todo.push(parent.id);
            }
        }
    }
    // Parents before their children.
    let mut placed: Vec<u16> = Vec::new();
    let bases: Vec<u16> = chosen.keys().copied().collect();
    let parent_base = |base: u16| rules.chamber(base).map(|c| c.parent).filter(|p| *p != 0).and_then(|p| rules.chamber(p)).filter(|p| !p.general).map(|p| rules.chamber_base(p.id));
    for _ in 0..=bases.len() {
        for &base in &bases {
            if placed.contains(&base) {
                continue;
            }
            let parent = parent_base(base);
            if parent.is_none_or(|p| placed.contains(&p)) {
                out.nodes.push((chosen[&base], parent.and_then(|p| placed.iter().position(|b| *b == p))));
                placed.push(base);
            }
        }
    }
    for &(id, _) in &out.nodes {
        let Some(c) = rules.chamber(id) else { continue };
        out.capacity += c.capacity;
        let allowed = c.permission == 0 || c.permission & if station { 2 } else { 1 } != 0;
        if !allowed {
            out.warnings.push(format!("{} does not work on a {}.", c.name, if station { "station" } else { "ship" }));
        }
        for &(other, _) in &out.nodes {
            if other != id && (c.excludes.contains(&other) || c.excludes.contains(&rules.chamber_base(other))) {
                out.warnings.push(format!("{} and {} cannot be on one reactor.", c.name, rules.chamber(other).map_or(String::new(), |o| o.name.clone())));
            }
        }
    }
    out.warnings.sort();
    out.warnings.dedup();
    if out.capacity > 1.009 {
        out.warnings.push(format!("The chambers ask for {:.0}% of the reactor's chamber capacity; over 100% none of them works.", out.capacity * 100.0));
    }
    out
}

/// How a lump spreads from its starting cell.
#[derive(Clone, Copy)]
enum Spread {
    /// Evenly: a ball.
    Ball,
    /// Flat against a side: wide across the axis, shallow along it.
    Against(usize),
    /// Long along Z: a barrel.
    Barrel,
}

const BLOCKED: u8 = 0;
const FREE: u8 = 1;
const TAKEN: u8 = 2;
const QUEUED: u8 = 3;
/// Free, but a start from it led nowhere large enough for the piece in hand.
const POCKET: u8 = 4;

struct Space {
    lo: Pos,
    n: [usize; 3],
    state: Vec<u8>,
    /// Every cell that was free at the start.
    open: Vec<u32>,
    /// The middle of the free space.
    middle: [i32; 3],
    /// Without a hull, systems start beside blocks that are there.
    attach: bool,
}

impl Space {
    fn index(&self, p: Pos) -> Option<usize> {
        let (x, y, z) = (p.x - self.lo.x, p.y - self.lo.y, p.z - self.lo.z);
        (x >= 0 && y >= 0 && z >= 0 && (x as usize) < self.n[0] && (y as usize) < self.n[1] && (z as usize) < self.n[2]).then(|| (z as usize * self.n[1] + y as usize) * self.n[0] + x as usize)
    }

    fn pos(&self, i: usize) -> Pos {
        let (x, rest) = (i % self.n[0], i / self.n[0]);
        Pos::new(self.lo.x + x as i32, self.lo.y + (rest % self.n[1]) as i32, self.lo.z + (rest / self.n[1]) as i32)
    }

    fn is_free(&self, p: Pos) -> bool {
        self.index(p).is_some_and(|i| self.state[i] == FREE)
    }

    fn free_count(&self) -> u64 {
        self.open.iter().filter(|&&i| self.state[i as usize] == FREE).count() as u64
    }

    fn block(&mut self, p: Pos) {
        if let Some(i) = self.index(p) {
            if self.state[i] == FREE {
                self.state[i] = BLOCKED;
            }
        }
    }

    /// Takes up to `count` free cells that hang together, nearest to
    /// `seed` first; `ok` can refuse cells.
    fn grow(&mut self, seed: Pos, count: u64, spread: Spread, ok: &dyn Fn(Pos) -> bool) -> Vec<Pos> {
        let mut taken = Vec::new();
        let Some(start) = self.index(seed).filter(|&i| self.state[i] == FREE) else { return taken };
        let cost = |p: Pos| -> u64 {
            let d = [(p.x - seed.x) as i64, (p.y - seed.y) as i64, (p.z - seed.z) as i64].map(|v| (v * v) as u64);
            match spread {
                Spread::Ball => d[0] + d[1] + d[2],
                Spread::Against(axis) => d[0] + d[1] + d[2] + 3 * d[axis],
                Spread::Barrel => 9 * (d[0] + d[1]) + d[2],
            }
        };
        let mut heap = BinaryHeap::new();
        let mut queued = vec![start];
        self.state[start] = QUEUED;
        heap.push(Reverse((0u64, start)));
        while (taken.len() as u64) < count {
            let Some(Reverse((_, i))) = heap.pop() else { break };
            self.state[i] = TAKEN;
            let p = self.pos(i);
            taken.push(p);
            for (dx, dy, dz) in SIDES {
                let q = p.offset(dx, dy, dz);
                if let Some(j) = self.index(q).filter(|&j| self.state[j] == FREE) {
                    if ok(q) {
                        self.state[j] = QUEUED;
                        queued.push(j);
                        heap.push(Reverse((cost(q), j)));
                    }
                }
            }
        }
        for j in queued {
            if self.state[j] == QUEUED {
                self.state[j] = FREE;
            }
        }
        taken
    }

    fn release(&mut self, cells: &[Pos], to: u8) {
        for p in cells {
            if let Some(i) = self.index(*p) {
                self.state[i] = to;
            }
        }
    }

    /// The free cell a system aligned so starts from.
    fn seed(&self, align: Align, toward: Option<Pos>, occupied: &dyn Fn(Pos) -> bool, ok: &dyn Fn(Pos) -> bool) -> Option<Pos> {
        let mut best: Option<(u64, Pos)> = None;
        for &i in &self.open {
            if self.state[i as usize] != FREE {
                continue;
            }
            let p = self.pos(i as usize);
            let at = p.to_array();
            let lateral = |skip: Option<usize>| (0..3).filter(|a| Some(*a) != skip).map(|a| ((at[a] - self.middle[a]) as i64).pow(2) as u64).sum::<u64>();
            let cost = match align.side() {
                _ if toward.is_some() => toward.map_or(0, |t| (0..3).map(|a| ((at[a] - t.to_array()[a]) as i64).pow(2) as u64).sum()),
                None => lateral(None),
                Some((axis, high)) => {
                    let depth = if high { self.lo.to_array()[axis] + self.n[axis] as i32 - 1 - at[axis] } else { at[axis] - self.lo.to_array()[axis] };
                    depth as u64 * 1_000_000_000 + lateral(Some(axis))
                }
            };
            if best.is_some_and(|(least, _)| least <= cost) || !ok(p) {
                continue;
            }
            if self.attach && !SIDES.iter().any(|(dx, dy, dz)| occupied(p.offset(*dx, *dy, *dz))) {
                continue;
            }
            best = Some((cost, p));
        }
        best.map(|(_, p)| p)
    }

    /// One lump of `count` cells aligned as asked. Starts that lead into
    /// a pocket too small are given up for the next best; if none is large
    /// enough, the largest lump found is kept.
    fn lump(&mut self, count: u64, align: Align, spread: Spread, occupied: &dyn Fn(Pos) -> bool, ok: &dyn Fn(Pos) -> bool) -> Vec<Pos> {
        self.lump_at(count, align, None, spread, occupied, ok)
    }

    /// [`Space::lump`], starting as near to `toward` as there is room when that is given.
    fn lump_at(&mut self, count: u64, align: Align, toward: Option<Pos>, spread: Spread, occupied: &dyn Fn(Pos) -> bool, ok: &dyn Fn(Pos) -> bool) -> Vec<Pos> {
        if count == 0 {
            return Vec::new();
        }
        let Some(seed) = self.seed(align, toward, occupied, ok) else { return Vec::new() };
        let got = self.grow(seed, count, spread, ok);
        if got.len() as u64 >= count {
            return got;
        }
        // That start led into a pocket. Sort the free space into the rooms
        // it falls into, and start again in those large enough only: or in
        // the largest, when none is.
        self.release(&got, FREE);
        let (mut roomy, mut small, mut largest): (Vec<usize>, Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new(), Vec::new());
        for k in 0..self.open.len() {
            let start = self.open[k] as usize;
            if self.state[start] != FREE || !ok(self.pos(start)) {
                continue;
            }
            let mut room = Vec::new();
            let mut stack = vec![start];
            self.state[start] = QUEUED;
            while let Some(i) = stack.pop() {
                room.push(i);
                let p = self.pos(i);
                for (dx, dy, dz) in SIDES {
                    let q = p.offset(dx, dy, dz);
                    if let Some(j) = self.index(q).filter(|&j| self.state[j] == FREE) {
                        if ok(q) {
                            self.state[j] = QUEUED;
                            stack.push(j);
                        }
                    }
                }
            }
            if room.len() as u64 >= count {
                roomy.extend(room);
            } else if room.len() > largest.len() {
                small.append(&mut largest);
                largest = room;
            } else {
                small.extend(room);
            }
        }
        if roomy.is_empty() {
            roomy = largest;
        } else {
            small.extend(largest);
        }
        roomy.iter().for_each(|&i| self.state[i] = FREE);
        small.iter().for_each(|&i| self.state[i] = POCKET);
        let got = match self.seed(align, toward, occupied, ok) {
            Some(seed) => self.grow(seed, count, spread, ok),
            None => Vec::new(),
        };
        for i in small {
            if self.state[i] == POCKET {
                self.state[i] = FREE;
            }
        }
        got
    }
}

/// The free cell nearest to any of `near`, touching one of them if any does.
fn beside(space: &Space, near: &[Pos]) -> Option<Pos> {
    for p in near {
        for (dx, dy, dz) in SIDES {
            let q = p.offset(dx, dy, dz);
            if space.is_free(q) {
                return Some(q);
            }
        }
    }
    let from = *near.first()?;
    space
        .open
        .iter()
        .filter(|&&i| space.state[i as usize] == FREE)
        .map(|&i| space.pos(i as usize))
        .min_by_key(|p| ((p.x - from.x) as i64).pow(2) + ((p.y - from.y) as i64).pow(2) + ((p.z - from.z) as i64).pow(2))
}

/// The block types a request builds: the ones taken out first when replacing.
pub fn types_of(rules: &Rules, want: &Want) -> Vec<u16> {
    match want {
        Want::Thrusters { .. } => vec![THRUSTER],
        Want::Reactor { .. } => [REACTOR, STABILIZER, CONDUIT].into_iter().chain(rules.chambers.iter().map(|c| c.id)).collect(),
        Want::Shields { .. } => vec![SHIELD_RECHARGER, SHIELD_CAPACITOR],
        Want::Weapon { key, second, effect, .. } => {
            let mut out = Vec::new();
            for key in [Some(key), second.as_ref().map(|s| &s.0)].into_iter().flatten() {
                out.extend(rules.weapon(key).map(|w| [w.computer, w.module]).into_iter().flatten());
            }
            if let Some(e) = effect.as_ref().and_then(|(key, _)| rules.effects.iter().find(|e| &e.key == key)) {
                out.extend([e.computer, e.module]);
            }
            out
        }
        Want::Blocks { ty, computer, .. } => std::iter::once(*ty).chain(*computer).collect(),
    }
}

/// How many blocks a request comes to, computers and conduits aside.
fn size_of(rules: &Rules, want: &Want, station: bool) -> u64 {
    match want {
        Want::Thrusters { blocks } => *blocks,
        Want::Reactor { blocks, stabilizers, chambers, chamber_extra } => {
            let tree = chamber_tree(rules, chambers, station);
            blocks + stabilizers.unwrap_or_else(|| rules.stabilizers_for(*blocks)) + tree.nodes.len() as u64 * (rules.chamber_min(*blocks) + chamber_extra)
        }
        Want::Shields { rechargers, capacitors } => rechargers + capacitors,
        Want::Weapon { blocks, second, effect, .. } => {
            let share = |s: &Option<(String, f64)>| s.as_ref().map_or(0, |(_, ratio)| (*blocks as f64 * ratio.clamp(0.0, 1.0)).round() as u64);
            blocks + share(second) + share(effect)
        }
        Want::Blocks { blocks, .. } => *blocks,
    }
}

fn scaled(want: &Want, by: f64) -> Want {
    let up = |n: u64| (n as f64 * by).floor().max(n as f64) as u64;
    match want.clone() {
        Want::Thrusters { blocks } => Want::Thrusters { blocks: up(blocks) },
        Want::Reactor { blocks, stabilizers, chambers, chamber_extra } => Want::Reactor { blocks: up(blocks), stabilizers: stabilizers.map(up), chambers, chamber_extra },
        Want::Shields { rechargers, capacitors } => Want::Shields { rechargers: up(rechargers), capacitors: up(capacitors) },
        Want::Weapon { key, blocks, outputs, second, effect } => Want::Weapon { key, blocks: up(blocks), outputs, second, effect },
        Want::Blocks { ty, blocks, computer } => Want::Blocks { ty, blocks: up(blocks), computer },
    }
}

/// Lays the systems asked for out in `entity`. `name` gives a block type's name.
pub fn plan(entity: &Entity, rules: &Rules, name: &dyn Fn(u16) -> String, requests: &[Request], options: &Options) -> Plan {
    let mut out = Plan { scale: 1.0, ..Plan::default() };
    // With replace, the old blocks of these systems go first.
    let mut work;
    let mut entity = entity;
    if options.replace {
        let gone: HashSet<u16> = requests.iter().flat_map(|r| types_of(rules, &r.want)).collect();
        entity.for_each(|p, b| {
            if gone.contains(&b.ty()) {
                out.removed.push(p);
            }
        });
        if !out.removed.is_empty() {
            work = entity.clone();
            out.removed.iter().for_each(|p| work.set(*p, Block::AIR));
            entity = &work;
        }
    }
    let asked: u64 = requests.iter().map(|r| size_of(rules, &r.want, options.station)).sum();
    let Some(bounds) = entity.bounds() else {
        out.warnings.push("There is nothing to build on yet.".to_string());
        return out;
    };
    // The space: inside the hull if there is one, else round what is there.
    let inside = Interior::find(entity).filter(|i| i.volume >= 8);
    out.hull = inside.is_some();
    let pad = if out.hull { 0 } else { (asked as f64).cbrt().ceil() as i32 + 3 };
    let lo = bounds.min.offset(-pad, -pad, -pad);
    let hi = bounds.max.offset(pad, pad, pad);
    let n = [(hi.x - lo.x + 1) as usize, (hi.y - lo.y + 1) as usize, (hi.z - lo.z + 1) as usize];
    let cells = n[0] as u64 * n[1] as u64 * n[2] as u64;
    if cells > MAX_SPACE {
        out.warnings.push(format!("This entity is too large for the generator to look through: {} by {} by {} cells.", n[0], n[1], n[2]));
        return out;
    }
    let mut space = Space { lo, n, state: vec![BLOCKED; cells as usize], open: Vec::new(), middle: [0; 3], attach: !out.hull };
    match &inside {
        Some(inside) => inside.for_each_in(lo, hi, |p| {
            if let Some(i) = space.index(p) {
                space.state[i] = FREE;
            }
        }),
        None => {
            space.state.fill(FREE);
            entity.for_each(|p, _| {
                if let Some(i) = space.index(p) {
                    space.state[i] = BLOCKED;
                }
            });
        }
    }
    space.open = (0..cells as u32).filter(|&i| space.state[i as usize] == FREE).collect();
    let mut sum = [0i64; 3];
    if out.hull {
        for &i in &space.open {
            let p = space.pos(i as usize).to_array();
            (0..3).for_each(|a| sum[a] += i64::from(p[a]));
        }
        space.middle = sum.map(|v| (v / space.open.len().max(1) as i64) as i32);
    } else {
        space.middle = [(bounds.min.x + bounds.max.x) / 2, (bounds.min.y + bounds.max.y) / 2, (bounds.min.z + bounds.max.z) / 2];
    }
    out.free = if out.hull { space.open.len() as u64 } else { 0 };
    // Fit the space: every system grows alike.
    let mut requests: Vec<Request> = requests.to_vec();
    if let (Some(fill), true) = (options.fill, out.hull) {
        let target = out.free as f64 * fill.clamp(0.0, 1.0) * 0.98;
        if asked > 0 && target > asked as f64 {
            let mut by = target / asked as f64;
            // Chambers grow with their reactor: come down until it all fits.
            for _ in 0..12 {
                let total: u64 = requests.iter().map(|r| size_of(rules, &scaled(&r.want, by), options.station)).sum();
                if total as f64 <= target {
                    break;
                }
                by *= target / total as f64;
            }
            out.scale = by.max(1.0);
            requests.iter_mut().for_each(|r| r.want = scaled(&r.want, out.scale));
        }
    }
    let total: u64 = requests.iter().map(|r| size_of(rules, &r.want, options.station)).sum();
    if out.hull && total > out.free {
        out.warnings.push(format!("These systems come to {} blocks; the hull has room for {} inside.", th(total), th(out.free)));
    }
    // What is where: the design's blocks, and the plan's as they are laid.
    let mut laid: HashMap<Pos, u16> = HashMap::new();
    let core = {
        let mut at = None;
        entity.for_each(|p, b| {
            if b.ty() == CORE {
                at = Some(p);
            }
        });
        at
    };
    // Reactors first, so their chambers find room beside them; weapons and
    // thrusters take the ends, which the rest leave alone.
    let rank = |want: &Want| match want {
        Want::Reactor { .. } => 0,
        Want::Weapon { .. } => 1,
        Want::Thrusters { .. } => 2,
        Want::Shields { .. } => 3,
        Want::Blocks { .. } => 4,
    };
    let mut order: Vec<usize> = (0..requests.len()).collect();
    order.sort_by_key(|&i| rank(&requests[i].want));
    for index in order {
        let request = &requests[index];
        let align = |auto: Align| if request.align == Align::Auto { auto } else { request.align };
        let spread_of = |align: Align| align.side().map_or(Spread::Ball, |(axis, _)| Spread::Against(axis));
        macro_rules! lay {
            ($label:expr, $ty:expr, $wanted:expr, $cells:expr) => {{
                let cells: Vec<Pos> = $cells;
                let (label, wanted): (String, u64) = ($label, $wanted);
                if (cells.len() as u64) < wanted {
                    out.warnings.push(if cells.is_empty() {
                        format!("No room for the {}.", label.to_lowercase())
                    } else {
                        format!("{label}: room for {} of {} blocks only.", th(cells.len() as u64), th(wanted))
                    });
                }
                cells.iter().for_each(|p| {
                    laid.insert(*p, $ty);
                });
                out.pieces.push(Piece { request: index, label, ty: $ty, wanted, cells });
                out.pieces.last().map(|p| p.cells.clone()).unwrap_or_default()
            }};
        }
        let occupied_in = |laid: &HashMap<Pos, u16>, p: Pos| laid.contains_key(&p) || !entity.get(p).is_air();
        let any = |_: Pos| true;
        match &request.want {
            Want::Thrusters { blocks } => {
                let a = align(Align::Back);
                let got = space.lump(*blocks, a, spread_of(a), &|p| occupied_in(&laid, p), &any);
                lay!("Thrusters".to_string(), THRUSTER, *blocks, got);
            }
            Want::Shields { rechargers, capacitors } => {
                let a = align(Align::Centre);
                let got = space.lump(*rechargers, a, spread_of(a), &|p| occupied_in(&laid, p), &any);
                let rechargers_at = lay!("Shield rechargers".to_string(), SHIELD_RECHARGER, *rechargers, got);
                // The capacitors beside them, well inside the shield's radius.
                let got = space.lump_at(*capacitors, a, rechargers_at.first().copied(), Spread::Ball, &|p| occupied_in(&laid, p), &any);
                lay!("Shield capacitors".to_string(), SHIELD_CAPACITOR, *capacitors, got);
            }
            Want::Blocks { ty, blocks, computer } => {
                let a = align(Align::Centre);
                let got = space.lump(*blocks, a, spread_of(a), &|p| occupied_in(&laid, p), &any);
                let at = lay!(name(*ty), *ty, *blocks, got);
                if let (Some(computer), false) = (computer, at.is_empty()) {
                    if let Some(seat) = beside(&space, &at) {
                        space.release(&[seat], TAKEN);
                        lay!(name(*computer), *computer, 1, vec![seat]);
                        out.links.push((seat, at));
                        out.links.extend(core.map(|core| (core, vec![seat])));
                    } else {
                        out.warnings.push(format!("No room for the {}.", name(*computer).to_lowercase()));
                    }
                }
            }
            Want::Weapon { key, blocks, outputs, second, effect } => {
                let Some(weapon) = rules.weapon(key) else {
                    out.warnings.push(format!("There is no weapon called {key}."));
                    continue;
                };
                if weapon.ship_only && options.station {
                    out.warnings.push(format!("A {} works on ships only.", weapon.name.to_lowercase()));
                }
                let a = align(Align::Front);
                // Each output is a group of its own: groups of one weapon must not touch.
                let outputs = u64::from((*outputs).max(1)).min((*blocks).max(1));
                let mut modules: Vec<Pos> = Vec::new();
                let mut fence: Vec<Pos> = Vec::new();
                for group in 0..outputs {
                    let size = blocks / outputs + u64::from(group < blocks % outputs);
                    let got = space.lump(size, a, Spread::Barrel, &|p| occupied_in(&laid, p), &any);
                    for p in &got {
                        for (dx, dy, dz) in SIDES {
                            let q = p.offset(dx, dy, dz);
                            if space.is_free(q) {
                                fence.push(q);
                            }
                        }
                    }
                    // Fenced off while the other groups are laid.
                    fence.iter().for_each(|q| space.block(*q));
                    modules.extend(got);
                }
                for q in &fence {
                    if let Some(i) = space.index(*q) {
                        if space.state[i] == BLOCKED {
                            space.state[i] = FREE;
                        }
                    }
                }
                let modules = lay!(format!("{} modules", weapon.name), weapon.module, *blocks, modules);
                if modules.is_empty() {
                    continue;
                }
                let Some(seat) = beside(&space, &modules) else {
                    out.warnings.push(format!("No room for the {} computer.", weapon.name.to_lowercase()));
                    continue;
                };
                space.release(&[seat], TAKEN);
                lay!(format!("{} computer", weapon.name), weapon.computer, 1, vec![seat]);
                out.links.push((seat, modules.clone()));
                out.links.extend(core.map(|core| (core, vec![seat])));
                if key == "missile" && !requests.iter().any(|r| matches!(r.want, Want::Blocks { ty: MISSILE_CAPACITY, .. })) && entity.counts_by_type().get(&MISSILE_CAPACITY).is_none() {
                    out.warnings.push("Missiles need missile capacity blocks to have anything to fire: add some under other systems.".to_string());
                }
                // The second weapon and the effect: a computer and modules each, linked to the first computer.
                let extra = |what: &str, computer: u16, module: u16, title: &str, ratio: f64, space: &mut Space, out: &mut Plan, laid: &mut HashMap<Pos, u16>| {
                    let count = (*blocks as f64 * ratio.clamp(0.0, 1.0)).round() as u64;
                    if count == 0 {
                        return;
                    }
                    let got = space.lump_at(count, Align::Centre, modules.first().copied(), Spread::Barrel, &|p| laid.contains_key(&p) || !entity.get(p).is_air(), &any);
                    if (got.len() as u64) < count {
                        out.warnings.push(format!("{title} ({what}): room for {} of {} blocks only.", th(got.len() as u64), th(count)));
                    }
                    if got.is_empty() {
                        return;
                    }
                    got.iter().for_each(|p| {
                        laid.insert(*p, module);
                    });
                    out.pieces.push(Piece { request: index, label: format!("{title} modules ({what})"), ty: module, wanted: count, cells: got.clone() });
                    let Some(other) = beside(space, &got) else {
                        out.warnings.push(format!("No room for the {} computer.", title.to_lowercase()));
                        return;
                    };
                    space.release(&[other], TAKEN);
                    laid.insert(other, computer);
                    out.pieces.push(Piece { request: index, label: format!("{title} computer ({what})"), ty: computer, wanted: 1, cells: vec![other] });
                    out.links.push((other, got));
                    out.links.push((seat, vec![other]));
                };
                if let Some((with, ratio)) = second {
                    match rules.weapon(with).filter(|_| weapon.combines) {
                        Some(o) if o.combines => extra("second weapon", o.computer, o.module, &o.name, *ratio, &mut space, &mut out, &mut laid),
                        _ => out.warnings.push(format!("A {} takes no second weapon.", weapon.name.to_lowercase())),
                    }
                }
                if let Some((with, ratio)) = effect {
                    match rules.effects.iter().find(|e| &e.key == with).filter(|_| weapon.combines) {
                        Some(e) => extra("effect", e.computer, e.module, &e.name, *ratio, &mut space, &mut out, &mut laid),
                        None => out.warnings.push(format!("A {} takes no effect.", weapon.name.to_lowercase())),
                    }
                }
            }
            Want::Reactor { blocks, stabilizers, chambers, chamber_extra } => {
                let a = align(Align::Centre);
                let got = space.lump(*blocks, a, spread_of(a), &|p| occupied_in(&laid, p), &any);
                let reactor = lay!("Reactor".to_string(), REACTOR, *blocks, got);
                let tree = chamber_tree(rules, chambers, options.station);
                out.warnings.extend(tree.warnings.iter().cloned());
                let size = rules.chamber_min(reactor.len() as u64) + chamber_extra;
                let kind = |laid: &HashMap<Pos, u16>, p: Pos| laid.get(&p).copied().unwrap_or_else(|| entity.get(p).ty());
                let mut built: Vec<Vec<Pos>> = Vec::new();
                for (i, &(id, parent)) in tree.nodes.iter().enumerate() {
                    let title = name(id);
                    let hangs_from: &[Pos] = match parent {
                        None => &reactor,
                        Some(p) => &built[p],
                    };
                    // A conduit between the two: beside the one it hangs
                    // from, with room beyond for the chamber. Between two
                    // chambers it may touch those two and no reactor.
                    let mut found: Option<(Pos, Pos)> = None;
                    'search: for p in hangs_from {
                        for (dx, dy, dz) in SIDES {
                            let conduit = p.offset(dx, dy, dz);
                            if !space.is_free(conduit) {
                                continue;
                            }
                            let clear = parent.is_none()
                                || SIDES.iter().all(|(ex, ey, ez)| {
                                    let q = conduit.offset(*ex, *ey, *ez);
                                    let ty = kind(&laid, q);
                                    ty != REACTOR && (!rules.is_chamber(ty) || hangs_from.contains(&q))
                                });
                            if !clear {
                                continue;
                            }
                            let seat = SIDES.iter().map(|(ex, ey, ez)| conduit.offset(*ex, *ey, *ez)).find(|q| {
                                space.is_free(*q) && !SIDES.iter().any(|(fx, fy, fz)| {
                                    let r = q.offset(*fx, *fy, *fz);
                                    r != conduit && kind(&laid, r) == CONDUIT
                                })
                            });
                            if let Some(seat) = seat {
                                found = Some((conduit, seat));
                                break 'search;
                            }
                        }
                    }
                    let Some((conduit, seat)) = found else {
                        out.warnings.push(format!("No room to join the {} chamber to {}.", title, if parent.is_some() { "the chamber it hangs from" } else { "the reactor" }));
                        built.push(Vec::new());
                        continue;
                    };
                    space.release(&[conduit], TAKEN);
                    lay!(format!("Conduit to {title}"), CONDUIT, 1, vec![conduit]);
                    // The chamber keeps clear of other conduits, which may join two things only.
                    let got = {
                        let laid = &laid;
                        space.grow(seat, size, Spread::Ball, &|q| !SIDES.iter().any(|(fx, fy, fz)| {
                            let r = q.offset(*fx, *fy, *fz);
                            r != conduit && kind(laid, r) == CONDUIT
                        }))
                    };
                    let chamber = lay!(title, id, size, got);
                    // Nothing else may come to touch a conduit between two chambers.
                    if parent.is_some() {
                        for (ex, ey, ez) in SIDES {
                            space.block(conduit.offset(ex, ey, ez));
                        }
                    }
                    let _ = i;
                    built.push(chamber);
                }
                let wanted = stabilizers.unwrap_or_else(|| rules.stabilizers_for(reactor.len() as u64));
                if wanted > 0 {
                    // Beside the reactor unless a side was asked for: how far away they are does not count.
                    let near = if request.align.side().is_none() { reactor.first().copied() } else { None };
                    let got = space.lump_at(wanted, a, near, spread_of(a), &|p| occupied_in(&laid, p), &any);
                    lay!("Stabilizers".to_string(), STABILIZER, wanted, got);
                }
            }
        }
    }
    if out.hull {
        let left = space.free_count();
        let _ = left;
    }
    let most = crate::edit::MAX_CELLS;
    if out.blocks() + out.removed.len() as u64 > most {
        out.warnings.push(format!("That is {} blocks in one step; the most is {}. Build it in parts.", th(out.blocks() + out.removed.len() as u64), th(most as u64)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysstats::{groups, stats};

    /// A hollow box of hull with its inside from (1,1,1) to (x-1, y-1, z-1), and a core.
    fn hull(x: i32, y: i32, z: i32) -> Entity {
        let mut e = Entity::new();
        for i in 0..=x {
            for j in 0..=y {
                for k in 0..=z {
                    if i == 0 || j == 0 || k == 0 || i == x || j == y || k == z {
                        e.set(Pos::new(i, j, k), Block::new(5, 0, false));
                    }
                }
            }
        }
        e.set(Pos::new(x / 2, 1, z / 2), Block::new(CORE, 0, false));
        e
    }

    fn rules() -> Rules {
        let mut r = Rules::default();
        let chamber = |id, parent, upgrade_of_parent, upgrades_to, capacity| crate::sysrules::Chamber { id, name: format!("Chamber {id}"), general: false, root: 1011, parent, upgrade_of_parent, upgrades_to, capacity, permission: 0, excludes: vec![] };
        r.chambers.push(crate::sysrules::Chamber { general: true, root: 0, ..chamber(1011, 0, false, 0, 0.0) });
        r.chambers.push(chamber(2000, 1011, false, 2001, 0.1));
        r.chambers.push(chamber(2001, 2000, true, 0, 0.3));
        r.chambers.push(chamber(2010, 2000, false, 0, 0.2));
        r
    }

    fn built(e: &Entity, plan: &Plan) -> Entity {
        let mut after = e.clone();
        crate::edit::apply(&mut after, &plan.ops()).unwrap();
        after
    }

    fn name(ty: u16) -> String {
        format!("Block {ty}")
    }

    #[test]
    fn systems_go_inside_the_hull_each_in_one_group() {
        let e = hull(20, 12, 40);
        let r = rules();
        let requests = [
            Request { want: Want::Thrusters { blocks: 300 }, align: Align::Auto },
            Request { want: Want::Reactor { blocks: 200, stabilizers: None, chambers: vec![], chamber_extra: 0 }, align: Align::Auto },
            Request { want: Want::Shields { rechargers: 40, capacitors: 100 }, align: Align::Auto },
        ];
        let plan = plan(&e, &r, &name, &requests, &Options::default());
        assert!(plan.hull);
        assert_eq!(plan.free, 19 * 11 * 39 - 1);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        for piece in &plan.pieces {
            assert_eq!(piece.cells.len() as u64, piece.wanted, "{}", piece.label);
            assert_eq!(groups(&piece.cells).len(), 1, "{} is one group", piece.label);
            assert!(piece.cells.iter().all(|p| e.get(*p).is_air()), "{} is built in empty cells", piece.label);
            assert!(piece.cells.iter().all(|p| (1..20).contains(&p.x) && (1..12).contains(&p.y) && (1..40).contains(&p.z)), "{} is inside", piece.label);
        }
        let all: Vec<Pos> = plan.pieces.iter().flat_map(|p| p.cells.iter().copied()).collect();
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len(), "no cell is used twice");
        // Thrusters sit at the back.
        let thrusters = plan.pieces.iter().find(|p| p.ty == THRUSTER).unwrap();
        assert!(thrusters.cells.iter().all(|p| p.z < 12), "thrusters at the back");
        let s = stats(&[&built(&e, &plan)], false, &r);
        assert_eq!((s.thrusters, s.reactor, s.stabilizers), (300, 200, 190));
        assert!((s.stabilization - 1.0).abs() < 1e-9);
        assert_eq!(s.shields.len(), 1);
        assert_eq!(s.shields[0].capacitors, 100);
    }

    #[test]
    fn too_much_for_the_hull_is_said() {
        let e = hull(6, 6, 6);
        let plan = plan(&e, &rules(), &name, &[Request { want: Want::Thrusters { blocks: 500 }, align: Align::Auto }], &Options::default());
        assert!(plan.warnings.iter().any(|w| w.contains("500 blocks") && w.contains("room for 124")), "{:?}", plan.warnings);
        assert_eq!(plan.blocks(), 124);
    }

    #[test]
    fn a_system_is_packed_against_the_side_asked_for() {
        let e = hull(20, 12, 40);
        let at = |align| {
            let plan = plan(&e, &rules(), &name, &[Request { want: Want::Blocks { ty: 120, blocks: 60, computer: None }, align }], &Options::default());
            let n = plan.blocks() as f64;
            plan.pieces[0].cells.iter().fold([0.0; 3], |s, p| [s[0] + f64::from(p.x) / n, s[1] + f64::from(p.y) / n, s[2] + f64::from(p.z) / n])
        };
        assert!(at(Align::Front)[2] > 35.0);
        assert!(at(Align::Back)[2] < 5.0);
        assert!(at(Align::Top)[1] > 9.0);
        assert!(at(Align::Bottom)[1] < 3.5);
        assert!(at(Align::Right)[0] > 17.0);
        assert!(at(Align::Left)[0] < 3.0);
        let middle = at(Align::Centre);
        assert!((middle[0] - 10.0).abs() < 2.0 && (middle[2] - 20.0).abs() < 2.0, "{middle:?}");
    }

    #[test]
    fn chambers_are_joined_by_conduits_the_game_accepts() {
        let e = hull(24, 16, 40);
        let r = rules();
        // 2001 is the second level of 2000; 2010 hangs from 2000.
        let requests = [Request { want: Want::Reactor { blocks: 320, stabilizers: None, chambers: vec![2001, 2010], chamber_extra: 3 }, align: Align::Auto }];
        let plan = plan(&e, &r, &name, &requests, &Options::default());
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        let s = stats(&[&built(&e, &plan)], false, &r);
        assert_eq!(s.reactor, 320);
        assert_eq!(s.chamber_min, 15);
        assert_eq!(s.chambers.len(), 2);
        for c in &s.chambers {
            assert!(c.attached, "chamber {} is joined to the reactor", c.id);
            assert_eq!(c.blocks, 18);
        }
        assert_eq!(s.chambers.iter().map(|c| c.id).collect::<Vec<_>>(), vec![2001, 2010]);
        assert!((s.chamber_capacity - 0.5).abs() < 1e-9);
        assert!((s.stabilization - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_weapon_is_linked_with_its_second_and_its_effect() {
        let e = hull(20, 12, 60);
        let r = rules();
        let requests = [Request { want: Want::Weapon { key: "cannon".into(), blocks: 120, outputs: 2, second: Some(("cannon".into(), 1.0)), effect: Some(("heat".into(), 0.5)) }, align: Align::Auto }];
        let plan = plan(&e, &r, &name, &requests, &Options::default());
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        let after = built(&e, &plan);
        let s = stats(&[&after], false, &r);
        let planned = crate::sysstats::stats_planned(&[&e], false, &r, Some((0, &plan)));
        assert_eq!((s.mass, s.resting, s.charging, s.weapons.len()), (planned.mass, planned.resting, planned.charging, planned.weapons.len()), "the plan counts the same before it is built");
        assert_eq!(s.weapons.len(), 1, "the second cannon is part of the first");
        let w = &s.weapons[0];
        assert_eq!((w.blocks, w.outputs), (120, 2));
        assert_eq!(w.combined.as_deref(), Some("Rapid fire"));
        assert_eq!(w.second.as_ref().map(|s| s.1), Some(120));
        assert_eq!(w.effect.as_ref().map(|s| s.1), Some(60));
        assert!((w.reload - 0.1).abs() < 1e-9);
        // The modules point forward: at the front of the hull.
        let modules = plan.pieces.iter().find(|p| p.label == "Cannon modules").unwrap();
        assert!(modules.cells.iter().all(|p| p.z > 30));
    }

    #[test]
    fn fitting_the_space_grows_every_system_alike() {
        let e = hull(20, 12, 40);
        let r = rules();
        let requests = [Request { want: Want::Thrusters { blocks: 100 }, align: Align::Auto }, Request { want: Want::Shields { rechargers: 20, capacitors: 80 }, align: Align::Auto }];
        let plan = plan(&e, &r, &name, &requests, &Options { fill: Some(0.5), ..Options::default() });
        assert!(plan.scale > 1.0);
        let used = plan.blocks() as f64 / plan.free as f64;
        assert!((0.45..=0.5).contains(&used), "{used}");
        let count = |ty| plan.pieces.iter().filter(|p| p.ty == ty).map(|p| p.cells.len()).sum::<usize>() as f64;
        assert!((count(THRUSTER) / count(SHIELD_RECHARGER) - 5.0).abs() < 0.1);
        // Never smaller than asked.
        let small = super::plan(&e, &r, &name, &requests, &Options { fill: Some(0.001), ..Options::default() });
        assert_eq!(small.blocks(), 200);
    }

    #[test]
    fn without_a_hull_systems_are_built_onto_what_is_there() {
        let mut e = Entity::new();
        e.set(Pos::new(0, 0, 0), Block::new(CORE, 0, false));
        let r = rules();
        let plan = plan(&e, &r, &name, &[Request { want: Want::Reactor { blocks: 30, stabilizers: None, chambers: vec![], chamber_extra: 0 }, align: Align::Auto }, Request { want: Want::Thrusters { blocks: 20 }, align: Align::Auto }], &Options::default());
        assert!(!plan.hull);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        let after = built(&e, &plan);
        let mut all = Vec::new();
        after.for_each(|p, _| all.push(p));
        assert_eq!(all.len(), 1 + 30 + 20 + 20);
        assert_eq!(groups(&all).len(), 1, "everything hangs together with the core");
    }

    #[test]
    fn replacing_takes_the_old_systems_out_first() {
        let mut e = hull(20, 12, 40);
        for z in 1..20 {
            e.set(Pos::new(3, 3, z), Block::new(THRUSTER, 0, false));
        }
        let r = rules();
        let request = [Request { want: Want::Thrusters { blocks: 50 }, align: Align::Auto }];
        let kept = plan(&e, &r, &name, &request, &Options::default());
        assert_eq!(stats(&[&built(&e, &kept)], false, &r).thrusters, 69);
        let replaced = plan(&e, &r, &name, &request, &Options { replace: true, ..Options::default() });
        assert_eq!(replaced.removed.len(), 19);
        assert_eq!(stats(&[&built(&e, &replaced)], false, &r).thrusters, 50);
    }
}
