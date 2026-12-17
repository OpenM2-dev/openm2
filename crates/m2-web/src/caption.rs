//! A line of the interface's text over the canvas's top left: `m2-ui`'s
//! text in the built-in font (a page sees no system fonts), drawn by
//! `m2_render::UiRenderer` over the frame, as `play` draws its interface.

use anyhow::Result;
use m2_render::{UiFilter, UiRenderer};
use m2_ui::{Colour, DrawList, Fonts};

use crate::page::Screen;

/// The text's size and its margin from the canvas's corner, in CSS pixels:
/// the interface's own size (`m2-ui`'s `skin.ron`).
const SIZE: f32 = 12.0;
const MARGIN: f32 = 10.0;
/// The interface's text colour, over a shadow a pixel below right.
const COLOUR: Colour = [232, 228, 214, 255];
const SHADOW: Colour = [0, 0, 0, 200];

/// The fonts, the pipeline and the quads of the line.
pub(crate) struct Caption {
    fonts: Fonts,
    renderer: UiRenderer,
    list: DrawList,
}

impl Caption {
    /// The built-in font and the interface's pipeline for `screen`'s
    /// surface.
    pub fn new(screen: &Screen) -> Result<Self> {
        Ok(Self {
            fonts: Fonts::built_in(),
            renderer: UiRenderer::new(&screen.gpu, screen.surface.format(), UiFilter::Smooth)?,
            list: DrawList::default(),
        })
    }

    /// Draws `text` over `view`, the frame of `screen`'s surface, at the
    /// screen's own pixels.
    pub fn draw(&mut self, screen: &Screen, view: &wgpu::TextureView, text: &str) -> Result<()> {
        let scale = (screen.window.device_pixel_ratio() as f32).max(1.0);
        let size = (SIZE * scale).round();
        let at = (MARGIN * scale).round();
        let shadow = scale.round();
        self.fonts.begin_frame();
        self.list.clear();
        for (offset, colour) in [(shadow, SHADOW), (0.0, COLOUR)] {
            let pen = (at + offset, at + offset);
            self.fonts
                .draw_text(&mut self.list, text, size, None, pen, colour, None);
        }
        self.renderer.draw(
            &screen.gpu,
            view,
            screen.surface.size(),
            &self.list,
            self.fonts.pages(),
        )?;
        Ok(())
    }
}
