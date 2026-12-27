//! A window and what draws into it: the GPU, the renderer and the frame's
//! attachments. `openm2 play` draws into one, and so do the viewers'
//! windows. In a browser the window is the page's canvas
//! (`Surface::start_in_canvas`), and the GPU comes later
//! ([`Surface::start`]): a page must never wait.

#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
#[cfg(target_arch = "wasm32")]
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use m2_render::renderer::Attachments;
use m2_render::{Gpu, GpuOptions, Renderer, WindowSurface};
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

/// A window and what draws into it.
pub struct Surface {
    /// The window.
    pub window: Arc<Window>,
    surface: WindowSurface,
    /// The GPU that draws into it.
    pub gpu: Gpu,
    /// The renderer, for the surface's format.
    pub renderer: Renderer,
    /// The frame's depth and multisampled targets, at the surface's size.
    pub attachments: Attachments,
}

/// A window whose GPU is on its way ([`Surface::start`]).
pub struct Opening {
    /// The surface, or why it could not be made, once its GPU came.
    #[cfg(not(target_arch = "wasm32"))]
    came: Option<Result<Surface>>,
    #[cfg(target_arch = "wasm32")]
    came: Rc<RefCell<Option<Result<Surface>>>>,
}

impl Opening {
    /// The surface once its GPU came, or why it could not be made; none
    /// before, and after it was taken.
    pub fn take(&mut self) -> Option<Result<Surface>> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.came.take();
        #[cfg(target_arch = "wasm32")]
        return self.came.borrow_mut().take();
    }
}

/// A window, the GPU instance for it and its surface, before the GPU.
type Parts = (Arc<Window>, wgpu::Instance, wgpu::Surface<'static>);

/// A window titled `title`, `size` logical pixels inside.
fn titled(title: &str, size: (u32, u32)) -> WindowAttributes {
    Window::default_attributes()
        .with_title(title.to_owned())
        .with_inner_size(LogicalSize::new(size.0, size.1))
}

impl Surface {
    /// Opens a window titled `title`, `size` logical pixels inside, and
    /// the GPU that draws into it, waiting for the GPU: on the desktop
    /// only.
    pub fn open(
        event_loop: &ActiveEventLoop,
        title: &str,
        size: (u32, u32),
        options: GpuOptions,
    ) -> Result<Self> {
        let (window, instance, surface) = Self::window(event_loop, titled(title, size))?;
        m2_render::gpu::block_on(Self::draw_into(window, instance, surface, options))
    }

    /// Opens a window as [`Surface::open`] does, and the GPU that draws
    /// into it without waiting: in a browser it comes later, and the
    /// window is asked to redraw when it has. [`Opening::take`] gives it.
    pub fn start(
        event_loop: &ActiveEventLoop,
        title: &str,
        size: (u32, u32),
        options: GpuOptions,
    ) -> Result<Opening> {
        Self::start_with(event_loop, titled(title, size), options)
    }

    /// As [`Surface::start`], without taking the keyboard from the window
    /// that has it: for a game an agent plays, opened while its player
    /// types elsewhere.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn start_aside(
        event_loop: &ActiveEventLoop,
        title: &str,
        size: (u32, u32),
        options: GpuOptions,
    ) -> Result<Opening> {
        Self::start_with(event_loop, titled(title, size).with_active(false), options)
    }

    /// As [`Surface::start`], in a page's `canvas`: it keeps the size the
    /// page gives it.
    #[cfg(target_arch = "wasm32")]
    pub fn start_in_canvas(
        event_loop: &ActiveEventLoop,
        canvas: web_sys::HtmlCanvasElement,
        options: GpuOptions,
    ) -> Result<Opening> {
        use winit::platform::web::WindowAttributesExtWebSys as _;
        let attributes = Window::default_attributes().with_canvas(Some(canvas));
        Self::start_with(event_loop, attributes, options)
    }

    /// Opens a window of `attributes` and starts the GPU for it.
    fn start_with(
        event_loop: &ActiveEventLoop,
        attributes: WindowAttributes,
        options: GpuOptions,
    ) -> Result<Opening> {
        let (window, instance, surface) = Self::window(event_loop, attributes)?;
        #[cfg(not(target_arch = "wasm32"))]
        return Ok(Opening {
            came: Some(m2_render::gpu::block_on(Self::draw_into(
                window, instance, surface, options,
            ))),
        });
        #[cfg(target_arch = "wasm32")]
        {
            let came: Rc<RefCell<Option<Result<Self>>>> = Rc::default();
            let slot = Rc::clone(&came);
            wasm_bindgen_futures::spawn_local(async move {
                let redraw = Arc::clone(&window);
                let made = Self::draw_into(window, instance, surface, options).await;
                *slot.borrow_mut() = Some(made);
                redraw.request_redraw();
            });
            Ok(Opening { came })
        }
    }

    /// The window and its surface, without a GPU yet.
    fn window(event_loop: &ActiveEventLoop, attributes: WindowAttributes) -> Result<Parts> {
        let window = Arc::new(event_loop.create_window(attributes)?);
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(event_loop.owned_display_handle()),
            ));
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| anyhow!("creating the window surface: {e}"))?;
        Ok((window, instance, surface))
    }

    /// The GPU for `surface` in `window`, then the renderer for it.
    async fn draw_into(
        window: Arc<Window>,
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        options: GpuOptions,
    ) -> Result<Self> {
        let gpu = Gpu::for_surface_async(instance, &surface, options).await?;
        let PhysicalSize { width, height } = window.inner_size();
        // Drawn in gamma space like offscreen targets.
        let surface = WindowSurface::new(&gpu, surface, (width, height))?;
        let format = surface.format();
        let renderer = Renderer::new(&gpu, format, gpu.sample_count(format))?;
        let (width, height) = surface.size();
        let attachments = Attachments::new(&gpu, &renderer, width, height);
        say!("drawing with {}", gpu.adapter_name());
        Ok(Self {
            window,
            surface,
            gpu,
            renderer,
            attachments,
        })
    }

    /// Follows the window to a new size.
    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if !self.surface.resize(&self.gpu, (size.width, size.height)) {
            return;
        }
        self.attachments = Attachments::new(&self.gpu, &self.renderer, size.width, size.height);
    }

    /// The frame's width over its height.
    pub fn aspect(&self) -> f32 {
        let (width, height) = self.attachments.size();
        width as f32 / height.max(1) as f32
    }

    /// The next frame to draw into and a view of it; `None` when there is
    /// nothing to draw this time.
    pub fn frame(&mut self) -> Result<Option<(wgpu::SurfaceTexture, wgpu::TextureView)>> {
        Ok(self.surface.frame(&self.gpu)?)
    }

    /// Shows a frame drawn into [`Self::frame`]'s texture.
    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.window.pre_present_notify();
        self.surface.present(&self.gpu, frame);
    }
}
