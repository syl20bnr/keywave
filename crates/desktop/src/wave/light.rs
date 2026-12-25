//! Soft light computed on a coarse grid and enlarged to pixels.

/// Pixels along each side of a grid cell.
const CELL: usize = 4;

#[derive(Clone)]
pub struct Light {
    width: usize,
    pub cells: Vec<f32>,
}

impl Light {
    pub fn dark(width: usize, height: usize) -> Self {
        let width = width.div_ceil(CELL);
        Self {
            width,
            cells: vec![0.; width * height.div_ceil(CELL)],
        }
    }

    /// Average a mask of `width` pixels per row, from 0 to 1.
    pub fn from_mask(mask: &[u8], width: usize) -> Self {
        let columns = width.div_ceil(CELL);
        let mut cells = vec![0.; columns * (mask.len() / width).div_ceil(CELL)];
        for (y, row) in mask.chunks_exact(width).enumerate() {
            let cells = &mut cells[y / CELL * columns..][..columns];
            for (block, cell) in row.chunks(CELL).zip(cells) {
                let sum: u32 = block.iter().map(|&v| u32::from(v)).sum();
                *cell += sum as f32 / (255 * CELL * CELL) as f32;
            }
        }
        Self {
            width: columns,
            cells,
        }
    }

    /// Add the light of an image placed at `x` and `y`.
    pub fn add(&mut self, image: &tiny_skia::Pixmap, x: i32, y: i32, power: f32) {
        let scale = power / (255 * CELL * CELL) as f32;
        let height = (self.cells.len() / self.width) as i32;
        for (row, pixels) in (y..).zip(image.pixels().chunks_exact(image.width() as usize)) {
            for (column, pixel) in (x..).zip(pixels) {
                let (column, row) = (column.div_euclid(CELL as i32), row.div_euclid(CELL as i32));
                if (0..self.width as i32).contains(&column) && (0..height).contains(&row) {
                    self.cells[row as usize * self.width + column as usize] +=
                        scale * f32::from(pixel.alpha());
                }
            }
        }
    }

    /// Scatter the light over `radius` cells. Two box passes along each axis
    /// come close to a Gaussian at a cost that ignores the radius.
    pub fn blur(&self, radius: usize) -> Self {
        let width = self.width;
        let mut cells = self.cells.clone();
        let mut source = vec![0.; cells.len()];
        for _ in 0..2 {
            std::mem::swap(&mut cells, &mut source);
            for (line, out) in source
                .chunks_exact(width)
                .zip(cells.chunks_exact_mut(width))
            {
                average_line(line, out, radius);
            }
            std::mem::swap(&mut cells, &mut source);
            average_columns(&source, &mut cells, width, radius);
        }
        Self { width, cells }
    }

    /// Interpolate row `y` of the full-size image between cell centers.
    pub fn row(&self, y: usize, out: &mut [f32]) {
        let last = self.cells.len() / self.width - 1;
        let at = ((y as f32 + 0.5) / CELL as f32 - 0.5).clamp(0., last as f32);
        let row = |y: usize| &self.cells[y.min(last) * self.width..][..self.width];
        let (top, bottom, t) = (row(at as usize), row(at as usize + 1), at.fract());
        let cell = |x: usize| {
            let x = x.min(self.width - 1);
            top[x] + (bottom[x] - top[x]) * t
        };
        // The pixels between two cell centers start half a cell in.
        const HALF: usize = CELL / 2;
        let (first, rest) = out.split_at_mut(HALF);
        let mut left = cell(0);
        first.fill(left);
        for (x, block) in rest.chunks_mut(CELL).enumerate() {
            let right = cell(x + 1);
            for (i, v) in block.iter_mut().enumerate() {
                *v = left + (right - left) * (i as f32 + 0.5) / CELL as f32;
            }
            left = right;
        }
    }
}

fn average_line(line: &[f32], out: &mut [f32], radius: usize) {
    let scale = 1. / (2 * radius + 1) as f32;
    let mut sum: f32 = line.iter().take(radius).sum();
    for (i, out) in out.iter_mut().enumerate() {
        sum += line.get(i + radius).unwrap_or(&0.);
        *out = sum * scale;
        sum -= i.checked_sub(radius).map_or(0., |i| line[i]);
    }
}

/// Average all columns at once, one row after the other.
fn average_columns(cells: &[f32], out: &mut [f32], width: usize, radius: usize) {
    let scale = 1. / (2 * radius + 1) as f32;
    let row = |y: usize| cells.chunks_exact(width).nth(y);
    let mut sums = vec![0.; width];
    let add = |y: Option<usize>, sign: f32, sums: &mut [f32]| {
        if let Some(row) = y.and_then(row) {
            sums.iter_mut().zip(row).for_each(|(s, v)| *s += sign * v);
        }
    };
    (0..radius).for_each(|y| add(Some(y), 1., &mut sums));
    for (y, out) in out.chunks_exact_mut(width).enumerate() {
        add(Some(y + radius), 1., &mut sums);
        out.iter_mut().zip(&sums).for_each(|(o, s)| *o = s * scale);
        add(y.checked_sub(radius), -1., &mut sums);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_spreads_evenly_and_fades_with_distance() {
        let (width, height) = (160, 120);
        let mut mask = vec![0; width * height];
        for y in 56..60 {
            mask[y * width + 80..][..4].fill(255);
        }
        let source = Light::from_mask(&mask, width);
        let light = source.blur(3);
        let total = |l: &Light| l.cells.iter().sum::<f32>();
        assert!((total(&source) - 1.).abs() < 1e-5);
        assert!((total(&light) - 1.).abs() < 1e-3);
        let mut row = vec![0.; width];
        light.row(57, &mut row);
        assert!(row[82] > row[92] && row[92] > row[102]);
        assert!((row[72] - row[91]).abs() < 1e-5);
        assert!(row[10].abs() < 1e-5);
    }
}
