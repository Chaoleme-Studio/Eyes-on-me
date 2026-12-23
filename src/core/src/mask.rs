//! Pure Z-order occlusion-aware screenshot privacy masking geometry
//! (ported from Work-Review `screenshot_mask.rs`).

/// Screen-coordinate rectangle (`[left, right) x [top, bottom)`) in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl MaskRect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub fn intersect(&self, other: &MaskRect) -> Option<MaskRect> {
        let rect = MaskRect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!rect.is_empty()).then_some(rect)
    }

    /// Computes `self - other`, yielding up to 4 non-overlapping rectangles.
    pub fn subtract(&self, other: &MaskRect) -> Vec<MaskRect> {
        let Some(overlap) = self.intersect(other) else {
            return vec![*self];
        };
        let mut pieces = Vec::with_capacity(4);
        if overlap.top > self.top {
            pieces.push(MaskRect::new(self.left, self.top, self.right, overlap.top));
        }
        if overlap.bottom < self.bottom {
            pieces.push(MaskRect::new(
                self.left,
                overlap.bottom,
                self.right,
                self.bottom,
            ));
        }
        if overlap.left > self.left {
            pieces.push(MaskRect::new(
                self.left,
                overlap.top,
                overlap.left,
                overlap.bottom,
            ));
        }
        if overlap.right < self.right {
            pieces.push(MaskRect::new(
                overlap.right,
                overlap.top,
                self.right,
                overlap.bottom,
            ));
        }
        pieces
    }
}

/// Top-level window layer attributes used for privacy masking calculations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowLayer {
    pub rect: MaskRect,
    /// Must be blackened when visible.
    pub sensitive: bool,
    /// Opaque enough to occlude windows underneath (translucent/click-through windows = false).
    pub occludes: bool,
}

const MAX_LAYERS: usize = 512;
const MAX_FRAGMENTS: usize = 256;

/// Returns regions to redact. `layers` MUST be ordered front-to-back (topmost Z-order first).
pub fn compute_mask_regions(layers: &[WindowLayer], capture: &MaskRect) -> Vec<MaskRect> {
    let mut covered: Vec<MaskRect> = Vec::new();
    let mut regions = Vec::new();

    for layer in layers.iter().take(MAX_LAYERS) {
        let Some(clipped) = layer.rect.intersect(capture) else {
            continue;
        };

        if layer.sensitive {
            let mut visible = vec![clipped];
            for occluder in &covered {
                visible = visible
                    .iter()
                    .flat_map(|piece| piece.subtract(occluder))
                    .collect();
                if visible.is_empty() {
                    break;
                }
                if visible.len() > MAX_FRAGMENTS {
                    visible = vec![clipped];
                    break;
                }
            }
            regions.extend(visible);
        }

        if layer.occludes {
            covered.push(clipped);
        }
    }

    regions
}

/// Fills masked regions with solid black `(0, 0, 0, 255)` inside an RGBA pixel buffer
/// whose top-left corresponds to `(origin_x, origin_y)`.
pub fn apply_mask_rgba(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    regions: &[MaskRect],
) -> usize {
    let width_i = width as i64;
    let height_i = height as i64;
    let Some(required_bytes) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return 0;
    };
    if pixels.len() < required_bytes {
        return 0;
    }

    let mut painted = 0usize;
    for region in regions {
        let left = (region.left as i64 - origin_x as i64).clamp(0, width_i) as usize;
        let right = (region.right as i64 - origin_x as i64).clamp(0, width_i) as usize;
        let top = (region.top as i64 - origin_y as i64).clamp(0, height_i) as usize;
        let bottom = (region.bottom as i64 - origin_y as i64).clamp(0, height_i) as usize;
        if right <= left || bottom <= top {
            continue;
        }
        for row in top..bottom {
            let start = (row * width as usize + left) * 4;
            let end = (row * width as usize + right) * 4;
            for pixel in pixels[start..end].as_chunks_mut::<4>().0 {
                *pixel = [0, 0, 0, 255];
            }
        }
        painted += (right - left) * (bottom - top);
    }
    painted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_only_unoccluded_portion_of_sensitive_window() {
        let capture = MaskRect::new(0, 0, 100, 100);
        let layers = vec![
            WindowLayer {
                rect: MaskRect::new(0, 0, 50, 100),
                sensitive: false,
                occludes: true,
            },
            WindowLayer {
                rect: MaskRect::new(0, 0, 100, 100),
                sensitive: true,
                occludes: true,
            },
        ];
        let regions = compute_mask_regions(&layers, &capture);
        assert_eq!(regions, vec![MaskRect::new(50, 0, 100, 100)]);

        let mut buf = vec![255u8; 100 * 100 * 4];
        let painted = apply_mask_rgba(&mut buf, 100, 100, 0, 0, &regions);
        assert_eq!(painted, 50 * 100);
        assert_eq!(&buf[0..4], &[255, 255, 255, 255]);
        let right_idx = 50 * 4;
        assert_eq!(&buf[right_idx..right_idx + 4], &[0, 0, 0, 255]);
    }
}
