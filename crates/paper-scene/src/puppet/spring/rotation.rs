use super::{BIND_BASIS, VECTOR_AXES};
use crate::matrix::{Mat4, cross3, direction, dot3, mat4_mul, model_matrix};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const QUATERNION_SIDE: usize = 4;
pub(in crate::puppet) const IDENTITY: Quaternion = [1.0, 0.0, 0.0, 0.0];
const DEGREE: f32 = PI / 180.0;
const FRAME: f32 = 1.0 / 60.0;
const PARALLEL: f32 = 0.999_999_9;
const RELATIVE: f32 = 1.421_085_5e-14;
const OPEN_TORQUE: f32 = 180.0;
const FITTED_INERTIA_GAIN: f32 = 0.70;
const FITTED_STIFFNESS_GAIN: f32 = 0.75;
const Y_FREE: [bool; VECTOR_AXES] = [true, false, true];
const X_AXIS: [f32; VECTOR_AXES] = [1.0, 0.0, 0.0];
const Z_AXIS: [f32; VECTOR_AXES] = [0.0, 0.0, 1.0];
const ORIGIN: [f32; VECTOR_AXES] = [0.0; VECTOR_AXES];
const UNIT_SCALE: [f32; VECTOR_AXES] = [1.0; VECTOR_AXES];

pub(in crate::puppet) type Quaternion = [f32; QUATERNION_SIDE];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub stiffness: f32,
    pub friction: f32,
    pub inertia: f32,
    pub tip: [f32; VECTOR_AXES],
    pub locked: [bool; VECTOR_AXES],
    pub limits: Option<[[f32; VECTOR_AXES]; 2]>,
    pub torque: Option<f32>,
    pub rigid: bool,
}

impl Rotation {
    fn free(&self) -> [f32; VECTOR_AXES] {
        self.locked.map(|locked| if locked { 0.0 } else { 1.0 })
    }

    fn single(&self) -> bool {
        self.locked.iter().filter(|locked| !**locked).count() == 1
    }

    fn twist(&self) -> Option<[f32; VECTOR_AXES]> {
        (self.single() && self.limits.is_some()).then(|| self.free())
    }

    fn settles(&self) -> bool {
        !self.rigid || self.limits.is_some() || self.locked.contains(&true)
    }
}

pub(super) struct Swing {
    pub(super) velocity: Quaternion,
    pub(super) euler: [f32; VECTOR_AXES],
}

impl Default for Swing {
    fn default() -> Self {
        Self { velocity: IDENTITY, euler: [0.0; VECTOR_AXES] }
    }
}

impl Swing {
    pub(super) fn push(&mut self, angular: [f32; VECTOR_AXES]) {
        self.velocity = multiply(self.velocity, half_angles(angular.map(|angle| angle * DEGREE)));
    }

    pub(super) fn step(
        &mut self,
        rotation: &Rotation,
        dt: f32,
        behind: [f32; VECTOR_AXES],
        gravity: Option<[f32; VECTOR_AXES]>,
    ) {
        let (damping, scale) = rates(rotation.friction, dt);
        let twist = rotation.twist();
        self.lag(rotation, behind);
        if rotation.settles() {
            self.settle(rotation);
        }
        if let Some(gravity) = gravity {
            self.fall(rotation.tip, gravity, dt);
        }
        if let Some(free) = twist {
            let [w, x, y, z] = self.velocity;
            let kept = [w, x * free[0], y * free[1], z * free[2]];
            self.velocity = if dot4(kept) > RELATIVE { unit(kept) } else { IDENTITY };
        }
        if !rotation.rigid {
            let amount = (rotation.stiffness * DEGREE * dt).min(1.0) * FITTED_STIFFNESS_GAIN;
            let rest = conjugate(half_angles(self.euler));
            self.velocity = multiply(slerp(IDENTITY, rest, amount), self.velocity);
        }
        if let Some(limit) = rotation.torque {
            self.velocity = clamp_torque(self.velocity, limit);
        }
        let before = self.euler;
        self.euler = self.follow(self.velocity, scale, twist);
        if rotation.settles() {
            self.rebound(rotation, before, scale);
        }
        self.velocity = slerp(self.velocity, IDENTITY, damping);
    }

    fn lag(&mut self, rotation: &Rotation, behind: [f32; VECTOR_AXES]) {
        let arm = direction(&model_matrix(ORIGIN, UNIT_SCALE, self.euler), rotation.tip);
        if !rotation.single() {
            if dot3(arm, arm) > f32::MIN_POSITIVE && dot3(behind, behind) > f32::MIN_POSITIVE {
                let pull = between(normalize(arm), normalize(behind));
                self.euler = self.follow(pull, rotation.inertia * FITTED_INERTIA_GAIN, None);
            }
            return;
        }
        let free = rotation.free();
        let flat = |vector: [f32; VECTOR_AXES]| {
            let kept: [f32; VECTOR_AXES] =
                std::array::from_fn(|axis| vector[axis] * (1.0 - free[axis]));
            let floor = (dot3(vector, vector) * RELATIVE).max(f32::MIN_POSITIVE);
            (dot3(kept, kept) > floor).then_some(kept)
        };
        let (Some(arm), Some(behind)) = (flat(arm), flat(behind)) else { return };
        let sine = dot3(free, cross3(arm, behind));
        let cosine = dot3(arm, behind);
        let turn = if sine == 0.0 && cosine < 0.0 { PI } else { sine.atan2(cosine) };
        let turn = turn * rotation.inertia * FITTED_INERTIA_GAIN;
        self.euler = std::array::from_fn(|axis| self.euler[axis] + free[axis] * turn);
    }

    fn follow(
        &self,
        turn: Quaternion,
        amount: f32,
        twist: Option<[f32; VECTOR_AXES]>,
    ) -> [f32; VECTOR_AXES] {
        let Some(free) = twist else {
            let partial =
                super::super::pose::matrix(slerp(IDENTITY, turn, amount), ORIGIN, UNIT_SCALE);
            return angles(&mat4_mul(&partial, &model_matrix(ORIGIN, UNIT_SCALE, self.euler)));
        };
        let [w, x, y, z] = turn;
        let along = dot3(free, [x, y, z]);
        let along = if w < 0.0 { -along } else { along };
        let angle = 2.0 * along.atan2(w.abs()) * amount;
        std::array::from_fn(|axis| self.euler[axis] + free[axis] * angle)
    }

    fn fall(&mut self, tip: [f32; VECTOR_AXES], gravity: [f32; VECTOR_AXES], dt: f32) {
        let arm = direction(&model_matrix(ORIGIN, UNIT_SCALE, self.euler), tip);
        if dot3(tip, tip) <= f32::MIN_POSITIVE || dot3(arm, arm) <= f32::MIN_POSITIVE {
            return;
        }
        let toward = normalize(arm);
        let along = dot3(gravity, toward);
        let target: [f32; VECTOR_AXES] =
            std::array::from_fn(|axis| arm[axis] - (gravity[axis] - along * toward[axis]));
        if dot3(target, target) <= f32::MIN_POSITIVE {
            return;
        }
        let pull = slerp(IDENTITY, between(normalize(target), toward), dt);
        self.velocity = multiply(pull, self.velocity);
    }

    fn settle(&mut self, rotation: &Rotation) -> [bool; VECTOR_AXES] {
        let [x, y, z] = self.euler;
        if rotation.locked == Y_FREE && x.abs() > FRAC_PI_2 && z.abs() > FRAC_PI_2 {
            self.euler = [wrap(x + PI), wrap(PI - y), wrap(z + PI)];
        }
        if !rotation.rigid && rotation.twist().is_none() {
            for (angle, locked) in self.euler.iter_mut().zip(rotation.locked) {
                if !locked {
                    *angle = wrap(*angle);
                }
            }
        }
        let unclamped = self.euler;
        if let Some([low, high]) = rotation.limits {
            self.euler =
                std::array::from_fn(|axis| self.euler[axis].max(low[axis]).min(high[axis]));
        }
        for (angle, locked) in self.euler.iter_mut().zip(rotation.locked) {
            if locked {
                *angle = 0.0;
            }
        }
        std::array::from_fn(|axis| unclamped[axis] != self.euler[axis])
    }

    fn rebound(&mut self, rotation: &Rotation, before: [f32; VECTOR_AXES], scale: f32) {
        let mut marks = self.settle(rotation);
        if let Some(limits) = rotation.limits {
            for (axis, mark) in marks.iter_mut().enumerate() {
                let angle = self.euler[axis];
                let bound = limits.iter().any(|limit| limit[axis] == angle);
                *mark |= angle != before[axis] && bound;
            }
        }
        if !marks.contains(&true) || scale <= 0.0 {
            return;
        }
        let chosen =
            std::array::from_fn(|axis| if marks[axis] { self.euler[axis] } else { before[axis] });
        let moved = multiply(half_angles(self.euler), conjugate(half_angles(chosen)));
        self.velocity = slerp(IDENTITY, moved, 1.0 / scale);
    }

    pub(super) fn finite(&self) -> bool {
        self.velocity.iter().chain(&self.euler).all(|value| value.is_finite())
    }
}

fn rates(friction: f32, dt: f32) -> (f32, f32) {
    let frames = dt / FRAME;
    let share = (friction * FRAME).min(1.0);
    if frames == 1.0 || share <= f32::EPSILON {
        return (share * frames, frames);
    }
    let damping = (1.0 - f64::from(1.0 - share).powf(f64::from(frames))) as f32;
    (damping, damping / share)
}

fn clamp_torque(turn: Quaternion, limit: f32) -> Quaternion {
    let [mut w, mut x, mut y, mut z] = turn;
    if limit < OPEN_TORQUE {
        w = w.abs().max(f32::EPSILON).copysign(w);
        let bound = w.abs() * (limit.max(0.0) * DEGREE * 0.5).tan();
        [x, y, z] = [x, y, z].map(|value| value.max(-bound).min(bound));
    }
    unit([w, x, y, z])
}

fn dot4(turn: Quaternion) -> f32 {
    turn.iter().map(|value| value * value).sum()
}

fn unit(turn: Quaternion) -> Quaternion {
    let length = dot4(turn).sqrt();
    if length <= 0.0 {
        return IDENTITY;
    }
    turn.map(|value| value / length)
}

pub(in crate::puppet) fn angles(matrix: &Mat4) -> [f32; VECTOR_AXES] {
    let at = |column: usize, row: usize| matrix[BIND_BASIS[column][row]];
    let z = at(0, 1).atan2(at(0, 0));
    let y = (-at(0, 2)).atan2((at(2, 2) * at(2, 2) + at(1, 2) * at(1, 2)).sqrt());
    let (sz, cz) = z.sin_cos();
    let x = (sz * at(2, 0) - cz * at(2, 1)).atan2(cz * at(1, 1) - sz * at(1, 0));
    [x, y, z]
}

fn wrap(angle: f32) -> f32 {
    if angle >= 0.0 { (angle + PI) % TAU - PI } else { (angle - PI) % TAU + PI }
}

fn half_angles(angles: [f32; VECTOR_AXES]) -> Quaternion {
    super::super::pose::half_turn(
        angles.map(|angle| (angle * 0.5).sin()),
        angles.map(|angle| (angle * 0.5).cos()),
    )
}

fn multiply(left: Quaternion, right: Quaternion) -> Quaternion {
    let [aw, ax, ay, az] = left;
    let [bw, bx, by, bz] = right;
    [
        ((bw * aw - bx * ax) - by * ay) - bz * az,
        (bx * aw + ax * bw + bz * ay) - az * by,
        (by * aw + ay * bw + az * bx) - bz * ax,
        (bz * aw + az * bw + by * ax) - ay * bx,
    ]
}

fn conjugate([w, x, y, z]: Quaternion) -> Quaternion {
    [w, -x, -y, -z]
}

pub(in crate::puppet) fn slerp(from: Quaternion, mut to: Quaternion, amount: f32) -> Quaternion {
    let [fw, fx, fy, fz] = from;
    let [tw, tx, ty, tz] = to;
    let mut cosine = fy * ty + fw * tw + fz * tz + fx * tx;
    if cosine < 0.0 {
        to = to.map(|value| -value);
        cosine = -cosine;
    }
    let remaining = 1.0 - amount;
    if cosine > PARALLEL {
        return std::array::from_fn(|index| remaining * from[index] + to[index] * amount);
    }
    let angle = cosine.acos();
    let sine = angle.sin();
    let near = (angle * amount).sin();
    let far = (remaining * angle).sin();
    std::array::from_fn(|index| (from[index] * far + to[index] * near) / sine)
}

pub(in crate::puppet) fn between(from: [f32; VECTOR_AXES], to: [f32; VECTOR_AXES]) -> Quaternion {
    let cosine = dot3(from, to);
    if cosine >= PARALLEL || cosine.is_nan() {
        return IDENTITY;
    }
    if cosine >= -PARALLEL {
        let root = (cosine + 1.0 + cosine + 1.0).sqrt();
        let [x, y, z] = cross3(from, to).map(|value| value * (1.0 / root));
        return [root * 0.5, x, y, z];
    }
    let mut axis = cross3(Z_AXIS, from);
    if dot3(axis, axis) < f32::EPSILON {
        axis = cross3(X_AXIS, from);
    }
    let scale = FRAC_PI_2.sin() / length(axis);
    let [x, y, z] = axis.map(|value| value * scale);
    [FRAC_PI_2.cos(), x, y, z]
}

pub(in crate::puppet) fn length(vector: [f32; VECTOR_AXES]) -> f32 {
    dot3(vector, vector).sqrt()
}

pub(in crate::puppet) fn normalize(vector: [f32; VECTOR_AXES]) -> [f32; VECTOR_AXES] {
    let scale = 1.0 / length(vector);
    vector.map(|value| value * scale)
}

#[cfg(test)]
#[path = "rotation_tests.rs"]
mod tests;
