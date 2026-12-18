//! Explicit, bounded, nondestructive native-to-bitmap baking. The source
//! CurveFile remains authored in the symbol/layer; this creates separate pixels.
use crate::{Document, NativeOwner};

/// Straight-alpha RGBA, with its native-local (untransformed) bounding origin.
/// The caller keeps the native object's own affine transform separately.
pub struct NativeBake {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Document {
    pub fn bake_native_rgba(&self, native: u64, frame: f32, instance: Option<u64>) -> Result<NativeBake, String> {
        if !frame.is_finite() || frame < 1.0 { return Err("baking requires a finite, one-based frame".into()); }
        let source = self.native_object(native).ok_or_else(|| format!("native object {native} not found"))?;
        let (sampled, mut file) = source.sampled(frame, instance)?;
        if !sampled.visible || sampled.opacity == 0.0 { return Err("native object is not visible at requested frame".into()); }
        let timeline = match source.owner {
            NativeOwner::Symbol(id) => self.library.iter().find(|symbol| symbol.id == id).map(|symbol| &symbol.timeline),
            NativeOwner::Layer(id) => self.timelines().find(|timeline| timeline.layer(id).is_some()),
        }.ok_or("native owner timeline not found")?;
        crate::native_motion::apply_bone_anchors(&mut file, &sampled, self, timeline, (frame.floor() as u32).saturating_sub(1))?;
        self.hide_transient_debris(native,&mut file);
        // Bake native-local pixels, not the current zoom-dependent Stage texture.
        // The caller keeps the sampled object transform on the bitmap element.
        let mut bake_object = sampled.clone();
        bake_object.transform = anicraft_geom::Affine::IDENTITY;
        let tiles = crate::native_render::with_native_display_scale(1.0, || crate::native_render::render_previews(&bake_object, &file, |bitmap| self.bitmap(crate::BitmapId(bitmap)).and_then(|b| b.pixels())))?;
        let x0 = tiles.iter().map(|t| t.x as i32).min().ok_or("native geometry rendered no visible pixels")?;
        let y0 = tiles.iter().map(|t| t.y as i32).min().ok_or("native geometry rendered no visible pixels")?;
        let x1 = tiles.iter().map(|t| t.x as i64 + i64::from(t.pixels.width)).max().ok_or("native bounds missing")?;
        let y1 = tiles.iter().map(|t| t.y as i64 + i64::from(t.pixels.height)).max().ok_or("native bounds missing")?;
        let width = u32::try_from(x1 - i64::from(x0)).map_err(|_| "native bake width overflow")?;
        let height = u32::try_from(y1 - i64::from(y0)).map_err(|_| "native bake height overflow")?;
        if width == 0 || height == 0 || width > 8192 || height > 8192 || u64::from(width) * u64::from(height) > 16_000_000 {
            return Err("native bitmap bake exceeds 8192-edge or 16MP limit".into());
        }
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        for tile in &tiles {
            let offset_x = usize::try_from(tile.x as i64 - i64::from(x0)).map_err(|_| "negative tile x")?;
            let offset_y = usize::try_from(tile.y as i64 - i64::from(y0)).map_err(|_| "negative tile y")?;
            for row in 0..tile.pixels.height as usize {
                let dst = ((offset_y + row) * width as usize + offset_x) * 4;
                let src = row * tile.pixels.width as usize * 4;
                let count = tile.pixels.width as usize * 4;
                rgba.get_mut(dst..dst + count).ok_or("native bake write outside bitmap")?.copy_from_slice(tile.pixels.rgba.get(src..src + count).ok_or("native tile data truncated")?);
            }
        }
        // Opacity is a post-composition property in the authored object. It becomes
        // a copy-only alpha multiplier in the baked bitmap, never modifying source.
        if sampled.opacity < 1.0 {
            for pixel in rgba.chunks_exact_mut(4) {
                pixel[3] = (f32::from(pixel[3]) * sampled.opacity).round() as u8;
            }
        }
        Ok(NativeBake { x: x0, y: y0, width, height, rgba })
    }
}
