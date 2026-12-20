//! The System generator's panel, and the bar of running stats under the view.

use crate::thousands;
use crate::work::{self, Ctx, FadeMode, SysItem, SysResult};
use leptos::prelude::*;
use std::sync::Arc;
use yard_core::sysgen::{self, Align, Want};
use yard_core::sysrules::Rules;
use yard_core::sysstats::{self, Stats};

/// A number short enough for a bar: 12,345 then 1.23M.
pub fn amount(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.2}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if a >= 100.0 || a == a.trunc() {
        let whole = thousands(a.round() as u64);
        if v < 0.0 { format!("-{whole}") } else { whole }
    } else {
        format!("{v:.1}")
    }
}

fn number(value: u64, min: u64, max: u64, title: &'static str, set: impl Fn(u64) + 'static) -> impl IntoView {
    view! {
        <input type="number" min=min.to_string() max=max.to_string() title=title prop:value=value.to_string()
               on:change=move |ev| {
                   if let Ok(n) = event_target_value(&ev).trim().parse::<u64>() {
                       set(n.clamp(min, max));
                   }
               }/>
    }
}

const MOST: u64 = 2_000_000;

/// One system asked for: its numbers, and what they come to.
fn item_view(ctx: Ctx, item: SysItem, rules: Arc<Rules>, result: Option<SysResult>, station: bool) -> AnyView {
    let id = item.id;
    let after: Option<Stats> = result.as_ref().and_then(|r| r.after.clone());
    let title = match &item.request.want {
        Want::Thrusters { .. } => "Thrusters".to_string(),
        Want::Reactor { .. } => "Reactor".to_string(),
        Want::Shields { .. } => "Shields".to_string(),
        Want::Weapon { key, .. } => rules.weapon(key).map_or(key.clone(), |w| w.name.clone()),
        Want::Blocks { ty, .. } => ctx.block_name(*ty),
    };
    let align = item.request.align;
    // With the space fitted, the numbers told are those of the sizes built.
    let scale = result.as_ref().map_or(1.0, |r| r.scale).max(1.0);
    let sized = move |n: u64| (n as f64 * scale).round() as u64;
    let fitted = if scale > 1.0 { "At the fitted size: " } else { "" };
    let body: AnyView = match item.request.want.clone() {
        Want::Thrusters { blocks } => {
            let ratio = RwSignal::new(1.0f64);
            let most = rules.thrust.max_ratio;
            let told = after.as_ref().filter(|s| !s.station).map(|s| {
                format!(
                    "With these: top speed {} m/s, acceleration {:.1} m/s², thrust {} for a mass of {} (ratio {:.2}). Turning force {:.2} pitch, {:.2} yaw, {:.2} roll: that follows the ship's mass and shape, not the thrusters. In use they draw {} power a second.",
                    amount(s.top_speed), s.acceleration, amount(s.thrust), amount(s.mass), s.ratio, s.turn[0], s.turn[1], s.turn[2], amount(s.thrusters as f64 * rules.thrust.power_in_use)
                )
            });
            view! {
                <label>"Blocks" {number(blocks, 1, MOST, "How many thruster blocks", move |n| ctx.sys_edit(id, move |r| r.want = Want::Thrusters { blocks: n }))}</label>
                <div class="row sized">
                    <label title="Thrust divided by mass. 0 is the server's speed limit and no more; the top speed grows with it up to the game's cap.">
                        {format!("Or a thrust to mass ratio (up to {most})")}
                        <input type="number" min="0.05" max=most.to_string() step="0.05" prop:value=move || ratio.get().to_string()
                               on:change=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<f64>() { ratio.set(v.clamp(0.05, most)); } }/>
                    </label>
                    <button on:click=move |_| match ctx.thrusters_for(ratio.get_untracked()) {
                        Some(n) => ctx.sys_edit(id, move |r| r.want = Want::Thrusters { blocks: n.min(MOST) }),
                        None => ctx.say("No number of thrusters gives a ship this heavy that ratio: each thruster adds less thrust the more there are."),
                    }>"Size for it"</button>
                </div>
                {told.map(|t| view! { <p class="told">{t}</p> })}
                {station.then(|| view! { <p class="alert">"A station does not move: thrusters do nothing on it."</p> })}
            }
            .into_any()
        }
        Want::Reactor { blocks, stabilizers, chambers, chamber_extra } => {
            let tree = sysgen::chamber_tree(&rules, &chambers, station);
            let needed = rules.stabilizers_for(blocks);
            let fewest = rules.chamber_min(blocks);
            let picks = chambers.clone();
            let edit = move |change: Box<dyn FnOnce(&mut u64, &mut Option<u64>, &mut Vec<u16>, &mut u64)>| {
                ctx.sys_edit(id, move |r| {
                    if let Want::Reactor { blocks, stabilizers, chambers, chamber_extra } = &mut r.want {
                        change(blocks, stabilizers, chambers, chamber_extra);
                    }
                })
            };
            // The chambers on offer: every purpose a chamber can have here, by family.
            let mut offered: Vec<(String, u16, String)> = rules
                .chambers
                .iter()
                .filter(|c| !c.general && !picks.contains(&c.id) && (c.permission == 0 || c.permission & if station { 2 } else { 1 } != 0))
                .map(|c| (rules.chamber(c.root).map_or(String::new(), |g| g.name.clone()), c.id, format!("{} ({:.0}%)", c.name, c.capacity * 100.0)))
                .collect();
            offered.sort();
            let listed: Vec<AnyView> = tree
                .nodes
                .iter()
                .map(|&(chamber, _)| {
                    let name = rules.chamber(chamber).map_or(String::new(), |c| format!("{} ({:.0}%)", c.name, c.capacity * 100.0));
                    let asked = picks.contains(&chamber);
                    view! {
                        <div class="chamber">
                            <span>{name}</span>
                            {if asked {
                                view! { <button class="x" title="Leave this chamber out" on:click=move |_| edit(Box::new(move |_, _, c, _| c.retain(|x| *x != chamber)))>"×"</button> }.into_any()
                            } else {
                                view! { <small title="A chamber picked above hangs from this one, so it is built too">"needed"</small> }.into_any()
                            }}
                        </div>
                    }
                    .into_any()
                })
                .collect();
            let told = after.as_ref().map(|s| {
                format!(
                    "With this: the reactor makes {} power a second ({:.0}% stabilized, level {}); the design's systems draw {} at rest and {} with everything in use.",
                    amount(s.regen), s.stabilization * 100.0, s.level, amount(s.resting), amount(s.charging)
                )
            });
            let capacity = tree.capacity;
            let over = capacity > 1.009;
            view! {
                <label>"Reactor blocks" {number(blocks, 1, MOST, "How many reactor blocks: each gives power when it is stabilized", move |n| edit(Box::new(move |b, _, _, _| *b = n)))}</label>
                <label class="check" title="One stabilizer for each reactor block past the first ten, which need none. How far they are from the reactor does not count in this game version.">
                    <input type="checkbox" prop:checked=stabilizers.is_none()
                           on:change=move |ev| { let auto = event_target_checked(&ev); edit(Box::new(move |_, s, _, _| *s = if auto { None } else { Some(needed) })) }/>
                    {format!("As many stabilizers as it needs ({})", thousands(needed))}
                </label>
                {stabilizers.map(|n| view! {
                    <label>"Stabilizers" {number(n, 0, MOST, "How many stabilizer blocks", move |n| edit(Box::new(move |_, s, _, _| *s = Some(n))))}</label>
                })}
                <h3>"Chambers"</h3>
                {listed}
                <select on:change=move |ev| {
                    if let Ok(chamber) = event_target_value(&ev).parse::<u16>() {
                        edit(Box::new(move |_, _, c, _| c.push(chamber)));
                    }
                }>
                    <option value="">"Add a chamber..."</option>
                    {offered.into_iter().map(|(family, chamber, name)| view! { <option value=chamber.to_string()>{format!("{family}: {name}")}</option> }).collect_view()}
                </select>
                <p class="told" class:alert=over>
                    {format!("Chamber capacity used: {:.0}% of 100%. Each chamber needs at least {} block{} on a reactor this size, joined to it by a conduit.", capacity * 100.0, fewest, if fewest == 1 { "" } else { "s" })}
                </p>
                <label title="Blocks added to each chamber over the fewest it needs: room to lose some, and to grow the reactor a little without rebuilding the chambers">
                    "Extra blocks for each chamber" {number(chamber_extra, 0, 100_000, "", move |n| edit(Box::new(move |_, _, _, e| *e = n)))}
                </label>
                {told.map(|t| view! { <p class="told">{t}</p> })}
            }
            .into_any()
        }
        Want::Shields { rechargers, capacitors } => {
            let s = &rules.shield;
            let (capacity, regen) = (sized(capacitors) as f64 * s.capacity_per_block, sized(rechargers) as f64 * s.regen_per_block);
            let upkeep = capacity * s.upkeep;
            let starved = capacitors > 0 && upkeep >= regen;
            let told = format!(
                "{fitted}capacity {}, recharge {} a second ({} less {} upkeep), reaching {:.0} blocks from the rechargers' middle. Draws {} power a second.",
                amount(capacity), amount(regen - upkeep), amount(regen), amount(upkeep), rules.shield_radius(sized(rechargers)), amount(regen * s.power_per_regen)
            );
            view! {
                <label>"Rechargers" {number(rechargers, 1, MOST, "Each recharges the shield and widens it", move |n| ctx.sys_edit(id, move |r| r.want = Want::Shields { rechargers: n, capacitors }))}</label>
                <label>"Capacitors" {number(capacitors, 0, MOST, "Each adds capacity, and costs a little recharge as upkeep", move |n| ctx.sys_edit(id, move |r| r.want = Want::Shields { rechargers, capacitors: n }))}</label>
                <p class="told" class:alert=starved>{told}</p>
            }
            .into_any()
        }
        Want::Weapon { key, blocks, outputs, second, effect } => {
            let combines = rules.weapon(&key).is_some_and(|w| w.combines);
            let edit = move |change: Box<dyn FnOnce(&mut u64, &mut u32, &mut Option<(String, f64)>, &mut Option<(String, f64)>)>| {
                ctx.sys_edit(id, move |r| {
                    if let Want::Weapon { blocks, outputs, second, effect, .. } = &mut r.want {
                        change(blocks, outputs, second, effect);
                    }
                })
            };
            let built = sized(blocks);
            let groups = u64::from(outputs.max(1)).min(built.max(1));
            let sizes: Vec<u64> = (0..groups).map(|g| built / groups + u64::from(g < built % groups)).collect();
            let share = |s: &Option<(String, f64)>| s.as_ref().map_or(0, |(_, ratio)| (built as f64 * ratio.clamp(0.0, 1.0)).round() as u64);
            let n = sysstats::weapon_numbers(&rules, &key, &sizes, second.as_ref().map(|(k, _)| (k.as_str(), share(&second))), share(&effect));
            let mut told = fitted.to_string();
            if let Some(name) = &n.combined {
                told.push_str(&format!("{name}. "));
            }
            if n.damage > 0.0 {
                told.push_str(&if n.burst > 0.0 {
                    format!("{} damage a second while firing ({} a tick), in bursts of {:.1} s with {:.1} s between; ", amount(n.dps), amount(n.damage), n.burst, n.cooldown)
                } else {
                    format!("{} damage a volley from {} output{}, every {:.2} s ({} a second); ", amount(n.damage), n.outputs, if n.outputs == 1 { "" } else { "s" }, n.reload, amount(n.dps))
                });
            }
            if n.range > 0.0 {
                told.push_str(&format!("range {} m; ", amount(n.range)));
            }
            told.push_str(&format!("draws {} power a second at rest, {} while charging.", amount(n.resting), amount(n.charging)));
            let with_ratio = |which: &'static str, now: Option<(String, f64)>, options: Vec<(String, String)>, second: bool| {
                let picked = now.as_ref().map(|(k, _)| k.clone()).unwrap_or_default();
                let percent = now.as_ref().map_or(100, |(_, r)| (r * 100.0).round() as u64);
                view! {
                    <label>
                        {which}
                        <select on:change=move |ev| {
                            let key = event_target_value(&ev);
                            let ratio = percent as f64 / 100.0;
                            edit(Box::new(move |_, _, s, e| *(if second { s } else { e }) = (!key.is_empty()).then_some((key, ratio))));
                        }>
                            <option value="" selected=picked.is_empty()>"None"</option>
                            {options.into_iter().map(|(k, name)| { let on = k == picked; view! { <option value=k selected=on>{name}</option> } }).collect_view()}
                        </select>
                    </label>
                    {now.map(|(key, _)| view! {
                        <label title="Its blocks as a share of the weapon's own: at 100% it counts in full, and more is wasted">
                            {format!("{which}: % of the weapon's size")}
                            {number(percent, 1, 100, "", move |p| { let key = key.clone(); edit(Box::new(move |_, _, s, e| *(if second { s } else { e }) = Some((key, p as f64 / 100.0)))) })}
                        </label>
                    })}
                }
            };
            let seconds: Vec<(String, String)> = rules.weapons.iter().filter(|w| w.combines).map(|w| (w.key.clone(), rules.weapon(&key).and_then(|m| m.combos.iter().find(|c| c.with == w.key)).map_or(w.name.clone(), |c| format!("{} ({})", w.name, c.name)))).collect();
            let effects: Vec<(String, String)> = rules.effects.iter().map(|e| (e.key.clone(), e.name.clone())).collect();
            view! {
                <label>"Blocks" {number(blocks, 1, MOST, "How many modules the weapon has", move |n| edit(Box::new(move |b, _, _, _| *b = n)))}</label>
                <label title="The modules are laid out in this many groups that do not touch: each fires on its own">
                    "Outputs" {number(u64::from(outputs), 1, 64, "", move |n| edit(Box::new(move |_, o, _, _| *o = n as u32)))}
                </label>
                {combines.then(|| view! {
                    {with_ratio("Second weapon", second.clone(), seconds, true)}
                    {with_ratio("Effect", effect.clone(), effects, false)}
                })}
                <p class="told">{told}</p>
            }
            .into_any()
        }
        Want::Blocks { ty, blocks, computer } => {
            let told = computer.map(|c| format!("With a {} linked to them.", ctx.block_name(c).to_lowercase()));
            view! {
                <label>"Blocks" {number(blocks, 1, MOST, "How many blocks", move |n| ctx.sys_edit(id, move |r| r.want = Want::Blocks { ty, blocks: n, computer }))}</label>
                {told.map(|t| view! { <p class="told">{t}</p> })}
            }
            .into_any()
        }
    };
    // What the plan made of this system.
    let pieces: Vec<AnyView> = result
        .iter()
        .flat_map(|r| r.pieces.iter().filter(|p| p.item == id))
        .map(|p| {
            let short = p.placed < p.wanted;
            let colour = format!("background: rgb({}, {}, {})", p.colour[0], p.colour[1], p.colour[2]);
            view! {
                <div class="sys-piece" class:alert=short>
                    <i style=colour></i>
                    <span>{p.label.clone()}</span>
                    <b>{if short { format!("{} of {}", thousands(p.placed), thousands(p.wanted)) } else { thousands(p.placed) }}</b>
                </div>
            }
            .into_any()
        })
        .collect();
    view! {
        <div class="system">
            <h3>
                <span>{title}</span>
                <button class="x" title="Take this system off the list" on:click=move |_| ctx.sys_remove(id)>"×"</button>
            </h3>
            {body}
            <label title="Which side of the free space the system is packed against. Automatic puts thrusters at the back, weapons at the front and the rest round the middle.">
                "Alignment"
                <select on:change=move |ev| {
                    if let Some(a) = event_target_value(&ev).parse::<usize>().ok().and_then(|i| Align::ALL.get(i).copied()) {
                        ctx.sys_edit(id, move |r| r.align = a);
                    }
                }>
                    {Align::ALL.iter().enumerate().map(|(i, a)| view! { <option value=i.to_string() selected=*a == align>{a.label()}</option> }).collect_view()}
                </select>
            </label>
            {pieces}
        </div>
    }
    .into_any()
}

#[component]
pub fn SystemsPanel(ctx: Ctx) -> impl IntoView {
    let adding = RwSignal::new("thrusters".to_string());
    let add = move |_| {
        let Some(rules) = ctx.sys_rules.get_untracked() else { return };
        let what = adding.get_untracked();
        let want = match what.as_str() {
            "thrusters" => Want::Thrusters { blocks: ctx.thrusters_for(1.0).unwrap_or(100).min(MOST) },
            "reactor" => Want::Reactor { blocks: 100, stabilizers: None, chambers: Vec::new(), chamber_extra: 0 },
            "shields" => Want::Shields { rechargers: 20, capacitors: 80 },
            "other" => {
                let ty = ctx.block_id.get_untracked();
                if ty == 0 || ty == yard_core::edit::CORE_TYPE {
                    return ctx.say("Choose the block the system is made of in the block list on the left first, then add it here.");
                }
                Want::Blocks { ty, blocks: 20, computer: ctx.controller_of(ty) }
            }
            key if rules.weapon(key).is_some() => Want::Weapon { key: key.to_string(), blocks: 50, outputs: 1, second: None, effect: None },
            _ => return,
        };
        ctx.sys_add(want);
    };
    let station = move || ctx.stats.with(|s| s.as_ref().is_some_and(|s| s.station));
    view! {
        <h2>"System generator"</h2>
        <Show when=move || ctx.sys_rules.get().is_none()>
            <p class="empty">"The game's numbers for systems have not arrived from the server."</p>
        </Show>
        <Show when=move || ctx.entity_path.get() == work::WHOLE>
            <p class="empty">"Systems are laid out in one entity: choose the ship, the station or a docked entity in the list on the left."</p>
        </Show>
        <p class="empty">
            {move || match ctx.sys_result.get() {
                Some(r) if r.hull => format!("Inside the hull there are {} empty cells; the systems below take {} ({:.0}%).", thousands(r.free), thousands(r.blocks), 100.0 * r.blocks as f64 / r.free.max(1) as f64),
                Some(r) => format!("This entity has no closed hull, so the systems are built onto what is there: {} blocks.", thousands(r.blocks)),
                None => "Add the systems you want. They are laid out in the space the hull encloses, each as one group of blocks that touch, with computers linked; the view shows them in colour before anything is built.".to_string(),
            }}
        </p>
        <div class="row">
            <select on:change=move |ev| adding.set(event_target_value(&ev))>
                <option value="thrusters">"Thrusters"</option>
                <option value="reactor">"Reactor, stabilizers and chambers"</option>
                <option value="shields">"Shields"</option>
                {move || ctx.sys_rules.get().map(|rules| rules.weapons.iter().map(|w| view! { <option value=w.key.clone()>{w.name.clone()}</option> }).collect_view())}
                <option value="other">"Other: the block chosen on the left"</option>
            </select>
            <button on:click=add>"Add"</button>
        </div>
        {move || {
            let rules = ctx.sys_rules.get()?;
            let result = ctx.sys_result.get();
            let station = station();
            Some(ctx.sys.get().items.into_iter().map(|item| item_view(ctx, item, rules.clone(), result.clone(), station)).collect_view())
        }}
        <Show when=move || !ctx.sys.get().items.is_empty()>
            <h3>"Size"</h3>
            <label class="check" title="Grows every system on the list alike until together they fill the share of the hull's free space chosen below. They are never made smaller than the numbers above.">
                <input type="checkbox" prop:checked=move || ctx.sys.get().fill.is_some()
                       on:change=move |ev| { let on = event_target_checked(&ev); ctx.sys_set(move |c| c.fill = on.then_some(60)); }/>
                "Fit the space (otherwise the sizes above)"
            </label>
            {move || ctx.sys.get().fill.map(|share| view! {
                <label>
                    {format!("Fill {share}% of the free space")}
                    <input type="range" min="5" max="100" step="5" prop:value=share.to_string()
                           on:change=move |ev| { if let Ok(p) = event_target_value(&ev).parse::<u32>() { ctx.sys_set(move |c| c.fill = Some(p)); } }/>
                </label>
            })}
            {move || ctx.sys_result.get().filter(|r| r.scale > 1.0).map(|r| view! { <p class="told">{format!("Every system is {:.2} times the size asked for.", r.scale)}</p> })}
            <label class="check" title="Takes this entity's blocks of the systems on the list out first (every thruster for a thruster system, and so on), and builds in the room they leave as well. Without it the new blocks are added to what is there.">
                <input type="checkbox" prop:checked=move || ctx.sys.get().replace
                       on:change=move |ev| { let on = event_target_checked(&ev); ctx.sys_set(move |c| c.replace = on); }/>
                {move || match ctx.sys_result.get().map(|r| r.removed).filter(|n| *n > 0) {
                    Some(n) => format!("Replace the blocks of these systems that are there ({})", thousands(n as u64)),
                    None => "Replace the blocks of these systems that are there".to_string(),
                }}
            </label>
            {move || ctx.sys_result.get().map(|r| r.warnings.into_iter().map(|w| view! { <p class="alert">{w}</p> }).collect_view())}
            {move || ctx.sys_result.get().and_then(|r| r.after).map(|s| s.warnings.into_iter().map(|w| view! { <p class="alert soft">{w}</p> }).collect_view())}
            <div class="row">
                <button disabled=move || ctx.sys_result.get().is_none_or(|r| r.blocks == 0) on:click=move |_| ctx.sys_build()>"Build the systems"</button>
                <button on:click=move |_| ctx.sys_clear()>"Clear the list"</button>
            </div>
        </Show>
        <h3>"See inside"</h3>
        <label>
            "Fade out"
            <select on:change=move |ev| {
                let mode = match event_target_value(&ev).as_str() { "hull" => FadeMode::Hull, "rest" => FadeMode::ButSystems, _ => FadeMode::Off };
                ctx.set_fade(mode, ctx.fade_see_through.get_untracked());
            }>
                <option value="off" selected=move || ctx.fade_mode.get() == FadeMode::Off>"Nothing"</option>
                <option value="hull" selected=move || ctx.fade_mode.get() == FadeMode::Hull>"The hull blocks"</option>
                <option value="rest" selected=move || ctx.fade_mode.get() == FadeMode::ButSystems>"Everything but these systems"</option>
            </select>
        </label>
        <Show when=move || ctx.fade_mode.get() != FadeMode::Off>
            <label>
                {move || format!("How see-through: {}%", ctx.fade_see_through.get())}
                <input type="range" min="0" max="100" step="5" prop:value=move || ctx.fade_see_through.get().to_string()
                       on:input=move |ev| { if let Ok(p) = event_target_value(&ev).parse::<u32>() { ctx.set_fade(ctx.fade_mode.get_untracked(), p); } }/>
            </label>
        </Show>
        <p class="empty">
            {move || format!("The numbers are worked out as the game does, from {}. Chamber effects are not counted in them.",
                ctx.sys_rules.get().map(|r| r.source.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "the game's defaults".to_string()))}
        </p>
    }
}

/// The open design's numbers, under the view.
#[component]
pub fn StatsBar(ctx: Ctx) -> impl IntoView {
    let open = RwSignal::new(false);
    view! {
        <Show when=move || ctx.current.get().is_some() && (ctx.stats.get().is_some() || ctx.stats_skipped.get())>
            <div class="statbar" class:open=move || open.get()>
                {move || match ctx.stats.get() {
                    None => view! {
                        <span>"A large design: its numbers are worked out when asked."</span>
                        <button on:click=move |_| ctx.refresh_stats(true)>"Work them out"</button>
                    }.into_any(),
                    Some(s) => {
                        let warned = s.warnings.len();
                        let power_short = s.charging > s.regen;
                        let speed = (!s.station).then(|| view! {
                            <span title=format!("Thrust {} from {} thrusters, mass {}: ratio {:.2}. Acceleration {:.1} m/s². Turning force {:.2} pitch, {:.2} yaw, {:.2} roll.", amount(s.thrust), thousands(s.thrusters), amount(s.mass), s.ratio, s.acceleration, s.turn[0], s.turn[1], s.turn[2])>
                                "Speed " <b>{format!("{} m/s", amount(s.top_speed))}</b>
                                <small>{format!(" accel {:.1} · turn {:.2}", s.acceleration, s.turn[1])}</small>
                            </span>
                        });
                        view! {
                            <span title="The design's mass, with everything docked to it">"Mass " <b>{amount(s.mass)}</b></span>
                            {speed}
                            <span class:short=power_short title=format!("The reactor ({} blocks, {:.0}% stabilized) makes {} power a second. The systems draw {} at rest and {} with everything in use.", thousands(s.reactor), s.stabilization * 100.0, amount(s.regen), amount(s.resting), amount(s.charging))>
                                "Power " <b>{amount(s.regen)}</b>
                                <small>{format!(" use {} to {}", amount(s.resting), amount(s.charging))}</small>
                            </span>
                            <span title=format!("Shield capacity {}, recharging {} a second after upkeep, in {} shield{}.", amount(s.shield_capacity), amount(s.shield_regen), s.shields.len(), if s.shields.len() == 1 { "" } else { "s" })>
                                "Shields " <b>{amount(s.shield_capacity)}</b>
                                <small>{format!(" +{}/s", amount(s.shield_regen))}</small>
                            </span>
                            <span title="Weapons and tools: computers with modules linked to them">"Weapons " <b>{s.weapons.len()}</b></span>
                            {(warned > 0).then(|| view! { <span class="short" title=s.warnings.join("\n")>{format!("⚠ {warned}")}</span> })}
                            <button class="more" title="Show what draws the power, each weapon, and anything amiss" on:click=move |_| open.update(|o| *o = !*o)>{move || if open.get() { "Less" } else { "More" }}</button>
                            <Show when=move || open.get()>
                                {
                                    let s = s.clone();
                                    view! {
                                        <div class="detail">
                                            {s.warnings.iter().map(|w| view! { <p class="alert">{w.clone()}</p> }).collect_view()}
                                            {(!s.draws.is_empty()).then(|| view! {
                                                <table>
                                                    <tr><th>"Draws power"</th><th>"Blocks"</th><th>"At rest"</th><th>"In use"</th></tr>
                                                    {s.draws.iter().map(|(name, blocks, resting, charging)| view! { <tr><td>{name.clone()}</td><td>{thousands(*blocks)}</td><td>{amount(*resting)}</td><td>{amount(*charging)}</td></tr> }).collect_view()}
                                                </table>
                                            })}
                                            {(!s.weapons.is_empty()).then(|| view! {
                                                <table>
                                                    <tr><th>"Weapon"</th><th>"Blocks"</th><th>"Outputs"</th><th>"Damage"</th><th>"Every"</th><th>"A second"</th><th>"Range"</th></tr>
                                                    {s.weapons.iter().map(|w| {
                                                        let name = match (&w.combined, &w.effect) {
                                                            (Some(c), Some(e)) => format!("{} ({c}, {})", w.name, e.0),
                                                            (Some(c), None) => format!("{} ({c})", w.name),
                                                            (None, Some(e)) => format!("{} ({})", w.name, e.0),
                                                            (None, None) => w.name.clone(),
                                                        };
                                                        view! { <tr><td>{name}</td><td>{thousands(w.blocks)}</td><td>{w.outputs}</td><td>{amount(w.damage)}</td><td>{format!("{:.2} s", w.reload)}</td><td>{amount(w.dps)}</td><td>{format!("{} m", amount(w.range))}</td></tr> }
                                                    }).collect_view()}
                                                </table>
                                            })}
                                            {(!s.chambers.is_empty()).then(|| view! {
                                                <p>{format!("Chambers: {} ({:.0}% of the capacity). ", s.chambers.len(), s.chamber_capacity * 100.0)}
                                                   {s.chambers.iter().filter(|c| !c.attached || !c.large_enough).map(|c| format!("{} is {}. ", ctx.block_name(c.id), if !c.attached { "not joined to the reactor by a conduit" } else { "too small for this reactor" })).collect::<String>()}</p>
                                            })}
                                            <p class="empty">"Chamber effects are not counted in these numbers."</p>
                                        </div>
                                    }
                                }
                            </Show>
                        }.into_any()
                    }
                }}
            </div>
        </Show>
    }
}
