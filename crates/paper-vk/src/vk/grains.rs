use super::Framing;
use image::imageops::{FilterType, crop_imm, resize};
use image::{GrayImage, ImageBuffer, Luma};
use paper_control::transitions::GrainDensity;
use paper_geom::{FILL_LETTERBOX, FILL_TILE};
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};
use paper_shaders::{GRAIN_TABLE_WIDTH, GrainSlot};

pub(crate) type Plane = ImageBuffer<Luma<u16>, Vec<u16>>;

const INSIDE: u16 = u16::MAX / 2;
const LOOSE_CENTRE: [f32; 2] = [0.5; 2];
const LOOSE_RANGE: [f32; 2] = [0.3, 0.6];
const LOOSE_DEPTH: f32 = 0.5;
const EMPTY_BOX: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
const TITLE_SIZES: [f32; 3] = [320.0, 16.0, 2.0];
const SINGLE_LINE_WORDS: usize = 2;
const TITLE_FIT: [f32; 2] = [0.84, 0.5];
const LINE_HEIGHT: f32 = 0.86;
const TITLE_RAISE: f32 = 0.08;
const TITLE_MARGIN: f32 = 0.06;
const OPAQUE: u8 = 127;
const WORD_BITS: u32 = u16::BITS;
const TEXEL: usize = 4;

pub(crate) struct Break {
    pub column: u32,
    pub word: bool,
}

pub(crate) struct Title {
    pub alpha: GrayImage,
    pub width: f32,
    pub left: f32,
    pub baseline: f32,
    pub breaks: Vec<Break>,
    pub em: f32,
    pub middle: f32,
    pub rtl: bool,
}

struct Row {
    span: [u32; 2],
    centre: f32,
    extent: f32,
}

struct Pieces {
    ink: Vec<Option<[u32; 2]>>,
    word: Vec<bool>,
}

impl Pieces {
    fn of(title: &Title) -> Self {
        let full = title.alpha.width();
        let [first, last] = if title.rtl { [full, 0] } else { [0, full] };
        let cuts = title.breaks.iter().map(|cut| cut.column);
        let bounds: Vec<u32> = std::iter::once(first).chain(cuts).chain([last]).collect();
        let inked: Vec<bool> = (0..full)
            .map(|column| {
                (0..title.alpha.height()).any(|row| title.alpha.get_pixel(column, row).0[0] != 0)
            })
            .collect();
        let ink = bounds
            .windows(2)
            .map(|pair| {
                let [low, high] = [pair[0].min(pair[1]), pair[0].max(pair[1])];
                let mut hits = (low..high).filter(|&column| inked[column as usize]);
                hits.next().map(|start| [start, hits.next_back().unwrap_or(start) + 1])
            })
            .collect();
        let word = std::iter::once(false).chain(title.breaks.iter().map(|cut| cut.word)).collect();
        Self { ink, word }
    }

    fn count(&self) -> usize {
        self.ink.len()
    }

    fn span(&self, [first, last]: [usize; 2]) -> Option<[u32; 2]> {
        self.ink[first..=last].iter().flatten().fold(None, |span, &[start, end]| {
            Some(span.map_or([start, end], |[low, high]: [u32; 2]| [low.min(start), high.max(end)]))
        })
    }

    fn row(&self, run: [usize; 2]) -> Option<Row> {
        let span = self.span(run)?;
        let [start, end] = span.map(|edge| edge as f32);
        Some(Row { span, centre: f32::midpoint(start, end), extent: end - start })
    }

    fn rows(&self, runs: &[[usize; 2]]) -> Vec<Row> {
        runs.iter().filter_map(|&run| self.row(run)).collect()
    }

    fn wrapped(&self, widest: f32) -> Option<Vec<[usize; 2]>> {
        let mut runs = Vec::new();
        let mut first = 0;
        while first < self.count() {
            let fits = |last| self.row([first, last]).is_none_or(|row| row.extent <= widest);
            if !fits(first) {
                return None;
            }
            let mut last = first;
            while last + 1 < self.count() && fits(last + 1) {
                last += 1;
            }
            if last + 1 < self.count() && !self.word[last + 1] {
                last = (first + 1..=last)
                    .rev()
                    .find(|&piece| self.word[piece])
                    .map_or(last, |piece| piece - 1);
            }
            runs.push([first, last]);
            first = last + 1;
        }
        Some(runs)
    }
}

pub(crate) struct GrainSource {
    pub subject: Option<Plane>,
    pub depth: Plane,
    pub framing: Framing,
    pub picture: [u32; 2],
    pub accent: [f32; 3],
    pub title: Option<Title>,
}

struct Screen {
    map: [f32; 4],
    page: [f32; 4],
    fill: i32,
}

struct Subject {
    cells: u32,
    sum: [f64; 3],
    near: f32,
    far: f32,
}

struct Lettering {
    cells: Vec<[f32; 2]>,
    by_x: Vec<[f32; 2]>,
    bounds: [f32; 4],
}

fn composed([scale_x, scale_y, shift_x, shift_y]: [f32; 4], outer: [f32; 4]) -> [f32; 4] {
    let [x, y] = windowed([shift_x, shift_y], outer);
    let [outer_x, outer_y, _, _] = outer;
    [scale_x * outer_x, scale_y * outer_y, x, y]
}

fn windowed([x, y]: [f32; 2], [scale_x, scale_y, shift_x, shift_y]: [f32; 4]) -> [f32; 2] {
    [x * scale_x + shift_x, y * scale_y + shift_y]
}

fn sample(plane: &Plane, [u, v]: [f32; 2]) -> f32 {
    let [u, v] = [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)];
    image::imageops::sample_bilinear(plane, u, v).map_or(0.0, |pixel| f32::from(pixel.0[0]))
}

impl Screen {
    fn new(framing: &Framing, uv: [f32; 4]) -> Self {
        Self {
            map: composed(uv, framing.maps),
            page: composed(uv, framing.page),
            fill: framing.fill,
        }
    }

    fn source(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [u, v] = windowed([x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)], self.map);
        if self.fill == FILL_TILE { [u.rem_euclid(1.0), v.rem_euclid(1.0)] } else { [u, v] }
    }

    fn bars(&self, point: [f32; 2]) -> bool {
        let [u, v] = windowed(point, self.page);
        self.fill == FILL_LETTERBOX && !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v))
    }
}

impl Subject {
    const EMPTY: Self = Self { cells: 0, sum: [0.0; 3], near: 1.0, far: 0.0 };

    fn add(&mut self, [u, v]: [f32; 2], depth: f32) {
        self.cells += 1;
        self.sum[0] += f64::from(u);
        self.sum[1] += f64::from(v);
        self.sum[2] += f64::from(depth);
        self.near = self.near.min(depth);
        self.far = self.far.max(depth);
    }

    fn centre(&self) -> [f32; 2] {
        if self.cells == 0 {
            return LOOSE_CENTRE;
        }
        [0, 1].map(|axis| (self.sum[axis] / f64::from(self.cells)) as f32)
    }

    fn header(&self) -> [[f32; TEXEL]; 2] {
        let [x, y] = self.centre();
        if self.cells == 0 {
            let [near, far] = LOOSE_RANGE;
            return [[x, y, near, far], [LOOSE_DEPTH, 0.0, 0.0, 0.0]];
        }
        let mean = (self.sum[2] / f64::from(self.cells)) as f32;
        [[x, y, self.near, self.far], [mean, 0.0, 0.0, 0.0]]
    }
}

fn subject(source: &GrainSource, screen: &Screen, [columns, rows]: [u32; 2]) -> Subject {
    let mut found = Subject::EMPTY;
    let Some(matte) = &source.subject else {
        return found;
    };
    let window = source.framing.window;
    let depth_window = source.framing.depth_window;
    for row in 0..rows {
        for column in 0..columns {
            let cell = [(column as f32 + 0.5) / columns as f32, (row as f32 + 0.5) / rows as f32];
            if screen.bars(cell) {
                continue;
            }
            let point = screen.source(cell);
            if sample(matte, windowed(point, window)) <= f32::from(INSIDE) {
                continue;
            }
            let depth = sample(&source.depth, windowed(point, depth_window)) / f32::from(u16::MAX);
            found.add(cell, depth);
        }
    }
    found
}

fn fits(title: &Title, rows: &[Row], size: f32, [columns, lines]: [u32; 2]) -> bool {
    let widest = rows.iter().map(|row| row.extent).fold(0.0, f32::max) / title.em;
    let count = rows.len() as f32;
    widest * size <= columns as f32 * TITLE_FIT[0]
        && size * LINE_HEIGHT * count <= lines as f32 * TITLE_FIT[1]
}

fn shrunk(title: &Title, rows: &[Row], grid: [u32; 2]) -> Option<f32> {
    let [start, least, step] = TITLE_SIZES;
    let mut size = start;
    while size > least && !fits(title, rows, size, grid) {
        size -= step;
    }
    fits(title, rows, size, grid).then_some(size)
}

fn wrapped(title: &Title, pieces: &Pieces, grid: [u32; 2]) -> (Vec<Row>, f32) {
    let [start, _, step] = TITLE_SIZES;
    let mut size = start;
    loop {
        let widest = grid[0] as f32 * TITLE_FIT[0] * title.em / size;
        let rows = pieces.wrapped(widest).map(|runs| pieces.rows(&runs));
        match rows {
            Some(rows) if size <= step || fits(title, &rows, size, grid) => return (rows, size),
            _ if size <= step => return (pieces.rows(&[[0, pieces.count() - 1]]), size),
            _ => size -= step,
        }
    }
}

fn layout(title: &Title, grid: [u32; 2]) -> (Vec<Row>, f32) {
    let words: Vec<usize> = title
        .breaks
        .iter()
        .enumerate()
        .filter(|(_, cut)| cut.word)
        .map(|(idx, _)| idx + 1)
        .collect();
    if words.len() < SINGLE_LINE_WORDS {
        let centre = title.left + title.width / 2.0;
        let rows = vec![Row { span: [0, title.alpha.width()], centre, extent: title.width }];
        if let Some(size) = shrunk(title, &rows, grid) {
            return (rows, size);
        }
    }
    let pieces = Pieces::of(title);
    if words.len() >= SINGLE_LINE_WORDS {
        let split = words[(words.len() + 1).div_ceil(2) - 1];
        let rows = pieces.rows(&[[0, split - 1], [split, pieces.count() - 1]]);
        if let Some(size) = shrunk(title, &rows, grid) {
            return (rows, size);
        }
    }
    wrapped(title, &pieces, grid)
}

struct Placed {
    origin: [i64; 2],
    image: GrayImage,
}

pub(crate) struct Placement {
    pub table: Pixels,
    pub title: Pixels,
}

fn placed(title: &Title, centre_y: f32, grid: [u32; 2], detail: f32) -> Vec<Placed> {
    let [columns, rows] = grid;
    let (lines, size) = layout(title, grid);
    let scale = size / title.em;
    let count = lines.len() as f32;
    let lead = size * LINE_HEIGHT;
    let margin = rows as f32 * TITLE_MARGIN;
    let middle = ((centre_y - TITLE_RAISE) * rows as f32)
        .max(lead * count / 2.0 + margin)
        .min(rows as f32 - lead * count / 2.0 - margin);
    let rise = title.middle * scale;
    let height = title.alpha.height();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let baseline = middle + (index as f32 - (count - 1.0) / 2.0) * lead + rise;
        let [start, end] = line.span;
        let crop = crop_imm(&title.alpha, start, 0, end - start, height);
        let [width, tall] =
            [end - start, height].map(|edge| (edge as f32 * scale).round().max(1.0) as u32);
        let [width, tall] = [width, tall].map(|edge| (edge as f32 * detail).round() as u32);
        let image = resize(&crop.to_image(), width, tall, FilterType::Triangle);
        let left = columns as f32 / 2.0 - (line.centre - start as f32) * scale;
        let top = baseline - title.baseline * scale;
        found.push(Placed { origin: [left.round() as i64, top.round() as i64], image });
    }
    found
}

fn letter_mask(title: &Title, centre_y: f32, coarse: [u32; 2], grid: [u32; 2]) -> GrayImage {
    let [columns, rows] = grid;
    let scale = [0, 1].map(|axis| grid[axis] as f32 / coarse[axis] as f32);
    let mut mask = GrayImage::new(columns, rows);
    for Placed { origin, image } in placed(title, centre_y, coarse, scale[1]) {
        let origin = [0, 1].map(|axis| (origin[axis] as f32 * scale[axis]).round() as i64);
        for (x, y, pixel) in image.enumerate_pixels() {
            let [column, row] = [origin[0] + i64::from(x), origin[1] + i64::from(y)];
            let inside =
                (0..i64::from(columns)).contains(&column) && (0..i64::from(rows)).contains(&row);
            if inside && pixel.0[0] > OPAQUE {
                mask.put_pixel(column as u32, row as u32, Luma([u8::MAX]));
            }
        }
    }
    mask
}

fn by_column(spots: &[[u32; 2]], columns: u32) -> Vec<[u32; 2]> {
    let mut starts = vec![0; columns as usize + 1];
    for &[x, _] in spots {
        starts[x as usize + 1] += 1;
    }
    for column in 1..starts.len() {
        starts[column] += starts[column - 1];
    }
    let mut sorted = vec![[0; 2]; spots.len()];
    for &spot in spots {
        let next = &mut starts[spot[0] as usize];
        sorted[*next] = spot;
        *next += 1;
    }
    sorted
}

fn lettering(title: &Title, centre_y: f32, coarse: [u32; 2], grid: [u32; 2]) -> Lettering {
    let [columns, rows] = grid.map(|edge| edge as f32);
    let mask = letter_mask(title, centre_y, coarse, grid);
    let spots: Vec<[u32; 2]> = mask
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel.0[0] != 0)
        .map(|(x, y, _)| [x, y])
        .collect();
    let bounds = spots.iter().fold(EMPTY_BOX, |[left, top, right, bottom], &[x, y]| {
        let [x, y] = [x as f32, y as f32];
        [
            left.min(x / columns),
            top.min(y / rows),
            right.max((x + 1.0) / columns),
            bottom.max((y + 1.0) / rows),
        ]
    });
    let cell = |&[x, y]: &[u32; 2]| [(x as f32 + 0.5) / columns, (y as f32 + 0.5) / rows];
    let by_x = by_column(&spots, grid[0]).iter().map(cell).collect();
    Lettering { cells: spots.iter().map(cell).collect(), by_x, bounds }
}

fn raster(title: &Title, centre_y: f32, grid: [u32; 2], detail: f32) -> (Pixels, [f32; 4]) {
    let (_, size) = layout(title, grid);
    let detail = detail.min(title.em / size).max(1.0);
    let lines = placed(title, centre_y, grid, detail);
    if lines.is_empty() {
        return (blank(), EMPTY_BOX);
    }
    let low = lines
        .iter()
        .map(|line| line.origin)
        .fold([i64::MAX; 2], |low, origin| [low[0].min(origin[0]), low[1].min(origin[1])]);
    let shifted: Vec<[i64; 2]> = lines
        .iter()
        .map(|line| {
            [0, 1].map(|axis| ((line.origin[axis] - low[axis]) as f32 * detail).round() as i64)
        })
        .collect();
    let high = lines.iter().zip(&shifted).fold([1, 1], |high, (line, [x, y])| {
        [
            high[0].max(x + i64::from(line.image.width())),
            high[1].max(y + i64::from(line.image.height())),
        ]
    });
    let mut canvas = GrayImage::new(high[0] as u32, high[1] as u32);
    let stride = canvas.width() as usize;
    for (line, &[x, y]) in lines.iter().zip(&shifted) {
        let width = line.image.width() as usize;
        for (row, source) in line.image.as_raw().chunks_exact(width).enumerate() {
            let start = (y as usize + row) * stride + x as usize;
            for (target, &level) in canvas.as_mut()[start..start + width].iter_mut().zip(source) {
                *target = (*target).max(level);
            }
        }
    }
    let [columns, rows] = grid.map(|edge| edge as f32);
    let [left, top] = low.map(|edge| edge as f32);
    let rect = [
        left / columns,
        top / rows,
        (left + high[0] as f32 / detail) / columns,
        (top + high[1] as f32 / detail) / rows,
    ];
    let level =
        MipLevel { width: canvas.width(), height: canvas.height(), data: canvas.into_raw() };
    (Pixels { format: PixelFormat::R8, levels: vec![level] }, rect)
}

fn blank() -> Pixels {
    let level = MipLevel { width: 1, height: 1, data: vec![0] };
    Pixels { format: PixelFormat::R8, levels: vec![level] }
}

fn channel(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
}

pub(crate) fn table(
    source: &GrainSource,
    extent: [u32; 2],
    uv: [f32; 4],
    density: GrainDensity,
) -> Placement {
    let coarse = paper_shaders::grain_grid(extent, GrainDensity::Coarse);
    let grid = paper_shaders::grain_grid(extent, density);
    let detail = extent[1] as f32 / coarse[1] as f32;
    let screen = Screen::new(&source.framing, uv);
    let found = subject(source, &screen, coarse);
    let [centre, mut depth] = found.header();
    depth[1..].copy_from_slice(&source.accent);
    let rtl = source.title.as_ref().is_some_and(|title| title.rtl);
    let centre_y = found.centre()[1];
    let letters = source.title.as_ref().map(|title| lettering(title, centre_y, coarse, grid));
    let (title, rect) = source
        .title
        .as_ref()
        .map_or((blank(), EMPTY_BOX), |title| raster(title, centre_y, coarse, detail));
    let (cells, by_x, bounds) = letters
        .map_or((Vec::new(), Vec::new(), EMPTY_BOX), |text| (text.cells, text.by_x, text.bounds));
    let count = cells.len() as u32;
    let mut words = vec![[0; TEXEL]; GrainSlot::Cells as usize];
    words[GrainSlot::Centre as usize] = centre.map(channel);
    words[GrainSlot::Depth as usize] = depth.map(channel);
    words[GrainSlot::Box as usize] = bounds.map(channel);
    let [rtl, pixel] = [rtl, density == GrainDensity::Pixel].map(|flag| f32::from(u8::from(flag)));
    words[GrainSlot::Reading as usize] = [rtl, pixel, 0.0, 0.0].map(channel);
    words[GrainSlot::Raster as usize] = rect.map(channel);
    words[GrainSlot::Sizes as usize] =
        [grid[0] as u16, grid[1] as u16, (count >> WORD_BITS) as u16, count as u16];
    words.extend(
        cells
            .iter()
            .zip(&by_x)
            .map(|(cell, along)| [cell[0], cell[1], along[0], along[1]].map(channel)),
    );
    let width = GRAIN_TABLE_WIDTH as usize;
    let rows = words.len().div_ceil(width);
    words.resize(rows * width, [0; TEXEL]);
    let data = words.into_iter().flatten().flat_map(u16::to_le_bytes).collect();
    let level = MipLevel { width: GRAIN_TABLE_WIDTH, height: rows as u32, data };
    Placement { table: Pixels { format: PixelFormat::Rgba16, levels: vec![level] }, title }
}

#[cfg(test)]
#[path = "grains_tests.rs"]
mod tests;
