//! The page: what its address asks for, drawn in its canvas, and what the
//! model and map pages share. Without a model, a map or a server, it is the
//! launcher's (`launcher_page`). The page has one thread, so nothing here
//! waits: fetches and the GPU's start are awaited on the browser's own
//! event loop, and long work gives it back now and then ([`yield_now`]).

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use m2_render::renderer::Attachments;
use m2_render::{Gpu, GpuOptions, Renderer, WindowSurface};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{HtmlCanvasElement, Response, UrlSearchParams, Window};

use crate::launcher_page::{Start, show_launcher};
use crate::model::asset_url;
use crate::query::{self, Request};
use crate::stored::{self, Import};

/// Most files fetched at once.
const AT_ONCE: usize = 32;

/// What `requestAnimationFrame` calls: the frame, then asking for the next.
type FrameCallback = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;

/// Runs when the page has loaded the module: panics go to the console,
/// errors to the page's status line.
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
    }));
    // In a worker, which has no window, its script starts it (`import.js`,
    // `help.js`, `server.js`).
    if web_sys::window().is_none() {
        return;
    }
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
    let imported = query::imported(|name| params.get(name));
    if query::agent(|name| params.get(name)) {
        crate::agent::offer(&window)?;
    }
    match query::request(|name| params.get(name)).map_err(anyhow::Error::msg)? {
        Some(Request::Model(path)) => {
            let files = Files::asked(&window, imported).await?;
            crate::model_page::show(window, canvas, files, path).await
        }
        Some(Request::Map(request)) => {
            let files = Files::asked(&window, imported).await?;
            crate::map_page::show(window, canvas, files, request).await
        }
        Some(Request::Server(address)) => crate::server_page::show(address).await,
        Some(Request::Import(helpers)) => {
            show_launcher(window, canvas, Start::Import(helpers)).await
        }
        Some(Request::Play(server)) => show_launcher(window, canvas, Start::Play(server)).await,
        Some(Request::Singleplayer(None)) => show_launcher(window, canvas, Start::Worlds).await,
        Some(Request::Singleplayer(Some(world))) => {
            show_launcher(window, canvas, Start::World(world)).await
        }
        None => show_launcher(window, canvas, Start::Home).await,
    }
}

/// The canvas drawn into: the GPU, the canvas's surface and the renderer.
pub(crate) struct Screen {
    pub window: Window,
    pub canvas: HtmlCanvasElement,
    pub gpu: Gpu,
    pub surface: WindowSurface,
    pub renderer: Renderer,
    pub attachments: Attachments,
}

impl Screen {
    /// Starts the browser's WebGPU on `canvas`, at the screen's own pixels.
    pub async fn open(window: Window, canvas: HtmlCanvasElement) -> Result<Self> {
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
        Ok(Self {
            window,
            canvas,
            gpu,
            surface,
            renderer,
            attachments,
        })
    }

    /// Follows the canvas's size on the screen: before each frame.
    pub fn fit(&mut self) {
        let size = pixel_size(&self.window, &self.canvas);
        if size != self.surface.size() {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
            if self.surface.resize(&self.gpu, size) {
                self.attachments = Attachments::new(&self.gpu, &self.renderer, size.0, size.1);
            }
        }
    }

    /// The canvas's width over its height.
    pub fn aspect(&self) -> f32 {
        let (width, height) = self.attachments.size();
        width as f32 / height.max(1) as f32
    }
}

/// Calls `frame` with the browser's time in milliseconds whenever the
/// browser draws, until it fails.
pub(crate) fn animate(mut frame: impl FnMut(f64) -> Result<()> + 'static) {
    let callback: FrameCallback = Rc::default();
    let next = Rc::clone(&callback);
    *callback.borrow_mut() = Some(Closure::new(move |now: f64| {
        if let Err(error) = frame(now) {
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

/// Where the page reads an asset folder's files from: the folder `just web`
/// serves under `assets/`, or the browser's import of the player's client
/// (`imported=1`, [`stored`](crate::stored)).
pub(crate) enum Files {
    Served(Window),
    Imported(Import),
}

impl Files {
    /// The browser's import with `imported`, if it holds a current one;
    /// else the served folder.
    async fn asked(window: &Window, imported: bool) -> Result<Self> {
        if !imported {
            return Ok(Self::Served(window.clone()));
        }
        Ok(Self::Imported(stored::current().await?))
    }

    /// A file of the asset folder, by its path there.
    pub(crate) async fn read(&self, path: &str) -> Result<Vec<u8>> {
        let buffer = JsFuture::from(self.buffer(path.to_owned()))
            .await
            .map_err(js)?;
        if buffer.is_null() {
            match self {
                Self::Served(_) => bail!("fetching {path}: HTTP 404"),
                Self::Imported(_) => bail!("{path}: no such file in the import"),
            }
        }
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    /// Files of the asset folder, by their paths there, read up to
    /// [`AT_ONCE`] at a time: each one's bytes, or `None` where the folder
    /// has none.
    pub(crate) async fn read_all(&self, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>> {
        let mut files = Vec::with_capacity(paths.len());
        for chunk in paths.chunks(AT_ONCE) {
            let reads: js_sys::Array = chunk.iter().map(|path| self.buffer(path.clone())).collect();
            let buffers: js_sys::Array = JsFuture::from(js_sys::Promise::all(&reads))
                .await
                .map_err(js)?
                .dyn_into()
                .map_err(|_| anyhow!("reading: not a list"))?;
            files.extend(buffers.iter().map(|buffer| {
                (!buffer.is_null()).then(|| js_sys::Uint8Array::new(&buffer).to_vec())
            }));
        }
        Ok(files)
    }

    /// A promise of a file's bytes (an `ArrayBuffer`), `null` where the
    /// folder has no such file.
    fn buffer(&self, path: String) -> js_sys::Promise {
        match self {
            Self::Served(window) => fetch_buffer(window.clone(), path),
            Self::Imported(import) => {
                let import = import.clone();
                wasm_bindgen_futures::future_to_promise(async move {
                    match import.buffer(&path).await {
                        Ok(Some(buffer)) => Ok(buffer),
                        Ok(None) => Ok(JsValue::NULL),
                        Err(error) => Err(JsValue::from_str(&format!("{error:#}"))),
                    }
                })
            }
        }
    }
}

/// A promise of a file's bytes (an `ArrayBuffer`) fetched from the served
/// folder, `null` where it has no such file; it fails on any other answer.
fn fetch_buffer(window: Window, path: String) -> js_sys::Promise {
    wasm_bindgen_futures::future_to_promise(async move {
        let failed = |why: String| JsValue::from_str(&format!("fetching {path}: {why}"));
        let response: Response = JsFuture::from(window.fetch_with_str(&asset_url(&path)))
            .await
            .map_err(|e| failed(format!("{:#}", js(e))))?
            .dyn_into()
            .map_err(|_| failed("not a response".to_owned()))?;
        if response.status() == 404 {
            return Ok(JsValue::NULL);
        }
        if !response.ok() {
            return Err(failed(format!("HTTP {}", response.status())));
        }
        JsFuture::from(response.array_buffer()?)
            .await
            .map_err(|e| failed(format!("{:#}", js(e))))
    })
}

/// A file beside the page, at most `most` bytes; none where there is no
/// such file.
pub(crate) async fn fetch(window: &Window, name: &str, most: usize) -> Result<Option<Vec<u8>>> {
    let response: Response = JsFuture::from(window.fetch_with_str(name))
        .await
        .map_err(js)
        .with_context(|| format!("fetching {name}"))?
        .dyn_into()
        .map_err(|_| anyhow!("fetching {name}: not a response"))?;
    if response.status() == 404 {
        return Ok(None);
    }
    if !response.ok() {
        bail!("fetching {name}: HTTP {}", response.status());
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(js)?)
        .await
        .map_err(js)?;
    let bytes = js_sys::Uint8Array::new(&buffer);
    if bytes.length() as usize > most {
        bail!("{name} is larger than {} kB", most / 1000);
    }
    Ok(Some(bytes.to_vec()))
}

/// Gives the browser its event loop back for a moment: it draws and answers
/// input, then the caller goes on.
pub(crate) async fn yield_now(window: &Window) -> Result<()> {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if window.set_timeout_with_callback(&resolve).is_err() {
            // Without a timer, go on at once.
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    JsFuture::from(promise).await.map_err(js)?;
    Ok(())
}

/// The browser's clock, in milliseconds.
pub(crate) fn now(window: &Window) -> f64 {
    window.performance().map_or(0.0, |p| p.now())
}

/// Shows `text` in the page's status line.
pub(crate) fn status(text: &str) {
    if let Some(element) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("status"))
    {
        element.set_text_content(Some(text));
    }
}

/// A JavaScript exception as an error.
pub(crate) fn js(value: JsValue) -> anyhow::Error {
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
