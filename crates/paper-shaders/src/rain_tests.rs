use super::*;

const ASPECT: f32 = 16.0 / 9.0;

fn impact(phase: f32) -> f32 {
    let [decay, ring, _] = IMPACT;
    1.0 - (-decay * phase).exp() * (ring * phase).cos() * (1.0 - phase)
}

fn land(phase: f32) -> f32 {
    0.5 * (phase * IMPACT[2]).clamp(0.0, 1.0) + 0.5 * impact(phase)
}

fn peak(curve: impl Fn(f32) -> f32) -> f32 {
    (0..=10_000).map(|step| curve(step as f32 / 10_000.0)).fold(0.0, f32::max)
}

#[test]
fn head_bound_holds() {
    let head = peak(impact).max(peak(land) * (1.0 + BURST_SWELL));
    assert!(head < HEAD_BOUND, "{head}");
}

#[test]
fn shape_bound_holds() {
    let origin = BURST_ORIGIN[0] * peak(land);
    let bead = 0.5 * BURST_BEAD_JITTER + BURST_BEAD_SIZE[0] + BURST_BEAD_SIZE[1];
    for part in [origin, bead, BURST_TAIL[1]] {
        assert!(part < BURST_SHAPE_BOUND, "{part}");
    }
}

#[test]
fn table_fills_texture() {
    for name in [CLOUDBURST, RAIN_WINDOW] {
        let table = rain_table(name, 0.25, ASPECT).expect(name);
        assert_eq!(table.texels.len(), (table.width * table.height) as usize * TEXEL);
        assert_eq!(table.drops.is_some(), name == CLOUDBURST, "{name} drop pass");
        let [width, height] = table.drops.unwrap_or_default();
        assert!(width < table.width && height < table.height, "{name} drop extent");
    }
    assert!(rain_table("crossfade", 0.25, ASPECT).is_none());
}

#[test]
fn seed_moves_table() {
    let table = |seed| rain_table(CLOUDBURST, seed, ASPECT).expect("table").texels;
    assert_eq!(table(0.25), table(0.25));
    assert_ne!(table(0.25), table(0.75));
}

#[test]
fn reach_never_shrinks() {
    let times: Vec<f32> = (0..=BUCKETS).map(|bucket| bucket as f32 / BUCKETS as f32).collect();
    let rising = |reaches: Vec<Option<f32>>| {
        reaches.windows(2).all(|pair| match pair {
            [Some(before), Some(after)] => before <= after,
            [Some(_), None] => false,
            _ => true,
        })
    };
    for layer in &LAYERS {
        for x in 0..8 {
            let Some(drop) = GridDrop::new(layer, [x as f32, 3.0], 0.25) else { continue };
            assert!(rising(times.iter().map(|&t| drop.reach(layer, t)).collect()));
        }
    }
    for index in 0..WINDOW_DROPS {
        let drop = LineDrop::window(index, 0.25);
        assert!(rising(times.iter().map(|&t| drop.window_reach(t)).collect()), "window {index}");
    }
    for index in 0..BURST_RUNNERS {
        let drop = LineDrop::runner(index, 0.25);
        assert!(rising(times.iter().map(|&t| drop.runner_reach(t)).collect()), "runner {index}");
    }
}
