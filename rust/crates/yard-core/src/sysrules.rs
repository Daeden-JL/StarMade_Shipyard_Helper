//! The numbers the game works its systems out with: what a block weighs,
//! what a thruster pushes, what a reactor gives and what each system draws.
//!
//! They are read from the game's own config (`BlockConfig.xml`,
//! `blockBehaviorConfig.xml`, `server.cfg`), so a server that changed them
//! is followed; a value the files do not give keeps the game's default.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;

pub const CORE: u16 = 1;
pub const THRUSTER: u16 = 8;
pub const REACTOR: u16 = 1008;
pub const STABILIZER: u16 = 1009;
pub const CONDUIT: u16 = 1010;
pub const SHIELD_CAPACITOR: u16 = 3;
pub const SHIELD_RECHARGER: u16 = 478;
pub const MISSILE_CAPACITY: u16 = 362;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thrust {
    /// thrust = mul * blocks^pow + linear * blocks
    pub mul: f64,
    pub pow: f64,
    pub linear: f64,
    /// The thrust to mass ratio is held between 0 and this for the top speed.
    pub max_ratio: f64,
    /// top speed = speed limit * (ratio * speed_mult + speed_add)
    pub speed_add: f64,
    pub speed_mult: f64,
    /// The ratio is held to this for acceleration.
    pub max_accel_ratio: f64,
    /// Power drawn per block while thrusting.
    pub power_in_use: f64,
    pub rot_mult: f64,
    pub inertia_pow: f64,
    pub max_rot: [f64; 3],
    pub base_rot: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reactor {
    /// Power made each second by a stabilized reactor block.
    pub regen_per_block: f64,
    pub capacity_per_block: f64,
    /// Reactor blocks that need no stabilizer.
    pub free_blocks: f64,
    pub blocks_per_level: f64,
    /// A chamber needs this share of the blocks the reactor's level stands for.
    pub chamber_share: f64,
    pub hp_per_block: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shield {
    pub capacity_per_block: f64,
    pub regen_per_block: f64,
    pub radius_base: f64,
    pub radius_mult: f64,
    pub radius_exp: f64,
    /// Share of the capacity lost each second, paid out of the recharge.
    pub upkeep: f64,
    /// Power drawn for each point recharged a second.
    pub power_per_regen: f64,
    pub max_capacity_groups: u32,
}

/// How a second weapon linked to the first changes one of its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modify {
    Skip,
    Buff(f64),
    Nerf(f64),
    Set(f64),
}

impl Modify {
    /// The number for a group of `blocks` (its own and its shares of the
    /// second weapon's and the effect's), with the second weapon at `ratio`.
    pub fn of(self, input: f64, blocks: f64, ratio: f64, linear: bool) -> f64 {
        let total = if linear { blocks } else { 1.0 };
        match self {
            Modify::Skip => total * input,
            Modify::Buff(v) => total * input * (1.0 + v * ratio),
            Modify::Nerf(v) => total * input * (1.0 - ratio * (1.0 - 1.0 / v)),
            Modify::Set(v) => total * v,
        }
    }
}

/// A weapon with another linked to it as its second.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Combo {
    /// The second weapon's key.
    pub with: String,
    pub name: String,
    pub damage: Modify,
    pub reload: Modify,
    pub distance: Modify,
    /// Beams: how long a burst lasts, and how long until the next.
    pub burst: Modify,
    pub cooldown: Modify,
}

/// A system of a computer and the modules linked to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Weapon {
    pub key: String,
    pub name: String,
    pub computer: u16,
    pub module: u16,
    /// Fights: can take a second weapon and an effect.
    pub combines: bool,
    pub ship_only: bool,
    /// Power per block each second, at rest and while charging.
    pub resting: f64,
    pub charging: f64,
    /// Damage per block for a shot (a beam: for a tick).
    pub damage: f64,
    /// Damage added to a shot whatever its size.
    pub additive: f64,
    /// Whether the added damage is there without a second weapon.
    pub additive_alone: bool,
    /// Seconds between shots (a beam: between ticks).
    pub reload: f64,
    /// Beams: seconds a burst lasts, and seconds until the next.
    pub burst: f64,
    pub cooldown: f64,
    /// Range as a share of the server's reference range.
    pub distance: f64,
    pub combos: Vec<Combo>,
}

/// An effect system: a computer and modules linked to a weapon as its third.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub key: String,
    pub name: String,
    pub computer: u16,
    pub module: u16,
}

/// A reactor chamber block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chamber {
    pub id: u16,
    pub name: String,
    /// One of the eight blocks a player places, not yet given a purpose.
    pub general: bool,
    /// The general block of its family.
    pub root: u16,
    pub parent: u16,
    /// The same chamber one level up: it takes the place of its parent.
    pub upgrade_of_parent: bool,
    pub upgrades_to: u16,
    /// What it costs of the reactor's chamber capacity (1 is all of it),
    /// with the levels below it counted in.
    pub capacity: f64,
    /// 0 anywhere, else bits: 1 ships, 2 stations, 4 planets.
    pub permission: u8,
    pub excludes: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    /// Where these numbers were read from, in words for the player.
    #[serde(default)]
    pub source: String,
    /// What each block type weighs.
    pub mass: BTreeMap<u16, f32>,
    /// The server's speed limit, in metres a second.
    pub speed_limit: f64,
    /// What a weapon range of 1 is in metres.
    pub range_reference: f64,
    pub thrust: Thrust,
    pub reactor: Reactor,
    pub shield: Shield,
    pub weapons: Vec<Weapon>,
    pub effects: Vec<Effect>,
    pub chambers: Vec<Chamber>,
    /// Power per block each second for systems with no computer: block type, at rest, charging.
    pub draws: Vec<(u16, f64, f64)>,
    /// Missiles held: blocks^exp.
    pub missile_capacity_exp: f64,
    /// System integrity: what a group starts with, and what each block adds by how many of its own kind touch it.
    pub integrity_start: f64,
    pub integrity_touching: [f64; 7],
}

impl Default for Rules {
    fn default() -> Self {
        let combo = |with: &str, name: &str, damage, reload, distance, burst| Combo { with: with.into(), name: name.into(), damage, reload, distance, burst, cooldown: Skip };
        use Modify::{Buff, Nerf, Skip};
        let weapon = |key: &str, name: &str, computer, module| Weapon {
            key: key.into(),
            name: name.into(),
            computer,
            module,
            combines: false,
            ship_only: false,
            resting: 0.0,
            charging: 0.0,
            damage: 0.0,
            additive: 0.0,
            additive_alone: false,
            reload: 0.0,
            burst: 0.0,
            cooldown: 0.0,
            distance: 0.0,
            combos: Vec::new(),
        };
        let effect = |key: &str, name: &str, computer, module| Effect { key: key.into(), name: name.into(), computer, module };
        Rules {
            source: String::new(),
            mass: BTreeMap::new(),
            speed_limit: 75.0,
            range_reference: 2000.0,
            thrust: Thrust { mul: 45.0, pow: 0.75, linear: -0.1, max_ratio: 5.0, speed_add: 1.0, speed_mult: 1.0, max_accel_ratio: 10.0, power_in_use: 25.0, rot_mult: 50.0, inertia_pow: 0.26, max_rot: [10.0, 10.0, 0.75], base_rot: [10.0, 10.0, 0.1] },
            reactor: Reactor { regen_per_block: 150.0, capacity_per_block: 100.0, free_blocks: 10.0, blocks_per_level: 150.0, chamber_share: 0.05, hp_per_block: 40.0 },
            shield: Shield { capacity_per_block: 250.0, regen_per_block: 5.0, radius_base: 10.0, radius_mult: 15.0, radius_exp: 0.3, upkeep: 0.004, power_per_regen: 10.0, max_capacity_groups: 20 },
            weapons: vec![
                Weapon {
                    combines: true,
                    resting: 25.0,
                    charging: 100.0,
                    damage: 15.5,
                    additive: 50.0,
                    reload: 1.0,
                    distance: 4.5,
                    combos: vec![
                        combo("cannon", "Rapid fire", Nerf(4.7), Nerf(10.0), Nerf(1.5), Skip),
                        combo("missile", "Charge cannon", Buff(8.51), Buff(2.0), Nerf(3.0), Skip),
                        combo("beam", "Artillery", Buff(7.65), Buff(9.0), Buff(0.3333), Skip),
                    ],
                    ..weapon("cannon", "Cannon", 6, 16)
                },
                Weapon {
                    combines: true,
                    resting: 25.0,
                    charging: 100.0,
                    damage: 82.82,
                    additive: 50.0,
                    additive_alone: true,
                    reload: 2.0,
                    distance: 3.0,
                    combos: vec![
                        combo("cannon", "Heat-seeking swarm", Buff(0.63), Buff(1.5), Buff(0.5), Skip),
                        combo("missile", "Bomb", Buff(20.0), Buff(19.0), Nerf(6.0), Skip),
                        combo("beam", "Lock-on", Buff(0.21), Buff(1.5), Buff(1.0), Skip),
                    ],
                    ..weapon("missile", "Missile", 38, 32)
                },
                Weapon {
                    combines: true,
                    resting: 25.0,
                    charging: 100.0,
                    damage: 2.5,
                    additive: 50.0,
                    reload: 0.0999,
                    burst: 5.0,
                    cooldown: 10.0,
                    distance: 4.5,
                    combos: vec![
                        Combo { cooldown: Nerf(10.0), ..combo("cannon", "Sustained beam", Nerf(1.31), Skip, Nerf(1.5), Nerf(5.0)) },
                        Combo { cooldown: Nerf(2.0), ..combo("missile", "Short-range charge beam", Buff(3.44), Skip, Nerf(3.0), Nerf(2.0)) },
                        Combo { cooldown: Nerf(2.0), ..combo("beam", "Long-range pulse beam", Buff(3.62), Skip, Buff(0.33), Nerf(12.5)) },
                    ],
                    ..weapon("beam", "Damage beam", 414, 415)
                },
                Weapon { resting: 5.0, charging: 25.0, ..weapon("salvage", "Salvage beam", 4, 24) },
                Weapon { resting: 5.0, charging: 25.0, ..weapon("astrotech", "Astrotech beam", 39, 30) },
                Weapon { resting: 10.0, charging: 50.0, ship_only: true, ..weapon("tractor", "Tractor beam", 360, 361) },
                Weapon { resting: 3.0, charging: 15.0, ..weapon("push_pulse", "Push pulse", 344, 345) },
            ],
            effects: vec![effect("em", "EM effect", 349, 350), effect("heat", "Heat effect", 351, 352), effect("kinetic", "Kinetic effect", 353, 354)],
            chambers: Vec::new(),
            draws: vec![(MISSILE_CAPACITY, 20.0, 20.0), (671, 10.0, 10.0)],
            missile_capacity_exp: 0.48,
            integrity_start: 400.0,
            integrity_touching: [-10.0, -8.5, -7.0, -4.0, -2.0, 0.5, 2.0],
        }
    }
}

/// The text of the first child element of `node` called `tag`.
fn text<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.text()).map(str::trim)
}

/// A list written as `{1, 2, 3}`.
fn id_set(text: Option<&str>) -> Vec<u16> {
    text.unwrap_or("").trim_matches(|c| c == '{' || c == '}').split(',').filter_map(|p| p.trim().parse().ok()).collect()
}

impl Rules {
    /// Reads the rules from the game's config files. `behavior` is
    /// `blockBehaviorConfig.xml` and `server_cfg` the server's `server.cfg`;
    /// without them, or where they say nothing, the game's defaults stand.
    pub fn read(catalog: &Catalog, block_config_xml: &str, block_types_properties: &str, behavior: &[&str], server_cfg: Option<&str>) -> Rules {
        let mut rules = Rules::default();
        let ids: BTreeMap<&str, u16> = block_types_properties.lines().filter_map(|l| l.split_once('=')).filter_map(|(k, v)| Some((k.trim(), v.trim().parse().ok()?))).collect();
        if let Ok(doc) = roxmltree::Document::parse(block_config_xml) {
            let mut raw: Vec<(Chamber, f64)> = Vec::new();
            for node in doc.descendants().filter(|n| n.has_tag_name("Block")) {
                let Some(id) = node.attribute("type").and_then(|key| ids.get(key).copied()) else { continue };
                if let Some(mass) = text(node, "Mass").and_then(|m| m.parse::<f32>().ok()) {
                    rules.mass.insert(id, mass);
                }
                let number = |tag: &str| text(node, tag).and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0);
                let general = text(node, "GeneralChamber").is_some_and(|t| t.eq_ignore_ascii_case("true"));
                let root = number("ChamberRoot") as u16;
                if !general && root == 0 {
                    continue;
                }
                let chamber = Chamber {
                    id,
                    name: catalog.name(id),
                    general,
                    root,
                    parent: number("ChamberParent") as u16,
                    upgrade_of_parent: false,
                    upgrades_to: number("ChamberUpgradesTo") as u16,
                    capacity: 0.0,
                    permission: number("ChamberPermission") as u8,
                    excludes: id_set(text(node, "ChamberMutuallyExclusive")),
                };
                raw.push((chamber, number("ChamberCapacity")));
            }
            let upgrade_to: BTreeMap<u16, u16> = raw.iter().map(|(c, _)| (c.id, c.upgrades_to)).collect();
            let own: BTreeMap<u16, (u16, f64)> = raw.iter().map(|(c, cost)| (c.id, (c.parent, *cost))).collect();
            for (chamber, cost) in &mut raw {
                chamber.upgrade_of_parent = chamber.parent != 0 && upgrade_to.get(&chamber.parent) == Some(&chamber.id);
                // An upgraded chamber costs all its levels together.
                let (mut total, mut at, mut steps) = (*cost, chamber.id, 0);
                while let Some(&(parent, _)) = own.get(&at) {
                    if parent == 0 || upgrade_to.get(&parent) != Some(&at) || steps > 16 {
                        break;
                    }
                    total += own.get(&parent).map_or(0.0, |p| p.1);
                    at = parent;
                    steps += 1;
                }
                chamber.capacity = total;
            }
            rules.chambers = raw.into_iter().map(|(c, _)| c).collect();
        }
        // Each in turn: a server's custom file after the game's own, as the game merges them.
        for doc in behavior.iter().filter_map(|xml| roxmltree::Document::parse(xml).ok()) {
            // The value under <Section><BasicValues>, leaving out the ones for the old power system.
            let value = |section: &str, key: &str| -> Option<f64> {
                let basic = doc.root_element().children().find(|n| n.has_tag_name(section))?.children().find(|n| n.has_tag_name("BasicValues"))?;
                basic.children().filter(|n| n.has_tag_name(key) && n.attribute("version") != Some("noreactor")).find_map(|n| n.text()?.trim().parse().ok())
            };
            let set = |slot: &mut f64, section: &str, key: &str| {
                if let Some(v) = value(section, key) {
                    *slot = v;
                }
            };
            let t = &mut rules.thrust;
            set(&mut t.mul, "Thruster", "MulTotalThrust");
            set(&mut t.pow, "Thruster", "PowTotalThrust");
            set(&mut t.linear, "Thruster", "LinearMulBonusThrust");
            set(&mut t.max_ratio, "Thruster", "MaxThrustMassRatio");
            set(&mut t.speed_add, "Thruster", "ThrustMassRatioMaxSpeedAddition");
            set(&mut t.speed_mult, "Thruster", "ThrustMassRatioMaxSpeedMultiplier");
            set(&mut t.max_accel_ratio, "Thruster", "MaxThrustToMassAcceleration");
            set(&mut t.power_in_use, "Thruster", "ReactorPowerPowerConsumptionPerBlockInUse");
            set(&mut t.rot_mult, "Thruster", "ThrustRotPercentMult");
            set(&mut t.inertia_pow, "Thruster", "InertiaPow");
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                set(&mut t.max_rot[i], "Thruster", &format!("MaxRotationalForce{axis}"));
                set(&mut t.base_rot[i], "Thruster", &format!("BaseRotationalForce{axis}"));
            }
            let r = &mut rules.reactor;
            set(&mut r.capacity_per_block, "General", "ReactorPowerCapacityMultiplier");
            if let Some(percent) = value("General", "ReactorRechargePercentPerSecond") {
                r.regen_per_block = percent * r.capacity_per_block;
            }
            set(&mut r.free_blocks, "General", "ReactorStabilizerFreeMainReactorBlocks");
            set(&mut r.chamber_share, "General", "ReactorChamberBlocksPerMainReactor");
            let s = &mut rules.shield;
            set(&mut s.capacity_per_block, "General", "ShieldLocalCapacityPerBlock");
            set(&mut s.regen_per_block, "General", "ShieldLocalRechargePerBlock");
            set(&mut s.radius_base, "General", "ShieldLocalDefaultRadius");
            set(&mut s.radius_mult, "General", "ShieldLocalRadiusExpMult");
            set(&mut s.radius_exp, "General", "ShieldLocalRadiusExp");
            set(&mut s.upkeep, "General", "ShieldUpkeepPerSecondOfTotalCapacity");
            set(&mut s.power_per_regen, "General", "ShieldLocalPowerConsumptionPerRechargePerSecondResting");
            set(&mut rules.integrity_start, "General", "CollectionIntegrityStartValue");
            for i in 0..7 {
                set(&mut rules.integrity_touching[i], "General", &format!("CollectionIntegrityBaseTouching{i}"));
            }
            for w in &mut rules.weapons {
                let section = match w.key.as_str() {
                    "cannon" => "Cannon",
                    "missile" => "Missile",
                    "beam" => "DamageBeam",
                    "salvage" => "SalvageBeam",
                    "astrotech" => "RepairBeam",
                    "tractor" => "TractorBeam",
                    "push_pulse" => "PushPulse",
                    _ => continue,
                };
                set(&mut w.resting, section, "ReactorPowerConsumptionResting");
                set(&mut w.charging, section, "ReactorPowerConsumptionCharging");
                set(&mut w.distance, section, "Distance");
                set(&mut w.additive, section, "AdditiveDamage");
                match w.key.as_str() {
                    "beam" => {
                        set(&mut w.damage, section, "DamagePerHit");
                        set(&mut w.reload, section, "TickRate");
                        set(&mut w.burst, section, "BurstTime");
                        set(&mut w.cooldown, section, "CoolDown");
                    }
                    "cannon" | "missile" => {
                        set(&mut w.damage, section, "Damage");
                        if let Some(ms) = value(section, "ReloadMs") {
                            w.reload = ms / 1000.0;
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(cfg) = server_cfg {
            let setting = |key: &str| cfg.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).and_then(|(_, v)| v.split("//").next()?.trim().parse::<f64>().ok());
            if let Some(v) = setting("THRUST_SPEED_LIMIT") {
                rules.speed_limit = v;
            }
            if let Some(v) = setting("WEAPON_RANGE_REFERENCE") {
                rules.range_reference = v;
            }
        }
        rules
    }

    pub fn mass_of(&self, ty: u16) -> f64 {
        f64::from(self.mass.get(&ty).copied().unwrap_or(0.1))
    }

    pub fn chamber(&self, id: u16) -> Option<&Chamber> {
        self.chambers.iter().find(|c| c.id == id)
    }

    pub fn is_chamber(&self, id: u16) -> bool {
        self.chamber(id).is_some()
    }

    pub fn weapon(&self, key: &str) -> Option<&Weapon> {
        self.weapons.iter().find(|w| w.key == key)
    }

    /// The first level of a chamber: the one it was upgraded from.
    pub fn chamber_base(&self, id: u16) -> u16 {
        let (mut at, mut steps) = (id, 0);
        while let Some(c) = self.chamber(at) {
            if !c.upgrade_of_parent || steps > 16 {
                break;
            }
            at = c.parent;
            steps += 1;
        }
        at
    }

    /// What thrusters push.
    pub fn thrust_of(&self, blocks: f64) -> f64 {
        if blocks <= 0.0 {
            return 0.0;
        }
        (self.thrust.mul * blocks.powf(self.thrust.pow) + self.thrust.linear * blocks).max(0.0)
    }

    /// The fastest a ship of that thrust and mass flies.
    pub fn top_speed(&self, thrust: f64, mass: f64) -> f64 {
        let ratio = if mass > 0.0 { (thrust / mass).clamp(0.0, self.thrust.max_ratio) } else { 0.0 };
        self.speed_limit * (ratio * self.thrust.speed_mult + self.thrust.speed_add)
    }

    /// The fewest thrusters that give a ship weighing `mass` without them
    /// the thrust to mass ratio asked for, or None where no number does:
    /// thrusters give less each the more there are.
    pub fn thrusters_for(&self, ratio: f64, mass: f64) -> Option<u64> {
        let each = self.mass_of(THRUSTER);
        let enough = |n: u64| self.thrust_of(n as f64) >= ratio * (mass + each * n as f64);
        let mut high = 1u64;
        while !enough(high) {
            high *= 2;
            if high > 1 << 26 {
                return None;
            }
        }
        let mut low = high / 2;
        while low + 1 < high {
            let mid = (low + high) / 2;
            if enough(mid) {
                high = mid;
            } else {
                low = mid;
            }
        }
        Some(high)
    }

    pub fn reactor_level(&self, blocks: u64) -> u64 {
        (blocks as f64 / self.reactor.blocks_per_level).floor() as u64
    }

    /// The fewest blocks a chamber needs on a reactor of that size.
    pub fn chamber_min(&self, reactor_blocks: u64) -> u64 {
        let level = self.reactor_level(reactor_blocks);
        let stands_for = if level == 0 { 1.0 } else { level as f64 * self.reactor.blocks_per_level };
        ((self.reactor.chamber_share as f32 * stands_for as f32) as u64).max(1)
    }

    /// The stabilizers a reactor needs to give all it can.
    pub fn stabilizers_for(&self, reactor_blocks: u64) -> u64 {
        (reactor_blocks as f64 - self.reactor.free_blocks).max(0.0).ceil() as u64
    }

    pub fn shield_radius(&self, rechargers: u64) -> f64 {
        self.shield.radius_base + (rechargers as f64).powf(self.shield.radius_exp) * self.shield.radius_mult
    }
}

/// A count with commas between its thousands, for telling people.
pub fn th(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_own_numbers_come_out() {
        let r = Rules::default();
        // 45 * N^0.75 - 0.1 * N
        assert!((r.thrust_of(100.0) - (45.0 * 100f64.powf(0.75) - 10.0)).abs() < 1e-6);
        assert_eq!(r.reactor_level(149), 0);
        assert_eq!(r.reactor_level(300), 2);
        assert_eq!((r.chamber_min(100), r.chamber_min(150), r.chamber_min(300), r.chamber_min(1000)), (1, 7, 15, 45));
        assert_eq!((r.stabilizers_for(10), r.stabilizers_for(11), r.stabilizers_for(1000)), (0, 1, 990));
        assert!((r.shield_radius(100) - 69.7).abs() < 0.1);
    }

    #[test]
    fn thrusters_are_found_for_a_ratio_or_said_to_be_out_of_reach() {
        let r = Rules::default();
        let n = r.thrusters_for(1.0, 1000.0).unwrap();
        assert!(r.thrust_of(n as f64) >= 1000.0 + 0.1 * n as f64);
        assert!(r.thrust_of((n - 1) as f64) < 1000.0 + 0.1 * (n - 1) as f64);
        // Thrust grows slower than the thrusters' own weight in the end.
        assert_eq!(r.thrusters_for(5.0, 1e9), None);
    }

    #[test]
    fn a_second_weapon_changes_the_numbers_as_the_game_does() {
        // Rapid fire at full ratio: a tenth of the reload.
        assert!((Modify::Nerf(10.0).of(1.0, 1.0, 1.0, false) - 0.1).abs() < 1e-9);
        // Half ratio lies between.
        assert!((Modify::Nerf(10.0).of(1.0, 1.0, 0.5, false) - 0.55).abs() < 1e-9);
        assert!((Modify::Buff(2.0).of(1.0, 1.0, 1.0, false) - 3.0).abs() < 1e-9);
        assert!((Modify::Skip.of(15.5, 20.0, 1.0, true) - 310.0).abs() < 1e-9);
    }
}
