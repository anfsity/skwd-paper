use super::{Entry, Knot, ROPE, Rig, Set, Solver, VECTOR_AXES, add, dot3, length, scaled, sub};
use crate::matrix::Mat4;

const DAMPING_FLOOR: f32 = 0.01;
const MOTION_FLOOR: f32 = 0.0001;
const SETTLED: f32 = 0.001;
const COLLAPSED: f32 = 0.01;
const COLLAPSED_DIRECTION: [f32; VECTOR_AXES] = [0.707, 0.707, 0.0];

pub(super) struct Space<'a> {
    pub owner: &'a Mat4,
    pub inverse: &'a Mat4,
}

impl Space<'_> {
    fn scene(&self, point: [f32; VECTOR_AXES]) -> [f32; VECTOR_AXES] {
        super::super::pose::point(self.owner, point)
    }

    fn model(&self, point: [f32; VECTOR_AXES]) -> [f32; VECTOR_AXES] {
        super::super::pose::point(self.inverse, point)
    }
}

impl Solver {
    pub(super) fn swing(&mut self, rig: &Rig, set: &Set, space: &Space<'_>, dt: f32) {
        let step = dt * dt;
        for group in set.groups.iter().rev() {
            for entry in group.entries.iter().filter(|entry| entry.flags & ROPE != 0) {
                let joint = rig.joints[entry.effector];
                let root = self.origin(group.root);
                let mut target = self.target(rig, entry);
                if !joint.stretch {
                    let delta = sub(target, root);
                    let distance = length(delta);
                    if entry.reach < distance {
                        target = add(root, delta.map(|value| value / distance * entry.reach));
                    }
                }
                self.knots[group.root].position = space.scene(root);
                let mut end = entry.chain.len();
                if !joint.free_end {
                    self.place(entry.effector, target);
                    self.knots[entry.effector].position = space.scene(target);
                    end -= 1;
                }
                if !self.knots[group.root].seeded {
                    self.knots[group.root].seeded = true;
                    for &bone in entry.chain.iter().take(end).skip(1) {
                        let point = space.scene(self.origin(bone));
                        self.knots[bone] =
                            Knot { position: point, previous: point, ..self.knots[bone] };
                    }
                }
                let pull = joint.mass.map_or([0.0; VECTOR_AXES], |mass| scaled(rig.gravity, mass));
                for &bone in entry.chain.iter().take(end).skip(1) {
                    let Knot { position, previous, .. } = self.knots[bone];
                    let mut next = sub(scaled(position, 2.0), previous);
                    let back = sub(previous, position);
                    if step > f32::EPSILON
                        && joint.damping > DAMPING_FLOOR
                        && dot3(back, back) > MOTION_FLOOR
                    {
                        next = add(
                            next,
                            back.map(|value| value * step * (1.0 / step) * joint.damping),
                        );
                    }
                    next = add(next, scaled(pull, step));
                    self.knots[bone].previous = position;
                    self.knots[bone].position = next;
                    self.place(bone, space.model(next));
                }
            }
        }
    }

    pub(super) fn relax(&mut self, rig: &Rig, entry: &Entry, forward: bool, space: &Space<'_>) {
        let joint = rig.joints[entry.effector];
        let chain = &entry.chain;
        let span = length(sub(self.knots[entry.effector].position, self.knots[chain[0]].position));
        let stretch = if entry.reach < span && joint.stretch { span / entry.reach } else { 1.0 };
        let end = chain.len() - 1 + usize::from(joint.free_end);
        for step in 1..end {
            let (far, near) = if forward {
                (chain[step], chain[step - 1])
            } else if joint.free_end {
                (chain[end - step], chain[end - step - 1])
            } else {
                (chain[end - step + 1], chain[end - step])
            };
            let pinned_far = !forward && step == 1;
            let pinned_near = forward && step == 1;
            let mut far_point = space.model(self.knots[far].position);
            let mut near_point = space.model(self.knots[near].position);
            let delta = sub(far_point, near_point);
            let distance = length(delta);
            let error = stretch * rig.lengths[far] - distance;
            if error.abs() <= SETTLED {
                continue;
            }
            let direction = if distance <= COLLAPSED {
                COLLAPSED_DIRECTION
            } else {
                delta.map(|value| value / distance)
            };
            if pinned_far {
                near_point = sub(near_point, scaled(direction, error));
                self.knots[near].position = space.scene(near_point);
            } else if pinned_near {
                far_point = add(far_point, scaled(direction, error));
                self.knots[far].position = space.scene(far_point);
            } else {
                let half = error * 0.5;
                far_point = add(far_point, scaled(direction, half));
                near_point = sub(near_point, scaled(direction, half));
                self.knots[far].position = space.scene(far_point);
                self.knots[near].position = space.scene(near_point);
            }
        }
    }
}
