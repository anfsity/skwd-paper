use super::super::tests::close;
use super::{IDENTITY, Rotation, Swing, angles, between, slerp, wrap};

const SWING: Rotation = Rotation {
    stiffness: 50.0,
    friction: 50.0,
    inertia: 0.91,
    tip: [0.0, 100.0, 0.0],
    locked: [true, true, false],
    limits: None,
    torque: None,
    rigid: false,
};

#[test]
fn euler_round_trip() {
    for euler in [[0.0, 0.0, 0.0], [0.3, -0.2, 1.1], [-1.0, 0.7, -2.9], [0.0, 0.0, 3.1]] {
        let matrix = crate::matrix::model_matrix([0.0; 3], [1.0; 3], euler);
        assert!(close(&angles(&matrix), &euler), "{euler:?}");
    }
}

#[test]
fn between_turns_vectors() {
    let turn = |from: [f32; 3], to: [f32; 3]| {
        let matrix = crate::puppet::pose::matrix(between(from, to), [0.0; 3], [1.0; 3]);
        crate::puppet::pose::point(&matrix, from)
    };
    let tilted = [0.6, 0.8, 0.0];
    assert!(close(&turn([1.0, 0.0, 0.0], tilted), &tilted));
    assert_eq!(between(tilted, tilted), IDENTITY);
    assert!(close(&turn([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]), &[-1.0, 0.0, 0.0]));
}

#[test]
fn slerp_short_path() {
    let quarter = [std::f32::consts::FRAC_1_SQRT_2, 0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2];
    assert!(close(&slerp(IDENTITY, quarter, 0.0), &IDENTITY));
    assert!(close(&slerp(IDENTITY, quarter, 1.0), &quarter));
    let flipped = quarter.map(|value| -value);
    assert!(close(&slerp(IDENTITY, flipped, 1.0), &quarter));
}

#[test]
fn lagging_tip_swings() {
    let mut swing = Swing::default();
    let lag = 0.2_f32;
    let previous = [-100.0 * lag.sin(), 100.0 * lag.cos(), 0.0];
    swing.step(&SWING, 1.0 / 60.0, previous, None);
    assert!(swing.euler[2] > 0.0 && swing.euler[2] < lag);
    assert_eq!(swing.euler[..2], [0.0, 0.0]);
}

#[test]
fn stiffness_restores_rest() {
    let mut swing = Swing { velocity: IDENTITY, euler: [0.0, 0.0, 0.5] };
    for _ in 0..600 {
        let [x, y, z] = crate::puppet::pose::point(
            &crate::matrix::model_matrix([0.0; 3], [1.0; 3], swing.euler),
            SWING.tip,
        );
        swing.step(&SWING, 1.0 / 60.0, [x, y, z], None);
    }
    assert!(swing.euler[2].abs() < 1e-3, "{:?}", swing.euler);
    assert!(swing.finite());
}

#[test]
fn limits_clamp_swing() {
    let limited = Rotation { limits: Some([[0.0, 0.0, -0.05], [0.0, 0.0, 0.05]]), ..SWING };
    let mut swing = Swing::default();
    for _ in 0..30 {
        swing.step(&limited, 1.0 / 60.0, [-100.0, 0.0, 0.0], None);
        assert!(swing.euler[2].abs() <= 0.05, "{:?}", swing.euler);
    }
    assert!((swing.euler[2] - 0.049_345_5).abs() < 1e-5, "{:?}", swing.euler);
}

#[test]
fn wrap_past_pi() {
    let turn = std::f32::consts::TAU;
    assert!(close(&[wrap(3.5), wrap(-3.5), wrap(0.25)], &[3.5 - turn, turn - 3.5, 0.25]));
}

fn free_swing(limits: Option<[[f32; 3]; 2]>) -> Swing {
    let rotation = Rotation {
        stiffness: 120.0,
        friction: 8.0,
        inertia: 0.85,
        tip: [30.0, 80.0, 20.0],
        locked: [false; 3],
        limits,
        torque: None,
        rigid: false,
    };
    let mut swing = Swing::default();
    for frame in 0..12_u8 {
        let phase = f32::from(frame);
        let previous = [60.0 * (phase * 0.3).cos(), 70.0, 40.0 * (phase * 0.5).sin()];
        let behind = [previous[0] - 1.0, previous[1] + 2.0, previous[2] - 0.5];
        swing.step(&rotation, 1.0 / 60.0, behind, None);
    }
    swing
}

#[test]
fn free_swing_golden() {
    let swing = free_swing(None);
    assert!(close(&swing.euler, &[-0.470_866_9, 0.122_885_5, 0.872_813_5]), "{:?}", swing.euler);
    assert!(
        close(&swing.velocity, &[0.999_037_5, 0.021_032_4, 0.007_953_1, -0.037_663]),
        "{:?}",
        swing.velocity
    );
}

#[test]
fn limited_swing_golden() {
    let swing = free_swing(Some([[-0.1, -0.05, -0.2], [0.1, 0.05, 0.2]]));
    assert!(close(&swing.euler, &[-0.091_184_1, 0.045_984_5, 0.180_127_4]), "{:?}", swing.euler);
    assert!(
        close(&swing.velocity, &[0.999_952_5, 0.004_075_9, -0.000_987_8, -0.008_794_5]),
        "{:?}",
        swing.velocity
    );
}

#[test]
fn rigid_ignores_stiffness() {
    let rigid = Rotation { rigid: true, stiffness: 5000.0, ..SWING };
    let free = Rotation { rigid: true, stiffness: 0.0, ..SWING };
    let mut swings = [Swing::default(), Swing::default()];
    for _ in 0..4 {
        swings[0].step(&rigid, 1.0 / 60.0, [-100.0, 40.0, 0.0], None);
        swings[1].step(&free, 1.0 / 60.0, [-100.0, 40.0, 0.0], None);
    }
    assert_eq!(swings[0].euler, swings[1].euler);
    assert_ne!(swings[0].euler[2], 0.0);
}

#[test]
fn rigid_locks_like_free() {
    let limits = Some([[-0.01, 0.0, 0.0], [0.01, 0.0, 0.0]]);
    let tip = [0.0, 0.0, 100.0];
    let free = Rotation { locked: [true, false, false], limits, tip, ..SWING };
    let rigid = Rotation { rigid: true, ..free };
    let mut swing = Swing::default();
    swing.step(&free, 1.0 / 60.0, [0.0, 100.0, 100.0], None);
    let mut locked = Swing::default();
    locked.step(&rigid, 1.0 / 60.0, [0.0, 100.0, 100.0], None);
    assert_eq!((swing.euler[0], locked.euler[0]), (0.0, 0.0));
    assert_eq!(swing.velocity, locked.velocity);
}

#[test]
fn gravity_bends_target() {
    let tip = [100.0, 0.0, 0.0];
    let rotation = Rotation { tip, locked: [false; 3], rigid: true, ..SWING };
    let mut swing = Swing::default();
    let pull = Some([0.0, -5.0, 0.0]);
    swing.step(&rotation, 1.0 / 60.0, tip, pull);
    assert!(swing.euler[2] < 0.0, "{:?}", swing.euler);
    let mut along = Swing::default();
    along.step(&rotation, 1.0 / 60.0, tip, Some([-5.0, 0.0, 0.0]));
    assert_eq!(along.euler, [0.0; 3]);
}
