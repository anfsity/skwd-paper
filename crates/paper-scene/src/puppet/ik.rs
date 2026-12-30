use super::spring::rotation::{
    IDENTITY as TURN_IDENTITY, Quaternion, between, length, normalize, slerp,
};
use super::{AnimationLayer, BIND_BASIS, BIND_ORIGIN, Bone, Mesh, Transform, VECTOR_AXES};
use crate::matrix::{MATRIX_SIDE, Mat4, cross3, dot3, mat4_mul, native_inverse_sqrt};
use anyhow::{Result, anyhow, ensure};

mod rope;

pub const TARGET: u32 = 0;
pub const POLE: u32 = 1;
pub const DEFAULT_GRAVITY: [f32; VECTOR_AXES] = [0.0, -1.0, 0.0];
pub(super) const CHAINED: u32 = 0x2;
const TARGETED: u32 = 0x1;
const BENT: u32 = 0x2;
const ROPE: u32 = 0x4;
const ITERATIONS: usize = 10;
const CONVERGED: f32 = 0.1;
const POLE_PLANE: f32 = 0.01;
const HALF_REACH: f32 = 0.5;
const AIM_START: f32 = 1.0;
const MIN_AIM_RAMP: f32 = 1.0;
const DAMPING_PERCENT: f32 = 100.0;
const X_AXIS: [f32; VECTOR_AXES] = [1.0, 0.0, 0.0];
const ORIGIN_START: usize = BIND_ORIGIN[0];
const AIM: &str = "ikr";
const AIM_RAMP: &str = "ikrd";
const STRETCH: &str = "ikse";
const FREE_END: &str = "ikfe";
const LIMITED: &str = "ikce";
const LIMIT_LOW: &str = "ikrminl";
const LIMIT_HIGH: &str = "ikrmaxl";
const GRAVITY: &str = "ge";
const MASS: &str = "m";
const FRICTION: &str = "tf";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Joint {
    pub aim: Option<f32>,
    pub stretch: bool,
    pub free_end: bool,
    pub limits: Option<[f32; 2]>,
    pub mass: Option<f32>,
    pub damping: f32,
}

#[derive(Debug, PartialEq)]
pub struct Handle {
    pub bone: usize,
    pub kind: u32,
    pub matrix: Mat4,
}

#[derive(Debug, PartialEq)]
pub struct Item {
    pub bone: usize,
    pub slot: usize,
    pub source: usize,
    pub flags: u32,
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub effector: usize,
    pub flags: u32,
    pub reach: f32,
    pub min_distance: f32,
    pub chain: Vec<usize>,
    pub rest: Vec<[f32; VECTOR_AXES]>,
}

#[derive(Debug, PartialEq)]
pub struct Group {
    pub root: usize,
    pub entries: Vec<Entry>,
}

#[derive(Debug, PartialEq)]
pub struct Set {
    pub root: usize,
    pub links: Vec<usize>,
    pub groups: Vec<Group>,
}

#[derive(Debug, PartialEq)]
pub struct Rig {
    pub sets: Vec<Set>,
    pub gravity: [f32; VECTOR_AXES],
    handles: Vec<Handle>,
    binds: Vec<Transform>,
    items: Vec<(usize, Item)>,
    slots: usize,
    lengths: Vec<f32>,
    joints: Vec<Joint>,
    chained: Vec<bool>,
    roots: Vec<Option<usize>>,
    targets: Vec<Option<usize>>,
    poles: Vec<Option<usize>>,
    bind: Vec<Mat4>,
}

pub(super) struct Parts {
    pub handles: Vec<Handle>,
    pub items: Vec<Item>,
    pub lengths: Vec<f32>,
    pub sets: Vec<Set>,
    pub joints: Vec<Option<Joint>>,
    pub chained: Vec<bool>,
}

impl Rig {
    pub(super) fn new(parts: Parts, bones: &[Bone]) -> Result<(Self, usize)> {
        let Parts { handles, items, lengths, sets, joints, chained } = parts;
        let count = bones.len();
        ensure!(lengths.len() == count, "puppet IK lengths do not match bones");
        ensure!(
            handles.iter().all(|handle| handle.bone < count)
                && sets.iter().all(|set| {
                    set.root < count
                        && set.links.iter().all(|link| *link < handles.len())
                        && set.groups.iter().all(|group| {
                            group.root < count
                                && group
                                    .entries
                                    .iter()
                                    .all(|entry| entry.chain.iter().all(|bone| *bone < count))
                        })
                }),
            "puppet IK index outside skeleton"
        );
        for group in sets.iter().flat_map(|set| &set.groups) {
            for entry in &group.entries {
                ensure!(
                    entry.chain.first() == Some(&group.root)
                        && entry.chain.last() == Some(&entry.effector)
                        && entry.chain.windows(2).all(|pair| {
                            bones[pair[1]].parent.map(usize::from) == Some(pair[0])
                        }),
                    "puppet IK chain invalid"
                );
            }
        }
        let lookup = |kind: u32| {
            let mut found = vec![None; bones.len()];
            for (index, handle) in handles.iter().enumerate().rev() {
                if handle.kind == kind {
                    found[handle.bone] = Some(index);
                }
            }
            found
        };
        let (targets, poles) = (lookup(TARGET), lookup(POLE));
        let mut roots = vec![None; bones.len()];
        for (index, set) in sets.iter().enumerate() {
            roots[set.root] = Some(index);
        }
        let mut unsupported = joints
            .iter()
            .zip(&chained)
            .filter(|(joint, chained)| joint.is_none() && **chained)
            .count();
        let joints = joints.into_iter().map(Option::unwrap_or_default).collect();
        let slots = items.len();
        let mut resolved = Vec::with_capacity(slots);
        for item in items {
            match targets.get(item.bone).copied().flatten() {
                Some(handle)
                    if item.flags == 0
                        && chained[item.bone]
                        && item.slot < slots
                        && item.source < count =>
                {
                    resolved.push((handle, item));
                }
                _ => unsupported += 1,
            }
        }
        let mut bind: Vec<Mat4> = Vec::with_capacity(bones.len());
        for bone in bones {
            let local = bone.raw_bind;
            bind.push(
                bone.parent.map_or(local, |parent| mat4_mul(&bind[usize::from(parent)], &local)),
            );
        }
        let binds = handles
            .iter()
            .map(|handle| super::native_bind_transform(handle.matrix))
            .collect::<Result<_>>()?;
        let rig = Self {
            sets,
            gravity: DEFAULT_GRAVITY,
            handles,
            binds,
            items: resolved,
            slots,
            lengths,
            joints,
            chained,
            roots,
            targets,
            poles,
            bind,
        };
        Ok((rig, unsupported))
    }

    pub fn handles(&self) -> usize {
        self.handles.len()
    }

    pub fn ropes(&self) -> bool {
        self.entries().any(|entry| entry.flags & ROPE != 0)
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.sets.iter().flat_map(|set| &set.groups).flat_map(|group| &group.entries)
    }

    fn follows(&self, bone: usize) -> bool {
        self.chained[bone] && self.roots[bone].is_none()
    }
}

pub(super) fn joint(metadata: &str, spring: bool) -> Option<Joint> {
    let Ok(metadata @ serde_json::Value::Object(_)) = crate::json::parse(metadata.as_bytes())
    else {
        return Some(Joint::default());
    };
    let on = |key: &str| metadata.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    let number =
        |key: &str| metadata.get(key).and_then(serde_json::Value::as_f64).map(|value| value as f32);
    let friction = number(FRICTION).unwrap_or(0.0);
    let mut joint = Joint {
        stretch: on(STRETCH),
        free_end: on(FREE_END),
        damping: if spring {
            friction
        } else {
            ((friction / DAMPING_PERCENT) * (friction / DAMPING_PERCENT)).clamp(0.0, 1.0)
        },
        ..Joint::default()
    };
    if on(AIM) {
        joint.aim = Some(number(AIM_RAMP)?.max(MIN_AIM_RAMP));
    }
    if on(LIMITED) {
        joint.limits = Some([number(LIMIT_LOW)?, number(LIMIT_HIGH)?]);
    }
    if on(GRAVITY) {
        joint.mass = Some(number(MASS)?);
    }
    Some(joint)
}

#[derive(Clone, Copy, Default)]
struct Knot {
    position: [f32; VECTOR_AXES],
    previous: [f32; VECTOR_AXES],
    seeded: bool,
}

pub struct Solver {
    world: Vec<Mat4>,
    handles: Vec<Mat4>,
    weights: Vec<f32>,
    knots: Vec<Knot>,
    locals: Vec<Transform>,
}

impl Solver {
    pub fn new(rig: &Rig) -> Self {
        Self {
            world: rig.bind.clone(),
            handles: rig.handles.iter().map(|handle| handle.matrix).collect(),
            weights: vec![0.0; rig.slots],
            knots: vec![Knot::default(); rig.bind.len()],
            locals: rig.binds.clone(),
        }
    }

    pub(super) fn aim(&mut self, rig: &Rig, mesh: &Mesh, samples: &[(AnimationLayer, f32)]) {
        self.locals.copy_from_slice(&rig.binds);
        self.weights.fill(0.0);
        let mut first = true;
        for (layer, seconds) in
            samples.iter().filter(|(layer, _)| layer.visible && layer.blend > 0.0)
        {
            let Some(animation) = mesh.animations.iter().find(|clip| clip.id == layer.id) else {
                continue;
            };
            for ((local, track), bind) in
                self.locals.iter_mut().zip(&animation.handles).zip(&rig.binds)
            {
                let sampled = super::sample(animation, track, *seconds);
                *local = if layer.additive {
                    super::add(*local, sampled, *bind, layer.blend)
                } else {
                    super::interpolate(*local, sampled, layer.blend)
                };
            }
            let (start, next, amount) = animation.sample_frame(seconds.max(0.0));
            for (weight, track) in self.weights.iter_mut().zip(&animation.weights) {
                let value = track[start] + (track[next] - track[start]) * amount;
                *weight = if first { value } else { *weight + value * layer.blend };
            }
            first = false;
        }
        for (handle, local) in self.handles.iter_mut().zip(&self.locals) {
            *handle =
                crate::matrix::model_matrix(local.translation, [1.0; VECTOR_AXES], local.rotation);
        }
    }

    pub(super) fn follow(&self, rig: &Rig, bone: usize) -> Option<Mat4> {
        rig.follows(bone).then(|| self.world[bone])
    }

    pub(super) fn settle(
        &mut self,
        rig: &Rig,
        bones: &[Bone],
        bone: usize,
        pose: Mat4,
        frame: &super::spring::Frame<'_>,
    ) -> Result<Mat4> {
        self.world[bone] = pose;
        let Some(set) = rig.roots[bone] else { return Ok(pose) };
        let set = &rig.sets[set];
        self.blend_items(rig, set);
        let ropes =
            set.groups.iter().flat_map(|group| &group.entries).any(|entry| entry.flags & ROPE != 0);
        let inverse = if ropes {
            Some(
                crate::matrix::mat4_inverse(frame.owner)
                    .ok_or_else(|| anyhow!("puppet rope owner singular"))?,
            )
        } else {
            None
        };
        let space = inverse.as_ref().map(|inverse| rope::Space { owner: frame.owner, inverse });
        if let Some(space) = &space {
            self.swing(rig, set, space, frame.dt);
        }
        self.drive(rig, set, bones, space.as_ref());
        self.orient(rig, set);
        ensure!(
            self.world.iter().flatten().all(|value| value.is_finite()),
            "puppet IK pose invalid"
        );
        Ok(self.world[bone])
    }

    fn origin(&self, bone: usize) -> [f32; VECTOR_AXES] {
        origin(&self.world[bone])
    }

    fn place(&mut self, bone: usize, point: [f32; VECTOR_AXES]) {
        place(&mut self.world[bone], point);
    }

    fn target(&self, rig: &Rig, entry: &Entry) -> [f32; VECTOR_AXES] {
        match rig.targets[entry.effector] {
            Some(handle) if entry.flags & TARGETED != 0 => origin(&self.handles[handle]),
            _ => self.origin(entry.effector),
        }
    }

    fn blend_items(&mut self, rig: &Rig, set: &Set) {
        for link in &set.links {
            for (_, item) in rig.items.iter().filter(|(handle, _)| handle == link) {
                let weight = self.weights[item.slot];
                let source = self.world[item.source];
                let handle = &mut self.handles[*link];
                *handle = blend(handle, &source, weight);
            }
        }
    }

    fn drive(&mut self, rig: &Rig, set: &Set, bones: &[Bone], space: Option<&rope::Space<'_>>) {
        let saved = self.origin(set.root);
        let anchored = bones[set.root].parent.is_some();
        for _ in 0..ITERATIONS {
            for group in set.groups.iter().rev() {
                let mut sum = [0.0; VECTOR_AXES];
                let mut count = 0.0;
                for entry in group.entries.iter().rev() {
                    if entry.flags & ROPE != 0 {
                        if let Some(space) = space {
                            self.relax(rig, entry, false, space);
                        }
                        continue;
                    }
                    self.reach(rig, group.root, entry, bones);
                    sum = add(sum, self.origin(group.root));
                    count += 1.0;
                }
                if count > 0.0 {
                    self.place(group.root, sum.map(|value| value / count));
                }
            }
            let mut converged = true;
            for group in &set.groups {
                for entry in &group.entries {
                    if entry.flags & ROPE != 0 {
                        if let Some(space) = space {
                            self.relax(rig, entry, true, space);
                        }
                        continue;
                    }
                    let anchor = if group.root == set.root && anchored {
                        saved
                    } else {
                        self.origin(group.root)
                    };
                    self.place(group.root, anchor);
                    for (link, pair) in entry.chain.windows(2).enumerate() {
                        let mut direction =
                            normalize(sub(self.origin(pair[1]), self.origin(pair[0])));
                        if link > 0 && rig.joints[pair[0]].limits.is_some() {
                            direction = self.limit(rig, bones, pair[0], direction);
                        }
                        let point =
                            add(self.origin(pair[0]), scaled(direction, rig.lengths[pair[1]]));
                        self.place(pair[1], point);
                    }
                    if entry.flags & TARGETED != 0 {
                        let miss = sub(self.origin(entry.effector), self.target(rig, entry));
                        converged &= dot3(miss, miss) <= CONVERGED;
                    }
                }
            }
            if converged {
                break;
            }
        }
    }

    fn reach(&mut self, rig: &Rig, root: usize, entry: &Entry, bones: &[Bone]) {
        let mut target = self.target(rig, entry);
        let delta = sub(target, self.origin(root));
        let mut distance = length(delta);
        let unit = delta.map(|value| value / distance);
        if entry.min_distance > 0.0 && distance < entry.min_distance {
            target = add(target, scaled(unit, entry.min_distance - distance));
            distance = entry.min_distance;
        }
        let mut pole = [0.0; VECTOR_AXES];
        if let Some(handle) = rig.poles[entry.effector] {
            pole = sub(origin(&self.handles[handle]), target);
            pole = sub(pole, scaled(unit, dot3(pole, unit)));
        }
        self.place(entry.effector, target);
        let chain = &entry.chain;
        let last = chain.len() - 1;
        if distance >= entry.reach && entry.flags & BENT == 0 {
            for link in (1..=last).rev() {
                let point = sub(self.origin(chain[link]), scaled(unit, rig.lengths[chain[link]]));
                self.place(chain[link - 1], point);
            }
            return;
        }
        let normal = (dot3(pole, pole) > POLE_PLANE).then(|| normalize(cross3(unit, pole)));
        let mut walked = 0.0;
        for link in (1..=last).rev() {
            let joint = self.origin(chain[link]);
            let mut toward = sub(self.origin(chain[link - 1]), joint);
            if link > 1 && rig.joints[chain[link - 1]].limits.is_some() {
                let limited =
                    self.limit(rig, bones, chain[link - 1], scaled(normalize(toward), -1.0));
                toward = scaled(limited, -1.0);
            }
            let span = rig.lengths[chain[link]];
            if link == last || walked + span < entry.reach * HALF_REACH {
                if let Some(normal) = normal {
                    toward = sub(toward, scaled(normal, dot3(toward, normal)));
                }
                let side = dot3(pole, toward);
                if side < 0.0 {
                    toward = sub(toward, scaled(pole, side * 2.0));
                }
            }
            self.place(chain[link - 1], add(joint, scaled(normalize(toward), span)));
            walked += span;
        }
    }

    fn limit(
        &self,
        rig: &Rig,
        bones: &[Bone],
        bone: usize,
        direction: [f32; VECTOR_AXES],
    ) -> [f32; VECTOR_AXES] {
        let Some([low, high]) = rig.joints[bone].limits else { return direction };
        let Some(parent) = bones[bone].parent.map(usize::from) else { return direction };
        let along = normalize(sub(self.origin(bone), self.origin(parent)));
        let frame = turn_matrix(between(X_AXIS, along));
        let planar = [direction[0], direction[1], 0.0];
        let size = length(planar);
        let flat = scaled(planar, 1.0 / size);
        let local: [f32; VECTOR_AXES] =
            std::array::from_fn(|axis| dot3(column(&frame, axis), flat));
        let angle = local[1].atan2(local[0]);
        let mut correction = if angle < low { low - angle } else { 0.0 };
        if angle > high && (correction == 0.0 || (high - angle).abs() < correction.abs()) {
            correction = high - angle;
        }
        if correction == 0.0 {
            return direction;
        }
        let (sine, cosine) = correction.sin_cos();
        let turned =
            [cosine * local[0] - sine * local[1], sine * local[0] + cosine * local[1], local[2]];
        let back = super::pose::point(&frame, turned);
        [back[0] * size, back[1] * size, direction[2]]
    }

    fn orient(&mut self, rig: &Rig, set: &Set) {
        for group in &set.groups {
            let count = group.entries.len();
            let start = usize::from(count != 1);
            for entry in &group.entries {
                for link in start..entry.chain.len() - 1 {
                    let (bone, child) = (entry.chain[link], entry.chain[link + 1]);
                    let direction = normalize(sub(self.origin(child), self.origin(bone)));
                    let turn = between(entry.rest[link], direction);
                    rotate(&mut self.world[bone], turn, &rig.bind[bone]);
                }
                if entry.flags & TARGETED != 0 {
                    self.face(rig, entry);
                }
            }
            if count != 1 {
                let share = 1.0 / count as f32;
                let mut turn = TURN_IDENTITY;
                for entry in &group.entries {
                    let direction =
                        normalize(sub(self.origin(entry.chain[1]), self.origin(group.root)));
                    turn = slerp(turn, between(entry.rest[0], direction), share);
                }
                rotate(&mut self.world[group.root], turn, &rig.bind[group.root]);
            }
        }
    }

    fn face(&mut self, rig: &Rig, entry: &Entry) {
        let effector = entry.effector;
        let joint = rig.joints[effector];
        let Some(handle) = rig.targets[effector].filter(|_| !joint.free_end) else {
            if entry.chain.len() > 2 {
                let parent = self.world[entry.chain[entry.chain.len() - 2]];
                let world = &mut self.world[effector];
                world[..ORIGIN_START].copy_from_slice(&parent[..ORIGIN_START]);
            }
            return;
        };
        let handle = self.handles[handle];
        let mut axes: [[f32; MATRIX_SIDE]; VECTOR_AXES] = std::array::from_fn(|axis| {
            let start = axis * MATRIX_SIDE;
            let row: [f32; MATRIX_SIDE] = std::array::from_fn(|index| handle[start + index]);
            let scale = native_inverse_sqrt(row.iter().map(|value| value * value).sum());
            row.map(|value| value * scale)
        });
        if let Some(ramp) = joint.aim {
            let facing = sub(origin(&handle), self.origin(effector));
            let squared = dot3(facing, facing);
            if squared > AIM_START {
                let distance = squared.sqrt();
                let amount = ((distance - AIM_START) / ramp).min(1.0);
                let held = quaternion(axes.map(|row| [row[0], row[1], row[2]]));
                let turn = slerp(held, between(X_AXIS, scaled(facing, 1.0 / distance)), amount);
                let matrix = turn_matrix(turn);
                axes = std::array::from_fn(|axis| {
                    let mut row = [0.0; MATRIX_SIDE];
                    row[..VECTOR_AXES].copy_from_slice(&column(&matrix, axis));
                    row
                });
            }
        }
        let world = &mut self.world[effector];
        for (axis, row) in axes.iter().enumerate() {
            world[axis * MATRIX_SIDE..(axis + 1) * MATRIX_SIDE].copy_from_slice(row);
        }
    }
}

fn origin(matrix: &Mat4) -> [f32; VECTOR_AXES] {
    BIND_ORIGIN.map(|index| matrix[index])
}

fn place(matrix: &mut Mat4, point: [f32; VECTOR_AXES]) {
    for (index, value) in BIND_ORIGIN.into_iter().zip(point) {
        matrix[index] = value;
    }
}

fn column(matrix: &Mat4, axis: usize) -> [f32; VECTOR_AXES] {
    BIND_BASIS[axis].map(|index| matrix[index])
}

fn add(left: [f32; VECTOR_AXES], right: [f32; VECTOR_AXES]) -> [f32; VECTOR_AXES] {
    std::array::from_fn(|axis| left[axis] + right[axis])
}

fn sub(left: [f32; VECTOR_AXES], right: [f32; VECTOR_AXES]) -> [f32; VECTOR_AXES] {
    std::array::from_fn(|axis| left[axis] - right[axis])
}

fn scaled(vector: [f32; VECTOR_AXES], amount: f32) -> [f32; VECTOR_AXES] {
    vector.map(|value| value * amount)
}

fn turn_matrix(turn: Quaternion) -> Mat4 {
    super::pose::matrix(turn, [0.0; VECTOR_AXES], [1.0; VECTOR_AXES])
}

fn rotate(world: &mut Mat4, turn: Quaternion, bind: &Mat4) {
    let matrix = turn_matrix(turn);
    for axis in 0..VECTOR_AXES {
        for component in 0..MATRIX_SIDE {
            world[axis * MATRIX_SIDE + component] = (0..VECTOR_AXES)
                .map(|basis| {
                    matrix[axis * MATRIX_SIDE + basis] * bind[basis * MATRIX_SIDE + component]
                })
                .sum::<f32>();
        }
    }
}

fn quaternion(axes: [[f32; VECTOR_AXES]; VECTOR_AXES]) -> Quaternion {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = axes;
    let traces = [xx + yy + zz, xx - yy - zz, yy - xx - zz, zz - xx - yy];
    let (biggest, trace) =
        traces.iter().copied().enumerate().fold((0, traces[0]), |best, (index, value)| {
            if value > best.1 { (index, value) } else { best }
        });
    let big = (trace + 1.0).sqrt() * 0.5;
    let scale = 0.5 / (big + big);
    match biggest {
        0 => [big, (yz - zy) * scale, (zx - xz) * scale, (xy - yx) * scale],
        1 => [(yz - zy) * scale, big, (xy + yx) * scale, (zx + xz) * scale],
        2 => [(zx - xz) * scale, (xy + yx) * scale, big, (yz + zy) * scale],
        _ => [(xy - yx) * scale, (zx + xz) * scale, (yz + zy) * scale, big],
    }
}

fn blend(handle: &Mat4, source: &Mat4, weight: f32) -> Mat4 {
    let keep = 1.0 - weight;
    let mix = |from: f32, to: f32| from * keep + to * weight;
    let sizes = |matrix: &Mat4| BIND_BASIS.map(|axis| length(axis.map(|index| matrix[index])));
    let (from, to) =
        (super::spring::rotation::angles(handle), super::spring::rotation::angles(source));
    let angles: [f32; VECTOR_AXES] = std::array::from_fn(|axis| {
        let target = if to[axis] - from[axis] > std::f32::consts::PI {
            to[axis] - std::f32::consts::PI
        } else {
            to[axis]
        };
        mix(from[axis], target)
    });
    let (start, end) = (sizes(handle), sizes(source));
    let (here, there) = (origin(handle), origin(source));
    crate::matrix::model_matrix(
        std::array::from_fn(|axis| mix(here[axis], there[axis])),
        std::array::from_fn(|axis| mix(start[axis], end[axis])),
        angles,
    )
}

#[cfg(test)]
mod tests;
