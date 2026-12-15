//! `?map=NAME`: a map of the asset folder, read in steps
//! (`m2_scene::MapLoad`) while the page stays responsive, its files read
//! many at once (from the served folder, or the browser's import), then
//! drawn with the desktop map window's controls, its effects playing near
//! the point looked at, and a line of the interface's text over it: the
//! map's name and the frames a second (`caption`). Its sound spots and the
//! game's music play from the player's first click or key (`sound`).

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Result, anyhow};
use m2_render::terrain::TEXTURE_SPAN;
use m2_render::{Camera, EffectGeometry, GpuArea, GpuPart, GpuTexture, World};
use m2_scene::effects::{EFFECT_REACH, EffectLibrary, PlacedEffects};
use m2_scene::{GpuMap, LoadedMap, MapLoad, MapUpload, Step};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    AddEventListenerOptions, HtmlCanvasElement, KeyboardEvent, PointerEvent, WheelEvent, Window,
};

use crate::caption::Caption;
use crate::frames::FrameRate;
use crate::page::{Files, Screen, animate, js, now, status, yield_now};
use crate::query::MapRequest;
use crate::sound::PageSound;

/// Milliseconds of reading between giving the browser its event loop back.
const BUDGET: f64 = 12.0;

/// What the status line says the controls are.
const CONTROLS: &str = "Drag to turn, scroll to zoom, WASD or the arrow keys to move \
                        (Shift faster), F for the fog, R to start again.";

/// Shows the map `request` names, its files read from `files`.
pub(crate) async fn show(
    window: Window,
    canvas: HtmlCanvasElement,
    files: Files,
    request: MapRequest,
) -> Result<()> {
    let started = now(&window);
    let (mut map, mut library) = read(&window, &files, &request).await?;
    let seconds = (now(&window) - started) / 1000.0;
    for note in &map.notes {
        web_sys::console::warn_1(&JsValue::from_str(note));
    }
    status(&format!("Reading {}: its sounds…", request.name));
    let sound = PageSound::read(&files, &map).await;

    status(&format!("{}: starting the GPU…", request.name));
    let screen = Screen::open(window.clone(), canvas.clone()).await?;
    let caption = Caption::new(&screen)?;
    let started = now(&window);
    let (uploaded, effect_textures) =
        upload(&window, &screen, &map, &mut library, &request.name).await?;
    let upload_seconds = (now(&window) - started) / 1000.0;
    // From here on only the ground is read: where the camera walks.
    map.models = Vec::new();
    map.layers = Vec::new();
    map.sky = None;
    let effects = PlacedEffects::new(&map.effects, 1.0);
    let camera = request.viewpoint.camera(&map, screen.aspect())?;

    let mut lines = vec![format!(
        "{}: {} areas, {} objects, {} effects, read in {seconds:.1} s, uploaded in {upload_seconds:.1} s, drawn with {}",
        request.name,
        map.areas.len(),
        map.objects.len(),
        effects.len(),
        screen.gpu.adapter_name()
    )];
    if !map.notes.is_empty() {
        lines.push(format!("{} notes in the console", map.notes.len()));
    }
    lines.push(CONTROLS.to_owned());
    if let Some(what) = sound.said() {
        lines.push(format!("Sound: {what}, from the first click or key."));
    }
    status(&lines.join("\n"));

    let view = Rc::new(RefCell::new(MapView {
        screen,
        map,
        uploaded,
        effects,
        geometry: EffectGeometry::default(),
        effect_textures,
        caption,
        rate: FrameRate::default(),
        sound,
        name: request.name.clone(),
        start: camera,
        camera,
        fog: request.fog,
        held: Held::default(),
        drag: None,
        last: None,
        seconds: 0.0,
    }));
    listen(&window, &canvas, &view)?;
    animate(move |now| view.borrow_mut().frame(now));
    Ok(())
}

/// Reads the map, reading from `files` what each step asks for, and giving
/// the browser its event loop back every [`BUDGET`] milliseconds of work;
/// its effects into the library returned with it.
async fn read(
    window: &Window,
    files: &Files,
    request: &MapRequest,
) -> Result<(LoadedMap, EffectLibrary)> {
    let mut load = MapLoad::new(&request.name, request.parts);
    let mut since = now(window);
    loop {
        match load.step()? {
            Step::Read(paths) => {
                let progress = load.progress();
                status(&format!(
                    "Reading {}: {} files of {}…",
                    request.name,
                    paths.len(),
                    progress.what
                ));
                for (path, bytes) in paths.iter().zip(files.read_all(&paths).await?) {
                    load.give(path, bytes);
                }
                since = now(window);
            }
            Step::Busy => {
                if now(window) - since > BUDGET {
                    let progress = load.progress();
                    status(&format!(
                        "Reading {}: {}, {} of {}…",
                        request.name, progress.what, progress.done, progress.of
                    ));
                    yield_now(window).await?;
                    since = now(window);
                }
            }
            Step::Done(map) => return Ok((*map, load.into_library())),
        }
    }
}

/// Uploads the map a piece at a time, then its effects' textures, giving
/// the browser its event loop back every [`BUDGET`] milliseconds of work.
async fn upload(
    window: &Window,
    screen: &Screen,
    map: &LoadedMap,
    library: &mut EffectLibrary,
    name: &str,
) -> Result<(GpuMap, Vec<GpuTexture>)> {
    let mut upload = MapUpload::new(TEXTURE_SPAN);
    let mut since = now(window);
    while upload.step(&screen.gpu, &screen.renderer, map)? {
        if now(window) - since > BUDGET {
            let (done, of) = upload.progress(map);
            status(&format!("{name}: uploading, {done} of {of}…"));
            yield_now(window).await?;
            since = now(window);
        }
    }
    let mut textures = Vec::new();
    for texture in library.take_pending() {
        textures.push(screen.renderer.upload_texture(&screen.gpu, &texture)?);
        if now(window) - since > BUDGET {
            status(&format!("{name}: uploading the effects' textures…"));
            yield_now(window).await?;
            since = now(window);
        }
    }
    screen.gpu.check("uploading the map")?;
    Ok((upload.finish()?, textures))
}

/// The movement keys held down.
#[derive(Default)]
struct Held {
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
    fast: bool,
}

/// A map on the screen, and where it is looked at from.
struct MapView {
    screen: Screen,
    map: LoadedMap,
    uploaded: GpuMap,
    effects: PlacedEffects,
    geometry: EffectGeometry,
    effect_textures: Vec<GpuTexture>,
    caption: Caption,
    rate: FrameRate,
    /// The map's sound spots and the game's music.
    sound: PageSound,
    /// The map's name, for the caption.
    name: String,
    start: Camera,
    camera: Camera,
    fog: bool,
    held: Held,
    /// Where the pointer is while it drags, in CSS pixels.
    drag: Option<(i32, i32)>,
    /// The last frame's time, in milliseconds.
    last: Option<f64>,
    /// Seconds since the first frame, for the clouds.
    seconds: f32,
}

impl MapView {
    /// Draws a frame at `now`, the browser's time in milliseconds, after
    /// moving as the keys say.
    fn frame(&mut self, now: f64) -> Result<()> {
        let elapsed =
            self.last
                .map_or(0.0, |last| ((now - last) / 1000.0).clamp(0.0, 0.1)) as f32;
        self.last = Some(now);
        self.rate.frame(now);
        self.seconds += elapsed;
        let held = &self.held;
        let ahead = f32::from(u8::from(held.forward)) - f32::from(u8::from(held.back));
        let side = f32::from(u8::from(held.right)) - f32::from(u8::from(held.left));
        m2_scene::walk(&mut self.camera, &self.map, ahead, side, held.fast, elapsed);
        self.sound.hear(&self.camera);

        let screen = &mut self.screen;
        screen.fit();
        let scene = m2_scene::scene(&self.map, self.camera, self.fog);
        let Some((frame, view)) = screen.surface.frame(&screen.gpu)? else {
            return Ok(());
        };
        let target = self.camera.target;
        self.effects.advance(elapsed, target, EFFECT_REACH);
        self.geometry.clear();
        self.effects.draw(
            &self.camera.view(),
            target,
            EFFECT_REACH,
            &mut self.geometry,
        );
        let effects = screen
            .renderer
            .upload_effects(&screen.gpu, &self.geometry)?;
        let areas: Vec<&GpuArea> = self.uploaded.areas.iter().collect();
        let parts: Vec<&GpuPart> = self.uploaded.parts.iter().collect();
        screen.renderer.draw_world(
            &screen.gpu,
            &screen.attachments,
            &view,
            &scene,
            &World {
                effects: Some(&effects),
                effect_textures: &self.effect_textures,
                seconds: self.seconds,
                ..self.uploaded.world(&areas, &parts)
            },
        )?;
        let line = match self.rate.said() {
            Some(rate) => format!("{}: {rate}", self.name),
            None => self.name.clone(),
        };
        self.caption.draw(screen, &view, &line)?;
        screen.surface.present(&screen.gpu, frame);
        Ok(())
    }

    /// A key pressed or let go; true if it is one of the map's.
    fn key(&mut self, key: &str, pressed: bool) -> bool {
        let held = &mut self.held;
        match key.to_ascii_lowercase().as_str() {
            "w" | "arrowup" => held.forward = pressed,
            "s" | "arrowdown" => held.back = pressed,
            "a" | "arrowleft" => held.left = pressed,
            "d" | "arrowright" => held.right = pressed,
            "shift" => held.fast = pressed,
            "f" => {
                if pressed {
                    self.fog = !self.fog;
                }
            }
            "r" => {
                if pressed {
                    self.camera = self.start;
                }
            }
            _ => return false,
        }
        true
    }
}

/// Listens for the keys on the page and the pointer and wheel on the
/// canvas, for as long as the page is open.
fn listen(window: &Window, canvas: &HtmlCanvasElement, view: &Rc<RefCell<MapView>>) -> Result<()> {
    for (name, pressed) in [("keydown", true), ("keyup", false)] {
        let view = Rc::clone(view);
        on(window, name, move |event: KeyboardEvent| {
            // A held key repeats: the first press is enough.
            let handled = if event.repeat() {
                moves(&event.key())
            } else {
                view.borrow_mut().key(&event.key(), pressed)
            };
            if handled {
                event.prevent_default();
            }
        })?;
    }
    // Browsers let a page start its sound at a click or a key, not before;
    // Escape doesn't count.
    let clicked = Rc::clone(view);
    on(window, "pointerdown", move |_: PointerEvent| {
        clicked.borrow_mut().sound.start();
    })?;
    let keyed = Rc::clone(view);
    on(window, "keydown", move |event: KeyboardEvent| {
        if event.key() != "Escape" {
            keyed.borrow_mut().sound.start();
        }
    })?;
    // Keys let go while the page had no focus stay held otherwise.
    let blurred = Rc::clone(view);
    on(window, "blur", move |_: web_sys::Event| {
        blurred.borrow_mut().held = Held::default();
    })?;

    let pressed = Rc::clone(view);
    let target = canvas.clone();
    on(canvas, "pointerdown", move |event: PointerEvent| {
        if event.button() == 0 {
            pressed.borrow_mut().drag = Some((event.client_x(), event.client_y()));
            let _ = target.set_pointer_capture(event.pointer_id());
        }
    })?;
    let moved = Rc::clone(view);
    on(canvas, "pointermove", move |event: PointerEvent| {
        let mut view = moved.borrow_mut();
        if let Some((x, y)) = view.drag {
            let (to_x, to_y) = (event.client_x(), event.client_y());
            m2_scene::turn(&mut view.camera, (to_x - x) as f32, (to_y - y) as f32);
            view.drag = Some((to_x, to_y));
        }
    })?;
    for name in ["pointerup", "pointercancel"] {
        let released = Rc::clone(view);
        on(canvas, name, move |_: PointerEvent| {
            released.borrow_mut().drag = None;
        })?;
    }

    // Not passive: the page itself must not scroll.
    let wheeled = Rc::clone(view);
    let wheel = Closure::<dyn FnMut(WheelEvent)>::new(move |event: WheelEvent| {
        event.prevent_default();
        let lines = match event.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => event.delta_y(),
            WheelEvent::DOM_DELTA_PAGE => event.delta_y() * 10.0,
            _ => event.delta_y() / 40.0,
        };
        m2_scene::zoom(&mut wheeled.borrow_mut().camera, -lines as f32);
    });
    let options = AddEventListenerOptions::new();
    options.set_passive(false);
    canvas
        .add_event_listener_with_callback_and_add_event_listener_options(
            "wheel",
            wheel.as_ref().unchecked_ref(),
            &options,
        )
        .map_err(js)?;
    wheel.forget();
    Ok(())
}

/// True if `key` moves the camera while it is held.
fn moves(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "w" | "s" | "a" | "d" | "arrowup" | "arrowdown" | "arrowleft" | "arrowright" | "shift"
    )
}

/// Calls `handle` on every event `name` of `target`, for as long as the
/// page is open.
fn on<E: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    handle: impl FnMut(E) + 'static,
) -> Result<()> {
    let closure = Closure::<dyn FnMut(E)>::new(handle);
    target
        .add_event_listener_with_callback(name, closure.as_ref().unchecked_ref())
        .map_err(|e| anyhow!("listening for {name}: {:#}", js(e)))?;
    closure.forget();
    Ok(())
}
