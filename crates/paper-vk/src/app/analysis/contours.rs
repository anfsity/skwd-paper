use paper_geom::visit_nearest;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const AXIS_COST: u32 = 1000;
const DIAGONAL_COST: u32 = 1414;
const OPEN_SEAM_RADIUS: f32 = 6.0;
const NORMAL_STEP: f32 = 2.0;
pub(super) const PIXEL_CENTRE: f32 = 0.5;
const REMOTE_BEGIN: f32 = 0.30;
const REMOTE_STAGGER: f32 = 0.25;
const REMOTE_END: f32 = 0.98;
const STEPS: [([isize; 2], u32); 8] = [
    ([1, 0], AXIS_COST),
    ([-1, 0], AXIS_COST),
    ([0, 1], AXIS_COST),
    ([0, -1], AXIS_COST),
    ([1, 1], DIAGONAL_COST),
    ([1, -1], DIAGONAL_COST),
    ([-1, 1], DIAGONAL_COST),
    ([-1, -1], DIAGONAL_COST),
];

pub(super) struct Contours {
    pub signed: Vec<f32>,
    pub order: Vec<f32>,
    pub summit: f32,
    pub length: f32,
    pub centre: f32,
    pub pole: [f32; 2],
    pub bounds: [f32; 4],
}

pub(super) struct Grid {
    pub size: [usize; 2],
}

impl Grid {
    pub(super) fn point(&self, idx: usize) -> [f32; 2] {
        [(idx % self.size[0]) as f32, (idx / self.size[0]) as f32]
    }

    pub(super) fn uv(&self, idx: usize) -> [f32; 2] {
        let [x, y] = self.point(idx);
        [(x + PIXEL_CENTRE) / self.size[0] as f32, (y + PIXEL_CENTRE) / self.size[1] as f32]
    }

    fn offset(&self, idx: usize, [dx, dy]: [isize; 2]) -> Option<usize> {
        let [width, height] = self.size;
        let x = (idx % width).checked_add_signed(dx)?;
        let y = (idx / width).checked_add_signed(dy)?;
        (x < width && y < height).then_some(y * width + x)
    }

    pub(super) fn distance(&self, from: usize, to: usize) -> f32 {
        let [x, y] = self.point(from);
        let [sx, sy] = self.point(to);
        (x - sx).hypot(y - sy)
    }

    fn normal(&self, signed: &[f32], idx: usize) -> [f32; 2] {
        let sample = |dx, dy| signed[self.offset(idx, [dx, dy]).unwrap_or(idx)];
        let step = NORMAL_STEP as isize;
        [sample(step, 0) - sample(-step, 0), sample(0, step) - sample(0, -step)]
    }
}

impl Contours {
    pub(super) fn build(size: [usize; 2], mask: &[bool], focus: [f32; 2]) -> Option<Self> {
        let grid = Grid { size };
        let edge: Vec<_> = mask
            .iter()
            .enumerate()
            .map(|(idx, &inside)| {
                inside
                    && STEPS.iter().filter(|(_, cost)| *cost == AXIS_COST).any(|&(delta, _)| {
                        grid.offset(idx, delta).is_some_and(|other| !mask[other])
                    })
            })
            .collect();
        let focus = [focus[0] * size[0] as f32, focus[1] * size[1] as f32];
        let start = edge
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .min_by(|&(left, _), &(right, _)| {
                let score = |idx| {
                    let [x, y] = grid.point(idx);
                    (x - focus[0]).hypot(y - focus[1])
                };
                score(left).total_cmp(&score(right))
            })?
            .0;

        let signed = signed_field(&grid, mask);
        let (arc, length) = trace(&grid, &edge, &signed, start);
        let mut order = vec![0.0; mask.len()];
        visit_nearest(size, |idx| edge[idx], |idx, near| order[idx] = arc[near]);
        let bounds = bounds(mask, size);
        let (deepest, &summit) =
            signed.iter().enumerate().max_by(|left, right| left.1.total_cmp(right.1))?;
        let centre = f32::midpoint(bounds[0], bounds[2]);
        let pole = grid.uv(deepest);
        Some(Self { signed, order, summit: summit.max(1.0), length, centre, pole, bounds })
    }
}

pub(super) fn signed_field(grid: &Grid, mask: &[bool]) -> Vec<f32> {
    let mut signed = vec![0.0; mask.len()];
    for inside in [false, true] {
        visit_nearest(
            grid.size,
            |idx| mask[idx] != inside,
            |idx, site| {
                if mask[idx] == inside {
                    let distance = (grid.distance(idx, site) - PIXEL_CENTRE).max(0.0);
                    signed[idx] = if inside { distance } else { -distance };
                }
            },
        );
    }
    signed
}

pub(super) fn bounds(mask: &[bool], [width, height]: [usize; 2]) -> [f32; 4] {
    let [left, top, right, bottom] = mask.iter().enumerate().filter(|(_, inside)| **inside).fold(
        [width, height, 0, 0],
        |[left, top, right, bottom], (idx, _)| {
            let [x, y] = [idx % width, idx / width];
            [left.min(x), top.min(y), right.max(x), bottom.max(y)]
        },
    );
    [
        (left as f32 + PIXEL_CENTRE) / width as f32,
        (top as f32 + PIXEL_CENTRE) / height as f32,
        (right as f32 + PIXEL_CENTRE) / width as f32,
        (bottom as f32 + PIXEL_CENTRE) / height as f32,
    ]
}

fn trace(grid: &Grid, edge: &[bool], signed: &[f32], start: usize) -> (Vec<f32>, f32) {
    let [nx, ny] = grid.normal(signed, start);
    let [sx, sy] = grid.point(start);
    let blocked = |idx| {
        let [x, y] = grid.point(idx);
        let [dx, dy] = [x - sx, y - sy];
        dx.hypot(dy) < OPEN_SEAM_RADIUS && dy * nx < dx * ny
    };

    let mut cost = vec![u32::MAX; edge.len()];
    cost[start] = 0;
    walk(
        grid,
        |idx| edge[idx] && !blocked(idx),
        &mut cost,
        BinaryHeap::from([Reverse((0, start))]),
    );

    let tail = cost.iter().copied().filter(|&value| value < u32::MAX).max().unwrap_or(0);
    let queue = cost
        .iter()
        .enumerate()
        .filter(|&(_, &value)| value > tail / 2 && value < u32::MAX)
        .map(|(idx, &value)| Reverse((value, idx)))
        .collect();
    let reached: Vec<_> = cost.iter().map(|&value| value < u32::MAX).collect();
    walk(grid, |idx| edge[idx] && !reached[idx], &mut cost, queue);

    let length = cost.iter().copied().filter(|&value| value < u32::MAX).max().unwrap_or(0) as f32
        / AXIS_COST as f32;
    let length = length.max(1.0);
    let mut arc: Vec<_> = cost
        .iter()
        .map(|&value| {
            if value < u32::MAX { value as f32 / AXIS_COST as f32 / length } else { f32::INFINITY }
        })
        .collect();
    trace_remaining(grid, edge, start, length, &mut cost, &mut arc);
    (arc, length)
}

fn trace_remaining(
    grid: &Grid,
    edge: &[bool],
    start: usize,
    length: f32,
    cost: &mut [u32],
    arc: &mut [f32],
) {
    let mut seeds: Vec<_> = edge
        .iter()
        .enumerate()
        .filter(|&(idx, on)| *on && cost[idx] == u32::MAX)
        .map(|(idx, _)| (grid.distance(start, idx), idx))
        .collect();
    seeds.sort_by(|left, right| left.0.total_cmp(&right.0));
    for (distance, seed) in seeds {
        if cost[seed] != u32::MAX {
            continue;
        }
        cost[seed] = 0;
        let members = walk(
            grid,
            |idx| edge[idx] && !arc[idx].is_finite(),
            cost,
            BinaryHeap::from([Reverse((0, seed))]),
        );
        let last = members.iter().map(|&idx| cost[idx]).max().unwrap_or(0).max(1);
        let begin = REMOTE_BEGIN + REMOTE_STAGGER * distance / (length + distance);
        arc[seed] = begin;
        for idx in members {
            arc[idx] = begin + (REMOTE_END - begin) * cost[idx] as f32 / last as f32;
        }
    }
}

fn walk(
    grid: &Grid,
    allowed: impl Fn(usize) -> bool,
    cost: &mut [u32],
    mut queue: BinaryHeap<Reverse<(u32, usize)>>,
) -> Vec<usize> {
    let mut members = Vec::new();
    while let Some(Reverse((distance, idx))) = queue.pop() {
        if distance != cost[idx] {
            continue;
        }
        for (delta, step) in STEPS {
            if let Some(next) = grid.offset(idx, delta).filter(|&next| allowed(next)) {
                let next_distance = distance + step;
                if next_distance < cost[next] {
                    if cost[next] == u32::MAX {
                        members.push(next);
                    }
                    cost[next] = next_distance;
                    queue.push(Reverse((next_distance, next)));
                }
            }
        }
    }
    members
}

#[cfg(test)]
#[path = "contours_tests.rs"]
mod tests;
