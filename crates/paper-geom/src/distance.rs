const FAR: f32 = f32::MAX / 4.0;
const PARABOLA_DERIVATIVE: f32 = 2.0;

#[derive(Default)]
struct Hull {
    sites: Vec<usize>,
    starts: Vec<f32>,
}

impl Hull {
    fn scan(&mut self, cost: &[f32], nearest: &mut [usize], best: &mut [f32]) {
        self.sites.clear();
        self.starts.clear();
        for site in 0..cost.len() {
            let mut start = f32::NEG_INFINITY;
            while let (Some(&last), Some(&bound)) = (self.sites.last(), self.starts.last()) {
                start = crossing(cost, last, site);
                if start > bound {
                    break;
                }
                self.sites.pop();
                self.starts.pop();
                start = f32::NEG_INFINITY;
            }
            self.sites.push(site);
            self.starts.push(start);
        }
        let mut segment = 0;
        for (index, (near, distance)) in nearest.iter_mut().zip(best.iter_mut()).enumerate() {
            while self.starts.get(segment + 1).is_some_and(|&next| next <= index as f32) {
                segment += 1;
            }
            let site = self.sites[segment];
            *near = site;
            *distance = squared(index, site) + cost[site];
        }
    }
}

fn squared(from: usize, to: usize) -> f32 {
    let gap = from.abs_diff(to) as f32;
    gap * gap
}

fn crossing(cost: &[f32], left: usize, right: usize) -> f32 {
    let lift = |site: usize| cost[site] + squared(site, 0);
    (lift(right) - lift(left)) / (PARABOLA_DERIVATIVE * (right - left) as f32)
}

pub fn visit_nearest(
    [width, height]: [usize; 2],
    seed: impl Fn(usize) -> bool,
    mut visit: impl FnMut(usize, usize),
) {
    if width == 0 || height == 0 || !(0..width * height).any(&seed) {
        return;
    }

    let mut hull = Hull::default();
    let mut rows = vec![0; width * height];
    let mut columns = vec![0.0; width * height];
    let mut cost = vec![0.0; height];
    let mut near = vec![0; width.max(height)];
    let mut best = vec![0.0; near.len()];
    for x in 0..width {
        for (y, cell) in cost.iter_mut().enumerate() {
            *cell = if seed(y * width + x) { 0.0 } else { FAR };
        }
        hull.scan(&cost, &mut near[..height], &mut best[..height]);
        for y in 0..height {
            rows[y * width + x] = near[y];
            columns[y * width + x] = best[y];
        }
    }

    for (y, row) in columns.chunks_exact(width).enumerate() {
        hull.scan(row, &mut near[..width], &mut best[..width]);
        for (x, &column) in near[..width].iter().enumerate() {
            visit(y * width + x, rows[y * width + column] * width + column);
        }
    }
}

#[cfg(test)]
#[path = "distance_tests.rs"]
mod tests;
