use std::collections::HashMap;
use std::sync::OnceLock;

use eframe::egui::{self, Color32, Vec2};

const APP_LOGO_SVG: &[u8] = include_bytes!("../icon.svg");
const SHADOW_SIGMA_FRACTION: f32 = 0.035;
const SHADOW_PADDING_SIGMAS: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Hourglass,
    Downloading,
    Check,
    Failed,
    Play,
    Retry,
}

impl Icon {
    fn svg(self) -> &'static [u8] {
        match self {
            Icon::Hourglass => include_bytes!("../assets/icons/hourglass_empty.svg"),
            Icon::Downloading => include_bytes!("../assets/icons/arrow_downward.svg"),
            Icon::Check => include_bytes!("../assets/icons/check.svg"),
            Icon::Failed => include_bytes!("../assets/icons/failed.svg"),
            Icon::Play => include_bytes!("../assets/icons/play_arrow.svg"),
            Icon::Retry => include_bytes!("../assets/icons/refresh.svg"),
        }
    }
}

#[derive(Default)]
pub struct Icons {
    masks: HashMap<(Icon, u32), egui::TextureHandle>,
    logos: HashMap<u32, egui::TextureHandle>,
    logo_shadows: HashMap<u32, egui::TextureHandle>,
}

impl Icons {
    pub fn image(
        &mut self,
        context: &egui::Context,
        icon: Icon,
        size: f32,
    ) -> egui::Image<'static> {
        let pixels = pixel_size(context, size);
        let texture = self.masks.entry((icon, pixels)).or_insert_with(|| {
            let image = parse_svg(icon.svg())
                .and_then(|tree| rasterize(&tree, pixels, pixels))
                .map(|pixmap| white_mask(&pixmap))
                .unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
            context.load_texture(
                format!("icon-{icon:?}-{pixels}"),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        egui::Image::from_texture(egui::load::SizedTexture::new(
            texture.id(),
            Vec2::splat(size),
        ))
    }

    pub fn tinted(
        &mut self,
        context: &egui::Context,
        icon: Icon,
        size: f32,
        color: Color32,
    ) -> egui::Image<'static> {
        self.image(context, icon, size).tint(color)
    }

    pub fn logo(&mut self, context: &egui::Context, size: f32) -> egui::Image<'static> {
        let pixels = pixel_size(context, size);
        let texture = self.logos.entry(pixels).or_insert_with(|| {
            let image = app_logo_tree()
                .and_then(|tree| rasterize(tree, pixels, pixels))
                .map(|pixmap| {
                    egui::ColorImage::from_rgba_premultiplied(
                        [pixmap.width() as usize, pixmap.height() as usize],
                        pixmap.data(),
                    )
                })
                .unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
            context.load_texture(
                format!("logo-{pixels}"),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        egui::Image::from_texture(egui::load::SizedTexture::new(
            texture.id(),
            Vec2::splat(size),
        ))
    }
}

impl Icons {
    pub fn logo_shadow(&mut self, context: &egui::Context, size: f32) -> egui::Image<'static> {
        let pixels = pixel_size(context, size);
        let sigma = pixels as f32 * SHADOW_SIGMA_FRACTION;
        let padding = (sigma * SHADOW_PADDING_SIGMAS).ceil() as u32;
        let texture = self.logo_shadows.entry(pixels).or_insert_with(|| {
            let image = app_logo_tree()
                .and_then(|tree| rasterize(tree, pixels, pixels))
                .map(|pixmap| blurred_mask(&pixmap, padding, sigma))
                .unwrap_or_else(|| egui::ColorImage::filled([1, 1], Color32::TRANSPARENT));
            context.load_texture(
                format!("logo-shadow-{pixels}"),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        let padded_size = size * (pixels + 2 * padding) as f32 / pixels as f32;
        egui::Image::from_texture(egui::load::SizedTexture::new(
            texture.id(),
            Vec2::splat(padded_size),
        ))
    }
}

fn blurred_mask(pixmap: &resvg::tiny_skia::Pixmap, padding: u32, sigma: f32) -> egui::ColorImage {
    let side = pixmap.width() + 2 * padding;
    let mut alpha = image::GrayImage::new(side, pixmap.height() + 2 * padding);
    for (index, pixel) in pixmap.pixels().iter().enumerate() {
        let x = index as u32 % pixmap.width();
        let y = index as u32 / pixmap.width();
        alpha.put_pixel(x + padding, y + padding, image::Luma([pixel.alpha()]));
    }
    let blurred = image::imageops::blur(&alpha, sigma);
    let pixels = blurred
        .pixels()
        .map(|&image::Luma([value])| Color32::from_rgba_premultiplied(value, value, value, value))
        .collect();
    egui::ColorImage::new(
        [blurred.width() as usize, blurred.height() as usize],
        pixels,
    )
}

pub fn window_icon(size: u32) -> Option<egui::IconData> {
    let pixmap = rasterize(app_logo_tree()?, size, size)?;
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Some(egui::IconData {
        rgba,
        width: size,
        height: size,
    })
}

fn pixel_size(context: &egui::Context, size: f32) -> u32 {
    ((size * context.pixels_per_point()).ceil() as u32).max(1)
}

fn app_logo_tree() -> Option<&'static resvg::usvg::Tree> {
    static TREE: OnceLock<Option<resvg::usvg::Tree>> = OnceLock::new();
    TREE.get_or_init(|| parse_svg(APP_LOGO_SVG)).as_ref()
}

fn parse_svg(data: &[u8]) -> Option<resvg::usvg::Tree> {
    resvg::usvg::Tree::from_data(data, &resvg::usvg::Options::default()).ok()
}

fn rasterize(
    tree: &resvg::usvg::Tree,
    width: u32,
    height: u32,
) -> Option<resvg::tiny_skia::Pixmap> {
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

fn white_mask(pixmap: &resvg::tiny_skia::Pixmap) -> egui::ColorImage {
    let pixels = pixmap
        .pixels()
        .iter()
        .map(|pixel| {
            let alpha = pixel.alpha();
            Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
        })
        .collect();
    egui::ColorImage::new([pixmap.width() as usize, pixmap.height() as usize], pixels)
}
