//! The System generator tool and the running stats: what the player asks
//! for, the plan that comes of it, and the design's numbers as the game
//! would work them out.

use super::*;
use std::collections::HashSet;
use std::sync::Arc;
use yard_core::sysgen::{self, Align, Request, Want};
use yard_core::sysrules::{self, Rules};
use yard_core::sysstats::{self, Stats};

/// Designs larger than this are worked out when asked, not after every edit.
const STATS_UNASKED: u64 = 1_500_000;
/// More boxes than this and a planned system is drawn without its edges.
const EDGES_UP_TO: usize = 1500;

#[derive(Clone, PartialEq)]
pub struct SysItem {
    pub id: u32,
    pub request: Request,
}

/// What the player has asked the generator for.
#[derive(Clone, PartialEq, Default)]
pub struct SysChoice {
    pub items: Vec<SysItem>,
    /// Fit the space: the share of it to fill, in percent. None builds the sizes asked for.
    pub fill: Option<u32>,
    /// Take the entity's blocks of these systems out first.
    pub replace: bool,
    next: u32,
}

/// One lump of the plan, for the panel.
#[derive(Clone, PartialEq)]
pub struct SysPiece {
    pub item: u32,
    pub label: String,
    pub placed: u64,
    pub wanted: u64,
    pub colour: [u8; 3],
}

/// What the plan comes to.
#[derive(Clone, PartialEq, Default)]
pub struct SysResult {
    pub pieces: Vec<SysPiece>,
    pub warnings: Vec<String>,
    pub free: u64,
    pub hull: bool,
    pub scale: f64,
    pub blocks: u64,
    pub removed: usize,
    /// The design's numbers with the plan built.
    pub after: Option<Stats>,
}

/// What is faded out so the systems show.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum FadeMode {
    #[default]
    Off,
    /// Armour, in every shape.
    Hull,
    /// Everything but the blocks of the systems being laid out.
    ButSystems,
}

/// A box of a planned system: its corners, colour, and whether its edges are drawn.
pub(super) type MarkBox = (Pos, Pos, [u8; 3], bool);

/// The colour a planned block type is drawn in.
fn colour_of(rules: &Rules, ty: u16) -> [u8; 3] {
    match ty {
        sysrules::REACTOR => [255, 190, 60],
        sysrules::STABILIZER => [90, 200, 255],
        sysrules::CONDUIT => [255, 255, 255],
        sysrules::THRUSTER => [255, 120, 50],
        sysrules::SHIELD_RECHARGER => [70, 140, 255],
        sysrules::SHIELD_CAPACITOR => [60, 220, 200],
        _ if rules.is_chamber(ty) => [200, 120, 255],
        _ if rules.weapons.iter().any(|w| w.computer == ty) || rules.effects.iter().any(|e| e.computer == ty) => [255, 255, 120],
        _ if rules.effects.iter().any(|e| e.module == ty) => [255, 90, 220],
        _ if rules.weapons.iter().any(|w| w.module == ty) => [255, 70, 70],
        _ => [150, 255, 120],
    }
}

impl Ctx {
    /// Fetches the numbers the game works systems out with.
    pub fn load_sys_rules(self) {
        spawn_local(async move {
            if let Ok(rules) = api::system_rules().await {
                self.sys_rules.set(Some(Arc::new(rules)));
                self.touch_stats();
            }
        });
    }

    /// The design changed: its numbers are worked out again once it has been still for a moment.
    pub fn touch_stats(self) {
        const STILL_FOR: std::time::Duration = std::time::Duration::from_millis(500);
        let turn = self.stats_turn.get_value().wrapping_add(1);
        self.stats_turn.set_value(turn);
        set_timeout(
            move || {
                if self.stats_turn.get_value() == turn {
                    self.refresh_stats(false);
                    if self.tool.get_untracked() == Tool::Systems {
                        self.sys_changed();
                    }
                }
            },
            STILL_FOR,
        );
    }

    /// Works the design's numbers out; a very large design only when `asked`.
    pub fn refresh_stats(self, asked: bool) {
        let Some(rules) = self.sys_rules.get_untracked() else { return };
        let found = self.ws.with_value(|w| {
            let bp = w.blueprint.as_ref()?;
            let entities = bp.entities();
            let parts: Vec<&yard_core::Entity> = entities.iter().map(|(_, e)| &e.entity).collect();
            if !asked && sysstats::size(&parts) > STATS_UNASKED {
                return Some(None);
            }
            Some(Some(sysstats::stats(&parts, bp.root.header.entity_type != 0, &rules)))
        });
        let (stats, skipped) = match found {
            Some(Some(stats)) => (Some(stats), false),
            Some(None) => (None, true),
            None => (None, false),
        };
        if self.stats_skipped.get_untracked() != skipped {
            self.stats_skipped.set(skipped);
        }
        if self.stats.with_untracked(|old| *old != stats) {
            self.stats.set(stats);
        }
    }

    /// The computer a block type has to be linked to before it does anything, if it needs one.
    pub fn controller_of(self, ty: u16) -> Option<u16> {
        self.ws.with_value(|w| Self::rules(w).needs_controller(ty))
    }

    /// Adds a system to the generator's list.
    pub fn sys_add(self, want: Want) {
        self.sys.update(|c| {
            c.next += 1;
            c.items.push(SysItem { id: c.next, request: Request { want, align: Align::Auto } });
        });
        self.sys_changed();
    }

    pub fn sys_remove(self, id: u32) {
        self.sys.update(|c| c.items.retain(|i| i.id != id));
        self.sys_changed();
    }

    /// Changes one system asked for, and lays everything out again.
    pub fn sys_edit(self, id: u32, change: impl FnOnce(&mut Request)) {
        self.sys.update(|c| {
            if let Some(item) = c.items.iter_mut().find(|i| i.id == id) {
                change(&mut item.request);
            }
        });
        self.sys_changed();
    }

    /// Changes the generator's settings, and lays everything out again.
    pub fn sys_set(self, change: impl FnOnce(&mut SysChoice)) {
        self.sys.update(change);
        self.sys_changed();
    }

    /// The blocks a thruster system needs for a thrust to mass ratio, with
    /// the design as it is now (its own thrusters aside when they are replaced).
    pub fn thrusters_for(self, ratio: f64) -> Option<u64> {
        let rules = self.sys_rules.get_untracked()?;
        let now = self.stats.get_untracked()?;
        let each = rules.mass_of(sysrules::THRUSTER);
        // The mass to move is that of the design with everything else on the list built.
        let planned = self.sys_result.with_untracked(|r| r.as_ref().and_then(|r| r.after.clone()));
        let rest = match &planned {
            Some(after) => after.mass - after.thrusters as f64 * each,
            None => now.mass - now.thrusters as f64 * each,
        };
        // Thrusters that stay count towards it: the new ones add to them.
        let kept = if self.sys.with_untracked(|c| c.replace) { 0 } else { now.thrusters };
        let all = rules.thrusters_for(ratio, rest)?;
        Some(all.saturating_sub(kept).max(1))
    }

    /// Lays the systems asked for out afresh, for the panel and the view.
    pub fn sys_changed(self) {
        let Some(rules) = self.sys_rules.get_untracked() else { return };
        let choice = self.sys.get_untracked();
        let made = self.ws.with_value(|w| {
            if w.path == WHOLE || choice.items.is_empty() || w.preview {
                return None;
            }
            let bp = w.blueprint.as_ref()?;
            let entities = bp.entities();
            let index = entities.iter().position(|(path, _)| *path == w.path)?;
            let station = bp.root.header.entity_type != 0;
            let requests: Vec<Request> = choice.items.iter().map(|i| i.request.clone()).collect();
            let options = sysgen::Options { fill: choice.fill.map(|p| f64::from(p) / 100.0), replace: choice.replace, station };
            let plan = sysgen::plan(&entities[index].1.entity, &rules, &|ty| w.looks.name(ty), &requests, &options);
            let parts: Vec<&yard_core::Entity> = entities.iter().map(|(_, e)| &e.entity).collect();
            let after = (sysstats::size(&parts) <= STATS_UNASKED * 4).then(|| sysstats::stats_planned(&parts, station, &rules, Some((index, &plan))));
            Some((plan, after))
        });
        let Some((plan, after)) = made else {
            self.sys_plan.set_value(None);
            self.sys_marks.set_value(Vec::new());
            if self.sys_result.with_untracked(Option::is_some) {
                self.sys_result.set(None);
            }
            self.apply_fade();
            self.refresh_links();
            self.redraw();
            return;
        };
        let mut marks: Vec<MarkBox> = Vec::new();
        for piece in &plan.pieces {
            let colour = colour_of(&rules, piece.ty);
            let boxes = links::boxes(&piece.cells.iter().copied().collect());
            let edges = boxes.len() <= EDGES_UP_TO;
            marks.extend(boxes.into_iter().map(|(lo, hi)| (lo, hi, colour, edges)));
        }
        let result = SysResult {
            pieces: plan
                .pieces
                .iter()
                .map(|p| SysPiece { item: choice.items.get(p.request).map_or(0, |i| i.id), label: p.label.clone(), placed: p.cells.len() as u64, wanted: p.wanted, colour: colour_of(&rules, p.ty) })
                .collect(),
            warnings: plan.warnings.clone(),
            free: plan.free,
            hull: plan.hull,
            scale: plan.scale,
            blocks: plan.blocks(),
            removed: plan.removed.len(),
            after,
        };
        self.sys_plan.set_value(Some(plan));
        self.sys_marks.set_value(marks);
        self.sys_result.set(Some(result));
        self.apply_fade();
        self.refresh_links();
        self.redraw();
    }

    /// Builds the plan into the entity on screen.
    pub fn sys_build(self) {
        let Some(plan) = self.sys_plan.get_value().filter(|p| !p.is_empty()) else {
            return self.say("Add a system first: there is nothing to build yet.");
        };
        let wanted: usize = plan.links.iter().map(|(_, targets)| targets.len()).sum();
        let Some(change) = self.submit(plan.ops()) else { return };
        let mut text = format!("Built {} blocks of systems", crate::thousands(plan.blocks()));
        if !plan.removed.is_empty() {
            text.push_str(&format!(", in place of {} that were there", crate::thousands(plan.removed.len() as u64)));
        }
        text.push_str(". ");
        if change.linked.len() < wanted {
            text.push_str(&format!("{} of its {wanted} links could not be made by the game's rules; check them with the Link tool. ", wanted - change.linked.len()));
        }
        text.push_str("Undo takes it back. Changing the numbers now rebuilds these systems rather than adding more.");
        // What was built is what further changes are made to.
        self.sys.update(|c| c.replace = true);
        self.say(text);
        self.touch_stats();
        self.sys_changed();
    }

    /// Lets go of everything asked for.
    pub fn sys_clear(self) {
        self.sys.update(|c| c.items.clear());
        self.sys_changed();
    }

    /// Another tool was chosen: the plan's marks go, and nothing stays faded.
    pub fn sys_left(self) {
        self.sys_marks.set_value(Vec::new());
        self.apply_fade();
        self.refresh_links();
        self.redraw();
    }

    /// Sets what is faded and how far, and draws the view again.
    pub fn set_fade(self, mode: FadeMode, see_through: u32) {
        self.fade_mode.set(mode);
        self.fade_see_through.set(see_through.min(100));
        self.apply_fade();
        self.redraw();
    }

    /// Brings the view's fading in line with the settings: only while the
    /// generator is the tool in hand.
    fn apply_fade(self) {
        let on = self.tool.get_untracked() == Tool::Systems;
        let mode = if on { self.fade_mode.get_untracked() } else { FadeMode::Off };
        let opacity = 1.0 - self.fade_see_through.get_untracked() as f32 / 100.0;
        let mut keep: HashSet<u16> = HashSet::new();
        if mode == FadeMode::ButSystems {
            if let Some(rules) = self.sys_rules.get_untracked() {
                self.sys.with_untracked(|c| c.items.iter().for_each(|i| keep.extend(sysgen::types_of(&rules, &i.request.want))));
            }
        }
        let changed = self
            .ws
            .try_update_value(|w| {
                if let Some(r) = &mut w.renderer {
                    r.fade_opacity = opacity;
                }
                match mode {
                    FadeMode::Off => w.looks.fade(crate::looks::Fade::Nothing),
                    FadeMode::Hull => w.looks.fade(crate::looks::Fade::Hull),
                    FadeMode::ButSystems => w.looks.fade(crate::looks::Fade::AllBut(&keep)),
                }
            })
            .unwrap_or(false);
        if changed {
            // Every block is drawn anew: faded ones go to the see-through pass.
            let path = self.entity_path.get_untracked();
            if self.current.with_untracked(Option::is_some) {
                self.show_entity(path, false);
            }
        }
    }

    /// Draws the planned systems through the design.
    pub(super) fn mark_systems(boxes: &[MarkBox], marks: &mut Overlay) {
        for &(lo, hi, c, edges) in boxes {
            marks.solid_box(corner(lo, -0.5), corner(hi, 0.5), [c[0], c[1], c[2], 70]);
            if edges {
                marks.wire_box(corner(lo, -0.5), corner(hi, 0.5), [c[0], c[1], c[2], 230]);
            }
        }
    }
}
