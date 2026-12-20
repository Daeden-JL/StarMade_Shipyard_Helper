//! Calls to the shipyard server.

use gloo_net::http::{Request, Response};
use yard_core::api::{ApiError, ClientBlock, NewDesign, StepRequest, StepResponse, Summary, SyncInfo, SyncSwitch, REV_HEADER};

/// Turns a non-2xx response into the server's own sentence where it sent one.
async fn check(res: Response) -> Result<Response, String> {
    if res.ok() {
        return Ok(res);
    }
    let status = res.status();
    match res.json::<ApiError>().await {
        Ok(body) => Err(body.error),
        Err(_) => Err(format!("The server answered with an error ({status}).")),
    }
}

fn unreachable_server(e: gloo_net::Error) -> String {
    format!("Could not reach the server ({e}).")
}

pub async fn catalog() -> Result<Vec<ClientBlock>, String> {
    let res = check(Request::get("/api/catalog").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// The numbers the game works systems out with, read from its config.
pub async fn system_rules() -> Result<yard_core::sysrules::Rules, String> {
    let res = check(Request::get("/api/systems").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// The 3D models the game draws for some blocks in place of a cube.
pub async fn models() -> Result<yard_core::model::ModelSet, String> {
    let res = check(Request::get("/api/models").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn designs() -> Result<Vec<Summary>, String> {
    let res = check(Request::get("/api/designs").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn design(id: &str) -> Result<Summary, String> {
    let res = check(Request::get(&format!("/api/designs/{id}")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// The design's blueprint file and the revision it is at.
pub async fn design_file(id: &str) -> Result<(Vec<u8>, u64), String> {
    let res = check(Request::get(&format!("/api/designs/{id}/file")).send().await.map_err(unreachable_server)?).await?;
    let rev = res
        .headers()
        .get(REV_HEADER)
        .and_then(|v| v.parse().ok())
        .ok_or("The server did not say which revision the design is at.")?;
    Ok((res.binary().await.map_err(|e| e.to_string())?, rev))
}

/// Uploads a blueprint file: as a design of its own, or with `replace` in
/// the place of that design's contents.
pub async fn upload(file_name: &str, bytes: &[u8], replace: Option<&str>) -> Result<Summary, String> {
    let name = js_sys::encode_uri_component(file_name);
    let body = js_sys::Uint8Array::from(bytes);
    let target = replace.map(|id| format!("&replace={}", js_sys::encode_uri_component(id))).unwrap_or_default();
    let res = Request::post(&format!("/api/designs?name={name}{target}"))
        .header("Content-Type", "application/octet-stream")
        .body(body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

pub async fn new_design(name: &str, station: bool) -> Result<Summary, String> {
    let res = Request::post("/api/designs/new")
        .json(&NewDesign { name: name.to_string(), station })
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// What the server knows about the game server it exchanges blueprints with.
pub async fn sync_info() -> Result<SyncInfo, String> {
    let res = check(Request::get("/api/sync").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// Puts a design into the exchange with the game server or takes it out.
/// Gives a design a new name.
pub async fn rename_design(id: &str, name: &str) -> Result<Summary, String> {
    let res = Request::post(&format!("/api/designs/{id}/rename"))
        .json(&yard_core::api::Rename { name: name.to_string() })
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

pub async fn switch_sync(id: &str, on: bool) -> Result<Summary, String> {
    let res = Request::post(&format!("/api/designs/{id}/sync"))
        .json(&SyncSwitch { on })
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

pub async fn sync_now(id: &str) -> Result<Summary, String> {
    let res = Request::post(&format!("/api/designs/{id}/sync/now")).send().await.map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

pub async fn yard_link(id: &str) -> Result<Option<yard_core::api::YardLinkInfo>, String> {
    let res = check(Request::get(&format!("/api/designs/{id}/yard")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn game_yards() -> Result<Vec<yard_core::api::GameYard>, String> {
    let res = check(Request::get("/api/sync/yards").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn link_yard(id: &str, request: &yard_core::api::YardLinkRequest) -> Result<Option<yard_core::api::YardLinkInfo>, String> {
    let res = Request::post(&format!("/api/designs/{id}/yard"))
        .json(request)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// The design here is to replace the shipyard design it is linked to.
pub async fn push_yard(id: &str) -> Result<(), String> {
    check(Request::post(&format!("/api/designs/{id}/yard/push")).send().await.map_err(unreachable_server)?).await?;
    Ok(())
}

pub async fn unlink_yard(id: &str) -> Result<(), String> {
    check(Request::delete(&format!("/api/designs/{id}/yard")).send().await.map_err(unreachable_server)?).await?;
    Ok(())
}

/// Why the server did not apply a step.
pub enum StepFailure {
    /// The step itself was turned down (nothing to undo, too large). The
    /// server's copy of the design is unchanged.
    Refused(String),
    /// This page's copy no longer matches the server's, or the server could not
    /// be asked. The design has to be loaded again.
    OutOfStep(String),
}

pub async fn step(id: &str, request: &StepRequest) -> Result<StepResponse, StepFailure> {
    let lost = |e: String| StepFailure::OutOfStep(e);
    let res = Request::post(&format!("/api/designs/{id}/steps"))
        .json(request)
        .map_err(|e| lost(e.to_string()))?
        .send()
        .await
        .map_err(|e| lost(unreachable_server(e)))?;
    let refused = res.status() == 422;
    match check(res).await {
        Ok(res) => res.json().await.map_err(|e| lost(e.to_string())),
        Err(e) if refused => Err(StepFailure::Refused(e)),
        Err(e) => Err(lost(e)),
    }
}

/// Where one version from a design's sync history can be downloaded.
pub fn version_file_url(id: &str, seq: u64) -> String {
    format!("/api/designs/{id}/history/{seq}/file")
}

/// The versions of a design that were in step with the game server, newest
/// first. If none is marked current, the design has changes the game has not
/// seen.
pub async fn sync_history(id: &str) -> Result<Vec<yard_core::api::SyncVersion>, String> {
    let res = check(Request::get(&format!("/api/designs/{id}/history")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// One version's blueprint file.
pub async fn version_file(id: &str, seq: u64) -> Result<Vec<u8>, String> {
    let res = check(Request::get(&version_file_url(id, seq)).send().await.map_err(unreachable_server)?).await?;
    res.binary().await.map_err(|e| e.to_string())
}

/// Makes a version the design's contents again. The design keeps its name.
/// If the design has edits the game never saw (no version is marked current),
/// the server keeps those as a new version first, so nothing is lost.
pub async fn restore_version(id: &str, seq: u64) -> Result<Summary, String> {
    let res = Request::post(&format!("/api/designs/{id}/history/{seq}/restore")).send().await.map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// Stores a version as a new design, which starts with syncing switched off.
pub async fn copy_version(id: &str, seq: u64) -> Result<Summary, String> {
    let res = Request::post(&format!("/api/designs/{id}/history/{seq}/copy")).send().await.map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// What the player chose for turning a 3D model into a ship.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportChoices {
    pub longest: u32,
    pub solid: bool,
    /// How thick the shell of a hollow result is, in blocks.
    pub shell: u8,
    /// "auto", "y" or "z".
    pub up: String,
    pub turn: u8,
    pub mirror: bool,
    pub smooth: bool,
    /// How tall a step the edges of are beveled, in blocks; 0 for none.
    pub step: u8,
    /// Make a station of it instead of a ship.
    pub station: bool,
    /// Lay nearly flat faces flat before cutting.
    pub straighten: bool,
    /// Make the turrets the file names docked entities.
    pub turrets: bool,
    /// The block shapes to build with: "cubes", "slopes" (wedges, corners,
    /// tetras and heptas too) or "slabs" (those and slabs).
    pub shapes: String,
}

impl ImportChoices {
    /// The choices as the server reads them from an address.
    fn query(&self) -> String {
        format!(
            "longest={}&solid={}&shell={}&up={}&turn={}&mirror={}&smooth={}&step={}&station={}&straighten={}&turrets={}&shapes={}",
            self.longest, self.solid, self.shell, self.up, self.turn, self.mirror, self.smooth, self.step, self.station, self.straighten, self.turrets, self.shapes
        )
    }
}

/// What a 3D model would become with these choices: a blueprint file that
/// is saved nowhere, the length it was cut at (a long ship is shown
/// shorter), and the size the model has in its file.
pub async fn import_preview(file_name: &str, bytes: &[u8], choices: &ImportChoices) -> Result<(Vec<u8>, u32, Option<[f64; 3]>), String> {
    let name = js_sys::encode_uri_component(file_name);
    let res = Request::post(&format!("/api/designs/import-preview?name={name}&{}", choices.query()))
        .header("Content-Type", "application/octet-stream")
        .body(js_sys::Uint8Array::from(bytes))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    let res = check(res).await?;
    let longest = res.headers().get("x-yard-preview-longest").and_then(|v| v.parse().ok()).unwrap_or(choices.longest);
    // The model's width, height and length in its file's own units.
    let own = res.headers().get("x-yard-model-size").and_then(|v| {
        let sides: Vec<f64> = v.split(',').filter_map(|n| n.parse().ok()).collect();
        <[f64; 3]>::try_from(sides).ok().filter(|s| s.iter().all(|n| n.is_finite() && *n >= 0.0))
    });
    Ok((res.binary().await.map_err(|e| e.to_string())?, longest, own))
}

/// Starts turning a 3D model file into a new design on the server; follow
/// it with [`job_status`], which names the design once it is done.
pub async fn start_import(file_name: &str, bytes: &[u8], choices: &ImportChoices, replace: Option<&str>) -> Result<yard_core::api::JobStarted, String> {
    let name = js_sys::encode_uri_component(file_name);
    let target = replace.map(|id| format!("&replace={}", js_sys::encode_uri_component(id))).unwrap_or_default();
    let uri = format!("/api/designs/import-job?name={name}&{}{target}", choices.query());
    let res = Request::post(&uri)
        .header("Content-Type", "application/octet-stream")
        .body(js_sys::Uint8Array::from(bytes))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// A model the assistant can run on.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct ChatModel {
    pub id: String,
    pub name: String,
    /// "claude" or "openai"
    pub provider: String,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct ChatModels {
    pub models: Vec<ChatModel>,
    pub notes: Vec<String>,
}

pub async fn chat_models() -> Result<ChatModels, String> {
    let res = check(Request::get("/api/chat/models").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// Gives the assistant a message to work on.
pub async fn chat_ask(id: &str, model: &ChatModel, message: &str, effort: Option<&str>, entity: &str) -> Result<(), String> {
    let body = serde_json::json!({"provider": model.provider, "model": model.id, "message": message, "effort": effort, "entity": entity});
    let res = Request::post(&format!("/api/designs/{id}/chat")).json(&body).map_err(|e| e.to_string())?.send().await.map_err(unreachable_server)?;
    check(res).await.map(|_| ())
}

/// What the assistant has done since entry `from`: the next entry to ask
/// for, whether it is still working, and the entries.
pub async fn chat_log(id: &str, from: usize) -> Result<serde_json::Value, String> {
    let res = check(Request::get(&format!("/api/designs/{id}/chat?from={from}")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn chat_stop(id: &str) -> Result<(), String> {
    let res = Request::post(&format!("/api/designs/{id}/chat/stop")).send().await.map_err(unreachable_server)?;
    check(res).await.map(|_| ())
}

pub async fn chat_reset(id: &str) -> Result<(), String> {
    let res = Request::delete(&format!("/api/designs/{id}/chat")).send().await.map_err(unreachable_server)?;
    check(res).await.map(|_| ())
}

/// Deletes a design. The server keeps its files in a trash folder.
pub async fn delete_design(id: &str) -> Result<(), String> {
    let res = Request::delete(&format!("/api/designs/{id}")).send().await.map_err(|e| e.to_string())?;
    check(res).await.map(|_| ())
}

/// Sends a change of structure. Turned down because this page's copy is
/// behind the server's, it fails as out of step: the design has to be loaded
/// again before the change can be asked for.
async fn post_structure<B: serde::Serialize>(uri: &str, body: &B) -> Result<yard_core::api::Restructured, StepFailure> {
    post_at_rev(uri, body).await
}

/// Sends a request made at a revision of the design: a 409 means this
/// page is behind the server and has to load the design again.
async fn post_at_rev<B: serde::Serialize, T: serde::de::DeserializeOwned>(uri: &str, body: &B) -> Result<T, StepFailure> {
    let refused = |e: String| StepFailure::Refused(e);
    let res = Request::post(uri).json(body).map_err(|e| refused(e.to_string()))?.send().await.map_err(|e| refused(unreachable_server(e)))?;
    let behind = res.status() == 409;
    match check(res).await {
        Ok(res) => res.json().await.map_err(|e| refused(e.to_string())),
        Err(e) if behind => Err(StepFailure::OutOfStep(e)),
        Err(e) => Err(refused(e)),
    }
}

/// Moves the core of an entity to another cell; the whole design shifts round it.
/// With `facing` (the ways that are to become forward and up), the entity also turns round the core.
/// With `dock_follows`, on a turret, the dock goes with the core.
pub async fn relocate_core(id: &str, rev: u64, entity: &str, to: [i32; 3], facing: Option<([i32; 3], [i32; 3])>, dock_follows: bool) -> Result<yard_core::api::Restructured, StepFailure> {
    let (forward, up) = (facing.map(|f| f.0), facing.map(|f| f.1));
    post_structure(&format!("/api/designs/{id}/relocate-core"), &yard_core::api::RelocateRequest { rev, entity: entity.to_string(), to, forward, up, dock_follows }).await
}

/// Starts a smoothing pass over a whole entity on the server; follow it with [`job_status`].
pub async fn start_smoothing(id: &str, request: &yard_core::api::SmoothRequest) -> Result<yard_core::api::JobStarted, StepFailure> {
    post_at_rev(&format!("/api/designs/{id}/smooth"), request).await
}

/// Starts making a copy of a design at `num / den` of its size, as a new
/// design; follow it with [`job_status`], which names the design once it is done.
pub async fn start_scaling(id: &str, num: u32, den: u32) -> Result<yard_core::api::JobStarted, String> {
    let res = check(Request::post(&format!("/api/designs/{id}/scale-job?num={num}&den={den}")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// How a piece of work the server is doing is going.
pub async fn job_status(job: &str) -> Result<yard_core::api::JobStatus, String> {
    let res = check(Request::get(&format!("/api/jobs/{job}")).send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// Asks the server to stop a piece of work.
pub async fn stop_job(job: &str) -> Result<(), String> {
    check(Request::post(&format!("/api/jobs/{job}/stop")).send().await.map_err(unreachable_server)?).await.map(|_| ())
}

/// Starts cutting a 3D model into a piece to place in the design; follow it with [`job_status`].
pub async fn start_piece(id: &str, file_name: &str, bytes: &[u8], choices: &ImportChoices) -> Result<yard_core::api::JobStarted, String> {
    let name = js_sys::encode_uri_component(file_name);
    let uri = format!("/api/designs/{id}/piece-job?name={name}&{}", choices.query());
    let res = Request::post(&uri)
        .header("Content-Type", "application/octet-stream")
        .body(js_sys::Uint8Array::from(bytes))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// Reads an uploaded blueprint to take something from (see [`SourceRead`](yard_core::api::SourceRead)).
pub async fn read_source_file(id: &str, file_name: &str, bytes: &[u8]) -> Result<yard_core::api::SourceRead, String> {
    let name = js_sys::encode_uri_component(file_name);
    let res = Request::post(&format!("/api/designs/{id}/source?name={name}"))
        .header("Content-Type", "application/octet-stream")
        .body(js_sys::Uint8Array::from(bytes))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// Reads another saved design to take something from.
pub async fn read_source_design(id: &str, from: &str) -> Result<yard_core::api::SourceRead, String> {
    let res = Request::post(&format!("/api/designs/{id}/source?from={}", js_sys::encode_uri_component(from))).send().await.map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// Takes the hull blocks of a blueprint read before as a piece to place;
/// the job is done at once, and the piece fetched with [`piece`].
pub async fn piece_from_source(id: &str, job: &str) -> Result<yard_core::api::JobStarted, String> {
    let res = Request::post(&format!("/api/designs/{id}/piece-blueprint?job={}", js_sys::encode_uri_component(job))).send().await.map_err(unreachable_server)?;
    check(res).await?.json().await.map_err(|e| e.to_string())
}

/// A blueprint read before, cut down to the entity at `entity`, to show it docked.
pub async fn source_blueprint(job: &str, entity: &str) -> Result<yard_core::Blueprint, String> {
    let res = check(Request::get(&format!("/api/jobs/{job}/source?entity={}", js_sys::encode_uri_component(entity))).send().await.map_err(unreachable_server)?).await?;
    let bytes = res.binary().await.map_err(|e| e.to_string())?;
    yard_core::Blueprint::from_sment(&bytes).map_err(|e| format!("The blueprint could not be read ({e})."))
}

/// Docks an entity of a blueprint read before into the design.
pub async fn dock_from(id: &str, request: &yard_core::api::DockFromRequest) -> Result<yard_core::api::Restructured, StepFailure> {
    post_structure(&format!("/api/designs/{id}/dock-from"), request).await
}

/// The piece a job made, as a blueprint.
pub async fn piece(job: &str) -> Result<yard_core::Blueprint, String> {
    let res = check(Request::get(&format!("/api/jobs/{job}/piece")).send().await.map_err(unreachable_server)?).await?;
    let bytes = res.binary().await.map_err(|e| e.to_string())?;
    yard_core::Blueprint::from_sment(&bytes).map_err(|e| format!("The piece could not be read ({e})."))
}

/// Locks a piece into an entity of the design where it was placed.
pub async fn merge_piece(id: &str, request: &yard_core::api::MergeRequest) -> Result<yard_core::api::MergeDone, StepFailure> {
    post_at_rev(&format!("/api/designs/{id}/merge"), request).await
}

/// Turns the design into a ship or a station (`to` is "ship" or "station").
pub async fn convert_design(id: &str, rev: u64, to: &str) -> Result<yard_core::api::Restructured, StepFailure> {
    post_structure(&format!("/api/designs/{id}/convert"), &yard_core::api::ConvertRequest { rev, to: to.to_string() }).await
}

/// Moves the rail a docked entity hangs from, by a cell given in `entity`'s coordinates (see `MoveRailRequest`).
pub async fn move_rail(id: &str, rev: u64, entity: &str, child: &str, to: [i32; 3], carried: bool) -> Result<yard_core::api::Restructured, StepFailure> {
    post_structure(&format!("/api/designs/{id}/move-rail"), &yard_core::api::MoveRailRequest { rev, entity: entity.to_string(), child: child.to_string(), to, carried }).await
}

/// Moves the cores of the sections of a dock chain as an auto-fit found, each with its dock following; all or none.
pub async fn fit_pivots(id: &str, rev: u64, steps: Vec<(String, [i32; 3])>) -> Result<yard_core::api::Restructured, StepFailure> {
    let steps = steps.into_iter().map(|(entity, to)| yard_core::api::PivotStep { entity, to }).collect();
    post_structure(&format!("/api/designs/{id}/fit-pivots"), &yard_core::api::PivotsRequest { rev, steps }).await
}

/// Copies a docked entity in place of another (`replace`) or onto a new rail at `at` in `parent`, facing `facing`.
pub async fn clone_docked(id: &str, rev: u64, source: &str, replace: Option<String>, new: Option<(String, [i32; 3], [i32; 3])>) -> Result<yard_core::api::Restructured, StepFailure> {
    let (parent, at, facing) = match new {
        Some((parent, at, facing)) => (Some(parent), Some(at), Some(facing)),
        None => (None, None, None),
    };
    post_structure(&format!("/api/designs/{id}/clone-docked"), &yard_core::api::CloneRequest { rev, source: source.to_string(), replace, parent, at, facing }).await
}

/// Cuts a box of blocks out of an entity and docks it as a turret.
#[allow(clippy::too_many_arguments)]
pub async fn make_turret(id: &str, rev: u64, entity: &str, min: [i32; 3], max: [i32; 3], base: u8, docker: [i32; 3], exclude: Vec<[i32; 3]>) -> Result<yard_core::api::Restructured, StepFailure> {
    post_structure(&format!("/api/designs/{id}/make-turret"), &yard_core::api::TurretRequest { rev, entity: entity.to_string(), min, max, base, docker: Some(docker), exclude }).await
}

/// Puts the design back as it was before its last relocation or turret.
pub async fn restore_structure(id: &str, rev: u64) -> Result<yard_core::api::Restructured, StepFailure> {
    post_structure(&format!("/api/designs/{id}/restore"), &yard_core::api::RestoreRequest { rev }).await
}

// ---- accounts ----

/// Who the browser is signed in as, and whether the shipyard has accounts at all.
pub async fn me() -> Result<yard_core::api::Me, String> {
    let res = check(Request::get("/api/auth/me").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

async fn post_json<T: serde::Serialize>(uri: &str, body: &T) -> Result<Response, String> {
    check(Request::post(uri).json(body).map_err(|e| e.to_string())?.send().await.map_err(unreachable_server)?).await
}

pub async fn login(name: &str, password: &str) -> Result<yard_core::api::Me, String> {
    post_json("/api/auth/login", &serde_json::json!({ "name": name, "password": password })).await?.json().await.map_err(|e| e.to_string())
}

pub async fn logout() -> Result<(), String> {
    check(Request::post("/api/auth/logout").send().await.map_err(unreachable_server)?).await.map(|_| ())
}

/// Asks for a sign-in link by email.
pub async fn email_link(email: &str) -> Result<(), String> {
    post_json("/api/auth/email", &serde_json::json!({ "email": email })).await.map(|_| ())
}

/// Asks for a link that adds an address to the signed-in account.
pub async fn add_email(email: &str) -> Result<(), String> {
    post_json("/api/auth/add-email", &serde_json::json!({ "email": email })).await.map(|_| ())
}

pub async fn set_password(password: &str) -> Result<(), String> {
    post_json("/api/auth/password", &serde_json::json!({ "password": password })).await.map(|_| ())
}

/// A code to type in the game, which links the player who types it to the signed-in account.
pub async fn link_code() -> Result<yard_core::api::LinkCode, String> {
    let res = check(Request::post("/api/auth/code").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn admin_view() -> Result<yard_core::api::AdminView, String> {
    let res = check(Request::get("/api/admin").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn admin_settings(settings: &yard_core::api::AccessSettings) -> Result<yard_core::api::AccessSettings, String> {
    let res = check(Request::put("/api/admin/settings").json(settings).map_err(|e| e.to_string())?.send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn admin_remove_user(id: &str) -> Result<(), String> {
    check(Request::delete(&format!("/api/admin/users/{id}")).send().await.map_err(unreachable_server)?).await.map(|_| ())
}

/// Makes a design a player's, or with no name nobody's.
pub async fn admin_owner(design: &str, player: Option<&str>) -> Result<(), String> {
    post_json(&format!("/api/admin/designs/{design}/owner"), &serde_json::json!({ "player": player })).await.map(|_| ())
}

pub async fn admin_mail(change: &yard_core::api::MailChange) -> Result<yard_core::api::MailView, String> {
    let res = check(Request::put("/api/admin/mail").json(change).map_err(|e| e.to_string())?.send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn admin_mail_off() -> Result<yard_core::api::MailView, String> {
    let res = check(Request::delete("/api/admin/mail").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

pub async fn admin_mail_test(to: &str) -> Result<(), String> {
    post_json("/api/admin/mail/test", &serde_json::json!({ "email": to })).await.map(|_| ())
}

/// Brings a design held in a shipyard of the game here as a new design, linked to it.
pub async fn yard_bring(yard: &str, uid: &str) -> Result<Summary, String> {
    post_json("/api/sync/yards/bring", &yard_core::api::YardBring { yard: yard.to_string(), uid: uid.to_string() }).await?.json().await.map_err(|e| e.to_string())
}

/// A code for the sign-in page, to type in the game.
pub async fn page_code() -> Result<yard_core::api::LinkCode, String> {
    let res = check(Request::post("/api/auth/page-code").send().await.map_err(unreachable_server)?).await?;
    res.json().await.map_err(|e| e.to_string())
}

/// Whether the sign-in page's code was typed in the game: signed in (Some), or not yet.
/// An error when the code is no more.
pub async fn claim(secret: &str) -> Result<Option<yard_core::api::Me>, String> {
    let res = post_json("/api/auth/claim", &serde_json::json!({ "secret": secret })).await?;
    if res.status() == 204 {
        return Ok(None);
    }
    res.json().await.map(Some).map_err(|e| e.to_string())
}
