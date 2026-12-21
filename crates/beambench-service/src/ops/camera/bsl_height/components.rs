//! Connected regions of pilot pixels in native sensor coordinates. Bounds are inclusive.
#[derive(Clone, Copy)]
pub(super) struct Window {
    pub(super) left: u32,
    pub(super) right: u32,
    pub(super) top: u32,
    pub(super) bottom: u32,
}

pub(super) struct Group<'a> {
    pub(super) pixels: &'a [(u32, u32)],
    pub(super) bounds: Window,
    pub(super) clipped: bool,
}

impl Group<'_> {
    pub(super) fn span(&self) -> u32 {
        let b = self.bounds;
        (b.right - b.left).max(b.bottom - b.top)
    }

    pub(super) fn compact(&self) -> bool {
        let b = self.bounds;
        let width = b.right - b.left + 1;
        let height = b.bottom - b.top + 1;
        width.min(height) * 2 >= width.max(height)
            && self.pixels.len() * 2 >= (width * height) as usize
    }

    pub(super) fn center(&self) -> (f64, f64) {
        let (x, y) = self.pixels.iter().fold((0u64, 0u64), |(sx, sy), &(x, y)| {
            (sx + u64::from(x), sy + u64::from(y))
        });
        let n = self.pixels.len() as f64;
        (x as f64 / n, y as f64 / n)
    }
}

impl Window {
    /// Flood-fill eight-connected pixels, retaining full-frame coordinates.
    pub(super) fn visit(
        self,
        matches: impl Fn(u32, u32) -> bool,
        mut visit: impl FnMut(Group<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let Self {
            left,
            top,
            right,
            bottom,
        } = self;
        let width = right - left + 1;
        let index = |x: u32, y: u32| ((y - top) * width + (x - left)) as usize;
        let mut mask = Vec::with_capacity((width * (bottom - top + 1)) as usize);
        for y in top..=bottom {
            for x in left..=right {
                mask.push(matches(x, y));
            }
        }
        let mut pixels = Vec::new();
        for start in 0..mask.len() {
            if !std::mem::take(&mut mask[start]) {
                continue;
            }
            let x = left + start as u32 % width;
            let y = top + start as u32 / width;
            pixels.clear();
            pixels.push((x, y));
            let (mut x0, mut y0, mut x1, mut y1) = (x, y, x, y);
            let mut cursor = 0;
            while cursor < pixels.len() {
                let (x, y) = pixels[cursor];
                cursor += 1;
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
                for ny in y.saturating_sub(1).max(top)..=(y + 1).min(bottom) {
                    for nx in x.saturating_sub(1).max(left)..=(x + 1).min(right) {
                        if std::mem::take(&mut mask[index(nx, ny)]) {
                            pixels.push((nx, ny));
                        }
                    }
                }
            }
            visit(Group {
                pixels: &pixels,
                bounds: Window {
                    left: x0,
                    top: y0,
                    right: x1,
                    bottom: y1,
                },
                clipped: x0 == left || x1 == right || y0 == top || y1 == bottom,
            })?;
        }
        Ok(())
    }
}
