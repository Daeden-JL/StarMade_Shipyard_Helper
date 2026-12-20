//! What a design's systems come to: its mass, thrust and speed, the power its
//! reactor gives and its systems draw, its shields and its weapons, worked
//! out from the blocks the way the game does.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::entity::{Entity, Pos};
use crate::sysrules::{th, Modify, Rules, CONDUIT, REACTOR, SHIELD_CAPACITOR, SHIELD_RECHARGER, STABILIZER, THRUSTER};

const SIDES: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];

/// The groups of cells that touch face to face, largest first.
pub fn groups(cells: &[Pos]) -> Vec<Vec<Pos>> {
    let mut left: HashSet<Pos> = cells.iter().copied().collect();
    let mut out = Vec::new();
    for &start in cells {
        if !left.remove(&start) {
            continue;
        }
        let mut group = vec![start];
        let mut next = 0;
        while next < group.len() {
            let p = group[next];
            next += 1;
            for (dx, dy, dz) in SIDES {
                let q = p.offset(dx, dy, dz);
                if left.remove(&q) {
                    group.push(q);
                }
            }
        }
        out.push(group);
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()));
    out
}

/// The game's integrity of one group: below zero, the group can blow up
/// when hit on servers that turn that on.
pub fn integrity(group: &[Pos], rules: &Rules) -> f64 {
    let set: HashSet<Pos> = group.iter().copied().collect();
    rules.integrity_start + group.iter().map(|p| rules.integrity_touching[SIDES.iter().filter(|(dx, dy, dz)| set.contains(&p.offset(*dx, *dy, *dz))).count()]).sum::<f64>()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChamberStat {
    pub id: u16,
    pub blocks: u64,
    /// Joined to the reactor by conduits the game accepts.
    pub attached: bool,
    pub large_enough: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShieldStat {
    pub rechargers: u64,
    pub capacitors: u64,
    pub capacity: f64,
    /// Recharge a second, before upkeep.
    pub regen: f64,
    pub upkeep: f64,
    pub radius: f64,
    pub center: [f64; 3],
    /// Not inside a larger shield, which would switch it off.
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeaponStat {
    pub key: String,
    pub name: String,
    /// Which entity of the design it is on (0 the main one), and its computer.
    pub entity: usize,
    pub computer: Pos,
    pub blocks: u64,
    /// Each group fires on its own.
    pub outputs: usize,
    /// The second weapon: its name, blocks, and how far it counts (0 to 1).
    pub second: Option<(String, u64, f64)>,
    /// The name the pair goes by.
    pub combined: Option<String>,
    pub effect: Option<(String, u64, f64)>,
    /// All outputs together: damage of one volley (a beam: of one tick).
    pub damage: f64,
    /// Seconds between volleys (a beam: between ticks).
    pub reload: f64,
    pub dps: f64,
    /// Beams: seconds firing and seconds waiting.
    pub burst: f64,
    pub cooldown: f64,
    pub range: f64,
    pub resting: f64,
    pub charging: f64,
    /// The lowest integrity among its groups.
    pub integrity: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub blocks: u64,
    /// With everything docked.
    pub mass: f64,
    pub station: bool,
    pub thrusters: u64,
    pub thrust: f64,
    pub ratio: f64,
    pub top_speed: f64,
    pub acceleration: f64,
    /// Turning force about X (pitch), Y (yaw) and Z (roll), as the game shows it.
    pub turn: [f64; 3],
    /// Blocks of the reactor in use: the largest.
    pub reactor: u64,
    pub reactors: usize,
    pub stabilizers: u64,
    /// 0 to 1.
    pub stabilization: f64,
    pub regen: f64,
    pub capacity: f64,
    pub level: u64,
    pub chamber_min: u64,
    pub chambers: Vec<ChamberStat>,
    /// Share of the chamber capacity used (1 is all).
    pub chamber_capacity: f64,
    /// Power drawn each second with everything at rest, and with everything in use.
    pub resting: f64,
    pub charging: f64,
    /// What draws it: name, blocks, at rest, in use.
    pub draws: Vec<(String, u64, f64, f64)>,
    pub shields: Vec<ShieldStat>,
    pub shield_capacity: f64,
    /// After upkeep.
    pub shield_regen: f64,
    pub weapons: Vec<WeaponStat>,
    pub warnings: Vec<String>,
}

fn middle(cells: &[Pos]) -> [f64; 3] {
    let n = cells.len().max(1) as f64;
    let sum = cells.iter().fold([0.0; 3], |s, p| [s[0] + f64::from(p.x), s[1] + f64::from(p.y), s[2] + f64::from(p.z)]);
    sum.map(|v| v / n)
}

/// The numbers of one weapon: `sizes` are its groups' block counts,
/// `second` the second weapon's key and blocks, `effect` the effect's blocks.
pub fn weapon_numbers(rules: &Rules, key: &str, sizes: &[u64], second: Option<(&str, u64)>, effect: u64) -> WeaponStat {
    let mut out = WeaponStat { key: key.to_string(), outputs: sizes.len(), ..WeaponStat::default() };
    let Some(w) = rules.weapon(key) else { return out };
    out.name = w.name.clone();
    let total: u64 = sizes.iter().sum();
    out.blocks = total;
    if total == 0 {
        return out;
    }
    let share = |own: u64, of: u64| own.min((own as f64 / total as f64 * of as f64) as u64);
    let second = second.filter(|(_, blocks)| *blocks > 0 && w.combines);
    let ratio = second.map_or(0.0, |(_, blocks)| (blocks as f64 / total as f64).min(1.0));
    let combo = second.and_then(|(with, _)| w.combos.iter().find(|c| c.with == with));
    let effect = if w.combines { effect } else { 0 };
    let (mut counted, mut damage) = (0.0, 0.0);
    for &size in sizes {
        let blocks = (size + second.map_or(0, |(_, s)| share(size, s)) + share(size, effect)) as f64;
        counted += blocks;
        damage += match combo {
            Some(c) => c.damage.of(w.damage, blocks, ratio, true) + w.additive,
            None => blocks * w.damage + if w.additive_alone { w.additive } else { 0.0 },
        };
    }
    let change = |m: fn(&crate::sysrules::Combo) -> Modify, input: f64| combo.map_or(input, |c| m(c).of(input, 1.0, ratio, false));
    out.combined = combo.map(|c| c.name.clone());
    out.damage = if w.damage > 0.0 { damage } else { 0.0 };
    out.reload = change(|c| c.reload, w.reload);
    out.burst = change(|c| c.burst, w.burst);
    out.cooldown = change(|c| c.cooldown, w.cooldown);
    out.dps = if out.reload > 0.0 { out.damage / out.reload } else { 0.0 };
    out.range = change(|c| c.distance, w.distance) * rules.range_reference;
    out.resting = counted * w.resting;
    out.charging = counted * w.charging;
    out
}

/// Works out a design: `parts` are its entities, the main one first, then
/// everything docked to it.
pub fn stats(parts: &[&Entity], station: bool, rules: &Rules) -> Stats {
    stats_planned(parts, station, rules, None)
}

/// How many blocks a design has, for deciding whether to work it out unasked.
pub fn size(parts: &[&Entity]) -> u64 {
    parts.iter().map(|e| e.block_count()).sum()
}

/// [`stats`] of the design as it would be with a plan built into one of
/// its entities: which of `parts`, and the plan.
pub fn stats_planned(parts: &[&Entity], station: bool, rules: &Rules, plan: Option<(usize, &crate::sysgen::Plan)>) -> Stats {
    let mut s = Stats { station, ..Stats::default() };
    let mut draws: BTreeMap<String, (u64, f64, f64)> = BTreeMap::new();
    let mut draw = |name: &str, blocks: u64, resting: f64, charging: f64| {
        let d = draws.entry(name.to_string()).or_insert((0, 0.0, 0.0));
        *d = (d.0 + blocks, d.1 + resting, d.2 + charging);
    };
    for (index, entity) in parts.iter().enumerate() {
        // The plan's blocks and links count as if they were built.
        let plan = plan.filter(|(part, _)| *part == index).map(|(_, plan)| plan);
        let removed: HashSet<Pos> = plan.map(|p| p.removed.iter().copied().collect()).unwrap_or_default();
        let added: HashMap<Pos, u16> = plan.map(|p| p.pieces.iter().flat_map(|piece| piece.cells.iter().map(move |c| (*c, piece.ty))).collect()).unwrap_or_default();
        let ty_at = |p: Pos| added.get(&p).copied().unwrap_or_else(|| if removed.contains(&p) { 0 } else { entity.get(p).ty() });
        let mut with_plan;
        let links: &crate::entity::Links = match plan {
            Some(plan) => {
                with_plan = entity.links().clone();
                with_plan.retain(|controller, _| !removed.contains(controller));
                for (controller, targets) in &plan.links {
                    for target in targets {
                        with_plan.entry(*controller).or_default().entry(ty_at(*target)).or_default().insert(*target);
                    }
                }
                &with_plan
            }
            None => entity.links(),
        };
        // Where the blocks the systems are made of are, by type.
        let mut cells: HashMap<u16, Vec<Pos>> = HashMap::new();
        let mut inertia = [0.0f64; 3];
        let wanted = |ty: u16| matches!(ty, REACTOR | STABILIZER | CONDUIT | SHIELD_CAPACITOR | SHIELD_RECHARGER | THRUSTER) || rules.is_chamber(ty) || rules.draws.iter().any(|d| d.0 == ty);
        let mut wanted_types: HashMap<u16, bool> = HashMap::new();
        let mut masses: HashMap<u16, f64> = HashMap::new();
        let mut see = |p: Pos, ty: u16| {
            let m = *masses.entry(ty).or_insert_with(|| rules.mass_of(ty));
            s.blocks += 1;
            s.mass += m;
            if index == 0 {
                let (x, y, z) = (f64::from(p.x), f64::from(p.y), f64::from(p.z));
                inertia[0] += m * (y * y + z * z);
                inertia[1] += m * (x * x + z * z);
                inertia[2] += m * (x * x + y * y);
            }
            if *wanted_types.entry(ty).or_insert_with(|| wanted(ty)) {
                cells.entry(ty).or_default().push(p);
            }
        };
        entity.for_each(|p, b| {
            if !removed.contains(&p) && !added.contains_key(&p) {
                see(p, b.ty());
            }
        });
        added.iter().for_each(|(p, ty)| see(*p, *ty));
        let count = |ty: u16| cells.get(&ty).map_or(0, |c| c.len() as u64);
        for &(ty, resting, charging) in &rules.draws {
            let n = count(ty);
            if n > 0 {
                let name = if ty == crate::sysrules::MISSILE_CAPACITY { "Missile capacity" } else { "Rail mass enhancers" };
                draw(name, n, n as f64 * resting, n as f64 * charging);
            }
        }
        // Weapons and tools: a computer and the modules linked to it.
        let linked = |computer: Pos, ty: u16| links.get(&computer).and_then(|by| by.get(&ty)).map(|set| set.iter().copied().filter(|p| ty_at(*p) == ty).collect::<Vec<Pos>>()).unwrap_or_default();
        let computers_linked = |computer: Pos, ty: u16| links.get(&computer).and_then(|by| by.get(&ty)).map(|set| set.iter().copied().collect::<Vec<Pos>>()).unwrap_or_default();
        // A weapon computer linked to another's is that one's second, not a weapon of its own.
        let fights = |p: Pos| rules.weapons.iter().any(|w| w.combines && w.computer == ty_at(p));
        let seconds: HashSet<Pos> = links.iter().filter(|(c, _)| fights(**c)).flat_map(|(c, by)| by.values().flatten().copied().filter(move |p| p != c)).filter(|p| fights(*p)).collect();
        for (&computer, _) in links {
            if seconds.contains(&computer) {
                continue;
            }
            let ty = ty_at(computer);
            let Some(w) = rules.weapons.iter().find(|w| w.computer == ty) else { continue };
            let modules = linked(computer, w.module);
            if modules.is_empty() {
                continue;
            }
            let found = groups(&modules);
            let sizes: Vec<u64> = found.iter().map(|g| g.len() as u64).collect();
            // A second weapon: another weapon's computer linked to this one.
            let second = rules.weapons.iter().filter(|o| o.combines).find_map(|o| {
                let other = computers_linked(computer, o.computer).into_iter().find(|p| *p != computer && ty_at(*p) == o.computer)?;
                Some((o, linked(other, o.module).len() as u64))
            });
            let effect = rules.effects.iter().find_map(|e| {
                let other = computers_linked(computer, e.computer).into_iter().find(|p| ty_at(*p) == e.computer)?;
                Some((e, linked(other, e.module).len() as u64))
            });
            let mut stat = weapon_numbers(rules, &w.key, &sizes, second.map(|(o, n)| (o.key.as_str(), n)), effect.map_or(0, |(_, n)| n));
            stat.entity = index;
            stat.computer = computer;
            stat.second = second.filter(|_| w.combines).map(|(o, n)| (o.name.clone(), n, (n as f64 / stat.blocks.max(1) as f64).min(1.0)));
            stat.effect = effect.filter(|_| w.combines).map(|(e, n)| (e.name.clone(), n, (n as f64 / stat.blocks.max(1) as f64).min(1.0)));
            stat.integrity = found.iter().map(|g| integrity(g, rules)).fold(f64::INFINITY, f64::min);
            draw(&w.name, stat.blocks, stat.resting, stat.charging);
            s.weapons.push(stat);
        }
        // Thrusters push only from the main entity; docked ones still weigh.
        if index > 0 {
            continue;
        }
        s.thrusters = count(THRUSTER);
        // The reactor in use is the largest.
        let reactors = groups(cells.get(&REACTOR).map_or(&[][..], |c| c));
        s.reactors = reactors.len();
        s.reactor = reactors.first().map_or(0, |g| g.len() as u64);
        // Only the twenty largest groups of stabilizers count.
        let stabilizers = groups(cells.get(&STABILIZER).map_or(&[][..], |c| c));
        s.stabilizers = stabilizers.iter().take(20).map(|g| g.len() as u64).sum();
        if stabilizers.len() > 20 {
            s.warnings.push(format!("The stabilizers are in {} groups; the game counts the 20 largest only.", stabilizers.len()));
        }
        if reactors.len() > 1 {
            s.warnings.push(format!("There are {} separate reactors; only one works at a time, the largest by default ({} blocks).", reactors.len(), s.reactor));
        }
        let effective = (s.reactor as f64).min(s.stabilizers as f64 + rules.reactor.free_blocks);
        s.stabilization = if s.reactor == 0 { 0.0 } else { (effective / s.reactor as f64).min(1.0) };
        s.regen = effective * rules.reactor.regen_per_block;
        s.capacity = (effective * rules.reactor.capacity_per_block).max(if s.reactor > 0 { rules.reactor.capacity_per_block } else { 0.0 });
        s.level = rules.reactor_level(s.reactor);
        s.chamber_min = rules.chamber_min(s.reactor);
        // Chambers: each touching group of one chamber block, joined to the
        // reactor through conduits.
        let mut chamber_groups: Vec<(u16, Vec<Pos>)> = Vec::new();
        for (&ty, at) in &cells {
            if rules.is_chamber(ty) {
                chamber_groups.extend(groups(at).into_iter().map(|g| (ty, g)));
            }
        }
        chamber_groups.sort_by_key(|(ty, g)| (*ty, g[0]));
        let owner: HashMap<Pos, usize> = chamber_groups.iter().enumerate().flat_map(|(i, (_, g))| g.iter().map(move |p| (*p, i))).collect();
        let in_reactor: HashSet<Pos> = reactors.first().map(|g| g.iter().copied().collect()).unwrap_or_default();
        let other_reactor: HashSet<Pos> = reactors.iter().skip(1).flatten().copied().collect();
        let mut attached = vec![false; chamber_groups.len()];
        let mut between: Vec<(usize, usize)> = Vec::new();
        for conduit in groups(cells.get(&CONDUIT).map_or(&[][..], |c| c)) {
            let (mut main, mut others, mut touched) = (false, false, std::collections::BTreeSet::new());
            for p in &conduit {
                for (dx, dy, dz) in SIDES {
                    let q = p.offset(dx, dy, dz);
                    main |= in_reactor.contains(&q);
                    others |= other_reactor.contains(&q);
                    if let Some(&i) = owner.get(&q) {
                        touched.insert(i);
                    }
                }
            }
            let touched: Vec<usize> = touched.into_iter().collect();
            if main && !others && !touched.is_empty() {
                touched.iter().for_each(|&i| attached[i] = true);
            } else if !main && !others && touched.len() == 2 {
                between.push((touched[0], touched[1]));
            }
        }
        loop {
            let before = attached.iter().filter(|a| **a).count();
            for &(a, b) in &between {
                if attached[a] || attached[b] {
                    attached[a] = true;
                    attached[b] = true;
                }
            }
            if attached.iter().filter(|a| **a).count() == before {
                break;
            }
        }
        for (i, (ty, group)) in chamber_groups.iter().enumerate() {
            let blocks = group.len() as u64;
            let stat = ChamberStat { id: *ty, blocks, attached: attached[i], large_enough: blocks >= s.chamber_min };
            let general = rules.chamber(*ty).is_some_and(|c| c.general);
            if stat.attached && stat.large_enough && !general {
                s.chamber_capacity += rules.chamber(*ty).map_or(0.0, |c| c.capacity);
            }
            s.chambers.push(stat);
        }
        if s.chamber_capacity > 1.009 {
            s.warnings.push(format!("The chambers ask for {:.0}% of the reactor's chamber capacity: over 100%, none of them works.", s.chamber_capacity * 100.0));
        }
        // Shields: each group of rechargers is one shield round its middle;
        // capacitor groups whose middle lies inside it give it capacity.
        let mut shields: Vec<ShieldStat> = groups(cells.get(&SHIELD_RECHARGER).map_or(&[][..], |c| c))
            .iter()
            .map(|g| ShieldStat { rechargers: g.len() as u64, radius: rules.shield_radius(g.len() as u64), regen: g.len() as f64 * rules.shield.regen_per_block, center: middle(g), active: true, ..ShieldStat::default() })
            .collect();
        shields.sort_by(|a, b| b.radius.total_cmp(&a.radius));
        let within = |shield: &ShieldStat, at: [f64; 3]| (0..3).map(|i| (shield.center[i] - at[i]).powi(2)).sum::<f64>().sqrt() <= shield.radius;
        for i in 0..shields.len() {
            if shields[i].active {
                let larger = shields[i].clone();
                shields.iter_mut().skip(i + 1).filter(|other| within(&larger, other.center)).for_each(|other| other.active = false);
            }
        }
        let mut taken = vec![0u32; shields.len()];
        let mut stray = 0u64;
        for group in groups(cells.get(&SHIELD_CAPACITOR).map_or(&[][..], |c| c)) {
            let at = middle(&group);
            match (0..shields.len()).find(|&i| shields[i].active && taken[i] < rules.shield.max_capacity_groups && within(&shields[i], at)) {
                Some(i) => {
                    taken[i] += 1;
                    shields[i].capacitors += group.len() as u64;
                }
                None => stray += group.len() as u64,
            }
        }
        if stray > 0 {
            s.warnings.push(format!("{stray} shield capacitors are outside every shield's radius (or past its {} groups) and give nothing.", rules.shield.max_capacity_groups));
        }
        if shields.iter().any(|sh| !sh.active) {
            s.warnings.push("A group of shield rechargers lies inside a larger shield, which switches it off.".to_string());
        }
        for shield in &mut shields {
            shield.capacity = shield.capacitors as f64 * rules.shield.capacity_per_block;
            shield.upkeep = shield.capacity * rules.shield.upkeep;
            if shield.active {
                s.shield_capacity += shield.capacity;
                s.shield_regen += shield.regen - shield.upkeep;
                let power = shield.regen * rules.shield.power_per_regen;
                draw("Shields", shield.rechargers, power, power);
                if shield.capacitors > 0 && shield.upkeep >= shield.regen {
                    s.warnings.push(format!("A shield's upkeep ({:.0} a second) eats all its recharge ({:.0}): it needs more rechargers or fewer capacitors.", shield.upkeep, shield.regen));
                }
            }
        }
        s.shields = shields;
        // Thrust, speed and turning.
        s.thrust = rules.thrust_of(s.thrusters as f64);
        if s.thrusters > 0 {
            draw("Thrusters", s.thrusters, 0.0, s.thrusters as f64 * rules.thrust.power_in_use);
        }
        let t = &rules.thrust;
        for k in 0..3 {
            s.turn[k] = t.max_rot[k].min(((t.base_rot[k] + t.rot_mult * 0.5) / inertia[k].powf(t.inertia_pow).max(1.0)).max(0.001));
        }
    }
    if !station && s.mass > 0.0 {
        s.ratio = s.thrust / s.mass;
        s.top_speed = rules.top_speed(s.thrust, s.mass);
        s.acceleration = 15.0 * s.ratio.min(rules.thrust.max_accel_ratio);
    }
    for (name, (blocks, resting, charging)) in draws {
        s.resting += resting;
        s.charging += charging;
        s.draws.push((name, blocks, resting, charging));
    }
    s.draws.sort_by(|a, b| b.3.total_cmp(&a.3));
    if s.reactor > 0 && s.stabilization < 1.0 {
        s.warnings.push(format!("The reactor is {:.0}% stabilized: it needs {} stabilizers to give all it can, and has {}.", s.stabilization * 100.0, th(rules.stabilizers_for(s.reactor)), th(s.stabilizers)));
    }
    if s.charging > s.regen && s.charging > 0.0 {
        s.warnings.push(if s.resting > s.regen {
            format!("The systems draw {} power a second even at rest; the reactor gives {}.", th(s.resting as u64), th(s.regen as u64))
        } else {
            format!("With everything in use the systems draw {} power a second; the reactor gives {}.", th(s.charging as u64), th(s.regen as u64))
        });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Block;

    fn fill(e: &mut Entity, lo: (i32, i32, i32), hi: (i32, i32, i32), ty: u16) {
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                for z in lo.2..=hi.2 {
                    e.set(Pos::new(x, y, z), Block::new(ty, 0, false));
                }
            }
        }
    }

    #[test]
    fn a_reactor_gives_what_its_stabilizers_let_it() {
        let rules = Rules::default();
        let mut e = Entity::new();
        fill(&mut e, (0, 0, 0), (9, 9, 0), REACTOR); // 100
        fill(&mut e, (0, 0, 5), (9, 4, 5), STABILIZER); // 50
        let s = stats(&[&e], false, &rules);
        assert_eq!((s.reactor, s.stabilizers), (100, 50));
        assert!((s.stabilization - 0.6).abs() < 1e-9);
        assert!((s.regen - 60.0 * 150.0).abs() < 1e-6);
        assert!(s.warnings.iter().any(|w| w.contains("90 stabilizers")), "{:?}", s.warnings);
    }

    #[test]
    fn thrust_and_speed_follow_the_mass() {
        let rules = Rules::default();
        let mut e = Entity::new();
        fill(&mut e, (0, 0, 0), (3, 3, 3), THRUSTER); // 64
        let s = stats(&[&e], false, &rules);
        let thrust = 45.0 * 64f64.powf(0.75) - 6.4;
        assert!((s.thrust - thrust).abs() < 1e-6);
        assert!((s.mass - 6.4).abs() < 1e-4, "{}", s.mass);
        // The ratio is far over the cap of 5.
        assert!((s.top_speed - 75.0 * 6.0).abs() < 1e-6);
        assert_eq!(stats(&[&e], true, &rules).top_speed, 0.0);
    }

    #[test]
    fn a_chamber_counts_once_a_conduit_joins_it_to_the_reactor() {
        let mut rules = Rules::default();
        rules.chambers.push(crate::sysrules::Chamber { id: 2000, name: "Test".into(), general: false, root: 1011, parent: 0, upgrade_of_parent: false, upgrades_to: 0, capacity: 0.25, permission: 0, excludes: vec![] });
        let mut e = Entity::new();
        fill(&mut e, (0, 0, 0), (1, 1, 1), REACTOR);
        fill(&mut e, (3, 0, 0), (3, 0, 0), 2000);
        let apart = stats(&[&e], false, &rules);
        assert!(!apart.chambers[0].attached);
        assert_eq!(apart.chamber_capacity, 0.0);
        fill(&mut e, (2, 0, 0), (2, 0, 0), CONDUIT);
        let joined = stats(&[&e], false, &rules);
        assert!(joined.chambers[0].attached && joined.chambers[0].large_enough);
        assert!((joined.chamber_capacity - 0.25).abs() < 1e-9);
    }

    #[test]
    fn a_shield_takes_the_capacitors_inside_its_radius() {
        let rules = Rules::default();
        let mut e = Entity::new();
        fill(&mut e, (0, 0, 0), (1, 1, 1), SHIELD_RECHARGER); // 8: radius 10 + 15 * 8^0.3 = 38
        fill(&mut e, (5, 0, 0), (6, 1, 1), SHIELD_CAPACITOR); // 8, inside
        fill(&mut e, (100, 0, 0), (100, 0, 0), SHIELD_CAPACITOR); // outside
        let s = stats(&[&e], false, &rules);
        assert_eq!(s.shields.len(), 1);
        assert_eq!(s.shields[0].capacitors, 8);
        assert!((s.shield_capacity - 2000.0).abs() < 1e-6);
        assert!((s.shield_regen - (40.0 - 8.0)).abs() < 1e-6);
        assert!(s.warnings.iter().any(|w| w.contains("outside every shield")));
        // 50 power for each recharger.
        assert!((s.resting - 400.0).abs() < 1e-6);
    }

    #[test]
    fn a_weapon_is_its_computer_and_the_modules_linked_to_it() {
        let rules = Rules::default();
        let mut e = Entity::new();
        let computer = Pos::new(0, 5, 0);
        e.set(computer, Block::new(6, 0, false));
        fill(&mut e, (0, 0, 0), (0, 0, 9), 16);
        for z in 0..10 {
            e.link(computer, Pos::new(0, 0, z), 16);
        }
        let s = stats(&[&e], false, &rules);
        assert_eq!(s.weapons.len(), 1);
        let w = &s.weapons[0];
        assert_eq!((w.blocks, w.outputs), (10, 1));
        assert!((w.damage - 155.0).abs() < 1e-6);
        assert!((w.charging - 1000.0).abs() < 1e-6);
        assert!((w.range - 9000.0).abs() < 1e-6);
        // With as many cannon blocks again as its second: rapid fire.
        let rapid = weapon_numbers(&rules, "cannon", &[10], Some(("cannon", 10)), 0);
        assert_eq!(rapid.combined.as_deref(), Some("Rapid fire"));
        assert!((rapid.reload - 0.1).abs() < 1e-9);
        assert!((rapid.damage - (20.0 * 15.5 / 4.7 + 50.0)).abs() < 1e-6);
        assert!((rapid.charging - 2000.0).abs() < 1e-6);
    }

    #[test]
    fn integrity_likes_thick_groups() {
        let rules = Rules::default();
        let line: Vec<Pos> = (0..60).map(|z| Pos::new(0, 0, z)).collect();
        assert!(integrity(&line, &rules) < 0.0);
        let mut cube = Vec::new();
        for x in 0..4 {
            for y in 0..4 {
                for z in 0..4 {
                    cube.push(Pos::new(x, y, z));
                }
            }
        }
        // 8 corners, 24 on edges, 24 on faces, 8 inside.
        assert!((integrity(&cube, &rules) - (400.0 - 32.0 - 48.0 + 12.0 + 16.0)).abs() < 1e-9);
    }
}
