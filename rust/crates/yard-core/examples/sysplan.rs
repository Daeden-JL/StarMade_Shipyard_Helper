//! Works a design's systems out and lays a set of systems into it, to try
//! the generator on real ships.
//!
//!     cargo run -p yard-core --release --example sysplan -- <config dir> <design.sment> [fill share]

use std::time::Instant;

use yard_core::catalog::Catalog;
use yard_core::sysgen::{plan, Align, Options, Request, Want};
use yard_core::sysrules::Rules;
use yard_core::sysstats::stats;
use yard_core::Blueprint;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cfg = std::path::Path::new(&a[0]);
    let read = |name: &str| std::fs::read_to_string(cfg.join(name)).ok();
    let (xml, props) = (read("BlockConfig.xml").expect("BlockConfig.xml"), read("BlockTypes.properties").expect("BlockTypes.properties"));
    let catalog = Catalog::parse(&xml, &props).expect("catalog");
    let rules = Rules::read(&catalog, &xml, &props, &read("blockBehaviorConfig.xml").iter().map(String::as_str).collect::<Vec<_>>(), std::fs::read_to_string(cfg.join("../../server.cfg")).ok().as_deref());
    println!("rules: {} masses, {} chambers, speed limit {}, thrust {:?}", rules.mass.len(), rules.chambers.len(), rules.speed_limit, rules.thrust);
    println!("reactor {:?}\nshield {:?}", rules.reactor, rules.shield);
    for w in &rules.weapons {
        println!("  {} {}/{} power {}/{} damage {} reload {} range {}", w.key, w.computer, w.module, w.resting, w.charging, w.damage, w.reload, w.distance);
    }
    let bp = Blueprint::from_sment(&std::fs::read(&a[1]).expect("design")).expect("blueprint");
    let entities = bp.entities();
    let parts: Vec<&yard_core::Entity> = entities.iter().map(|(_, e)| &e.entity).collect();
    let t = Instant::now();
    let s = stats(&parts, false, &rules);
    println!("stats in {:?}: {} blocks, mass {:.0}, thrusters {} thrust {:.0} speed {:.1}, reactor {} stab {} regen {:.0}, draw {:.0}/{:.0}, shields {:.0}+{:.1}/s, {} weapons, turn {:?}", t.elapsed(), s.blocks, s.mass, s.thrusters, s.thrust, s.top_speed, s.reactor, s.stabilizers, s.regen, s.resting, s.charging, s.shield_capacity, s.shield_regen, s.weapons.len(), s.turn);
    s.warnings.iter().for_each(|w| println!("  ! {w}"));
    let speed = rules.thrusters_for(2.0, s.mass);
    let top = rules.chambers.iter().filter(|c| !c.general && c.name.contains("Top Speed")).map(|c| c.id).max();
    let requests = [
        Request { want: Want::Thrusters { blocks: speed.unwrap_or(1000).min(20_000) }, align: Align::Auto },
        Request { want: Want::Reactor { blocks: 2000, stabilizers: None, chambers: top.into_iter().collect(), chamber_extra: 0 }, align: Align::Auto },
        Request { want: Want::Shields { rechargers: 400, capacitors: 1500 }, align: Align::Auto },
        Request { want: Want::Weapon { key: "cannon".into(), blocks: 600, outputs: 2, second: Some(("beam".into(), 1.0)), effect: Some(("kinetic".into(), 0.5)) }, align: Align::Auto },
    ];
    let options = Options { fill: a.get(2).and_then(|f| f.parse().ok()), ..Options::default() };
    let t = Instant::now();
    let made = plan(parts[0], &rules, &|ty| catalog.name(ty), &requests, &options);
    println!("plan in {:?}: hull {}, free {}, scale {:.2}, {} blocks", t.elapsed(), made.hull, made.free, made.scale, made.blocks());
    for p in &made.pieces {
        println!("  {} ({}): {} of {}", p.label, p.ty, p.cells.len(), p.wanted);
    }
    made.warnings.iter().for_each(|w| println!("  ! {w}"));
    let mut after = parts[0].clone();
    let kind = yard_core::links::Kind::Ship;
    let _ = kind;
    yard_core::edit::apply_within(&mut after, &made.ops(), &yard_core::links::Rules::unchecked(), u64::MAX).expect("applies");
    let mut all: Vec<&yard_core::Entity> = vec![&after];
    all.extend(parts.iter().skip(1));
    let s = stats(&all, false, &rules);
    println!("after: mass {:.0}, thrust {:.0} ratio {:.2} speed {:.1} accel {:.1}, reactor {} level {} stab {:.0}% regen {:.0}, draw {:.0}/{:.0}, shields {:.0}+{:.1}/s", s.mass, s.thrust, s.ratio, s.top_speed, s.acceleration, s.reactor, s.level, s.stabilization * 100.0, s.regen, s.resting, s.charging, s.shield_capacity, s.shield_regen);
    for c in &s.chambers {
        println!("  chamber {} {}: {} blocks attached {} large enough {}", c.id, catalog.name(c.id), c.blocks, c.attached, c.large_enough);
    }
    for w in &s.weapons {
        println!("  weapon {} {:?}: {} blocks {} outputs, damage {:.0} reload {:.2}s dps {:.0} range {:.0}, power {:.0}/{:.0}, second {:?} effect {:?}", w.name, w.combined, w.blocks, w.outputs, w.damage, w.reload, w.dps, w.range, w.resting, w.charging, w.second, w.effect);
    }
    s.warnings.iter().for_each(|w| println!("  ! {w}"));
}
