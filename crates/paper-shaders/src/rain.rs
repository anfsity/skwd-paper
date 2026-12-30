use paper_control::transitions::{CLOUDBURST, RAIN_WINDOW};
use std::fmt::Write as _;

pub(crate) const RAIN_MARKER: &str = "RAIN_GENERATED";

const CELL_HASH: [f32; 2] = [123.34, 456.21];
const CELL_MIX: f32 = 45.32;
const PAIR_SHIFT: f32 = 17.3;
const PLACE_SALT: [f32; 2] = [4.1, 6.7];
const PLACE_SHIFT: f32 = 3.0;
const BEAD_SALT: [f32; 2] = [3.0, 7.0];
const BUCKETS: usize = 16;
pub const RAIN_MESH_GRID: [u32; 2] = [40, 22];
const MESH_BOX: usize = 16;
pub(crate) const RAIN_MESH: &str = "rain-mesh";
pub(crate) const RAIN_DROPS: &str = "rain-drops";
const TILE: f32 = 0.05;
const TEXEL: usize = 4;
const DROP_TEXELS: usize = 3;
const HEADER_ROWS: usize = 1;
const INCLUDE_MARGIN: f32 = 0.01;
const HEAD_BOUND: f32 = 1.25;
const SIZE_UNIT: f32 = 0.1;
const SPAN_UNIT: f32 = 2.0;
const SLIDE: [f32; 3] = [0.07, 0.75, 1.5];
const HERMITE: [f32; 2] = [3.0, 2.0];
const EASE_SCALE: f32 = 4.0;
const EASE_POWER: i32 = 3;
const GLSL_FLOAT: &str = "float";
const LAYER_STRUCT: &str = "struct BurstLayer {\n    float cell;\n    vec2 radius;\n    int reach;\n    float run_cells;\n    float blend;\n};\n";
const GLSL_SEPARATOR: &str = ", ";
const IMPACT: [f32; 3] = [7.0, 13.0, 6.0];
const LAND_TIME: f32 = 0.12;

struct Layer {
    cell: f32,
    seed: [f32; 2],
    window: [f32; 2],
    bias: f32,
    radius: [f32; 2],
    keep: f32,
    reach: i32,
    run_odds: f32,
    run_cells: f32,
    blend: f32,
}

const LAYERS: [Layer; 4] = [
    Layer {
        cell: 0.045,
        seed: [31.0, 1.0],
        window: [0.02, 0.78],
        bias: 0.5,
        radius: [0.28, 0.45],
        keep: 0.55,
        reach: 4,
        run_odds: 0.35,
        run_cells: 2.0,
        blend: 0.01,
    },
    Layer {
        cell: 0.075,
        seed: [17.0, 2.0],
        window: [0.08, 0.82],
        bias: 0.5,
        radius: [0.32, 0.58],
        keep: 1.0,
        reach: 6,
        run_odds: 0.85,
        run_cells: 4.0,
        blend: 0.01,
    },
    Layer {
        cell: 0.16,
        seed: [7.0, 3.0],
        window: [0.3, 0.86],
        bias: 0.6,
        radius: [0.48, 0.75],
        keep: 1.0,
        reach: 5,
        run_odds: 0.9,
        run_cells: 3.0,
        blend: 0.02,
    },
    Layer {
        cell: 0.12,
        seed: [5.0, 4.0],
        window: [0.62, 0.88],
        bias: 0.7,
        radius: [1.15, 1.3],
        keep: 1.0,
        reach: 1,
        run_odds: 0.0,
        run_cells: 0.0,
        blend: 0.02,
    },
];

const BURST_SALT_TIME: [f32; 2] = [1.31, 7.0];
const BURST_SALT_SIZE: [f32; 2] = [0.77, 3.0];
const BURST_SALT_RUN: [f32; 2] = [2.9, 5.0];
const BURST_SALT_START: f32 = 3.7;
const BURST_SALT_BEAD: [f32; 2] = [5.0, 1.9];
const BURST_JITTER: f32 = 0.6;
const BURST_RUN_BIAS: f32 = 0.45;
const BURST_LATE: [f32; 2] = [0.55, 0.75];
const BURST_RUN_DELAY: [f32; 2] = [0.06, 0.1];
const BURST_RUN_TIME: [f32; 2] = [0.3, 0.25];
const BURST_RUN_REACH: [f32; 2] = [0.45, 0.55];
const BURST_WOBBLE: [f32; 3] = [0.08, 40.0, 20.0];
const BURST_SWELL: f32 = 0.1;
const BURST_SHAPE_BOUND: f32 = 0.6;
const BURST_ORIGIN: [f32; 2] = [0.55, 0.5];
const BURST_BEAD_JITTER: f32 = 0.5;
const BURST_BEAD_SIZE: [f32; 2] = [0.16, 0.12];
const BURST_TAIL: [f32; 2] = [1.8, 0.32];
const BURST_DROP_BLEND: f32 = 0.5;
const BURST_BEAD_COUNT: usize = 2;
const BURST_RUNNERS: usize = 24;
const BURST_RUNNER_START: [f32; 2] = [0.08, 0.6];
const BURST_RUNNER_CURVE: f32 = 0.7;
const BURST_RUNNER_SALT: f32 = 1300.0;
const BURST_RUNNER_SIZE: [f32; 2] = [0.036, 0.024];
const BURST_RUNNER_HASH: [f32; 2] = [2.3, 5.0];
const BURST_RUNNER_PACE: [f32; 2] = [0.6, 0.8];
const BURST_RUNNER_FLOOR: f32 = 0.3;
const BURST_RUNNER_BLEND: f32 = 0.02;
const BURST_RUNNER_SPAN: [f32; 4] = [0.04, 0.92, 0.06, 0.88];
const RAIN_BEAD_COUNT: usize = 3;

const WINDOW_DROPS: usize = 64;
const WINDOW_START: [f32; 2] = [0.02, 0.46];
const WINDOW_START_CURVE: f32 = 0.6;
const WINDOW_SIZE: [f32; 2] = [0.012, 0.058];
const WINDOW_RUNNER: f32 = 0.034;
const WINDOW_SPAN: [f32; 4] = [0.03, 0.94, 0.08, 0.88];
const WINDOW_HASH: [f32; 2] = [2.3, 5.0];
const WINDOW_GROW_SALT: f32 = 8.1;
const WINDOW_PACE: [f32; 2] = [0.6, 0.8];
const WINDOW_GROWTH: f32 = 0.85;
const WINDOW_GROW: [f32; 3] = [0.4, 0.25, 0.92];
const WINDOW_BLEND: [f32; 2] = [0.02, 0.14];
const WINDOW_MERGE: [f32; 2] = [0.42, 0.8];

pub struct RainTable {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<u16>,
    pub drops: Option<[u32; 2]>,
}

#[derive(Clone, Copy)]
struct Rect {
    min: [f32; 2],
    max: [f32; 2],
}

impl Rect {
    fn cell(home: [i32; 2], size: f32) -> Self {
        let min = home.map(|value| value as f32 * size);
        let max = home.map(|value| (value + 1) as f32 * size);
        Self { min, max }
    }

    fn reaches(self, centre: [f32; 2], radius: f32) -> bool {
        let dx = (self.min[0] - centre[0]).max(centre[0] - self.max[0]).max(0.0);
        let dy = (self.min[1] - centre[1]).max(centre[1] - self.max[1]).max(0.0);
        dx.hypot(dy) <= radius
    }
}

fn fract(value: f32) -> f32 {
    value - value.floor()
}

fn span(t: f32, [from, to]: [f32; 2]) -> f32 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

fn smoothstep(from: f32, to: f32, t: f32) -> f32 {
    let x = span(t, [from, to]);
    x * x * (HERMITE[0] - HERMITE[1] * x)
}

fn ease(t: f32) -> f32 {
    let p = t.clamp(0.0, 1.0);
    if p < 0.5 {
        EASE_SCALE * p.powi(EASE_POWER)
    } else {
        1.0 - (-2.0 * p + 2.0).powi(EASE_POWER) * 0.5
    }
}

fn hash(id: [f32; 2], [scale, shift]: [f32; 2]) -> f32 {
    let p = [0, 1].map(|axis| fract((id[axis] * scale + shift) * CELL_HASH[axis]));
    let dot = p[0] * (p[0] + CELL_MIX) + p[1] * (p[1] + CELL_MIX);
    fract((p[0] + dot) * (p[1] + dot))
}

fn line_hash(fi: f32, salt: [f32; 2]) -> f32 {
    hash([fi, 0.0], salt)
}

fn pair_hash(id: [f32; 2], shift: f32) -> [f32; 2] {
    let first = hash(id, [1.0, shift]);
    [first, hash(id, [1.0, shift + first + PAIR_SHIFT])]
}

fn slide(t: f32, start: f32) -> f32 {
    SLIDE[1] * (t - start - SLIDE[0]).max(0.0).powf(SLIDE[2])
}

fn place(fi: f32, [left, width, bottom, height]: [f32; 4], seed: f32) -> [f32; 2] {
    let x = left + width * line_hash(fi, [PLACE_SALT[0], seed]);
    let y = bottom + height * line_hash(fi, [PLACE_SALT[1], seed + PLACE_SHIFT]);
    [x, y]
}

fn unorm(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
}

fn bead_hashes(fi: f32) -> [f32; RAIN_BEAD_COUNT] {
    std::array::from_fn(|bead| line_hash(fi, [BEAD_SALT[0], bead as f32]))
}

fn bead_sizes(fi: f32) -> [f32; RAIN_BEAD_COUNT] {
    std::array::from_fn(|bead| line_hash(fi, [1.0, bead as f32 * BEAD_SALT[1]]))
}

struct GridDrop {
    offset: [f32; 2],
    start: f32,
    hr: f32,
    runs: f32,
    leave: f32,
    drift: [f32; BURST_BEAD_COUNT],
    bead: [f32; BURST_BEAD_COUNT],
}

impl GridDrop {
    fn new(layer: &Layer, id: [f32; 2], seed: f32) -> Option<Self> {
        let seed = seed * layer.seed[0] + layer.seed[1];
        let rn = pair_hash(id, seed);
        if rn[1] > layer.keep {
            return None;
        }
        let timing = hash(id, [BURST_SALT_TIME[0], seed + BURST_SALT_TIME[1]]).powf(layer.bias);
        let start = layer.window[0] + (layer.window[1] - layer.window[0]) * timing;
        let hr = hash(id, [BURST_SALT_SIZE[0], seed + BURST_SALT_SIZE[1]]);
        let odds = hash(id, [BURST_SALT_RUN[0], seed + BURST_SALT_RUN[1]]);
        let runs = f32::from(u8::from(layer.run_odds * (BURST_RUN_BIAS + hr) >= odds))
            * (1.0 - span(start, BURST_LATE));
        let leave =
            start + BURST_RUN_DELAY[0] + BURST_RUN_DELAY[1] * hash(id, [BURST_SALT_START, seed]);
        Some(Self {
            offset: rn.map(|value| 0.5 + (value - 0.5) * BURST_JITTER),
            start,
            hr,
            runs,
            leave,
            drift: std::array::from_fn(|bead| {
                hash(id, [1.0, bead as f32 * BURST_SALT_BEAD[0] + seed])
            }),
            bead: std::array::from_fn(|bead| hash(id, [BURST_SALT_BEAD[1], bead as f32 + seed])),
        })
    }

    fn texels(&self) -> [[u16; TEXEL]; DROP_TEXELS] {
        [
            [unorm(self.offset[0]), unorm(self.offset[1]), unorm(self.start), unorm(self.hr)],
            [
                unorm(self.runs),
                unorm(self.leave / SPAN_UNIT),
                unorm(0.5 + 0.5 * (self.hr * BURST_WOBBLE[2]).sin()),
                0,
            ],
            [unorm(self.drift[0]), unorm(self.drift[1]), unorm(self.bead[0]), unorm(self.bead[1])],
        ]
    }

    fn reach(&self, layer: &Layer, t: f32) -> Option<f32> {
        if self.start > t {
            return None;
        }
        let run_time = BURST_RUN_TIME[0] + BURST_RUN_TIME[1] * (1.0 - self.hr);
        let run = smoothstep(self.leave, self.leave + run_time, t);
        let slid = layer.run_cells
            * layer.cell
            * (BURST_RUN_REACH[0] + BURST_RUN_REACH[1] * self.hr)
            * self.runs
            * run;
        let size = layer.cell * (layer.radius[0] + (layer.radius[1] - layer.radius[0]) * self.hr);
        Some(slid + BURST_WOBBLE[0] * layer.cell + HEAD_BOUND * size)
    }
}

struct LineDrop {
    centre: [f32; 2],
    size: f32,
    start: f32,
    pace: f32,
    swell: f32,
    drift: [f32; RAIN_BEAD_COUNT],
    bead: [f32; RAIN_BEAD_COUNT],
}

impl LineDrop {
    fn runner(index: usize, seed: f32) -> Self {
        let fi = index as f32;
        let [x, y] = place(fi + BURST_RUNNER_SALT, BURST_RUNNER_SPAN, seed);
        Self {
            centre: [x, y.max(BURST_RUNNER_FLOOR)],
            size: BURST_RUNNER_SIZE[0]
                + BURST_RUNNER_SIZE[1]
                    * line_hash(fi, [BURST_RUNNER_HASH[0], seed + BURST_RUNNER_SALT]),
            start: BURST_RUNNER_START[0]
                + BURST_RUNNER_START[1] * (fi / BURST_RUNNERS as f32).powf(BURST_RUNNER_CURVE),
            pace: BURST_RUNNER_PACE[0]
                + BURST_RUNNER_PACE[1] * line_hash(fi, [BURST_RUNNER_HASH[1], seed]),
            swell: 0.0,
            drift: bead_hashes(fi),
            bead: bead_sizes(fi),
        }
    }

    fn window(index: usize, seed: f32) -> Self {
        let fi = index as f32;
        let hh = line_hash(fi, [WINDOW_HASH[0], seed]);
        Self {
            centre: place(fi, WINDOW_SPAN, seed),
            size: WINDOW_SIZE[0] + (WINDOW_SIZE[1] - WINDOW_SIZE[0]) * hh * hh,
            start: WINDOW_START[0]
                + WINDOW_START[1] * (fi / WINDOW_DROPS as f32).powf(WINDOW_START_CURVE),
            pace: WINDOW_PACE[0] + WINDOW_PACE[1] * line_hash(fi, [WINDOW_HASH[1], seed]),
            swell: WINDOW_GROW[0] + WINDOW_GROW[1] * line_hash(fi, [WINDOW_GROW_SALT, seed]),
            drift: bead_hashes(fi),
            bead: bead_sizes(fi),
        }
    }

    fn texels(&self) -> [[u16; TEXEL]; DROP_TEXELS] {
        [
            [
                unorm(self.centre[0]),
                unorm(self.centre[1]),
                unorm(self.size / SIZE_UNIT),
                unorm(self.start),
            ],
            [
                unorm(self.pace / SPAN_UNIT),
                unorm(self.swell),
                unorm(self.drift[0]),
                unorm(self.drift[1]),
            ],
            [unorm(self.drift[2]), unorm(self.bead[0]), unorm(self.bead[1]), unorm(self.bead[2])],
        ]
    }

    fn runner_reach(&self, t: f32) -> Option<f32> {
        (self.start <= t).then(|| {
            slide(t, self.start) * self.pace + HEAD_BOUND * self.size + 2.0 * BURST_RUNNER_BLEND
        })
    }

    fn window_reach(&self, t: f32) -> Option<f32> {
        if self.start > t {
            return None;
        }
        let slid = if self.size > WINDOW_RUNNER {
            slide(t, self.start) * (self.size / WINDOW_SIZE[1]) * self.pace
        } else {
            0.0
        };
        let grown = WINDOW_GROWTH * ease(span(t, [self.swell, WINDOW_GROW[2]]));
        let blend = WINDOW_BLEND[0] + (WINDOW_BLEND[1] - WINDOW_BLEND[0]) * span(t, WINDOW_MERGE);
        Some(slid + HEAD_BOUND * self.size + grown + 2.0 * blend)
    }
}

struct Sheet {
    width: usize,
    rows: Vec<Vec<[u16; TEXEL]>>,
}

impl Sheet {
    fn band(&mut self, rows: Vec<Vec<[u16; TEXEL]>>) -> u16 {
        let base = self.rows.len() as u16;
        self.width = rows.iter().map(Vec::len).fold(self.width, usize::max);
        self.rows.extend(rows);
        base
    }

    fn finish(mut self, header: Vec<[u16; TEXEL]>, drops: Option<[u32; 2]>) -> RainTable {
        self.width = self.width.max(header.len());
        self.rows[0] = header;
        let texels = self
            .rows
            .iter()
            .flat_map(|row| {
                row.iter().copied().chain(std::iter::repeat([0; TEXEL])).take(self.width)
            })
            .flatten()
            .collect();
        RainTable { width: self.width as u32, height: self.rows.len() as u32, texels, drops }
    }
}

fn bucket_end(bucket: usize) -> f32 {
    (bucket + 1) as f32 / BUCKETS as f32
}

fn split_mask(mask: u32) -> [u16; 2] {
    [(mask & u32::from(u16::MAX)) as u16, (mask >> u16::BITS) as u16]
}

fn grid_bands(sheet: &mut Sheet, aspect: f32, seed: f32) -> Vec<[u16; TEXEL]> {
    LAYERS
        .iter()
        .map(|layer| {
            let home_cols = (aspect / layer.cell).ceil() as i32 + 1;
            let home_rows = (1.0 / layer.cell).ceil() as i32 + 1;
            let cols = home_cols + 2;
            let rows = home_rows + layer.reach + 1;
            let drops: Vec<Vec<Option<GridDrop>>> = (-1..rows - 1)
                .map(|y| {
                    (-1..cols - 1)
                        .map(|x| GridDrop::new(layer, [x as f32, y as f32], seed))
                        .collect()
                })
                .collect();
            let data = drops
                .iter()
                .map(|row| {
                    row.iter()
                        .flat_map(|drop| {
                            drop.as_ref()
                                .map_or([[0, 0, u16::MAX, 0]; DROP_TEXELS], GridDrop::texels)
                        })
                        .collect()
                })
                .collect();
            let data_base = sheet.band(data);
            let masks = (0..home_rows)
                .map(|hy| {
                    (0..home_cols)
                        .flat_map(|hx| {
                            let rect = Rect::cell([hx, hy], layer.cell);
                            (0..BUCKETS).map(move |bucket| (rect, hx, hy, bucket))
                        })
                        .map(|(rect, hx, hy, bucket)| {
                            let t = bucket_end(bucket);
                            let widest = layer.cell * layer.radius[1] * BURST_DROP_BLEND;
                            (-1..=layer.reach)
                                .flat_map(|oy| (-1..=1).map(move |ox| (ox, oy)))
                                .enumerate()
                                .filter(|(_, (ox, oy))| {
                                    let id = [hx + ox, hy + oy];
                                    let drop = &drops[(id[1] + 1) as usize][(id[0] + 1) as usize];
                                    drop.as_ref().is_some_and(|drop| {
                                        let centre = [0, 1].map(|axis| {
                                            (id[axis] as f32 + drop.offset[axis]) * layer.cell
                                        });
                                        drop.reach(layer, t).is_some_and(|reach| {
                                            rect.reaches(
                                                centre,
                                                reach + 2.0 * widest + INCLUDE_MARGIN,
                                            )
                                        })
                                    })
                                })
                                .fold(0u32, |mask, (bit, _)| mask | 1 << bit)
                        })
                        .collect::<Vec<u32>>()
                        .chunks(2)
                        .map(|pair| {
                            let [even_low, even_high] = split_mask(pair[0]);
                            let [odd_low, odd_high] = split_mask(pair[1]);
                            [even_low, even_high, odd_low, odd_high]
                        })
                        .collect()
                })
                .collect();
            let mask_base = sheet.band(masks);
            [data_base, cols as u16, home_cols as u16, mask_base]
        })
        .collect()
}

fn line_band(
    sheet: &mut Sheet,
    aspect: f32,
    drops: &[LineDrop],
    reach: fn(&LineDrop, f32) -> Option<f32>,
) -> [u16; TEXEL] {
    let data = sheet.band(vec![drops.iter().flat_map(LineDrop::texels).collect()]);
    let cols = (aspect / TILE).ceil() as i32 + 1;
    let rows = (1.0 / TILE).ceil() as i32 + 1;
    let masks = (0..rows)
        .map(|ty| {
            (0..cols)
                .flat_map(|tx| (0..BUCKETS).map(move |bucket| (tx, bucket)))
                .map(|(tx, bucket)| {
                    let rect = Rect::cell([tx, ty], TILE);
                    let t = bucket_end(bucket);
                    let mask = drops
                        .iter()
                        .enumerate()
                        .filter(|(_, drop)| {
                            let centre = [drop.centre[0] * aspect, drop.centre[1]];
                            reach(drop, t)
                                .is_some_and(|reach| rect.reaches(centre, reach + INCLUDE_MARGIN))
                        })
                        .fold(0u64, |mask, (bit, _)| mask | 1 << bit);
                    std::array::from_fn(|part| (mask >> (part as u32 * u16::BITS)) as u16)
                })
                .collect()
        })
        .collect();
    let mask_base = sheet.band(masks);
    [data, mask_base, cols as u16, rows as u16]
}

pub fn rain_landmarks(name: &str, seed: f32, aspect: f32, t: f32) -> Vec<([f32; 2], f32)> {
    match name {
        CLOUDBURST => LAYERS
            .iter()
            .flat_map(|layer| {
                let cols = (aspect / layer.cell).ceil() as i32;
                let rows = (1.0 / layer.cell).ceil() as i32;
                (0..rows).flat_map(move |y| (0..cols).map(move |x| (layer, [x, y])))
            })
            .filter_map(|(layer, id)| {
                let drop = GridDrop::new(layer, id.map(|value| value as f32), seed)?;
                let still = drop.runs == 0.0 || t < drop.leave;
                (t >= drop.start + LAND_TIME && still).then(|| {
                    let centre =
                        [0, 1].map(|axis| (id[axis] as f32 + drop.offset[axis]) * layer.cell);
                    (
                        centre,
                        layer.cell
                            * (layer.radius[0] + (layer.radius[1] - layer.radius[0]) * drop.hr),
                    )
                })
            })
            .collect(),
        RAIN_WINDOW => (0..WINDOW_DROPS)
            .map(|index| LineDrop::window(index, seed))
            .filter(|drop| t >= drop.start + LAND_TIME && drop.size <= WINDOW_RUNNER)
            .map(|drop| ([drop.centre[0] * aspect, drop.centre[1]], drop.size))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn rain_mesh_frag_vk() -> String {
    crate::effect_frag_vk(RAIN_MESH, crate::effects::RAIN_MESH_FRAG)
}

pub fn rain_drops_frag_vk() -> String {
    crate::effect_frag_vk(RAIN_DROPS, crate::effects::RAIN_DROPS_FRAG)
}

pub fn rain_table(name: &str, seed: f32, aspect: f32) -> Option<RainTable> {
    let mut sheet = Sheet { width: 0, rows: vec![Vec::new(); HEADER_ROWS] };
    let (header, drops) = match name {
        CLOUDBURST => {
            let mut header = grid_bands(&mut sheet, aspect, seed);
            let drops = header.iter().fold([0, 0], |[width, height], &[_, cols, _, masks]| {
                [width.max(u32::from(cols) * DROP_TEXELS as u32), height.max(u32::from(masks))]
            });
            let runners: Vec<LineDrop> =
                (0..BURST_RUNNERS).map(|index| LineDrop::runner(index, seed)).collect();
            header.push(line_band(&mut sheet, aspect, &runners, LineDrop::runner_reach));
            (header, Some(drops))
        }
        RAIN_WINDOW => {
            let drops: Vec<LineDrop> =
                (0..WINDOW_DROPS).map(|index| LineDrop::window(index, seed)).collect();
            (vec![line_band(&mut sheet, aspect, &drops, LineDrop::window_reach)], None)
        }
        _ => return None,
    };
    Some(sheet.finish(header, drops))
}

fn vector(values: &[f32]) -> String {
    let parts: Vec<String> = values.iter().map(|value| format!("{value:?}")).collect();
    match values.len() {
        1 => parts[0].clone(),
        count => format!("vec{count}({})", parts.join(GLSL_SEPARATOR)),
    }
}

const GLSL_FLOATS: [(&str, &[f32]); 24] = [
    ("RAIN_HEAD_BOUND", &[HEAD_BOUND]),
    ("RAIN_IMPACT", &IMPACT),
    ("RAIN_LAND_TIME", &[LAND_TIME]),
    ("RAIN_SIZE_UNIT", &[SIZE_UNIT]),
    ("RAIN_SPAN_UNIT", &[SPAN_UNIT]),
    ("RAIN_SLIDE", &SLIDE),
    ("RAIN_TILE", &[TILE]),
    ("BURST_SWELL", &[BURST_SWELL]),
    ("BURST_SHAPE_BOUND", &[BURST_SHAPE_BOUND]),
    ("BURST_ORIGIN", &BURST_ORIGIN),
    ("BURST_BEAD_JITTER", &[BURST_BEAD_JITTER]),
    ("BURST_BEAD_SIZE", &BURST_BEAD_SIZE),
    ("BURST_TAIL", &BURST_TAIL),
    ("BURST_RUN_TIME", &BURST_RUN_TIME),
    ("BURST_RUN_REACH", &BURST_RUN_REACH),
    ("BURST_WOBBLE", &BURST_WOBBLE),
    ("BURST_DROP_BLEND", &[BURST_DROP_BLEND]),
    ("BURST_RUNNER_BLEND", &[BURST_RUNNER_BLEND]),
    ("WINDOW_SIZE", &WINDOW_SIZE),
    ("WINDOW_RUNNER", &[WINDOW_RUNNER]),
    ("WINDOW_GROWTH", &[WINDOW_GROWTH]),
    ("WINDOW_GROW_END", &[WINDOW_GROW[2]]),
    ("WINDOW_BLEND", &WINDOW_BLEND),
    ("WINDOW_MERGE", &WINDOW_MERGE),
];

const GLSL_INTS: [(&str, usize); 7] = [
    ("RAIN_BUCKETS", BUCKETS),
    ("RAIN_DROP_TEXELS", DROP_TEXELS),
    ("RAIN_MESH_BOX", MESH_BOX),
    ("RAIN_BEAD_COUNT", RAIN_BEAD_COUNT),
    ("BURST_BEAD_COUNT", BURST_BEAD_COUNT),
    ("BURST_RUNNERS", BURST_RUNNERS),
    ("WINDOW_DROPS", WINDOW_DROPS),
];

pub(crate) fn rain_consts() -> String {
    let mut out = String::new();
    for (name, values) in GLSL_FLOATS {
        let kind =
            if values.len() == 1 { GLSL_FLOAT.to_owned() } else { format!("vec{}", values.len()) };
        let _ = writeln!(out, "const {kind} {name} = {};", vector(values));
    }
    for (name, value) in GLSL_INTS {
        let _ = writeln!(out, "const int {name} = {value};");
    }
    let layers: Vec<String> = LAYERS
        .iter()
        .map(|layer| {
            format!(
                "BurstLayer({:?}, {}, {}, {:?}, {:?})",
                layer.cell,
                vector(&layer.radius),
                layer.reach,
                layer.run_cells,
                layer.blend
            )
        })
        .collect();
    let [cols, rows] = RAIN_MESH_GRID.map(|cells| cells as f32);
    let _ = writeln!(out, "const vec2 RAIN_MESH_GRID = {};", vector(&[cols, rows]));
    out.push_str(LAYER_STRUCT);
    let _ = writeln!(out, "const int BURST_LAYER_COUNT = {};", LAYERS.len());
    let _ = writeln!(
        out,
        "const BurstLayer BURST_LAYERS[BURST_LAYER_COUNT] = BurstLayer[BURST_LAYER_COUNT]({});",
        layers.join(GLSL_SEPARATOR)
    );
    out
}

#[cfg(test)]
#[path = "rain_tests.rs"]
mod tests;
