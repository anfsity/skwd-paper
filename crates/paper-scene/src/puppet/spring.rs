use super::{BIND_BASIS, BIND_ORIGIN, VECTOR_AXES};
use crate::matrix::{MATRIX_SIDE, Mat4, cross3, direction, dot3, mat4_inverse, mat4_mul};

pub(super) mod rotation;

pub use rotation::Rotation;

pub const MAX_STEP_SECONDS: f32 = 1.0 / 15.0;
pub const OWNER_UNSUPPORTED: &str = "spring owner unsupported";
pub const POSE_INVALID: &str = "puppet spring pose invalid";
pub const PALETTE_INVALID: &str = "puppet spring palette invalid";
const GRAVITY_RATE: f32 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Translation {
    pub stiffness: f32,
    pub friction: f32,
    pub inertia: f32,
    pub maximum: f32,
    pub locked: [bool; VECTOR_AXES],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gravity {
    pub direction: [f32; VECTOR_AXES],
    pub mass: f32,
}

#[derive(Clone, Copy, Default)]
pub struct State {
    offset: [f32; VECTOR_AXES],
    velocity: [f32; VECTOR_AXES],
}

impl State {
    fn fall(&mut self, gravity: Gravity, dt: f32) {
        let speed = gravity.mass * dt * GRAVITY_RATE;
        for (velocity, direction) in self.velocity.iter_mut().zip(gravity.direction) {
            *velocity += speed * direction;
        }
    }

    pub fn step(
        &mut self,
        parameters: Translation,
        dt: f32,
        current: &Mat4,
        previous: [f32; VECTOR_AXES],
        scale: f32,
    ) -> [f32; VECTOR_AXES] {
        let baseline = BIND_ORIGIN.map(|index| current[index]);
        let half = dt * parameters.stiffness * 0.5;
        let implicit = 1.0 / (half * dt * 0.5 + 1.0);
        for axis in 0..self.offset.len() {
            self.offset[axis] -=
                ((self.offset[axis] + baseline[axis]) - previous[axis]) * parameters.inertia;
            let mut midpoint = self.velocity[axis];
            if parameters.stiffness > 0.0 {
                midpoint = implicit * midpoint - half * implicit * self.offset[axis];
                self.velocity[axis] = (midpoint - self.velocity[axis]) + midpoint;
            }
            self.offset[axis] += dt * midpoint;
        }
        self.lock(parameters.locked, current);
        let maximum = scale * parameters.maximum;
        let squared = dot3(self.offset, self.offset);
        if maximum > 0.0 && squared > 0.0 && maximum * maximum <= squared {
            let inverse = squared.sqrt().recip();
            let outward = self.offset.map(|value| inverse * value);
            let escape = dot3(self.velocity, outward).max(0.0);
            self.offset = outward.map(|value| maximum * value);
            for (velocity, along) in self.velocity.iter_mut().zip(outward) {
                *velocity -= escape * along;
            }
        }
        let damping = (dt * parameters.friction).min(1.0);
        for value in &mut self.velocity {
            *value -= damping * *value;
        }
        std::array::from_fn(|axis| baseline[axis] + self.offset[axis])
    }

    fn lock(&mut self, locked: [bool; VECTOR_AXES], current: &Mat4) {
        let axes = BIND_BASIS.map(|axis| axis.map(|index| current[index]));
        let mut free = (0..VECTOR_AXES).filter(|axis| !locked[*axis]);
        let project = |vector: [f32; VECTOR_AXES], along: [f32; VECTOR_AXES], keep: bool| {
            let amount = dot3(vector, along) / dot3(along, along);
            std::array::from_fn(|axis| {
                if keep { amount * along[axis] } else { vector[axis] - amount * along[axis] }
            })
        };
        match (free.next(), free.next(), free.next()) {
            (None, ..) => {
                self.offset = [0.0; VECTOR_AXES];
                self.velocity = [0.0; VECTOR_AXES];
            }
            (Some(axis), None, _) => {
                self.offset = project(self.offset, axes[axis], true);
                self.velocity = project(self.velocity, axes[axis], true);
            }
            (Some(first), Some(second), None) => {
                let normal = cross3(axes[second], axes[first]);
                self.offset = project(self.offset, normal, false);
                self.velocity = project(self.velocity, normal, false);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub struct Impulse {
    pub linear: [f32; VECTOR_AXES],
    pub angular: [f32; VECTOR_AXES],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Definition {
    pub bone: u16,
    pub translation: Option<Translation>,
    pub rotation: Option<Rotation>,
    pub gravity: Option<Gravity>,
}

#[derive(Default)]
struct Particle {
    state: State,
    swing: rotation::Swing,
    basis: Option<Mat4>,
}

pub struct Simulation {
    particles: Vec<Particle>,
    corrections: Vec<Option<Mat4>>,
    solver: Option<super::ik::Solver>,
}

pub struct Frame<'a> {
    pub dt: f32,
    pub owner: &'a Mat4,
    pub scale: f32,
    pub samples: &'a [(super::AnimationLayer, f32)],
}

impl Simulation {
    pub fn new(bones: usize, definitions: &[Definition]) -> Self {
        Self {
            particles: (0..definitions.len()).map(|_| Particle::default()).collect(),
            corrections: vec![None; bones],
            solver: None,
        }
    }

    pub fn of(mesh: &super::Mesh) -> Option<Box<Self>> {
        if !mesh.simulated() {
            return None;
        }
        let mut simulation = Self::new(mesh.bones.len(), &mesh.springs);
        simulation.solver = mesh.ik.as_ref().map(super::ik::Solver::new);
        Some(Box::new(simulation))
    }

    pub fn palette(&self, bones: &mut [Option<super::BonePose>]) -> bool {
        for (bone, correction) in bones.iter_mut().zip(&self.corrections) {
            let (Some(pose), Some(correction)) = (bone, correction) else { continue };
            let matrix = mat4_mul(correction, &pose.matrix());
            if matrix.iter().any(|value| !value.is_finite()) {
                return false;
            }
            *pose = super::BonePose::Spatial(matrix);
        }
        true
    }

    pub fn skin(&self, mesh: &super::Mesh, pose: &mut super::Frame) -> bool {
        if !self.palette(std::sync::Arc::make_mut(&mut pose.bones)) {
            return false;
        }
        for (position, vertex) in pose.positions.iter_mut().zip(&mesh.vertices) {
            *position = super::skin_vertex(vertex, &pose.bones);
            if position.iter().any(|value| !value.is_finite()) {
                return false;
            }
        }
        true
    }

    pub fn correct(&self, matrices: &mut [Mat4]) -> bool {
        for (matrix, correction) in matrices.iter_mut().zip(&self.corrections) {
            let Some(correction) = correction else { continue };
            *matrix = mat4_mul(correction, matrix);
            if matrix.iter().any(|value| !value.is_finite()) {
                return false;
            }
        }
        true
    }

    pub fn impulse(&mut self, definitions: &[Definition], bone: Option<u16>, impulse: Impulse) {
        for particle in self.chosen(definitions, bone) {
            for (velocity, push) in particle.state.velocity.iter_mut().zip(impulse.linear) {
                *velocity += push;
            }
            particle.swing.push(impulse.angular);
        }
    }

    pub fn reset(&mut self, definitions: &[Definition], bone: Option<u16>) {
        for particle in self.chosen(definitions, bone) {
            particle.state = State::default();
            particle.swing = rotation::Swing::default();
        }
    }

    fn chosen<'a>(
        &'a mut self,
        definitions: &'a [Definition],
        bone: Option<u16>,
    ) -> impl Iterator<Item = &'a mut Particle> {
        self.particles
            .iter_mut()
            .zip(definitions)
            .filter(move |(_, definition)| bone.is_none_or(|bone| definition.bone == bone))
            .map(|(particle, _)| particle)
    }

    pub fn record(&mut self, definitions: &[Definition], bone: u16, world: &Mat4) {
        if let Ok(index) = definitions.binary_search_by_key(&bone, |definition| definition.bone) {
            self.particles[index].basis = Some(*world);
        }
    }

    pub fn step(&mut self, mesh: &super::Mesh, world: &mut [Mat4], frame: &Frame<'_>) -> bool {
        if !affine_owner(frame.owner)
            || !frame.scale.is_finite()
            || !frame.dt.is_finite()
            || frame.dt < 0.0
        {
            return false;
        }
        let definitions = &mesh.springs;
        let rig = mesh.ik.as_ref();
        if let (Some(solver), Some(rig)) = (&mut self.solver, rig) {
            solver.aim(rig, mesh, frame.samples);
        }
        let mut next = 0;
        for (index, (bone, matrix)) in mesh.bones.iter().zip(world).enumerate() {
            let inherited = bone.parent.and_then(|parent| self.corrections[usize::from(parent)]);
            let start = inherited.map_or(*matrix, |correction| mat4_mul(&correction, matrix));
            let definition = definitions.get(next).filter(|entry| usize::from(entry.bone) == index);
            next += usize::from(definition.is_some());
            let mut pose = start;
            if let Some(followed) = self.follow(rig, index) {
                pose = followed;
            } else if let Some(definition) = definition {
                let Some(simulated) = self.particles[next - 1].settle(definition, &start, frame)
                else {
                    return false;
                };
                pose = simulated;
            }
            if let (Some(solver), Some(rig)) = (&mut self.solver, rig) {
                let Ok(solved) = solver.settle(rig, &mesh.bones, index, pose, frame) else {
                    return false;
                };
                pose = solved;
            }
            let mut correction = inherited;
            if pose != start
                && let Some(unsimulated) = mat4_inverse(matrix)
            {
                correction = Some(mat4_mul(&pose, &unsimulated));
            }
            self.corrections[index] = correction;
            *matrix = pose;
        }
        true
    }

    fn follow(&self, rig: Option<&super::ik::Rig>, bone: usize) -> Option<Mat4> {
        self.solver.as_ref()?.follow(rig?, bone)
    }
}

impl Particle {
    fn settle(&mut self, definition: &Definition, start: &Mat4, frame: &Frame<'_>) -> Option<Mat4> {
        let current = mat4_mul(frame.owner, start);
        let Some(inverse) = mat4_inverse(&current) else {
            *self = Self::default();
            return Some(*start);
        };
        let Some(last) = self.basis.replace(current) else {
            return Some(*start);
        };
        let dt = frame.dt.min(MAX_STEP_SECONDS);
        if let Some(translation) = definition.translation {
            if let Some(gravity) = definition.gravity {
                self.state.fall(gravity, dt);
            }
            self.state.step(
                translation,
                dt,
                &current,
                BIND_ORIGIN.map(|index| last[index]),
                frame.scale,
            );
        }
        let offset = direction(&inverse, self.state.offset);
        if let Some(rotation) = &definition.rotation {
            let origin = BIND_ORIGIN.map(|index| current[index]);
            let tip = super::pose::point(&last, rotation.tip);
            let lag = direction(&inverse, std::array::from_fn(|axis| tip[axis] - origin[axis]));
            let behind = std::array::from_fn(|axis| lag[axis] - offset[axis]);
            let gravity = definition.gravity.map(|gravity| {
                direction(&inverse, gravity.direction).map(|value| value * gravity.mass)
            });
            self.swing.step(rotation, dt, behind, gravity);
        }
        let simulated = mat4_mul(
            start,
            &crate::matrix::model_matrix(offset, [1.0; VECTOR_AXES], self.swing.euler),
        );
        self.basis = Some(mat4_mul(frame.owner, &simulated));
        let finite =
            self.state.velocity.iter().chain(&self.state.offset).all(|value| value.is_finite());
        (finite && self.swing.finite() && simulated.iter().all(|value| value.is_finite()))
            .then_some(simulated)
    }
}

fn affine_owner(owner: &Mat4) -> bool {
    let [_, _, _, xw, _, _, _, yw, _, _, _, zw, _, _, _, tw] = *owner;
    [xw, yw, zw].iter().all(|value| *value == 0.0)
        && tw == 1.0
        && owner.iter().all(|value| value.is_finite())
}

fn planar_owner(owner: &Mat4) -> bool {
    let [_, _, xz, xw, _, _, yz, yw, zx, zy, _, zw, _, _, _, tw] = *owner;
    [xz, xw, yz, yw, zx, zy, zw].iter().all(|value| *value == 0.0)
        && tw == 1.0
        && owner.iter().all(|value| value.is_finite())
}

pub fn owner_supported(owner: &Mat4) -> bool {
    planar_owner(owner) && mat4_inverse(owner).is_some()
}

#[cfg(test)]
mod tests;

const PERCENT: f32 = 100.0;
const ROTATION: &str = "r";
const TRANSLATION: &str = "t";
const SPRING: &str = "se";
const RIGID: &str = "re";
const GRAVITY: &str = "ge";
const TORQUE: &str = "lt";
const LIMITS: &str = "la";
const MOTIONS: [&str; 2] = [ROTATION, TRANSLATION];
const MODES: [&str; 2] = [SPRING, RIGID];
const TRANSLATION_AXES: [&str; VECTOR_AXES] = ["tax", "tay", "taz"];
const ROTATION_AXES: [&str; VECTOR_AXES] = ["rax", "ray", "raz"];

pub(super) enum Constraint {
    Inactive,
    Spring {
        translation: Option<Translation>,
        rotation: Option<Rotation>,
        gravity: Option<Gravity>,
    },
    Unsupported,
}

#[derive(serde::Deserialize)]
struct Parameters {
    ts: f32,
    tf: f32,
    ti: f32,
    tm: f32,
}

#[derive(serde::Deserialize)]
struct Falling {
    gd: serde_json::Value,
    m: f32,
}

#[derive(serde::Deserialize)]
struct Swinging {
    rs: f32,
    rf: f32,
    ri: f32,
    tp: serde_json::Value,
    lamin: Option<serde_json::Value>,
    lamax: Option<serde_json::Value>,
    ltmax: Option<f32>,
}

struct Switches {
    limited: bool,
    torque: bool,
    rigid: bool,
}

pub(super) fn constraint(metadata: &str) -> Constraint {
    if metadata.is_empty() {
        return Constraint::Inactive;
    }
    let Ok(metadata @ serde_json::Value::Object(_)) = crate::json::parse(metadata.as_bytes())
    else {
        return Constraint::Unsupported;
    };
    let switch = |key: &str| metadata.get(key).and_then(serde_json::Value::as_bool);
    let on = |key: &&str| switch(key) == Some(true);
    if !(MOTIONS.iter().any(on) && MODES.iter().any(on)) {
        return Constraint::Inactive;
    }
    let rigid = on(&RIGID);
    let locked = |keys: [&str; VECTOR_AXES]| {
        let axes = keys.map(switch);
        axes.map(|axis| axes.iter().all(Option::is_some) && axis == Some(false))
    };
    let translation =
        on(&TRANSLATION).then(|| translation(&metadata, locked(TRANSLATION_AXES), rigid));
    let switches = Switches { limited: on(&LIMITS), torque: on(&TORQUE), rigid };
    let rotation = on(&ROTATION).then(|| rotation(&metadata, locked(ROTATION_AXES), &switches));
    let gravity = on(&GRAVITY).then(|| gravity(&metadata));
    match (translation, rotation, gravity) {
        (Some(None), _, _) | (_, Some(None), _) | (_, _, Some(None)) => Constraint::Unsupported,
        (translation, rotation, gravity) => Constraint::Spring {
            translation: translation.flatten(),
            rotation: rotation.flatten(),
            gravity: gravity.flatten(),
        },
    }
}

fn gravity(metadata: &serde_json::Value) -> Option<Gravity> {
    let parameters = <Falling as serde::Deserialize>::deserialize(metadata).ok()?;
    let direction = crate::effects::json_numbers(&parameters.gd)?;
    let direction = <[f32; VECTOR_AXES]>::try_from(direction).ok()?;
    (direction.iter().all(|value| value.is_finite()) && parameters.m.is_finite())
        .then_some(Gravity { direction, mass: parameters.m })
}

fn translation(
    metadata: &serde_json::Value,
    locked: [bool; VECTOR_AXES],
    rigid: bool,
) -> Option<Translation> {
    let parameters = <Parameters as serde::Deserialize>::deserialize(metadata).ok()?;
    let values = [parameters.ts, parameters.tf, parameters.ti, parameters.tm];
    values.into_iter().all(f32::is_finite).then(|| Translation {
        stiffness: if rigid { 0.0 } else { parameters.ts },
        friction: parameters.tf,
        inertia: (1.0 - parameters.ti / PERCENT).clamp(0.0, 1.0),
        maximum: parameters.tm,
        locked,
    })
}

fn rotation(
    metadata: &serde_json::Value,
    locked: [bool; VECTOR_AXES],
    switches: &Switches,
) -> Option<Rotation> {
    let parameters = <Swinging as serde::Deserialize>::deserialize(metadata).ok()?;
    let vector = |value: Option<&serde_json::Value>| {
        let values = crate::effects::json_numbers(value?)?;
        <[f32; VECTOR_AXES]>::try_from(values)
            .ok()
            .filter(|values| values.iter().all(|value| value.is_finite()))
    };
    let limits = if switches.limited {
        Some([vector(parameters.lamin.as_ref())?, vector(parameters.lamax.as_ref())?])
    } else {
        None
    };
    let torque = switches.torque.then(|| parameters.ltmax.unwrap_or(0.0));
    if ![parameters.rs, parameters.rf, parameters.ri].into_iter().chain(torque).all(f32::is_finite)
    {
        return None;
    }
    Some(Rotation {
        stiffness: parameters.rs,
        friction: parameters.rf,
        inertia: (1.0 - parameters.ri / PERCENT).clamp(0.0, 1.0),
        tip: vector(Some(&parameters.tp))?,
        locked,
        limits,
        torque,
        rigid: switches.rigid,
    })
}

const SCALE_AXES: f32 = VECTOR_AXES as f32;

pub fn owner_scale(owner: &Mat4) -> f32 {
    let length = |column: usize| {
        let start = column * MATRIX_SIDE;
        let [x, y, z, w] = std::array::from_fn(|index| owner[start + index]);
        (((w * w + z * z) + y * y) + x * x).sqrt()
    };
    (length(1) + length(0) + length(2)) / SCALE_AXES
}
