//! The import dialog's preview: a small view of its own that shows what a
//! 3D model would become with the settings chosen, before anything is made.
//!
//! One canvas and one WebGL context for the life of the page: the dialog
//! borrows the canvas each time it opens. (A browser keeps only so many
//! contexts alive, and drops the oldest, which is the editor's own.) Blocks
//! are drawn in their flat colours with their edges marked, which shows the
//! shapes better than textures would at this size.

use crate::gl::Renderer;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlCanvasElement;
use yard_core::mesh::ChunkMesh;

thread_local! {
    static VIEW: RefCell<Option<(HtmlCanvasElement, Renderer)>> = const { RefCell::new(None) };
}

/// The preview's canvas, made the first time it is asked for. None where
/// the browser gives no second 3D view.
pub fn canvas() -> Option<HtmlCanvasElement> {
    VIEW.with(|view| {
        if view.borrow().is_none() {
            let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.unchecked_into();
            let renderer = Renderer::new(canvas.clone()).ok()?;
            listen(&canvas);
            *view.borrow_mut() = Some((canvas, renderer));
        }
        view.borrow().as_ref().map(|(canvas, _)| canvas.clone())
    })
}

/// Dragging turns the model, the wheel moves nearer and further.
fn listen(canvas: &HtmlCanvasElement) {
    let held = std::rc::Rc::new(Cell::new(false));
    let (down, up, moved) = (held.clone(), held.clone(), held);
    let on_down = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |ev: web_sys::PointerEvent| {
        down.set(true);
        if let Some(target) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
            let _ = target.set_pointer_capture(ev.pointer_id());
        }
        ev.prevent_default();
    });
    let on_up = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |_| up.set(false));
    let on_move = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |ev: web_sys::PointerEvent| {
        if moved.get() {
            with_renderer(|r| r.camera.orbit(ev.movement_x() as f32, ev.movement_y() as f32));
        }
    });
    let on_wheel = Closure::<dyn Fn(web_sys::WheelEvent)>::new(move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        with_renderer(|r| r.camera.zoom(ev.delta_y() as f32));
    });
    let _ = canvas.add_event_listener_with_callback("pointerdown", on_down.as_ref().unchecked_ref());
    let _ = canvas.add_event_listener_with_callback("pointerup", on_up.as_ref().unchecked_ref());
    let _ = canvas.add_event_listener_with_callback("pointercancel", on_up.as_ref().unchecked_ref());
    let _ = canvas.add_event_listener_with_callback("pointermove", on_move.as_ref().unchecked_ref());
    let _ = canvas.add_event_listener_with_callback("wheel", on_wheel.as_ref().unchecked_ref());
    // They live as long as the page does.
    on_down.forget();
    on_up.forget();
    on_move.forget();
    on_wheel.forget();
}

/// Changes the view and draws it again.
fn with_renderer(change: impl FnOnce(&mut Renderer)) {
    VIEW.with(|view| {
        if let Some((_, renderer)) = view.borrow_mut().as_mut() {
            change(renderer);
            renderer.draw();
        }
    });
}

/// One entity of the model to show: a mesh for each of its segments, and
/// where the entity sits (the main one where it is, a docked one where its
/// dock holds it).
pub type Part = (Vec<((i32, i32, i32), ChunkMesh)>, [f32; 16]);

/// Shows these entities, with `marks` drawn through them. With `frame` the
/// view backs off to see the box from `low` to `high`; without, it stays
/// where the player turned it, so a change of settings can be compared.
pub fn show(parts: &[Part], marks: &crate::gl::Overlay, low: [f32; 3], high: [f32; 3], frame: bool) {
    with_renderer(|r| {
        r.clear_chunks();
        for (group, (meshes, placed)) in parts.iter().enumerate() {
            for (key, mesh) in meshes {
                r.set_chunk(group, *key, mesh);
            }
            r.place_group(group, *placed);
        }
        r.set_marks(marks);
        if frame {
            r.camera.frame(low, high);
        }
    });
}

/// Takes the model off the view.
pub fn clear() {
    with_renderer(|r| {
        r.clear_chunks();
        r.set_marks(&crate::gl::Overlay::default());
    });
}

/// Draws again, when the canvas has come on screen or changed size.
pub fn redraw() {
    with_renderer(|_| {});
}
