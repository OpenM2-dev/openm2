//! The launcher's screens (`m2_launcher_ui`) drawn in the page's canvas
//! `launcher`, as the desktop's window draws them (`m2-launcher`'s
//! `window/draw.rs`): the browser's WebGPU, the interface's pipeline with
//! the game's picture, and `m2-ui`'s built-in font (a page sees no system
//! fonts). The canvas is the window's 640 × 400 on the page, smaller in a
//! narrower window (`index.html`), and the interface is drawn at its own
//! pixels. [`listen`] hands the page's pointer, wheel, keys and pastes to
//! the launcher as [`Input`], as the window's events are on the desktop.

use std::rc::Rc;

use anyhow::{Result, anyhow};
use m2_launcher_ui::{Look, PICTURE, SIZE};
use m2_render::{Gpu, GpuOptions, UiFilter, UiRenderer, WindowSurface};
use m2_ui::{ImageId, Key, Rect, Sprite, Ui};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    ClipboardEvent, Event, EventTarget, HtmlCanvasElement, KeyboardEvent, PointerEvent, WheelEvent,
    Window,
};

use crate::page::js;

/// The number the picture is uploaded under.
const PICTURE_IMAGE: ImageId = ImageId(1);

/// The wheel's pixels for a line, and a page's lines.
const WHEEL_LINE: f64 = 100.0;
const WHEEL_PAGE: f64 = 3.0;

/// The canvas and what draws into it.
pub(crate) struct Canvas {
    window: Window,
    canvas: HtmlCanvasElement,
    gpu: Gpu,
    surface: WindowSurface,
    renderer: UiRenderer,
    clear: [f64; 4],
}

impl Canvas {
    /// Starts the browser's WebGPU on `canvas`, with the adapter that uses
    /// less power (the game takes the other), and uploads `look`'s picture
    /// for `ui`.
    pub async fn open(
        window: Window,
        canvas: HtmlCanvasElement,
        look: &Look,
        ui: &mut Ui,
    ) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(|e| anyhow!("drawing in the canvas: {e}"))?;
        let options = GpuOptions {
            software: false,
            low_power: true,
        };
        let gpu = Gpu::for_surface_async(instance, &surface, options).await?;
        let size = pixel_size(&window, &canvas);
        canvas.set_width(size.0);
        canvas.set_height(size.1);
        let surface = WindowSurface::new(&gpu, surface, size)?;
        // Smooth: the picture is drawn smaller than it is.
        let mut renderer = UiRenderer::new(&gpu, surface.format(), UiFilter::Smooth)?;
        if let Some(bytes) = &look.picture {
            let (image, _) = m2_render::png::decode_any(bytes)?;
            let size = (image.width() as f32, image.height() as f32);
            renderer.set_image(&gpu, PICTURE_IMAGE, &image)?;
            ui.set_sprite(
                PICTURE,
                Sprite {
                    image: PICTURE_IMAGE,
                    uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                    size,
                },
            );
        }
        ui.set_scale(scale(size));
        Ok(Self {
            window,
            canvas,
            gpu,
            surface,
            renderer,
            clear: look.clear_colour(),
        })
    }

    /// Follows the canvas's size on the page: its pixels, and `ui`'s scale.
    pub fn fit(&mut self, ui: &mut Ui) {
        let size = pixel_size(&self.window, &self.canvas);
        if size != self.surface.size() {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
            self.surface.resize(&self.gpu, size);
        }
        ui.set_scale(scale(size));
    }

    /// Draws `ui` into the canvas.
    pub fn draw(&mut self, ui: &mut Ui) -> Result<()> {
        let Some((frame, view)) = self.surface.frame(&self.gpu)? else {
            return Ok(());
        };
        let (width, height) = self.surface.size();
        self.renderer.clear(&self.gpu, &view, self.clear)?;
        let (list, pages) = ui.draw(width as f32, height as f32);
        self.renderer
            .draw(&self.gpu, &view, (width, height), list, pages)?;
        self.surface.present(&self.gpu, frame);
        Ok(())
    }
}

/// The canvas's size on the page in device pixels, at least 1 × 1.
fn pixel_size(window: &Window, canvas: &HtmlCanvasElement) -> (u32, u32) {
    let ratio = window.device_pixel_ratio();
    let pixels = |css: i32| (f64::from(css) * ratio).round().max(1.0) as u32;
    (
        pixels(canvas.client_width()),
        pixels(canvas.client_height()),
    )
}

/// The interface's scale for a canvas of `size` pixels: the window's
/// width across it.
fn scale(size: (u32, u32)) -> f32 {
    size.0 as f32 / SIZE.0 as f32
}

/// What the page's input asks of the launcher.
pub(crate) enum Input {
    /// The pointer moved over the canvas: where, in its pixels.
    Moved(f32, f32),
    /// It left the canvas.
    Left,
    /// The main button went down over the canvas.
    Pressed,
    /// It came up (wherever it is: the canvas keeps the pointer).
    Released,
    /// The wheel turned over the canvas: lines, up the wheel more.
    Wheel(f32),
    /// A key went down: the interface's key, the text it types, and
    /// whether it is Enter.
    Key {
        key: Option<Key>,
        text: Option<String>,
        enter: bool,
    },
    /// Text pasted.
    Paste(String),
    /// The window's size or its pixels changed.
    Resized,
}

/// Hands the page's input over `canvas`, its keys, pastes and size to
/// `input`, which says whether it took it (a key or paste it takes does
/// nothing else). For as long as the page is open.
pub(crate) fn listen(
    window: &Window,
    canvas: &HtmlCanvasElement,
    input: Rc<dyn Fn(Input) -> bool>,
) -> Result<()> {
    let at = {
        let window = window.clone();
        move |event: &PointerEvent| {
            let ratio = window.device_pixel_ratio() as f32;
            Input::Moved(
                event.offset_x() as f32 * ratio,
                event.offset_y() as f32 * ratio,
            )
        }
    };
    let to = Rc::clone(&input);
    let moved = at.clone();
    on(canvas, "pointermove", move |event: PointerEvent| {
        to(moved(&event));
    })?;
    let to = Rc::clone(&input);
    on(canvas, "pointerleave", move |_: PointerEvent| {
        to(Input::Left);
    })?;
    let to = Rc::clone(&input);
    let pressed = at.clone();
    let held = canvas.clone();
    on(canvas, "pointerdown", move |event: PointerEvent| {
        if event.button() != 0 {
            return;
        }
        // Its release comes here too, wherever the pointer is then.
        let _ = held.set_pointer_capture(event.pointer_id());
        to(pressed(&event));
        to(Input::Pressed);
    })?;
    let to = Rc::clone(&input);
    on(canvas, "pointerup", move |event: PointerEvent| {
        if event.button() != 0 {
            return;
        }
        to(at(&event));
        to(Input::Released);
    })?;
    let to = Rc::clone(&input);
    on(canvas, "wheel", move |event: WheelEvent| {
        let lines = match event.delta_mode() {
            WheelEvent::DOM_DELTA_PIXEL => event.delta_y() / WHEEL_LINE,
            WheelEvent::DOM_DELTA_LINE => event.delta_y(),
            _ => event.delta_y() * WHEEL_PAGE,
        };
        to(Input::Wheel(-lines as f32));
    })?;
    let to = Rc::clone(&input);
    on(window, "keydown", move |event: KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        let name = event.key();
        let key = ui_key(&name);
        // With Ctrl (not AltGr's Ctrl and Alt) or the system's key, a
        // shortcut: the browser's paste comes as a paste.
        let shortcut = (event.ctrl_key() && !event.alt_key()) || event.meta_key();
        let text = (key.is_none() && !shortcut && name.chars().count() == 1).then(|| name.clone());
        let enter = name == "Enter";
        if to(Input::Key { key, text, enter }) {
            event.prevent_default();
        }
    })?;
    let to = Rc::clone(&input);
    on(window, "paste", move |event: ClipboardEvent| {
        let Some(text) = event
            .clipboard_data()
            .and_then(|data| data.get_data("text").ok())
        else {
            return;
        };
        if to(Input::Paste(text)) {
            event.prevent_default();
        }
    })?;
    on(window, "resize", move |_: Event| {
        input(Input::Resized);
    })?;
    Ok(())
}

/// Calls `handle` with each `name` event of `target`, for as long as the
/// page is open.
fn on<E: JsCast + 'static>(
    target: &EventTarget,
    name: &str,
    mut handle: impl FnMut(E) + 'static,
) -> Result<()> {
    let closure = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        if let Ok(event) = event.dyn_into::<E>() {
            handle(event);
        }
    });
    target
        .add_event_listener_with_callback(name, closure.as_ref().unchecked_ref())
        .map_err(js)?;
    closure.forget();
    Ok(())
}

/// The interface's key for a key's name (`KeyboardEvent.key`).
fn ui_key(name: &str) -> Option<Key> {
    Some(match name {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "Tab" => Key::Tab,
        _ => return None,
    })
}
