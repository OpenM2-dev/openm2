//! The page: its canvas, the model and its textures fetched from the asset
//! folder, the GPU, and a frame whenever the browser asks for one. The
//! page has one thread, so nothing here waits: fetches and the GPU's start
//! are awaited on the browser's own event loop.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use m2_render::renderer::Attachments;
use m2_render::{
    Bounds, Camera, Gpu, GpuOptions, GpuPart, Pose, Renderer, Scene, TextureData, WindowSurface,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{HtmlCanvasElement, Response, UrlSearchParams, Window};

use crate::model::{self, TextureSource};

/// How fast the model turns, in radians a second.
const TURN: f32 = 0.4;
/// The camera's height angle, in radians.
const PITCH: f32 = 0.25;

/// What `requestAnimationFrame` calls: the frame, then asking for the next.
type FrameCallback = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

/// Runs when the page has loaded the module: panics go to the console,
/// errors to the page's status line.
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
    }));
    wasm_bindgen_futures::spawn_local(async {
        if let Err(error) = run().await {
            status(&format!("{error:#}"));
        }
    });
}

async fn run() -> Result<()> {
    let window = web_sys::window().context("no window")?;
    let document = window.document().context("no document")?;
    let canvas: HtmlCanvasElement = document
        .get_element_by_id("view")
        .context("the page has no canvas `view`")?
        .dyn_into()
        .map_err(|_| anyhow!("`view` is not a canvas"))?;
    let search = window.location().search().map_err(js)?;
    let params = UrlSearchParams::new_with_str(&search).map_err(js)?;
    let Some(requested) = params.get("model") else {
        status("Name a model: ?model=PATH, a .glb file's path in the asset folder.");
        return Ok(());
    };
    let path = model::model_path(&requested).map_err(|why| anyhow!("?model={why}"))?;
    status(&format!("Loading {path}…"));

    let file = model::read(&path, &fetch(&window, &path).await?)?;
    let mut notes = Vec::new();
    let mut textures = Vec::new();
    for (texture, source) in file.part.textures.iter().zip(&file.textures) {
        let png = match source {
            TextureSource::Embedded(png) => Ok(png.clone()),
            TextureSource::File(file) => fetch(&window, file).await,
            TextureSource::Missing(why) => Err(anyhow!("{why}")),
        };
        match png.and_then(|png| Ok(TextureData::from_png(&png)?)) {
            Ok(data) => textures.push(Some(data.with_alpha(texture.alpha))),
            Err(error) => {
                notes.push(format!("{error:#}"));
                textures.push(None);
            }
        }
    }
    let bounds = model::rest_bounds(&file.part).context("the model has no vertices")?;

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(|e| anyhow!("drawing in the canvas: {e}"))?;
    let gpu = Gpu::for_surface_async(instance, &surface, GpuOptions::default()).await?;
    let size = pixel_size(&window, &canvas);
    canvas.set_width(size.0);
    canvas.set_height(size.1);
    let surface = WindowSurface::new(&gpu, surface, size)?;
    let format = surface.format();
    let renderer = Renderer::new(&gpu, format, gpu.sample_count(format))?;
    let attachments = Attachments::new(&gpu, &renderer, size.0, size.1);
    let part = renderer.upload(&gpu, &file.part, &textures)?;
    let skeleton = &file.part.skeleton;
    renderer.set_palette(&gpu, &part, &Pose::rest(skeleton).palette(skeleton));
    gpu.check("uploading the model")?;

    notes.insert(0, format!("{path}, drawn with {}", gpu.adapter_name()));
    status(&notes.join("\n"));
    animate(View {
        window,
        canvas,
        gpu,
        surface,
        renderer,
        attachments,
        part,
        bounds,
        start: None,
    });
    Ok(())
}

/// Everything a frame draws with.
struct View {
    window: Window,
    canvas: HtmlCanvasElement,
    gpu: Gpu,
    surface: WindowSurface,
    renderer: Renderer,
    attachments: Attachments,
    part: GpuPart,
    bounds: Bounds,
    /// The first frame's time, in milliseconds.
    start: Option<f64>,
}

impl View {
    /// Draws a frame at `now`, the browser's time in milliseconds,
    /// following the canvas's size first.
    fn frame(&mut self, now: f64) -> Result<()> {
        let size = pixel_size(&self.window, &self.canvas);
        if size != self.surface.size() {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
            if self.surface.resize(&self.gpu, size) {
                self.attachments = Attachments::new(&self.gpu, &self.renderer, size.0, size.1);
            }
        }
        let start = *self.start.get_or_insert(now);
        let seconds = ((now - start) / 1000.0) as f32;
        let (width, height) = self.attachments.size();
        let aspect = width as f32 / height.max(1) as f32;
        let camera = Camera::framing(self.bounds, seconds * TURN, PITCH, aspect);
        let Some((frame, view)) = self.surface.frame(&self.gpu)? else {
            return Ok(());
        };
        self.renderer.draw(
            &self.gpu,
            &self.attachments,
            &view,
            &Scene::new(camera),
            &[&self.part],
        )?;
        self.surface.present(&self.gpu, frame);
        Ok(())
    }
}

/// Draws a frame whenever the browser asks, until one fails.
fn animate(mut view: View) {
    let callback: FrameCallback = Rc::default();
    let next = Rc::clone(&callback);
    *callback.borrow_mut() = Some(Closure::new(move |now: f64| {
        if let Err(error) = view.frame(now) {
            status(&format!("{error:#}"));
            return;
        }
        request_frame(&next);
    }));
    request_frame(&callback);
}

fn request_frame(callback: &FrameCallback) {
    let callback = callback.borrow();
    let (Some(window), Some(closure)) = (web_sys::window(), callback.as_ref()) else {
        return;
    };
    if let Err(error) = window.request_animation_frame(closure.as_ref().unchecked_ref()) {
        status(&format!("{:#}", js(error)));
    }
}

/// The canvas's size on the screen in device pixels, at least 1 × 1.
fn pixel_size(window: &Window, canvas: &HtmlCanvasElement) -> (u32, u32) {
    let ratio = window.device_pixel_ratio();
    let pixels = |css: i32| (f64::from(css) * ratio).round().max(1.0) as u32;
    (
        pixels(canvas.client_width()),
        pixels(canvas.client_height()),
    )
}

/// A file of the asset folder, by its path there.
async fn fetch(window: &Window, path: &str) -> Result<Vec<u8>> {
    let response: Response = JsFuture::from(window.fetch_with_str(&model::asset_url(path)))
        .await
        .map_err(js)
        .with_context(|| format!("fetching {path}"))?
        .dyn_into()
        .map_err(|_| anyhow!("fetching {path}: not a response"))?;
    if !response.ok() {
        bail!("fetching {path}: HTTP {}", response.status());
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(js)?)
        .await
        .map_err(js)
        .with_context(|| format!("fetching {path}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// Shows `text` in the page's status line.
fn status(text: &str) {
    if let Some(element) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("status"))
    {
        element.set_text_content(Some(text));
    }
}

/// A JavaScript exception as an error.
fn js(value: JsValue) -> anyhow::Error {
    let text = value
        .as_string()
        .or_else(|| {
            value
                .dyn_ref::<js_sys::Error>()
                .map(|e| String::from(e.message()))
        })
        .unwrap_or_else(|| format!("{value:?}"));
    anyhow!(text)
}
