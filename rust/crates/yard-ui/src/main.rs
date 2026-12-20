//! The shipyard web client: open a StarMade blueprint, look at it, edit it.

mod account;
mod api;
mod camera;
mod chat;
mod gl;
mod looks;
mod panel;
mod preview;
mod syspanel;
mod work;

use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, HtmlInputElement};
use std::collections::BTreeSet;
use work::{Act, Ctx, Tool};
use yard_core::api::{Summary, SyncDirection, SyncInfo, SyncStatus, SyncVersion};
use yard_core::edit::Op;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(account::Gate);
}

/// "12,345".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "" -> "Main entity", "ATTACHED_0/ATTACHED_2" -> "Docked 1 > 3".
pub fn entity_label(path: &str) -> String {
    if path.is_empty() {
        return "Main entity".into();
    }
    let parts: Vec<String> = path
        .split('/')
        .map(|p| p.strip_prefix("ATTACHED_").and_then(|n| n.parse::<u32>().ok()).map_or(p.to_string(), |n| (n + 1).to_string()))
        .collect();
    format!("Docked {}", parts.join(" > "))
}

/// How often the page asks the server what has changed, in milliseconds.
const POLL_MS: u64 = 8000;

/// Where a design stands with the game server, in two or three words.
fn sync_label(status: SyncStatus) -> &'static str {
    match status {
        SyncStatus::Synced => "In the game",
        SyncStatus::Waiting => "Waiting to sync",
        SyncStatus::Off => "Not synced",
        SyncStatus::Gone => "Deleted in the game",
    }
}

/// Which way a kept version travelled, in a few words.
fn direction_label(direction: SyncDirection) -> &'static str {
    match direction {
        SyncDirection::FromGame => "from the game",
        SyncDirection::ToGame => "to the game",
        SyncDirection::Matched => "same on both sides",
        SyncDirection::Unsynced => "never synced, kept when a version was restored",
        SyncDirection::FromShipyard => "from a shipyard in the game",
    }
}

/// A kept version in a sentence: "the version that came from the game on".
fn version_phrase(direction: SyncDirection) -> &'static str {
    match direction {
        SyncDirection::FromGame => "the version that came from the game on",
        SyncDirection::ToGame => "the version that went to the game on",
        SyncDirection::Matched => "the version both sides had on",
        SyncDirection::Unsynced => "edits that were never synced, kept on",
        SyncDirection::FromShipyard => "the version that came from the shipyard on",
    }
}

/// A time in seconds since 1970 as the visitor's own date and time of day.
fn when(seconds: u64) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(seconds as f64 * 1000.0));
    let day: String = date.to_locale_date_string("default", &wasm_bindgen::JsValue::UNDEFINED).into();
    let time: String = date.to_locale_time_string("default").into();
    format!("{day} {time}")
}

/// Most designs listed at once; the filter narrows it down.
const DESIGN_ROWS: usize = 150;

/// The header's line about the game server; empty while none has ever called.
fn game_line(info: &SyncInfo) -> String {
    let Some(seconds) = info.seconds_ago else {
        return if info.known { "Game server: not connected".into() } else { String::new() };
    };
    let name = info.server.as_deref().filter(|n| !n.is_empty()).unwrap_or("Game server");
    match seconds {
        0..=45 => format!("{name}: connected, {} blueprints", info.blueprints),
        46..=119 => format!("{name}: last heard from {seconds} seconds ago"),
        _ => format!("{name}: last heard from {} minutes ago", seconds / 60),
    }
}

/// The design id in a `/d/<id>` address, if that is where the page was opened.
fn id_from_location() -> Option<String> {
    let path = window().location().pathname().ok()?;
    path.strip_prefix("/d/").map(|id| id.trim_end_matches('/').to_string()).filter(|id| !id.is_empty())
}

/// Whether a key press was typed into a text field, where shortcuts must not fire.
fn typing(ev: &leptos::ev::KeyboardEvent) -> bool {
    let Some(element) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return false };
    match element.tag_name().as_str() {
        "TEXTAREA" | "SELECT" => true,
        // A ticked checkbox keeps the focus but takes no text.
        "INPUT" => !matches!(element.get_attribute("type").as_deref(), Some("checkbox" | "radio" | "file" | "button")),
        _ => false,
    }
}

/// Takes the keyboard from whatever control of the page has it, so the keys
/// fly the view and move things in it again: a dropdown or a number box
/// keeps the focus after it is used, and keys pressed there are typing.
pub fn let_go_of_focus() {
    if let Some(element) = document().active_element().and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = element.blur();
    }
}

/// `MouseEvent.button` of the middle and right mouse buttons.
const MIDDLE_BUTTON: i16 = 1;
const RIGHT_BUTTON: i16 = 2;
/// The keys that move the view, by position on the keyboard, as in the game's
/// build mode: forward, left, back, right, up, down.
const MOVE_KEYS: [&str; 6] = ["KeyW", "KeyA", "KeyS", "KeyD", "KeyE", "KeyQ"];
/// The thickest shell a hollow import may have; the server's importer holds
/// it to the same.
const MAX_SHELL: u8 = 16;
/// A press that moves no further than this many pixels is a click, not a drag.
const CLICK_SLACK: i32 = 4;
/// With mouse look on a double-click, how long a click waits to see whether
/// a second one follows before it does its work.
const DOUBLE_CLICK_MS: u64 = 250;

/// Pointer state while a button is held.
#[derive(Clone, Copy)]
struct Drag {
    x: i32,
    y: i32,
    button: i16,
    pan: bool,
    /// Total distance moved; past a few pixels the press is a drag, not a click.
    travelled: i32,
}

/// The shipyard itself, once whoever is looking may use it.
#[component]
pub fn Shipyard() -> impl IntoView {
    let ctx = Ctx::new();
    // The walk through using a shipyard in the game.
    let guide = RwSignal::new(false);
    // The shipyards the game reports, with the designs they hold: looked at
    // again every few seconds for as long as the page is open.
    let game_yards = RwSignal::new(Vec::<yard_core::api::GameYard>::new());
    let look_at_yards = move || {
        spawn_local(async move {
            if let Ok(list) = api::game_yards().await {
                if game_yards.with_untracked(|old| *old != list) {
                    game_yards.set(list);
                }
            }
        });
    };
    look_at_yards();
    let _ = set_interval_with_handle(look_at_yards, std::time::Duration::from_secs(6));
    let bring = move |yard: String, uid: String| {
        ctx.say("Bringing the shipyard's design here...");
        spawn_local(async move {
            match api::yard_bring(&yard, &uid).await {
                Ok(summary) => {
                    ctx.refresh_designs();
                    look_at_yards();
                    ctx.open_design_noting(summary.id, format!("{} is linked to the shipyard's design. It shows a bare core until the game hands its copy over, which takes a few seconds while the design is loaded in its shipyard.", summary.name));
                }
                Err(e) => ctx.fail(e),
            }
        });
    };
    // The designs the game's shipyards have loaded right now: the shipyard,
    // the station's name, the design's name there and its unique name, and
    // the design here that is linked to it.
    let loaded_now = move || {
        game_yards.with(|yards| {
            yards
                .iter()
                .filter(|y| y.state == yard_core::api::YardState::Loaded)
                .filter_map(|y| {
                    let uid = y.loaded.as_ref()?;
                    let held = y.designs.iter().find(|d| d.uid == *uid)?;
                    Some((y.id.clone(), y.station.clone(), held.name.clone(), held.uid.clone(), held.design.clone()))
                })
                .collect::<Vec<_>>()
        })
    };
    // Opens the design a shipyard has loaded: the design here that is linked
    // to it, or a new one made from it. With several shipyards loaded, the
    // first whose design is not the one on screen already.
    let open_loaded = move || {
        let on_screen = ctx.current.with_untracked(|c| c.as_ref().map(|s| s.id.clone()));
        let loaded = loaded_now();
        let pick = loaded.iter().find(|l| l.4.is_none() || l.4 != on_screen).or(loaded.first()).cloned();
        match pick {
            Some((_, _, _, _, Some(id))) => ctx.open_design(id, true),
            Some((yard, _, _, uid, None)) => bring(yard, uid),
            None => ctx.say("No shipyard in the game has a design loaded right now."),
        }
    };
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let new_name = RwSignal::new(String::new());

    // Start-up: renderer once the canvas exists, then catalog, list, and the
    // design named in the address if there is one.
    Effect::new(move |started: Option<()>| {
        if started.is_some() {
            return;
        }
        let Some(canvas) = canvas_ref.get() else { return };
        let canvas: HtmlCanvasElement = canvas.unchecked_into();
        if let Err(e) = ctx.start(canvas) {
            ctx.fail(e);
            return;
        }
        spawn_local(async move {
            // Without the 3D models their blocks are drawn as cubes; the
            // editor works all the same.
            let models = api::models().await.unwrap_or_default();
            match api::catalog().await {
                Ok(blocks) => {
                    ctx.load_catalog(blocks, models);
                    ctx.load_sys_rules();
                }
                Err(e) => {
                    ctx.fail(e);
                    return;
                }
            }
            ctx.refresh_designs();
            ctx.poll();
            if let Some(id) = id_from_location() {
                ctx.open_design(id, true);
            }
        });
        // Lives as long as the page does.
        let _ = set_interval_with_handle(move || ctx.poll(), std::time::Duration::from_millis(POLL_MS));
    });

    // The brush outline and mirror planes follow the build settings.
    Effect::new(move |_| {
        ctx.tool.track();
        ctx.selected.track();
        ctx.brush.track();
        ctx.brush_shape.track();
        ctx.brush_hollow.track();
        ctx.brush_centred.track();
        ctx.stretch_reach.track();
        ctx.brush_shown.track();
        ctx.symmetry.track();
        ctx.block_id.track();
        ctx.turn.track();
        ctx.refresh_overlay();
        ctx.redraw();
    });

    // The Move core tool: choosing it starts choosing the core's new place,
    // and choosing another tool calls that off.
    Effect::new(move |was: Option<Tool>| {
        let tool = ctx.tool.get();
        if was.is_some_and(|t| t != tool) {
            if tool != Tool::Clone && ctx.cloning.get_untracked().is_some() {
                ctx.cancel_relocation();
            }
            if tool == Tool::Core && ctx.relocating.get_untracked().is_none() && ctx.entity_path.get_untracked() != work::WHOLE {
                ctx.start_relocation();
            } else if tool != Tool::Core && ctx.relocating.get_untracked().is_some() {
                ctx.cancel_relocation();
            }
            if tool != Tool::Stretch {
                ctx.release_stretch_saving();
            }
            // The System generator shows its plan, and fades what it was told to, only while it is in hand.
            if tool == Tool::Systems {
                ctx.sys_changed();
            } else if was == Some(Tool::Systems) {
                ctx.sys_left();
            }
        }
        tool
    });
    // The Stretch tool lets go of its block when another entity or design comes on screen.
    Effect::new(move |was: Option<(String, Option<String>)>| {
        let now = (ctx.entity_path.get(), ctx.current.with(|c| c.as_ref().map(|s| s.id.clone())));
        if let Some(was) = was.filter(|was| *was != now) {
            // Another design replaces this one, and what was not saved with it; another entity of it keeps the changes.
            if was.1 != now.1 {
                ctx.discard_stretch();
            } else {
                ctx.release_stretch_saving();
            }
        }
        now
    });

    let _ = window_event_listener(leptos::ev::resize, move |_| ctx.redraw());
    // Mouse look lasts as long as the view holds the pointer; the browser lets
    // it go on Esc.
    let on_lock = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
        let canvas = canvas_ref.get_untracked().map(|c| -> web_sys::Element { c.unchecked_into() });
        let locked = document().pointer_lock_element().is_some_and(|e| Some(e) == canvas);
        ctx.looking.set(locked);
        if !locked {
            ctx.arm(None);
        }
    });
    let _ = document().add_event_listener_with_callback("pointerlockchange", on_lock.as_ref().unchecked_ref());
    on_lock.forget();
    // The movement keys that are down. Which way they push the view is worked
    // out afresh at every change, so opposite keys cancel.
    let held = StoredValue::new(BTreeSet::<String>::new());
    let steer = move |fast: bool| {
        let axis = |plus: &str, minus: &str| held.with_value(|h| h.contains(plus) as i8 - h.contains(minus) as i8) as f32;
        ctx.steer([axis("KeyD", "KeyA"), axis("KeyE", "KeyQ"), axis("KeyW", "KeyS")], fast);
    };
    // The panels over the view: each can be put away, and the page remembers.
    let kept = |key: &str| window().local_storage().ok().flatten().and_then(|s| s.get_item(key).ok().flatten()).is_none_or(|v| v != "closed");
    let left_open = RwSignal::new(kept("yard.left"));
    let right_open = RwSignal::new(kept("yard.right"));
    let keep = |key: &'static str, open: bool| {
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(key, if open { "open" } else { "closed" });
        }
    };
    let set_left = move |open: bool| {
        left_open.set(open);
        keep("yard.left", open);
    };
    let set_right = move |open: bool| {
        right_open.set(open);
        keep("yard.right", open);
    };
    // Which of the bar's menus is open: "new" or "add".
    let menu = RwSignal::new(None::<&'static str>);
    let _ = window_event_listener(leptos::ev::keydown, move |ev| {
        if typing(&ev) {
            return;
        }
        // Tab clears the view of both panels, and brings them back.
        if ev.key() == "Tab" && !(ev.ctrl_key() || ev.meta_key() || ev.alt_key()) {
            ev.prevent_default();
            let show = !(left_open.get_untracked() || right_open.get_untracked());
            set_left(show);
            set_right(show);
            return;
        }
        if ev.key() == "Escape" && menu.get_untracked().is_some() {
            ev.prevent_default();
            return menu.set(None);
        }
        if ev.key() == "Escape" && ctx.looking.get_untracked() {
            ev.prevent_default();
            return ctx.stop_looking();
        }
        // A model being placed: the movement keys move it, not the view.
        if ctx.placing.get_untracked().is_some() && !(ev.ctrl_key() || ev.meta_key() || ev.alt_key()) {
            let code = ev.code();
            let handled = match code.as_str() {
                "Enter" => {
                    ctx.lock_piece();
                    true
                }
                "Escape" => {
                    ctx.cancel_piece();
                    ctx.say("Placing the model was called off; nothing was changed.");
                    true
                }
                "KeyR" => {
                    ctx.turn_piece(0, ev.shift_key());
                    true
                }
                "KeyW" | "KeyA" | "KeyS" | "KeyD" | "KeyE" | "KeyQ" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "PageUp" | "PageDown" => {
                    ctx.nudge_piece(&code, ev.shift_key());
                    true
                }
                _ => false,
            };
            if handled {
                ev.prevent_default();
                return;
            }
        }
        // Choosing a new place for the core: the movement keys move it, not
        // the view. While the move is previewed they fly the view again, and
        // Escape goes back to choosing.
        if (ctx.relocating.get_untracked().is_some() || ctx.cloning.get_untracked().is_some()) && !(ev.ctrl_key() || ev.meta_key() || ev.alt_key()) {
            let code = ev.code();
            let previewing = ctx.core_preview.get_untracked().is_some();
            let movement = matches!(code.as_str(), "KeyW" | "KeyA" | "KeyS" | "KeyD" | "KeyE" | "KeyQ" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "PageUp" | "PageDown");
            match code.as_str() {
                "Enter" => ctx.confirm_relocation(),
                "Escape" if previewing => ctx.end_relocation_preview(),
                "Escape" => ctx.cancel_relocation(),
                _ if movement && !previewing => ctx.nudge_relocation(&code),
                _ => {}
            }
            if matches!(code.as_str(), "Enter" | "Escape") || (movement && !previewing) {
                ev.prevent_default();
                return;
            }
        }
        // A corner of the turret box or its docker in hand: the movement keys move it.
        if ctx.tool.get_untracked() == Tool::Turret && ctx.turret_box.get_untracked().is_some() && !(ev.ctrl_key() || ev.meta_key() || ev.alt_key()) {
            let code = ev.code();
            let grabbed = ctx.turret_grabbed();
            let handled = match code.as_str() {
                "Tab" => {
                    ctx.next_turret_handle();
                    true
                }
                "Enter" if grabbed => {
                    ctx.make_turret();
                    true
                }
                "Escape" if grabbed => {
                    ctx.release_turret();
                    true
                }
                "KeyW" | "KeyA" | "KeyS" | "KeyD" | "KeyE" | "KeyQ" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "PageUp" | "PageDown" if grabbed => {
                    ctx.nudge_turret(&code);
                    true
                }
                _ => false,
            };
            if handled {
                ev.prevent_default();
                return;
            }
        }
        // A block held with the Stretch tool: the movement keys move it.
        if ctx.tool.get_untracked() == Tool::Stretch && ctx.stretch.get_untracked().is_some() && !(ev.ctrl_key() || ev.meta_key() || ev.alt_key()) {
            let code = ev.code();
            let handled = match code.as_str() {
                "Escape" => {
                    ctx.release_stretch();
                    true
                }
                "Enter" => {
                    ctx.save_stretch();
                    true
                }
                "KeyW" | "KeyA" | "KeyS" | "KeyD" | "KeyE" | "KeyQ" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "PageUp" | "PageDown" => {
                    ctx.nudge_stretch(&code);
                    true
                }
                _ => false,
            };
            if handled {
                ev.prevent_default();
                return;
            }
        }
        let command = ev.ctrl_key() || ev.meta_key();
        if command {
            // The browser does not always report keys let go while Ctrl or
            // Cmd is down, which would leave the view drifting.
            held.update_value(BTreeSet::clear);
            steer(false);
        } else if !ev.alt_key() && MOVE_KEYS.contains(&ev.code().as_str()) {
            held.update_value(|h| {
                h.insert(ev.code());
            });
            steer(ev.shift_key());
            ev.prevent_default();
            return;
        }
        match ev.key().to_lowercase().as_str() {
            "z" if command && ev.shift_key() => ctx.history_step(Op::Redo),
            "z" if command => ctx.history_step(Op::Undo),
            "y" if command => ctx.history_step(Op::Redo),
            _ if command => return,
            "shift" => return steer(true),
            "1" => ctx.tool.set(Tool::Pick),
            "2" => ctx.tool.set(Tool::Paint),
            "3" => ctx.tool.set(Tool::Build),
            "4" => ctx.tool.set(Tool::Link),
            "5" => ctx.tool.set(Tool::Use),
            "6" => ctx.tool.set(Tool::Smooth),
            "7" => ctx.tool.set(Tool::Turret),
            "8" => ctx.tool.set(Tool::Core),
            "9" => ctx.tool.set(Tool::Clone),
            "0" => ctx.tool.set(Tool::Stretch),
            "b" => ctx.tool.set(Tool::Bay),
            "g" => ctx.tool.set(Tool::Systems),
            // The game's activate key.
            "r" => ctx.use_under_pointer(),
            // As in the game's build mode: C selects the block looked at, V
            // links the block looked at to it, Shift+V its whole group.
            "c" => ctx.select_under_pointer(),
            "v" => ctx.connect_under_pointer(ev.shift_key()),
            "escape" => {
                if ctx.deleting.get_untracked() {
                    return ctx.deleting.set(false);
                }
                ctx.picked.set(None);
                ctx.swap_from.set(None);
                ctx.clear_turret();
                ctx.select(None)
            }
            // The game turns the block to place with the period key.
            "." => ctx.rotate(1),
            "," => ctx.rotate(-1),
            _ => return,
        }
        ev.prevent_default();
    });
    let _ = window_event_listener(leptos::ev::keyup, move |ev| {
        held.update_value(|h| {
            h.remove(&ev.code());
        });
        steer(ev.shift_key());
    });
    let _ = window_event_listener(leptos::ev::blur, move |_| {
        held.update_value(BTreeSet::clear);
        steer(false);
    });

    // A 3D model waiting for the player to say how to turn it into blocks.
    let import = RwSignal::new(None::<(String, Vec<u8>)>);
    let (size, solid, up, quarter, mirror) = (RwSignal::new(64u32), RwSignal::new(false), RwSignal::new("auto".to_string()), RwSignal::new(0u8), RwSignal::new(false));
    let large = move || size.get() > 512;
    let shell = RwSignal::new(2u8);
    let straighten = RwSignal::new(true);
    let find_turrets = RwSignal::new(true);
    // Whether the preview outlines the turrets and barrels the import would dock.
    let outline_docks = RwSignal::new(true);
    // The block shapes to build with: "cubes", "slopes" or "slabs".
    let shapes = RwSignal::new("cubes".to_string());
    let importing = RwSignal::new(false);
    let as_station = RwSignal::new(false);
    // The model goes into the design on screen rather than becoming a design of its own.
    let into = RwSignal::new(false);
    // With `replace` the result takes the place of the design on screen,
    // rather than becoming a design of its own.
    let do_import = move |replace: bool| {
        let Some((name, bytes)) = import.get_untracked() else { return };
        let target = if replace { ctx.current.with_untracked(|c| c.as_ref().map(|s| s.id.clone())) } else { None };
        if into.get_untracked() {
            let choices = api::ImportChoices { longest: size.get_untracked(), solid: solid.get_untracked(), shell: shell.get_untracked(), up: up.get_untracked(), turn: quarter.get_untracked(), mirror: mirror.get_untracked(), smooth: false, step: 1, station: false, straighten: straighten.get_untracked(), turrets: false, shapes: shapes.get_untracked() };
            import.set(None);
            ctx.add_piece(work::PieceFrom::Model { name, bytes, choices });
            return;
        }
        let choices = api::ImportChoices { longest: size.get_untracked(), solid: solid.get_untracked(), shell: shell.get_untracked(), up: up.get_untracked(), turn: quarter.get_untracked(), mirror: mirror.get_untracked(), smooth: false, step: 1, station: as_station.get_untracked(), straighten: straighten.get_untracked(), turrets: find_turrets.get_untracked(), shapes: shapes.get_untracked() };
        importing.set(true);
        let station = choices.station;
        spawn_local(async move {
            match api::start_import(&name, &bytes, &choices, target.as_deref()).await {
                Ok(started) => {
                    // The dialog makes way for the progress bar.
                    importing.set(false);
                    import.set(None);
                    ctx.job_starting(if station { "Making the station" } else { "Making the ship" });
                    ctx.follow_job(started.job, move |status| {
                        use yard_core::api::JobState;
                        match (status.state, status.design) {
                            (JobState::Done, Some(design)) => {
                                ctx.refresh_designs();
                                ctx.open_design_noting(design, status.message);
                            }
                            (JobState::Failed, _) => ctx.fail(status.message),
                            _ => ctx.say(status.message),
                        }
                    });
                }
                Err(e) => ctx.fail(e),
            }
            importing.set(false);
        });
    };


    // The preview: what the model would become with the settings as they
    // stand, made again a moment after any of them changes.
    let preview_holder = NodeRef::<leptos::html::Div>::new();
    let preview_note = RwSignal::new(String::new());
    // The model's width, height and length in its file's own units, once a preview has measured it.
    let model_size = RwSignal::new(None::<[f64; 3]>);
    let preview_turn = StoredValue::new(0u32);
    // The file, size and turning the view was last framed for: any other
    // change of settings leaves the view where the player turned it.
    let preview_framed = StoredValue::new(None::<(String, usize, u32, String, u8)>);
    Effect::new(move |_| {
        let Some(holder) = preview_holder.get() else { return };
        match preview::canvas() {
            Some(canvas) => {
                let _ = holder.append_child(&canvas);
                preview::redraw();
            }
            None => preview_note.set("This browser gives no second 3D view, so there is no preview.".into()),
        }
    });
    Effect::new(move |_| {
        let turn = preview_turn.get_value() + 1;
        preview_turn.set_value(turn);
        let Some(file) = import.with(|i| i.as_ref().map(|(name, bytes)| (name.clone(), bytes.len(), size.get(), up.get(), quarter.get()))) else {
            preview::clear();
            preview_framed.set_value(None);
            model_size.set(None);
            return;
        };
        let choices = api::ImportChoices { longest: size.get(), solid: solid.get(), shell: shell.get(), up: up.get(), turn: quarter.get(), mirror: mirror.get(), smooth: false, step: 1, station: false, straighten: straighten.get(), turrets: find_turrets.get(), shapes: shapes.get() };
        let outline = outline_docks.get();
        preview_note.set("Working out the preview...".into());
        set_timeout(
            move || {
                if preview_turn.get_value() != turn {
                    return;
                }
                let Some((name, bytes)) = import.get_untracked() else { return };
                spawn_local(async move {
                    let got = api::import_preview(&name, &bytes, &choices).await;
                    // A later change of settings has its own preview on the way.
                    if preview_turn.get_value() != turn {
                        return;
                    }
                    let frame = preview_framed.get_value().as_ref() != Some(&file);
                    let shown = got.and_then(|(sment, longest, own)| {
                        model_size.set(own);
                        ctx.show_import_preview(&sment, frame, outline).map(|counts| (counts, longest))
                    });
                    match shown {
                        Ok(((blocks, turrets, barrels), longest)) => {
                            preview_framed.set_value(Some(file));
                            let mut note = if longest < choices.longest {
                                format!("Shown {longest} blocks long, to keep the preview quick. At {} long the ship has the same shapes, only finer.", choices.longest)
                            } else {
                                format!("As it will be built: {} blocks. Drag to turn it, scroll to move nearer.", thousands(blocks))
                            };
                            if choices.turrets {
                                note.push_str(&match (turrets, barrels) {
                                    (0, _) => " No turrets were found in the file.".to_string(),
                                    (t, b) => format!(
                                        " {t} turret{} would be docked{}{}.",
                                        if t == 1 { "" } else { "s" },
                                        if b > 0 { format!(", {b} with barrels docked in turn") } else { String::new() },
                                        if outline { if b > 0 { ": turrets outlined in orange, barrels in blue" } else { ": outlined in orange" } } else { "" }
                                    ),
                                });
                            }
                            preview_note.set(note);
                        }
                        Err(why) => {
                            preview::clear();
                            preview_note.set(why);
                        }
                    }
                });
            },
            std::time::Duration::from_millis(350),
        );
    });

    // A blueprint or design read to take something from, when it has turrets
    // to dock as well as hull blocks to place: the player chooses which.
    let choosing = RwSignal::new(None::<yard_core::api::SourceRead>);
    let took_source = move |read: yard_core::api::SourceRead| {
        if read.dockable.is_empty() {
            ctx.add_piece(work::PieceFrom::Source(read.job));
        } else {
            choosing.set(Some(read));
        }
    };
    let pick_design = move |from: String| {
        let Some(summary) = ctx.current.get_untracked() else { return };
        ctx.say("Reading the design...");
        spawn_local(async move {
            match api::read_source_design(&summary.id, &from).await {
                Ok(read) => {
                    ctx.say("");
                    took_source(read);
                }
                Err(e) => ctx.fail(e),
            }
        });
    };
    // A 3D model to cut into blocks, or a blueprint, to place in the design on screen.
    let on_piece_file = move |ev: leptos::ev::Event| {
        let input: HtmlInputElement = event_target(&ev);
        let Some(file) = input.files().and_then(|f| f.get(0)) else { return };
        input.set_value("");
        let name = file.name();
        spawn_local(async move {
            let bytes = match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => js_sys::Uint8Array::new(&buffer).to_vec(),
                Err(_) => return ctx.fail(format!("Could not read {name} from disk.")),
            };
            let lower = name.to_lowercase();
            // A blueprint goes straight on screen. A zip may be one, or a
            // model with its textures: tried as a blueprint first.
            if lower.ends_with(".sment") || lower.ends_with(".zip") {
                let Some(summary) = ctx.current.get_untracked() else { return };
                ctx.say(format!("Reading {name}..."));
                match api::read_source_file(&summary.id, &name, &bytes).await {
                    Ok(read) => {
                        ctx.say("");
                        took_source(read);
                    }
                    Err(e) if lower.ends_with(".zip") && e.contains("could not be read as a blueprint") => {
                        ctx.say("");
                        into.set(true);
                        import.set(Some((name, bytes)));
                    }
                    Err(e) => ctx.fail(e),
                }
                return;
            }
            into.set(true);
            import.set(Some((name, bytes)));
        });
    };
    // Choosing another saved design to place in the design on screen.
    let picking = RwSignal::new(false);
    let pick_filter = RwSignal::new(String::new());
    let pickable = Memo::new(move |_| {
        let needle = pick_filter.get().trim().to_lowercase();
        let mut list: Vec<Summary> = ctx.designs.get().into_iter().filter(|d| needle.is_empty() || d.name.to_lowercase().contains(&needle)).collect();
        list.sort_by_cached_key(|d| d.name.to_lowercase());
        let more = list.len().saturating_sub(DESIGN_ROWS);
        list.truncate(DESIGN_ROWS);
        (list, more)
    });
    // The design on screen, by name, when an upload could take its place:
    // the design itself is shown, not an old version of it.
    let open_name = move || if ctx.viewing.with(Option::is_some) { None } else { ctx.current.with(|c| c.as_ref().map(|s| s.name.clone())) };
    // A blueprint file waiting for the player to say whether it becomes a
    // new design or takes the place of the one on screen.
    let asking = RwSignal::new(None::<(String, Vec<u8>)>);
    let send_blueprint = move |name: String, bytes: Vec<u8>, replace: bool| {
        let target = if replace { ctx.current.with_untracked(|c| c.as_ref().map(|s| s.id.clone())) } else { None };
        let model = !name.to_lowercase().ends_with(".sment");
        ctx.say(format!("Uploading {name}..."));
        spawn_local(async move {
            match api::upload(&name, &bytes, target.as_deref()).await {
                Ok(summary) => {
                    ctx.refresh_designs();
                    if replace {
                        ctx.open_design_noting(summary.id, format!("{} now holds the uploaded blueprint. What it held before is kept as a version in its history.", summary.name));
                    } else {
                        ctx.open_design(summary.id, true);
                    }
                }
                // A zip that holds no blueprint: a 3D model, then.
                Err(_) if model => {
                    ctx.say("");
                    into.set(false);
                    import.set(Some((name, bytes)));
                }
                Err(e) => ctx.fail(e),
            }
        });
    };
    // The file was chosen to take the place of the design on screen.
    let replacing = RwSignal::new(false);
    let on_file = move |ev: leptos::ev::Event, replace: bool| {
        let replace = replace && open_name().is_some();
        let input: HtmlInputElement = event_target(&ev);
        let Some(file) = input.files().and_then(|f| f.get(0)) else { return };
        // Clear the field so choosing the same file again fires another change.
        input.set_value("");
        let name = file.name();
        ctx.say(format!("Uploading {name}..."));
        spawn_local(async move {
            let bytes = match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => js_sys::Uint8Array::new(&buffer).to_vec(),
                Err(_) => {
                    ctx.fail(format!("Could not read {name} from disk."));
                    return;
                }
            };
            let lower = name.to_lowercase();
            // Blueprints go straight in. Anything else is a 3D model, and
            // the player says how to turn it into blocks; so is a zip that
            // turns out not to hold a blueprint.
            let model = !lower.ends_with(".sment");
            if model && !lower.ends_with(".zip") {
                ctx.say("");
                into.set(false);
                replacing.set(replace);
                import.set(Some((name, bytes)));
                return;
            }
            // With a design on screen, the player says whether this is a new
            // design or takes that one's place, unless they said so already.
            if replace {
                send_blueprint(name, bytes, true);
            } else if open_name().is_some() {
                ctx.say("");
                asking.set(Some((name, bytes)));
            } else {
                send_blueprint(name, bytes, false);
            }
        });
    };

    let create = move |station: bool| {
        let name = new_name.get_untracked().trim().to_string();
        if name.is_empty() {
            ctx.fail(if station { "Type a name for the new station first." } else { "Type a name for the new ship first." });
            return;
        }
        spawn_local(async move {
            match api::new_design(&name, station).await {
                Ok(summary) => {
                    new_name.set(String::new());
                    ctx.refresh_designs();
                    ctx.open_design(summary.id, true);
                }
                Err(e) => ctx.fail(e),
            }
        });
    };

    let drag = StoredValue::new(None::<Drag>);
    // In mouse look the pointer stays put and the tools work on the middle of the view.
    let middle = move || {
        let canvas = canvas_ref.get_untracked()?;
        let rect = canvas.get_bounding_client_rect();
        Some(((rect.left() + rect.width() / 2.0) as i32, (rect.top() + rect.height() / 2.0) as i32))
    };
    let aim = move |ev: &leptos::ev::MouseEvent| {
        if ctx.looking.get_untracked() {
            if let Some(at) = middle() {
                return at;
            }
        }
        (ev.client_x(), ev.client_y())
    };
    // A click waiting to see whether it is the first half of a double-click.
    let waiting = StoredValue::new(None::<TimeoutHandle>);
    let on_down = move |ev: leptos::ev::MouseEvent| {
        // Pressing in the view does not move the focus by itself (the default is prevented).
        ev.prevent_default();
        let_go_of_focus();
        let looking = ctx.looking.get_untracked();
        if ev.detail() >= 2 && ev.button() == 0 && ctx.mouse_look.get_untracked() && !looking {
            // The second press of a double-click: the first one's click is called off.
            if let Some(h) = waiting.get_value() {
                h.clear();
            }
            waiting.set_value(None);
            drag.set_value(None);
            return;
        }
        let pan = !looking && (ev.button() != 0 || ev.shift_key());
        let (x, y) = aim(&ev);
        drag.set_value(Some(Drag { x, y, button: ev.button(), pan, travelled: 0 }));
        if ev.button() == RIGHT_BUTTON {
            // Show what letting go without dragging would do.
            ctx.arm(ctx.on_click(true));
        }
    };
    let on_move = move |ev: leptos::ev::MouseEvent| {
        if ctx.looking.get_untracked() {
            ctx.look_camera(ev.movement_x() as f32, ev.movement_y() as f32);
            ctx.pointer_moved(middle());
            return;
        }
        let held = drag.get_value().filter(|_| ev.buttons() != 0);
        let Some(mut d) = held else {
            drag.set_value(None);
            ctx.arm(None);
            ctx.pointer_moved(Some((ev.client_x(), ev.client_y())));
            return;
        };
        let (dx, dy) = (ev.client_x() - d.x, ev.client_y() - d.y);
        d.travelled += dx.abs() + dy.abs();
        d.x = ev.client_x();
        d.y = ev.client_y();
        drag.set_value(Some(d));
        if d.travelled > CLICK_SLACK {
            ctx.arm(None);
            ctx.turn_camera(dx as f32, dy as f32, d.pan);
        }
    };
    let on_up = move |ev: leptos::ev::MouseEvent| {
        let Some(d) = drag.get_value() else { return };
        drag.set_value(None);
        ctx.arm(None);
        if d.travelled > CLICK_SLACK {
            return; // It was a drag: the camera moved, nothing is clicked.
        }
        let act = match d.button {
            0 if !d.pan => ctx.on_click(false),
            RIGHT_BUTTON => ctx.on_click(true),
            // As in the game's advanced build mode: take the block looked at.
            MIDDLE_BUTTON => Some(Act::Pick),
            _ => None,
        };
        let Some(act) = act else { return };
        let ((x, y), shift) = (aim(&ev), ev.shift_key());
        if d.button == 0 && ctx.mouse_look.get_untracked() && !ctx.looking.get_untracked() {
            // Wait: a second click makes it a double-click, which turns on mouse look instead.
            let handle = set_timeout_with_handle(
                move || {
                    waiting.set_value(None);
                    ctx.act(act, x, y, shift);
                },
                std::time::Duration::from_millis(DOUBLE_CLICK_MS),
            );
            waiting.set_value(handle.ok());
            return;
        }
        ctx.act(act, x, y, shift);
    };
    let on_double = move |_: leptos::ev::MouseEvent| {
        if !ctx.mouse_look.get_untracked() || ctx.looking.get_untracked() {
            return;
        }
        let Some(canvas) = canvas_ref.get_untracked() else { return };
        // Called by hand: browsers answer with a promise that fails when they
        // refuse, as they do just after Esc let the mouse go.
        let refused = move |_: wasm_bindgen::JsValue| ctx.say("The browser would not hand the mouse over just then. Double-click again in a moment.");
        let asked = js_sys::Reflect::get(&canvas, &"requestPointerLock".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
            .map(|f| f.call0(&canvas));
        match asked {
            Some(Ok(answer)) => {
                if let Ok(promise) = answer.dyn_into::<js_sys::Promise>() {
                    let on_refusal = wasm_bindgen::closure::Closure::once(refused);
                    let _ = promise.catch(&on_refusal);
                    on_refusal.forget();
                }
                ctx.pointer_moved(middle());
            }
            _ => refused(wasm_bindgen::JsValue::NULL),
        }
    };
    let on_leave = move |_: leptos::ev::MouseEvent| {
        if ctx.looking.get_untracked() {
            return;
        }
        drag.set_value(None);
        ctx.arm(None);
        ctx.pointer_moved(None);
    };
    let on_wheel = move |ev: leptos::ev::WheelEvent| {
        ev.prevent_default();
        ctx.zoom_camera(ev.delta_y() as f32);
    };

    let current = ctx.current;
    let designs = ctx.designs;
    let status = ctx.status;
    // The designs to list: those matching the filter, by name, and how many
    // more there are than fit.
    let filter = RwSignal::new(String::new());
    let listed = Memo::new(move |_| {
        let needle = filter.get().trim().to_lowercase();
        let mut list: Vec<Summary> =
            designs.get().into_iter().filter(|d| needle.is_empty() || d.name.to_lowercase().contains(&needle)).collect();
        list.sort_by_cached_key(|d| d.name.to_lowercase());
        let more = list.len().saturating_sub(DESIGN_ROWS);
        list.truncate(DESIGN_ROWS);
        (list, more)
    });
    view! {
        <div class="app"
             class:left-closed=move || !left_open.get()
             class:right-closed=move || !right_open.get() || current.get().is_none()
             class:looking=move || ctx.looking.get()>
            <Show when=move || ctx.deleting.get()>
                <div class="dialog-back" on:click=move |_| ctx.deleting.set(false)>
                    <div class="dialog" on:click=|ev| ev.stop_propagation()>
                        <h2>"Delete this blueprint?"</h2>
                        <p>
                            <strong>{move || ctx.current.with(|c| c.as_ref().map(|s| s.name.clone()).unwrap_or_default())}</strong>
                            " (" {move || ctx.current.with(|c| thousands(c.as_ref().map_or(0, |s| s.blocks)))} " blocks) is removed from the shipyard, with its docked entities and its sync history."
                        </p>
                        <Show when=move || ctx.current.with(|c| c.as_ref().and_then(|s| ctx.sync_of(&s.id))) == Some(SyncStatus::Synced)>
                            <p class="empty">"The game server has a copy of it. That copy stays there: the shipyard never deletes in the game, and does not bring it back here unless it changes there."</p>
                        </Show>
                        <Show when=move || ctx.current.with(|c| c.as_ref().and_then(|s| ctx.sync_of(&s.id))) == Some(SyncStatus::Waiting)>
                            <p class="empty">"If the game server has an older copy of it, that stays there: the shipyard never deletes in the game."</p>
                        </Show>
                        <p class="empty">"The files are kept in the server's trash folder, so an administrator can still put them back."</p>
                        <div class="row">
                            <button class="danger" on:click=move |_| ctx.delete_design()>"Delete"</button>
                            <button class="current" on:click=move |_| ctx.deleting.set(false)>"Cancel"</button>
                        </div>
                    </div>
                </div>
            </Show>
            <Show when=move || guide.get()>
                <account::GameGuide ctx open=guide/>
            </Show>
            <Show when=move || asking.with(Option::is_some)>
                <div class="dialog-back" on:click=move |_| asking.set(None)>
                    <div class="dialog" on:click=|ev| ev.stop_propagation()>
                        <h2>"New design, or replace this one?"</h2>
                        <p>
                            {move || asking.with(|a| a.as_ref().map(|(name, _)| name.clone()).unwrap_or_default())}
                            " can become a design of its own, or take the place of "
                            <strong>{move || open_name().unwrap_or_default()}</strong>
                            ", the design on screen."
                        </p>
                        <p class="empty">"Replaced, the design keeps its name and its link with the game; what it holds now is kept as a version in its history, and can be put back from there."</p>
                        <div class="row">
                            <button class="current" on:click=move |_| { if let Some((name, bytes)) = asking.get_untracked() { asking.set(None); send_blueprint(name, bytes, false); } }>"Make a new design"</button>
                            <button on:click=move |_| { if let Some((name, bytes)) = asking.get_untracked() { asking.set(None); send_blueprint(name, bytes, true); } }>
                                {move || format!("Replace {}", open_name().unwrap_or_default())}
                            </button>
                            <button on:click=move |_| asking.set(None)>"Cancel"</button>
                        </div>
                    </div>
                </div>
            </Show>
            <Show when=move || choosing.get().is_some()>
                <div class="dialog-back" on:click=move |_| choosing.set(None)>
                    <div class="dialog" on:click=|ev| ev.stop_propagation()>
                        {move || choosing.get().map(|read| {
                            let name = read.name.clone();
                            let job = read.job.clone();
                            let hull = read.blocks;
                            let piece_job = job.clone();
                            view! {
                                <h2>{format!("What to take from {name}?")}</h2>
                                <p class="empty">"A turret is docked onto a new turret axis, with its barrels, links and AI settings: click where the axis goes, preview it, then confirm. Its hull blocks are placed like a model, and locked in."</p>
                                <ul class="pick-list">
                                    {read.dockable.into_iter().map(|d| {
                                        let kind = if d.turret { "Turret" } else { "Docked entity" };
                                        let number = d.path.strip_prefix("ATTACHED_").and_then(|n| n.parse::<u32>().ok()).map_or(String::new(), |n| format!(" {}", n + 1));
                                        let (title, label) = if d.path.is_empty() {
                                            (format!("{name}, as a turret"), name.clone())
                                        } else {
                                            (format!("{kind}{number}"), format!("{}{number} of {name}", kind.to_lowercase()))
                                        };
                                        let with = match d.docked {
                                            0 => String::new(),
                                            1 => ", with 1 docked part".to_string(),
                                            n => format!(", with {n} docked parts"),
                                        };
                                        let outside = work::Outside { job: job.clone(), path: d.path.clone(), label, rail_ty: d.rail_ty };
                                        view! {
                                            <li>
                                                <button on:click=move |_| { choosing.set(None); ctx.start_docking(outside.clone()); }>
                                                    {title}
                                                    <span class="empty">{format!(" {} blocks{with}: dock it", thousands(d.blocks))}</span>
                                                </button>
                                            </li>
                                        }
                                    }).collect_view()}
                                    <Show when=move || { hull > 0 }>
                                        {
                                            let piece_job = piece_job.clone();
                                            view! {
                                                <li>
                                                    <button on:click=move |_| { choosing.set(None); ctx.add_piece(work::PieceFrom::Source(piece_job.clone())); }>
                                                        "Its hull blocks"
                                                        <span class="empty">{format!(" {} blocks, without turrets or core: place them", thousands(hull))}</span>
                                                    </button>
                                                </li>
                                            }
                                        }
                                    </Show>
                                </ul>
                                <div class="row">
                                    <button class="current" on:click=move |_| choosing.set(None)>"Cancel"</button>
                                </div>
                            }
                        })}
                    </div>
                </div>
            </Show>
            <Show when=move || picking.get()>
                <div class="dialog-back" on:click=move |_| picking.set(false)>
                    <div class="dialog" on:click=|ev| ev.stop_propagation()>
                        <h2>"Add a saved design"</h2>
                        <p class="empty">"Its hull blocks are put above the entity on screen, with their links (weapon groups and the like), to move into place and lock in. If it has turrets, or is a turret, you can choose to dock one onto a new turret axis instead."</p>
                        <input type="search" placeholder="Filter by name" prop:value=move || pick_filter.get() on:input=move |ev| pick_filter.set(event_target_value(&ev))/>
                        <ul class="pick-list">
                            {move || pickable.get().0.into_iter().map(|d| {
                                let id = d.id.clone();
                                let kind = if d.entity_type == Some(yard_core::convert::STATION) { "station" } else { "ship" };
                                view! {
                                    <li>
                                        <button on:click=move |_| { picking.set(false); pick_design(id.clone()); }>
                                            {d.name.clone()}
                                            <span class="empty">{format!(" {kind}, {} blocks", thousands(d.blocks))}</span>
                                        </button>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                        <Show when=move || { pickable.get().1 > 0 }>
                            <p class="empty">{move || format!("{} more; type to narrow the list.", pickable.get().1)}</p>
                        </Show>
                        <div class="row">
                            <button class="current" on:click=move |_| picking.set(false)>"Cancel"</button>
                        </div>
                    </div>
                </div>
            </Show>
            <Show when=move || import.get().is_some()>
                <div class="dialog-back">
                    <div class="dialog with-preview">
                      <div class="preview">
                        <div class="preview-view" node_ref=preview_holder></div>
                        <p class="empty">{move || preview_note.get()}</p>
                        <p class="empty forward-key" title="Forward in the game is +Z: where the ship flies when you push forward, and where its core faces. If the arrow points out of the model's side or back, change \"Turn the nose\" until it leaves through the nose.">
                            <span class="arrow">"→"</span>" The green arrow points forward in the game, and the green frame is the front end. Use \"Turn the nose\" if that is not the model's nose."
                        </p>
                      </div>
                      <div class="options">
                        <h2>{move || if into.get() { "Add a 3D model to the design" } else if as_station.get() { "Make a station from a 3D model" } else { "Make a ship from a 3D model" }}</h2>
                        <Show when=move || into.get()>
                            <p class="empty">"It is cut into blocks and put above the entity on screen. Move it into place there, then lock it in; until then nothing changes."</p>
                        </Show>
                        <p class="empty">
                            {move || import.get().map(|(name, bytes)| format!("{name}, {} KB. The model is cut into blocks, coloured with the nearest hull colour.", bytes.len() / 1024)).unwrap_or_default()}
                        </p>
                        <label>"Length of the longest side, in blocks"
                            // The number is taken as it is typed when it is in range, and
                            // the field is left alone while it is typed: clamping on every
                            // key turns the "1" of "1054" into a 4. Out of range, it is
                            // brought into range when the field is left.
                            <input type="number" min="4" max="8192" prop:value=move || size.get().to_string()
                                   on:input=move |ev| {
                                       if let Ok(n) = event_target_value(&ev).parse::<u32>() {
                                           if (4..=8192).contains(&n) {
                                               size.set(n);
                                           }
                                       }
                                   }
                                   on:change=move |ev| {
                                       let n = event_target_value(&ev).parse::<u32>().unwrap_or_else(|_| size.get_untracked()).clamp(4, 8192);
                                       size.set(n);
                                       event_target::<web_sys::HtmlInputElement>(&ev).set_value(&n.to_string());
                                   }/>
                        </label>
                        {move || model_size.get().map(|own| {
                            let widest = own.iter().copied().fold(0.0, f64::max);
                            if widest <= 0.0 {
                                return ().into_any();
                            }
                            // The sides the ship gets at the length asked for, as the import cuts them.
                            let scale = f64::from(size.get()) / widest;
                            let [w, h, l] = own.map(|side| ((side * scale - 1e-6).ceil() as u32).clamp(1, size.get()));
                            let side = |n: f64| if n >= 100.0 { format!("{n:.0}") } else if n >= 10.0 { format!("{n:.1}") } else { format!("{n:.2}") };
                            let as_is = widest.round() as u32;
                            let fits = (4.0..=8192.0).contains(&widest.round());
                            view! {
                                <p class="empty model-size">
                                    {format!("The ship will be {w} wide, {h} high and {l} long, in blocks. In its file the model is {} x {} x {}. ", side(own[0]), side(own[1]), side(own[2]))}
                                    {if fits {
                                        view! { <button title="Sets the length so that one unit of the file is one block (a block is one metre)" disabled=move || size.get() == as_is on:click=move |_| size.set(as_is)>{format!("Use the file's size: {as_is} blocks")}</button> }.into_any()
                                    } else {
                                        view! { <span>"That is outside the 4 to 8192 blocks a ship can be long, so the length is yours to choose."</span> }.into_any()
                                    }}
                                </p>
                            }.into_any()
                        })}
                        <Show when=large>
                            <p class="empty">
                                "A large ship takes a while to cut and can be millions of blocks even hollow (a hull 4096 long came to about 11 million). Results over 40 million blocks are refused."
                            </p>
                        </Show>
                        <label class="check">
                            <input type="checkbox" prop:checked=move || solid.get() on:change=move |ev| solid.set(event_target_checked(&ev))/>
                            "Solid inside (otherwise a hollow shell)"
                        </label>
                        <Show when=move || !solid.get()>
                            <label title="Walls thicker than one block hold together where the surface slants, and smoothing has room to work on them">
                                {move || format!("Shell thickness: {}", match shell.get() { 1 => "1 block".to_string(), n => format!("{n} blocks") })}
                                <input type="range" min="1" max=MAX_SHELL.to_string() step="1" prop:value=move || shell.get().to_string()
                                       on:input=move |ev| shell.set(event_target_value(&ev).parse().unwrap_or(1))/>
                            </label>
                        </Show>
                        <label class="check" title="A barrel or a deck that leans by a block or so over its whole length is laid flat, so it does not jump over by one block halfway along. Turn it off to cut the model exactly as it lies.">
                            <input type="checkbox" prop:checked=move || straighten.get() on:change=move |ev| straighten.set(event_target_checked(&ev))/>
                            "Straighten faces that are nearly flat"
                        </label>
                        <Show when=move || !into.get() && !as_station.get()>
                            <label class="check" title="Where the file keeps a turret as an object of its own, named for what it is (turret, gun, cannon), it becomes a docked entity on a turret axis; objects named barrel, or long thin ones on the turret, are docked to the turret in turn so they can tilt. Files that do not name their parts come out as one hull: use the Make turret tool on those.">
                                <input type="checkbox" prop:checked=move || find_turrets.get() on:change=move |ev| find_turrets.set(event_target_checked(&ev))/>
                                "Make turrets and their barrels docked entities, where the file names them"
                        </label>
                        <label class="check" title="In the preview, each turret the import would dock gets an orange outline and its barrels a blue one">
                            <input type="checkbox" prop:checked=move || outline_docks.get() prop:disabled=move || !find_turrets.get() on:change=move |ev| outline_docks.set(event_target_checked(&ev))/>
                            "Outline the docked turrets and barrels in the preview"
                            </label>
                        </Show>
                        <label title="Whole blocks only gives stairs wherever the model slants. With wedges, corners, tetras and heptas, each block the surface cuts through gets the shape that fits the model there (a wall slanting across all three directions comes out as heptas and tetras, flush), and the steps that are left are smoothed as the Smooth tool does. Slabs add blocks a quarter, a half and three quarters thick where the surface lies nearly flat, and ramp the treads of shallow steps.">"Block shapes"
                            <select on:change=move |ev| shapes.set(event_target_value(&ev))>
                                <option value="cubes" selected=move || shapes.get() == "cubes">"Whole blocks only"</option>
                                <option value="slopes" selected=move || shapes.get() == "slopes">"Wedges, corners, tetras and heptas too"</option>
                                <option value="slabs" selected=move || shapes.get() == "slabs">"Those, and slabs on gentle slopes"</option>
                            </select>
                        </label>
                        <p class="empty">"The Smooth tool (6) can smooth further afterwards: \"Smooth whole entity\" goes over the whole ship, as many times as you like."</p>
                        <label>"Which way is up in the file"
                            <select on:change=move |ev| up.set(event_target_value(&ev))>
                                <option value="auto" selected=move || up.get() == "auto">"The file type's usual way"</option>
                                <option value="y" selected=move || up.get() == "y">"Y is up (glTF, OBJ, FBX)"</option>
                                <option value="z" selected=move || up.get() == "z">"Z is up (Blender, STL, 3MF)"</option>
                            </select>
                        </label>
                        <label>"Turn the nose"
                            <select on:change=move |ev| quarter.set(event_target_value(&ev).parse().unwrap_or(0))>
                                <option value="0" selected=move || quarter.get() == 0>"As it is"</option>
                                <option value="1" selected=move || quarter.get() == 1>"A quarter turn to the left"</option>
                                <option value="2" selected=move || quarter.get() == 2>"Around"</option>
                                <option value="3" selected=move || quarter.get() == 3>"A quarter turn to the right"</option>
                            </select>
                        </label>
                        <label class="check">
                            <input type="checkbox" prop:checked=move || mirror.get() on:change=move |ev| mirror.set(event_target_checked(&ev))/>
                            "Swap left and right"
                        </label>
                        <label class="check" class:hidden=move || into.get() title="A station has no core and stays where it is put; the game spawns it with the stations">
                            <input type="checkbox" prop:checked=move || as_station.get() on:change=move |ev| as_station.set(event_target_checked(&ev))/>
                            "Make a station instead of a ship"
                        </label>
                        <div class="row">
                            <button class:current=move || !(replacing.get() && !into.get() && open_name().is_some()) disabled=move || importing.get() on:click=move |_| do_import(false)>
                                {move || if importing.get() { "Working..." } else if into.get() { "Cut it out and place it" } else if open_name().is_some() { if as_station.get() { "Make a new station" } else { "Make a new ship" } } else if as_station.get() { "Make the station" } else { "Make the ship" }}
                            </button>
                            <Show when=move || !into.get() && open_name().is_some()>
                                <button disabled=move || importing.get() class:current=move || replacing.get()
                                        title="The design on screen keeps its name and gets these blocks; what it holds now is kept as a version in its history"
                                        on:click=move |_| do_import(true)>
                                    {move || format!("Replace {}", open_name().unwrap_or_default())}
                                </button>
                            </Show>
                            <button disabled=move || importing.get() on:click=move |_| import.set(None)>"Cancel"</button>
                        </div>
                      </div>
                    </div>
                </div>
            </Show>
            <header class="bar">
                <button class="ghost" class:current=move || left_open.get() title="Show or hide the designs panel. Tab hides and shows both panels."
                        on:click=move |_| set_left(!left_open.get_untracked())>"☰"</button>
                <img class="logo" src="/logo.svg" alt="" width="24" height="24"/>
                <h1>"Shipyard"</h1>
                <div class="menu-back" class:hidden=move || menu.get().is_none() on:click=move |_| menu.set(None)></div>
                // What "Replace..." under the design's name opens.
                <input id="replace-file" type="file" class="hidden" on:change=move |ev| on_file(ev, true)/>
                <div class="menu">
                    <button class:current=move || menu.get() == Some("new") title="Start a ship or station, or upload a blueprint or a 3D model"
                            on:click=move |_| menu.update(|m| *m = if *m == Some("new") { None } else { Some("new") })>"New ▾"</button>
                    <div class="menu-pop" class:hidden=move || menu.get() != Some("new")>
                        <input class="name" type="text" placeholder="New design name" maxlength="48"
                               prop:value=move || new_name.get()
                               on:input=move |ev| new_name.set(event_target_value(&ev))
                               on:keydown=move |ev: leptos::ev::KeyboardEvent| if ev.key() == "Enter" { menu.set(None); create(false) }/>
                        <div class="row">
                            <button title="A new ship: just its core" on:click=move |_| { menu.set(None); create(false) }>"New ship"</button>
                            <button title="A new space station: a Build Block to build from, as in the game" on:click=move |_| { menu.set(None); create(true) }>"New station"</button>
                        </div>
                        <div class="menu-rule"></div>
                        <label class="button" title="A blueprint (.sment) is taken as it is; a 3D model is cut into blocks, with a preview of the result">
                            "Upload blueprint or 3D model"
                            <input type="file" on:change=move |ev| { menu.set(None); on_file(ev, false) }/>
                        </label>
                        <Show when=move || open_name().is_some()>
                            <label class="button" title="The design on screen keeps its name, its link to the game and its history, and gets what the file holds. What it holds now is kept as a version in its history.">
                                {move || format!("Replace {} with a file", open_name().unwrap_or_default())}
                                <input type="file" on:change=move |ev| { menu.set(None); on_file(ev, true) }/>
                            </label>
                        </Show>
                    </div>
                </div>
                <Show when=move || current.get().is_some()>
                    <div class="menu">
                        <button class:current=move || menu.get() == Some("add") title="Place a blueprint, a 3D model or a saved design in the entity on screen"
                                on:click=move |_| menu.update(|m| *m = if *m == Some("add") { None } else { Some("add") })>"Add ▾"</button>
                        <div class="menu-pop" class:hidden=move || menu.get() != Some("add")>
                            <label class="button" title="Place a blueprint (.sment) or a 3D model (cut into blocks) in the entity on screen: move it, turn it, then lock it in">
                                "Add a blueprint or model"
                                <input type="file" on:change=move |ev| { menu.set(None); on_piece_file(ev) }/>
                            </label>
                            <button title="Place the main entity of one of the designs here in the entity on screen: move it, turn it, then lock it in"
                                    on:click=move |_| { menu.set(None); pick_filter.set(String::new()); picking.set(true); }>"Add a saved design"</button>
                        </div>
                    </div>
                    <a class="button" download title="Download the design as a blueprint file for the game"
                       href=move || current.get().map(|s| format!("/api/designs/{}/file", s.id)).unwrap_or_default()>
                        "Download .sment"
                    </a>
                    <span class="pair">
                        <button title="Undo (Ctrl+Z)"
                                disabled=move || ctx.viewing.get().is_some() || ctx.history.get().is_some_and(|(undo, _)| undo == 0)
                                on:click=move |_| ctx.history_step(Op::Undo)>"Undo"</button>
                        <button title="Redo (Ctrl+Shift+Z)"
                                disabled=move || ctx.viewing.get().is_some() || ctx.history.get().is_some_and(|(_, redo)| redo == 0)
                                on:click=move |_| ctx.history_step(Op::Redo)>"Redo"</button>
                    </span>
                    <span class="sync" class:busy=move || { ctx.pending.get() != 0 }>{move || if ctx.pending.get() > 0 { "Saving..." } else { "Saved" }}</span>
                </Show>
                <Show when=move || current.get().is_some()>
                    <chat::Assistant ctx/>
                </Show>
                <span class="status" class:error=move || status.get().1 title=move || status.get().0>{move || status.get().0}</span>
                <Show when=move || !loaded_now().is_empty()>
                    <button class="primary" disabled=move || { let on = current.get().map(|s| s.id); loaded_now().iter().all(|l| l.4.is_some() && l.4 == on) }
                            title=move || {
                                let on = current.get().map(|s| s.id);
                                let all = loaded_now();
                                if all.iter().all(|l| l.4.is_some() && l.4 == on) {
                                    return "The design loaded in the shipyard is the one open here.".to_string();
                                }
                                let names: Vec<String> = all.iter().map(|l| format!("\"{}\" in the shipyard of {}", l.2, l.1)).collect();
                                let how = if all.iter().any(|l| l.4.is_none()) { " A design that is not here yet is brought over as a new design of yours and kept in step with the shipyard's." } else { "" };
                                format!("Open the design the game's shipyard has loaded right now: {}.{how}", names.join(", "))
                            }
                            on:click=move |_| open_loaded()>"Open shipyard design"</button>
                </Show>
                <button class="ghost game" class:away=move || ctx.game.get().seconds_ago.is_none_or(|s| s > 45)
                        title="How to get a shipyard of the game onto this page, step by step"
                        on:click=move |_| guide.set(true)>
                    {move || Some(game_line(&ctx.game.get())).filter(|line| !line.is_empty()).unwrap_or_else(|| "Shipyards in the game".into())}
                </button>
                <account::AccountMenu/>
                <Show when=move || current.get().is_some()>
                    <button class="ghost" class:current=move || right_open.get() title="Show or hide the tools panel. Tab hides and shows both panels."
                            on:click=move |_| set_right(!right_open.get_untracked())>"Tools"</button>
                </Show>
            </header>
            <JobBar ctx/>
            <PiecePanel ctx/>
            <div class="main">
                <aside class="side">
                    <Show when=move || current.get().is_some()>
                        <DesignInfo ctx/>
                    </Show>
                    <div class="designs">
                        <Show when=move || game_yards.with(|y| !y.is_empty())>
                            <h2 title="Shipyards on stations the game has loaded right now, and the designs they hold">"In the game's shipyards"</h2>
                            {move || game_yards.get().into_iter().map(|y| {
                                use yard_core::api::YardState;
                                let state = match y.state {
                                    YardState::Idle => "nothing loaded".to_string(),
                                    YardState::Loaded => y.loaded.as_ref().and_then(|uid| y.designs.iter().find(|d| d.uid == *uid)).map_or("a design loaded".into(), |d| format!("\"{}\" loaded", d.name)),
                                    YardState::Busy => "busy".to_string(),
                                };
                                let yard_id = y.id.clone();
                                let none = y.designs.is_empty();
                                let loaded_uid = y.loaded.clone().filter(|_| y.state == YardState::Loaded);
                                view! {
                                    <div class="game-yard">
                                        <div class="yard-name">{format!("{} · shipyard at {}, {}, {}", y.station, y.at[0], y.at[1], y.at[2])} <small>{format!(" ({state})")}</small></div>
                                        {none.then(|| view! { <div class="empty yard-name">"It holds no design. Make one at its computer in the game, or open a design here and link it."</div> })}
                                        {y.designs.into_iter().map(|d| {
                                            let (yard, uid) = (yard_id.clone(), d.uid.clone());
                                            // The design the shipyard has loaded right now stands out.
                                            let loaded = loaded_uid.as_deref() == Some(d.uid.as_str());
                                            let tag = loaded.then(|| view! { <small class="loaded-now" title="The shipyard has this design loaded right now">" loaded"</small> });
                                            match d.design.clone() {
                                                Some(id) => view! {
                                                    <div class="yard-design">
                                                        <span>{d.name.clone()}{tag}</span>
                                                        <button class:primary=loaded title="Open the design here that is linked to it" on:click=move |_| ctx.open_design(id.clone(), true)>"Open"</button>
                                                    </div>
                                                }.into_any(),
                                                None => view! {
                                                    <div class="yard-design">
                                                        <span>{d.name.clone()}{tag}</span>
                                                        <button class:primary=loaded title="Make a design here from the shipyard's, yours, and keep the two in step from then on"
                                                                on:click=move |_| bring(yard.clone(), uid.clone())>"Bring here"</button>
                                                    </div>
                                                }.into_any(),
                                            }
                                        }).collect_view()}
                                    </div>
                                }
                            }).collect_view()}
                        </Show>
                        <h2>"Designs" <small>{move || designs.with(|d| if d.is_empty() { String::new() } else { format!(" {}", d.len()) })}</small></h2>
                        <Show when=move || designs.get().is_empty()>
                            <p class="empty">"Nothing here yet. Open New, above, to start a ship or station, or to upload a blueprint."</p>
                        </Show>
                        <Show when=move || { designs.with(|d| d.len() > 8) }>
                            <input class="search" type="search" placeholder="Filter designs"
                                   prop:value=move || filter.get()
                                   on:input=move |ev| filter.set(event_target_value(&ev))/>
                        </Show>
                        <For each=move || listed.get().0 key=|d| (d.id.clone(), d.blocks, d.name.clone(), d.sync, d.owner.clone(), d.read_only, d.yard.clone().map(|y| (y.station, y.at, y.in_step))) let:d>
                            {
                                let id = d.id.clone();
                                let id_for_class = d.id.clone();
                                view! {
                                    <button class="design"
                                            class:current=move || current.get().is_some_and(|c| c.id == id_for_class)
                                            on:click=move |_| ctx.open_design(id.clone(), true)>
                                        {d.name.clone()}
                                        <small>
                                            {(d.entity_type == Some(yard_core::convert::STATION)).then_some("Station, ")}
                                            {thousands(d.blocks)} " blocks"
                                            {d.owner.clone().map(|owner| format!(" · {owner}"))}
                                            {d.yard.clone().map(|y| view! {
                                                <span class="yard-tag" class:waiting=!y.in_step title=y.status.clone()>
                                                    {format!("⚓ {} · shipyard at {}, {}, {}", y.station, y.at[0], y.at[1], y.at[2])}
                                                </span>
                                            })}
                                            {d.read_only.then_some(" · view only")}
                                            {d.sync.map(|s| view! {
                                                <span class="sync" class:waiting=s == SyncStatus::Waiting
                                                      class:off=matches!(s, SyncStatus::Off | SyncStatus::Gone)>
                                                    {sync_label(s)}
                                                </span>
                                            })}
                                        </small>
                                    </button>
                                }
                            }
                        </For>
                        <Show when=move || { listed.get().1 > 0 }>
                            <p class="empty">{move || listed.get().1} " more. Type in the filter to narrow the list."</p>
                        </Show>
                    </div>
                </aside>
                <section class="view">
                    <canvas node_ref=canvas_ref
                            on:mousedown=on_down on:mousemove=on_move on:mouseup=on_up on:mouseleave=on_leave on:dblclick=on_double
                            on:wheel=on_wheel on:contextmenu=move |ev: leptos::ev::MouseEvent| ev.prevent_default()/>
                    <Show when=move || current.get().is_none()>
                        <div class="drop">"Open New, top left, to start a ship or station, or to upload a StarMade blueprint (.sment) or a 3D model."</div>
                    </Show>
                    {move || ctx.viewing.get().map(|v| view! { <VersionBanner version=v ctx/> })}
                    {move || ctx.core_preview.get().map(|p| view! { <CorePreviewBanner preview=p ctx/> })}
                    <Show when=move || ctx.looking.get()>
                        <div class="crosshair"></div>
                    </Show>
                    <syspanel::StatsBar ctx/>
                    <Show when=move || current.get().is_some() && ctx.entity_path.get() != work::WHOLE>
                        <panel::BrushPanel ctx/>
                    </Show>
                    <Show when=move || ctx.brush_shown.get() && current.get().is_some() && ctx.entity_path.get() != work::WHOLE>
                        <div class="brush-badge">
                            {move || {
                                let b = ctx.brush.get();
                                let shape = match ctx.brush_shape.get() {
                                    work::BrushShape::Cube => "Cube",
                                    work::BrushShape::Cylinder => "Cylinder",
                                    work::BrushShape::Sphere => "Sphere",
                                };
                                let hollow = if ctx.brush_hollow.get() { "Hollow " } else { "" };
                                let centred = if ctx.brush_centred.get() { ", centred" } else { "" };
                                format!("{hollow}{shape} brush {} × {} × {}{centred}", b[0], b[1], b[2])
                            }}
                        </div>
                    </Show>
                    <div class="hint">
                        <div class="hover">{move || ctx.hover.get()}</div>
                        {move || if ctx.looking.get() {
                            "Mouse look: move the mouse to look round, click to use the tool on the block in the middle, W A S D E Q to move, Esc to stop".to_string()
                        } else if ctx.entity_path.get() == work::WHOLE {
                            "The whole design: for looking at, and for swapping a material everywhere (right)".to_string()
                        } else {
                            format!("{}. Middle-click picks a block", ctx.tool.get().help(ctx.swap.get()))
                        }}
                        {move || if ctx.looking.get() {
                            "."
                        } else if ctx.mouse_look.get() {
                            ". Drag to rotate, right-drag or shift-drag to pan, scroll to zoom, W A S D E Q to move, double-click for mouse look."
                        } else {
                            ". Drag to rotate, right-drag or shift-drag to pan, scroll to zoom, W A S D E Q to move."
                        }}
                    </div>
                </section>
                <Show when=move || current.get().is_some()>
                    <Show when=move || ctx.entity_path.get() == work::WHOLE fallback=move || view! { <panel::BuildPanel ctx/> }>
                        <panel::DockPanel ctx/>
                    </Show>
                </Show>
            </div>
        </div>
    }
}

/// The open design's link to a design held in a shipyard in the game, or the
/// way to make one.
#[component]
fn YardLink(ctx: Ctx) -> impl IntoView {
    view! {
        <div class="yard">
            {move || match (ctx.yard.get(), ctx.yards.get()) {
                (Some(link), _) => view! {
                    <div title="This design and a design held in a shipyard in the game follow each other while that design is loaded in its shipyard">
                        "Linked to "
                        {link.name.clone().map_or_else(|| "a new design".to_string(), |n| format!("\"{n}\""))}
                        " in the shipyard of " {link.station.clone()}
                        {format!(" (at {}, {}, {})", link.at[0], link.at[1], link.at[2])}
                    </div>
                    <div class="sync" class:waiting=!link.in_step>{link.status.clone()}</div>
                    {match link.space {
                        Some(room) => {
                            let sides = ["-X", "+X", "-Y", "+Y", "-Z", "+Z"];
                            let over: Vec<String> = (0..6).filter(|s| room.over[*s] > 0)
                                .map(|s| format!("{} past the {} end", room.over[s], sides[s])).collect();
                            let size = [0, 1, 2].map(|i| room.max[i] - room.min[i] + 1);
                            // How the design lies in the station: where each of the station's axes points among its blocks.
                            let toward = |axis: [i8; 3]| axis.iter().position(|v| *v != 0).map(|a| format!("{}{}", if axis[a] > 0 { "+" } else { "-" }, ["X", "Y", "Z"][a]));
                            let lies = match (toward(room.station[0]), toward(room.station[1]), toward(room.station[2])) {
                                (Some(x), Some(y), Some(z)) => Some(format!("Anchor: at the design's core, orientation {}. The station's up (+Y) is the design's {y}; its +X is the design's {x} and its +Z the design's {z}.", room.orientation)),
                                _ => None,
                            };
                            let too_big = !over.is_empty();
                            let fits = match (too_big, room.axis) {
                                (true, _) => format!("Too big for the shipyard: {} (blocks of the main entity).", over.join(", ")),
                                (false, Some(axis)) => format!("Fits the shipyard along {}, the length the game tests.", ["X", "Y", "Z"][axis as usize % 3]),
                                (false, None) => "Fits the shipyard.".to_string(),
                            };
                            view! {
                                <label class="check" title="Draws the room the shipyard's arcs span around this design, placed as the game docks it: the core in the shipyard's anchor block. A side the design sticks out of is crossed in red. The anchor is boxed in orange at the core, with arrows for the station's axes: X red, Y (up) green, Z blue. Shown on the main entity and on the whole design.">
                                    <input type="checkbox" prop:checked=move || ctx.yard_outline.get()
                                           on:change=move |ev| { ctx.yard_outline.set(event_target_checked(&ev)); ctx.refresh_overlay(); ctx.redraw(); }/>
                                    {format!("Show the shipyard's room ({} x {} x {})", size[0], size[1], size[2])}
                                </label>
                                <div class="sync" class:waiting=too_big>{fits}</div>
                                {lies.map(|text| view! { <div class="note">{text}</div> })}
                            }.into_any()
                        }
                        None => view! {
                            <div class="note" title="The game says how big a shipyard is while its station is loaded: a player has to be near it.">"The shipyard's room shows here once the game reports it."</div>
                        }.into_any(),
                    }}
                    {(!link.in_step).then(|| view! {
                        <button class="link" title="This design takes the place of the shipyard's, whatever that one holds, as soon as the shipyard has nothing loaded. Use it when the game will not load the shipyard's design, for instance because its core is in the wrong place."
                                on:click=move |_| ctx.push_yard()>"Put this design into the shipyard"</button>
                    })}
                    <button class="link" title="Stop following the shipyard design; both keep what they hold"
                            on:click=move |_| ctx.unlink_yard()>"Unlink from the shipyard"</button>
                }.into_any(),
                (None, None) => view! {
                    <button class="link" title="Keep this design in step with a design held in a shipyard in the game"
                            on:click=move |_| ctx.pick_yard(true)>"Link to a shipyard design..."</button>
                }.into_any(),
                (None, Some(yards)) => view! { <YardPicker ctx=ctx yards=yards/> }.into_any(),
            }}
        </div>
    }
}

/// The game's shipyards and the designs they hold, to link the open design to.
#[component]
fn YardPicker(ctx: Ctx, yards: Vec<yard_core::api::GameYard>) -> impl IntoView {
    use yard_core::api::{YardKeep, YardState};
    let empty = yards.is_empty();
    view! {
        <div class="yard-pick">
            <div class="row">
                <b>"Link to a shipyard design"</b>
                <button class="link" on:click=move |_| ctx.pick_yard(false)>"Cancel"</button>
            </div>
            {empty.then(|| view! {
                <p class="empty note">"The game reports no shipyards yet. A shipyard shows up here while its station is loaded in the game (a player is near it) and belongs to the faction of the sync's owner."</p>
            })}
            {yards.into_iter().map(|y| {
                let free = y.state == YardState::Idle;
                let yard_id = y.id.clone();
                let state = match y.state {
                    YardState::Idle => "free".to_string(),
                    YardState::Loaded => y.loaded.as_ref().and_then(|uid| y.designs.iter().find(|d| d.uid == *uid)).map_or("a design loaded".into(), |d| format!("\"{}\" loaded", d.name)),
                    YardState::Busy => "busy".to_string(),
                };
                view! {
                    <div class="yard-one">
                        <div class="yard-name">{format!("{}, shipyard at {}, {}, {}", y.station, y.at[0], y.at[1], y.at[2])} <small>{format!(" ({state})")}</small></div>
                        {y.designs.into_iter().map(|d| {
                            let (here, there) = (yard_id.clone(), yard_id.clone());
                            let (uid_here, uid_there) = (d.uid.clone(), d.uid.clone());
                            view! {
                                <div class="yard-design">
                                    <span>{d.name.clone()}</span>
                                    <button title="This design replaces the shipyard's design, and they follow each other from then on"
                                            on:click=move |_| ctx.link_yard(here.clone(), Some(uid_here.clone()), YardKeep::Here)>"Send this one"</button>
                                    <button title="The shipyard's design replaces this one (what this one holds now is kept as a separate design), and they follow each other from then on"
                                            on:click=move |_| ctx.link_yard(there.clone(), Some(uid_there.clone()), YardKeep::Shipyard)>"Take the shipyard's"</button>
                                </div>
                            }
                        }).collect_view()}
                        <button class="yard-new" disabled=!free
                                title=if free { "Make a new design in this shipyard from this one" } else { "The shipyard has a design loaded; unload it in the game to make a new one here" }
                                on:click=move |_| ctx.link_yard(yard_id.clone(), None, YardKeep::Here)>"New design in this shipyard"</button>
                    </div>
                }
            }).collect_view()}
            <p class="empty note">"Changes move while the design is loaded in its shipyard. A design is replaced in the shipyard by unloading it, making a new one from the game's catalog and removing the old one; this needs one free slot in the shipyard's inventory."</p>
        </div>
    }
}

/// The side panel for the open design: its entities, block totals and warnings.
/// It stays in place while the design changes under it, so what is unfolded
/// or scrolled to stays so through every edit.
/// How far the work the server is doing for the page has got, with a way to stop it.
#[component]
fn JobBar(ctx: Ctx) -> impl IntoView {
    let status = move || ctx.job.with(|j| j.as_ref().and_then(|j| j.status.clone()));
    let fraction = move || status().filter(|s| s.total > 0).map(|s| (s.done as f64 / s.total as f64).clamp(0.0, 1.0));
    view! {
        <Show when=move || ctx.job.with(Option::is_some)>
            <div class="job" role="status">
                <div class="job-line">
                    <strong>{move || ctx.job.with(|j| j.as_ref().map(|j| j.title.clone()).unwrap_or_default())}</strong>
                    <span class="job-steps" title="Which step the work is at, and how many there are">{move || status().and_then(|s| steps_line(s.stage, s.stages))}</span>
                </div>
                <div class="job-line">
                    <span>{move || status().map(|s| s.what).unwrap_or_else(|| "Starting...".into())}</span>
                </div>
                <div class="job-track" class:unknown=move || fraction().is_none()>
                    <div class="job-fill" style:width=move || fraction().map_or("30%".to_string(), |f| format!("{:.1}%", f * 100.0))></div>
                </div>
                <div class="job-line">
                    <small>
                        {move || fraction().map(|f| format!("{:.0}%", f * 100.0)).unwrap_or_default()}
                        {move || status().filter(|s| s.total > 0).map(|s| format!(" ({} of {} blocks)", thousands(s.done), thousands(s.total))).unwrap_or_default()}
                        {move || status().map(|s| format!(", {:.0} s", s.seconds)).unwrap_or_default()}
                    </small>
                    <button disabled=move || ctx.job.with(|j| j.as_ref().is_none_or(|j| j.id.is_none()))
                            title="Stop the work; nothing is changed"
                            on:click=move |_| ctx.stop_job()>"Stop"</button>
                </div>
            </div>
        </Show>
    }
}

/// Moving a piece made from a 3D model into place, and locking it in.
#[component]
fn PiecePanel(ctx: Ctx) -> impl IntoView {
    let placing = move || ctx.placing.get();
    let fit = move || placing().map(|p| p.fit).unwrap_or_default();
    let axis_input = move |axis: usize| {
        view! {
            <input type="number" class="piece-at"
                   prop:value=move || fit().at[axis].to_string()
                   on:change=move |ev| {
                       if let Ok(v) = event_target_value(&ev).trim().parse::<i32>() {
                           ctx.set_piece_at(axis, v);
                       }
                   }/>
        }
    };
    let nudge = move |label: &'static str, title: &'static str, by: [i32; 3]| {
        view! { <button title=title on:click=move |_| ctx.move_piece(by)>{label}</button> }
    };
    view! {
        <Show when=move || placing().is_some()>
            <div class="piece" role="dialog" aria-label="Placing a model">
                <div class="piece-row">
                    <strong>"Placing the model"</strong>
                    <small>{move || placing().map(|p| format!("{} blocks", thousands(p.blocks))).unwrap_or_default()}</small>
                </div>
                <div class="piece-row">
                    <span class="piece-label">"At"</span>
                    "X" {axis_input(0)} "Y" {axis_input(1)} "Z" {axis_input(2)}
                </div>
                <div class="piece-row">
                    <span class="piece-label">"Move"</span>
                    {nudge("X−", "Toward -X (left)", [-1, 0, 0])}{nudge("X+", "Toward +X (right)", [1, 0, 0])}
                    {nudge("Y−", "Down", [0, -1, 0])}{nudge("Y+", "Up", [0, 1, 0])}
                    {nudge("Z−", "Toward the back", [0, 0, -1])}{nudge("Z+", "Toward the front", [0, 0, 1])}
                    <select title="How far one press moves it" on:change=move |ev| ctx.piece_step(event_target_value(&ev).parse().unwrap_or(1))>
                        <option value="1" selected=move || placing().is_some_and(|p| p.step == 1)>"1 block"</option>
                        <option value="5" selected=move || placing().is_some_and(|p| p.step == 5)>"5 blocks"</option>
                        <option value="10" selected=move || placing().is_some_and(|p| p.step == 10)>"10 blocks"</option>
                    </select>
                </div>
                <div class="piece-row">
                    <span class="piece-label">"Turn"</span>
                    <button title="A quarter turn to the left, about the up axis (Shift+R)" on:click=move |_| ctx.turn_piece(0, true)>"⟲ Left"</button>
                    <button title="A quarter turn to the right, about the up axis (R)" on:click=move |_| ctx.turn_piece(0, false)>"⟳ Right"</button>
                    <button title="A quarter turn nose down" on:click=move |_| ctx.turn_piece(1, false)>"Nose down"</button>
                    <button title="A quarter turn nose up" on:click=move |_| ctx.turn_piece(1, true)>"Nose up"</button>
                    <button title="A quarter roll to the left" on:click=move |_| ctx.turn_piece(2, false)>"Roll ⟲"</button>
                    <button title="A quarter roll to the right" on:click=move |_| ctx.turn_piece(2, true)>"Roll ⟳"</button>
                </div>
                <div class="piece-row">
                    <label class="check">
                        <input type="checkbox" prop:checked=move || fit().mirror on:change=move |ev| ctx.mirror_piece(event_target_checked(&ev))/>
                        "Mirror (swap left and right)"
                    </label>
                </div>
                <div class="piece-row">
                    <span class="piece-label">"Overlap"</span>
                    <label class="check" title="Where the model and the design both have a block, the design's stays">
                        <input type="radio" name="piece-overlap" prop:checked=move || placing().is_some_and(|p| !p.replace) on:change=move |_| ctx.piece_replaces(false)/>
                        "Keep the design's blocks"
                    </label>
                    <label class="check" title="Where the model and the design both have a block, the model's takes its place (never the core)">
                        <input type="radio" name="piece-overlap" prop:checked=move || placing().is_some_and(|p| p.replace) on:change=move |_| ctx.piece_replaces(true)/>
                        "The model's blocks win"
                    </label>
                </div>
                <p class="empty note">"Movement keys (W A S D, arrows, Q E, Page Up/Down) move it from where you look, Shift for 10 at a time; R turns it. Enter locks it in, Esc calls it off."</p>
                <div class="piece-row">
                    <button class="current" title="Join it to the design: one step, which Undo takes back (Enter)" on:click=move |_| ctx.lock_piece()>"Lock it in"</button>
                    <button title="Take it away; nothing is changed (Esc)" on:click=move |_| {
                        ctx.cancel_piece();
                        ctx.say("Placing the model was called off; nothing was changed.");
                    }>"Cancel"</button>
                </div>
            </div>
        </Show>
    }
}

/// "Step 3 of 7, 4 to go" for a progress bar; nothing before the work has said.
fn steps_line(stage: u32, stages: u32) -> Option<String> {
    if stage == 0 || stages == 0 {
        return None;
    }
    let stage = stage.min(stages);
    let left = stages - stage;
    Some(match left {
        0 => format!("Step {stage} of {stages}, the last"),
        1 => format!("Step {stage} of {stages}, 1 to go"),
        n => format!("Step {stage} of {stages}, {n} to go"),
    })
}

/// What kind of entity the open design is, and turning it into the other.
#[component]
fn ConvertKind(ctx: Ctx) -> impl IntoView {
    let station = Memo::new(move |_| ctx.current.with(|c| c.as_ref().and_then(|s| s.entity_type)) == Some(yard_core::convert::STATION));
    view! {
        <Show when=move || ctx.converting.get()
              fallback=move || view! {
                  <div class="row">
                      <span class="empty">{move || if station.get() { "Space station" } else { "Ship" }}</span>
                      <button class="link" title="Turn this design into the other kind of entity"
                              on:click=move |_| ctx.converting.set(true)>
                          {move || if station.get() { "Make it a ship..." } else { "Make it a station..." }}
                      </button>
                  </div>
              }>
            <div class="rename">
                <p class="empty note">
                    {move || if station.get() {
                        "A ship core goes at the centre of the station, in place of any block there; move it afterwards with the Move core tool (8). Blocks that only work on stations stay, but do nothing on a ship."
                    } else {
                        "The ship core gives way to a Build Block, which a station is built from, and its links go with it. Thrusters and other blocks that only work on ships stay, but do nothing on a station."
                    }}
                    " Undo cannot follow this; \"Put back as it was\" can, until the next edit."
                </p>
                <div class="row">
                    <button class="current" on:click=move |_| ctx.convert_design(if station.get_untracked() { "ship" } else { "station" })>
                        {move || if station.get() { "Make it a ship" } else { "Make it a station" }}
                    </button>
                    <button on:click=move |_| ctx.converting.set(false)>"Cancel"</button>
                </div>
            </div>
        </Show>
    }
}

#[component]
fn DesignInfo(ctx: Ctx) -> impl IntoView {
    // The owner being typed, while an administrator changes it.
    let owner_edit = RwSignal::new(None::<String>);
    let id = Memo::new(move |_| ctx.current.with(|c| c.as_ref().map(|s| s.id.clone()).unwrap_or_default()));
    let status = Memo::new(move |_| ctx.sync_of(&id.get()));
    // Read one thing of the open design, re-read when the design changes.
    fn of<T: Default>(ctx: Ctx, read: impl Fn(&Summary) -> T) -> T {
        ctx.current.with(|c| c.as_ref().map(&read).unwrap_or_default())
    }
    let block_search = RwSignal::new(String::new());
    // Making a copy at another size: the scale chosen, as "num/den", while the choice is open.
    let scaling = RwSignal::new(None::<String>);
    let scale_now = move || {
        let Some(choice) = scaling.get_untracked() else { return };
        let Some((num, den)) = choice.split_once('/').and_then(|(n, d)| Some((n.parse::<u32>().ok()?, d.parse::<u32>().ok()?))) else { return };
        let design = id.get_untracked();
        scaling.set(None);
        spawn_local(async move {
            match api::start_scaling(&design, num, den).await {
                Ok(started) => {
                    ctx.job_starting("Making the scaled copy");
                    ctx.follow_job(started.job, move |status| {
                        use yard_core::api::JobState;
                        match (status.state, status.design) {
                            (JobState::Done, Some(design)) => {
                                ctx.refresh_designs();
                                ctx.open_design_noting(design, status.message);
                            }
                            (JobState::Failed, _) => ctx.fail(status.message),
                            _ => ctx.say(status.message),
                        }
                    });
                }
                Err(e) => ctx.fail(e),
            }
        });
    };
    view! {
        <div class="info">
            <div class="name">{move || of(ctx, |s| s.name.clone())}</div>
            <div class="empty">{move || of(ctx, |s| thousands(s.blocks))} " blocks"</div>
            <Show when=move || account::Account::get().is_some_and(|me| me.auth)>
                <div class="empty owner-line">
                    {move || match of(ctx, |s| s.owner.clone()) { Some(owner) => format!("Belongs to {owner}"), None => "Belongs to nobody".to_string() }}
                    <Show when=move || account::Account::get().is_some_and(|me| me.admin)>
                        <button class="link" title="Give the design to a player, by their name in the game; an empty name makes it nobody's"
                                on:click=move |_| owner_edit.update(|e| *e = if e.is_some() { None } else { Some(of(ctx, |s| s.owner.clone()).unwrap_or_default()) })>"Change..."</button>
                    </Show>
                </div>
                <Show when=move || owner_edit.with(Option::is_some)>
                    <form class="rename" on:submit=move |ev| {
                        ev.prevent_default();
                        let Some(id) = ctx.current.with_untracked(|c| c.as_ref().map(|s| s.id.clone())) else { return };
                        let player = owner_edit.get_untracked().unwrap_or_default().trim().to_string();
                        spawn_local(async move {
                            let named = Some(player.as_str()).filter(|p| !p.is_empty());
                            match api::admin_owner(&id, named).await {
                                Ok(()) => {
                                    ctx.current.update(|c| if let Some(s) = c { s.owner = named.map(str::to_string) });
                                    owner_edit.set(None);
                                    ctx.refresh_designs();
                                }
                                Err(why) => ctx.fail(why),
                            }
                        });
                    }>
                        <input type="text" placeholder="Player name (empty: nobody)" maxlength="64"
                               prop:value=move || owner_edit.get().unwrap_or_default()
                               on:input=move |ev| owner_edit.set(Some(event_target_value(&ev)))/>
                        <div class="row"><button type="submit">"Set the owner"</button></div>
                    </form>
                </Show>
            </Show>
            {move || ctx.dims.with(|d| d.whole).map(|size| view! {
                <div class="empty" title="The space the design takes up in blocks: across (X), up (Y) and from back to front (Z), with every docked entity at rest where it docks. Turrets that turn can sweep a little further.">
                    {format!("{} wide × {} high × {} long", size[0], size[1], size[2])}
                    {(of(ctx, |s| s.entities.len()) > 1).then_some(", docked parts included")}
                </div>
            })}
            <Show when=move || status.get().is_some()>
                <label class="check" title="While ticked, this design and the blueprint of the same name in the game follow each other">
                    <input type="checkbox" prop:checked=move || !matches!(status.get(), Some(SyncStatus::Off | SyncStatus::Gone))
                           on:change=move |ev| ctx.switch_sync(id.get_untracked(), event_target_checked(&ev))/>
                    "Sync with the game server"
                    <span class="sync">{move || status.get().map(sync_label)}</span>
                </label>
                <Show when=move || status.get() == Some(SyncStatus::Waiting)>
                    <button class="sync-now" title="Send this design to the game now instead of waiting until it has been left alone for a while"
                            on:click=move |_| ctx.sync_now(id.get_untracked())>"Sync now"</button>
                </Show>
                <Show when=move || matches!(status.get(), Some(SyncStatus::Synced | SyncStatus::Waiting)) || ctx.yard.with(Option::is_some)>
                    <YardLink ctx=ctx/>
                </Show>
            </Show>
            <Show when=move || ctx.renaming.with(Option::is_some)
                  fallback=move || view! {
                      <div class="row">
                          <button class="link" title="Give this design another name"
                                  on:click=move |_| ctx.renaming.set(Some(of(ctx, |s| s.name.clone())))>"Rename..."</button>
                          <button class="link" title="Make a copy of this design at another size, larger or smaller, as a new design"
                                  on:click=move |_| scaling.set(Some("1/2".to_string()))>"Scale..."</button>
                          <button class="link" title="Upload a blueprint or a 3D model to take the place of what this design holds. It keeps its name, its link to the game and its history, where what it holds now is kept as a version."
                                  on:click=move |_| {
                                      if let Some(input) = document().get_element_by_id("replace-file").and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
                                          input.click();
                                      }
                                  }>"Replace..."</button>
                          <button class="link-danger" title="Remove this blueprint from the shipyard" on:click=move |_| ctx.deleting.set(true)>"Delete design..."</button>
                      </div>
                      <Show when=move || scaling.with(Option::is_some)>
                          <div class="rename">
                              <label title="The hull is cut into blocks again at the new size, with wedges and corner pieces where its slopes fit them. The copy is a new design; this one stays as it is. Only the main entity is scaled: docked entities and links are left out, and other blocks than hull are carried over as they are.">
                                  "Size of the copy"
                                  <select on:change=move |ev| scaling.set(Some(event_target_value(&ev)))>
                                      {[("1/4", "A quarter"), ("1/3", "A third"), ("1/2", "Half"), ("2/3", "Two thirds"), ("3/4", "Three quarters"), ("3/2", "One and a half times"), ("2/1", "Twice"), ("3/1", "Three times"), ("4/1", "Four times")]
                                          .map(|(value, label)| view! { <option value=value selected=move || scaling.get().as_deref() == Some(value)>{label}</option> })
                                          .collect_view()}
                                  </select>
                              </label>
                              <p class="empty">"Walls thinner than half a block at the new size vanish: before making a hollow model smaller, give it a shell at least as many blocks thick as it shrinks by."</p>
                              <div class="row">
                                  <button on:click=move |_| scale_now()>"Make the copy"</button>
                                  <button on:click=move |_| scaling.set(None)>"Cancel"</button>
                              </div>
                          </div>
                      </Show>
                  }>
                <form class="rename" on:submit=move |ev| { ev.prevent_default(); ctx.rename_design(); }>
                    <input type="text" maxlength=yard_core::blueprint::MAX_NAME.to_string() autofocus
                           prop:value=move || ctx.renaming.get().unwrap_or_default()
                           on:input=move |ev| ctx.renaming.set(Some(event_target_value(&ev)))
                           on:keydown=move |ev| if ev.key() == "Escape" { ctx.renaming.set(None); }/>
                    <div class="row">
                        <button type="submit" class="current">"Rename"</button>
                        <button type="button" on:click=move |_| ctx.renaming.set(None)>"Cancel"</button>
                    </div>
                    <p class="empty note">"Letters, digits, spaces, - and _. The game cannot rename a blueprint: one it has under the old name stays there, and this design goes to the game under the new one."</p>
                </form>
            </Show>
            <Show when=move || matches!(of(ctx, |s| s.entity_type), Some(yard_core::convert::SHIP | yard_core::convert::STATION))>
                <ConvertKind ctx/>
            </Show>
            {move || of(ctx, |s| s.warnings.clone()).into_iter().map(|w| view! { <p class="warning">{w}</p> }).collect_view()}
            <Show when=move || !ctx.versions.get().is_empty()>
                <button class="fold" class:open=move || ctx.versions_open.get()
                        on:click=move |_| ctx.versions_open.update(|open| *open = !*open)>
                    "Sync history (" {move || ctx.versions.get().len()} ")"
                </button>
                <Show when=move || ctx.versions_open.get()>
                    <p class="empty note">"The last " {yard_core::api::SYNC_VERSIONS_KEPT} " versions that were synced with the game are kept. Click one to look at it."</p>
                    <For each=move || ctx.versions.get() key=|v| (v.seq, v.current, v.direction) let:v>
                        {
                            let seq = v.seq;
                            let shown = v.clone();
                            view! {
                                <button class="version"
                                        class:current=move || ctx.viewing.get().is_some_and(|x| x.seq == seq)
                                        on:click=move |_| ctx.view_version(shown.clone())>
                                    {when(v.time)}
                                    <small>
                                        {direction_label(v.direction)} ", " {thousands(v.blocks)} " blocks"
                                        {v.current.then_some(", the design as it is now")}
                                    </small>
                                </button>
                            }
                        }
                    </For>
                </Show>
            </Show>
            <h2>"Entities"</h2>
            <Show when=move || { of(ctx, |s| s.entities.len()) > 1 }>
                <button class="entity" class:current=move || ctx.entity_path.get() == work::WHOLE
                        title="Every docked entity in its place on the main one. For looking, for trying how the docked parts move, and for swapping a material through the whole design."
                        on:click=move |_| ctx.show_entity(work::WHOLE.to_string(), true)>
                    "Whole design"
                    <br/>
                    <small>{move || of(ctx, |s| s.entities.len())} " entities, docked together"</small>
                </button>
            </Show>
            {move || {
                of(ctx, |s| s.entities.clone())
                    .into_iter()
                    .map(|e| {
                        let path = e.path.clone();
                        let path_for_class = e.path.clone();
                        view! {
                            <button class="entity"
                                    class:current=move || ctx.entity_path.get() == path_for_class
                                    on:click=move |_| ctx.show_entity(path.clone(), true)>
                                {entity_label(&e.path)}
                                <br/>
                                <small>{thousands(e.blocks)} " blocks, " {thousands(e.links as u64)} " links"</small>
                                {
                                    let path = e.path.clone();
                                    move || ctx.dims.with(|d| d.entities.get(&path).copied()).map(|size| view! {
                                        <br/>
                                        <small>{format!("{} × {} × {} (wide × high × long)", size[0], size[1], size[2])}</small>
                                    })
                                }
                            </button>
                        }
                    })
                    .collect_view()
            }}
            <h2>{move || if ctx.entity_path.get() == work::WHOLE { "Blocks used" } else { "Blocks in this entity" }}</h2>
            <input type="search" class="block-search" placeholder="Search blocks"
                   prop:value=move || block_search.get()
                   on:input=move |ev| block_search.set(event_target_value(&ev))/>
            <div class="empty block-count">
                {move || {
                    let words = search_words(&block_search.get());
                    let (all, shown) = ctx.used_blocks.with(|l| (l.len(), l.iter().filter(|(_, name, _)| matches_words(name, &words)).count()));
                    match (all, shown == all) {
                        (1, true) => "1 type".to_string(),
                        (_, true) => format!("{all} types"),
                        _ => format!("{shown} of {all} types"),
                    }
                }}
            </div>
            <table class="used">
                {move || {
                    let words = search_words(&block_search.get());
                    ctx.used_blocks
                        .get()
                        .into_iter()
                        .filter(|(_, name, _)| matches_words(name, &words))
                        .map(|(id, name, count)| {
                            let label = name.clone();
                            view! {
                                <tr class="pick" class:current=move || ctx.highlight.get() == Some(id)
                                    title=move || if ctx.entity_path.get() == work::WHOLE { "Click to choose this material to swap out through the whole design" } else { "Click to mark these blocks through the entity" }
                                    on:click=move |_| ctx.used_block_clicked(id, name.clone())>
                                    <td>{label}</td><td>{thousands(count)}</td>
                                </tr>
                            }
                        })
                        .collect_view()
                }}
            </table>
        </div>
    }
}

/// The words of a search, in lower case.
fn search_words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether a name holds every word of a search.
fn matches_words(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w.as_str()))
}

/// Shown over the viewport while an old version is on screen: what it is and
/// what can be done with it.
/// Over the whole-design view while a core move is previewed on a copy of
/// the design: what it would do, and the way to make it or to go back.
#[component]
fn CorePreviewBanner(preview: work::CorePreview, ctx: Ctx) -> impl IntoView {
    let what = format!("Previewing {}; nothing is saved. Play shows the turrets turning about their lines. {}", preview.about, preview.notes.join(" "));
    view! {
        <div class="banner">
            <span>{what}</span>
            <button class="primary" on:click=move |_| ctx.confirm_relocation()>"Confirm"</button>
            <button title="The design as it is, with the cell chosen for the core still marked" on:click=move |_| ctx.end_relocation_preview()>"Back to choosing"</button>
            <button on:click=move |_| ctx.cancel_relocation()>"Cancel"</button>
        </div>
    }
}

#[component]
fn VersionBanner(version: SyncVersion, ctx: Ctx) -> impl IntoView {
    let seq = version.seq;
    let file = ctx.current.with_untracked(|c| c.as_ref().map(|s| api::version_file_url(&s.id, seq))).unwrap_or_default();
    view! {
        <div class="banner">
            <span>
                "Looking at " {version_phrase(version.direction)} " " {when(version.time)}
                {if version.current { ". The design is the same now." } else { ". It cannot be edited here." }}
            </span>
            <button class="primary" on:click=move |_| ctx.back_to_current()>"Back to the current version"</button>
            <Show when=move || !version.current>
                <button title="Makes this version the design again; the version it replaces stays in the history"
                        on:click=move |_| ctx.restore_version(seq)>"Restore this version"</button>
            </Show>
            <button title="Keeps the design as it is and stores this version as a separate design, not synced"
                    on:click=move |_| ctx.copy_version(seq)>"Save as a new design"</button>
            <a class="button" download href=file>"Download"</a>
        </div>
    }
}
