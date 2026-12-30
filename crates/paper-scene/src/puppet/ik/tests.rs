use super::rope::Space;
use super::{
    Entry, Group, Handle, Joint, Knot, POLE, Parts, ROPE, Rig, Set, Solver, TARGET, TARGETED,
    X_AXIS, blend, joint, origin,
};
use crate::matrix::{IDENTITY, Mat4, model_matrix};
use crate::puppet::{AnimationLayer, Bone, Mesh, parse, sampled_world, spring};

const LINK: f32 = 10.0;
const FRAME: f32 = 1.0 / 60.0;
const NORMALIZED: f32 = 0.002;
const YUUKA: &str = r#"{"a":"1 0 0","gd":"6.123233995736766e-17 -1 0","ge":false,"ik":true,"ikce":false,"ikd":2,"ikg":true,"ikr":true,"ikrd":25,"ikrmax":3.1415927,"ikrmin":0,"la":false,"lamax":"0.00000 0.00000 3.14159","lamin":"0.00000 0.00000 -3.14159","lt":false,"ltmax":100,"m":20,"r":true,"rax":false,"ray":false,"raz":true,"re":false,"rf":20,"ri":30,"rs":200,"s":0,"se":false,"t":false,"tax":true,"tay":true,"taz":true,"tf":20,"ti":30,"tm":200.0,"tp":"100.00000 0.00000 0.00000","ts":200}"#;
const DOOM: &str = r#"{"a":"1 0 0","gd":"6.123233995736766e-17 -1 0","ge":true,"ik":true,"ikce":false,"ikcp":false,"ikcpn":1,"ikd":6,"ikg":false,"ikr":false,"ikrd":25,"ikrmax":3.1415927,"ikrmin":0,"ikse":true,"la":false,"lamax":"0.00000 0.00000 3.14159","lamin":"0.00000 0.00000 -3.14159","lt":false,"ltmax":100,"m":500,"r":true,"rax":false,"ray":false,"raz":true,"re":false,"rf":20,"ri":30,"rs":200,"s":0,"se":false,"t":false,"tax":true,"tay":true,"taz":true,"tf":10,"ti":30,"tm":200.0,"tp":"100.00000 0.00000 0.00000","ts":200}"#;

fn at(x: f32, y: f32) -> Mat4 {
    model_matrix([x, y, 0.0], [1.0; 3], [0.0; 3])
}

struct Arm {
    lengths: Vec<f32>,
    target: [f32; 2],
    pole: Option<[f32; 2]>,
    effector: Joint,
    flags: u32,
}

impl Arm {
    fn reaching(target: [f32; 2]) -> Self {
        Self {
            lengths: vec![LINK, LINK],
            target,
            pole: None,
            effector: Joint::default(),
            flags: TARGETED,
        }
    }

    fn mesh(&self) -> Mesh {
        let mut mesh = parse(&crate::puppet::tests::empty_old_fixture()).unwrap();
        for (parent, length) in std::iter::once(0.0).chain(self.lengths.iter().copied()).enumerate()
        {
            let parent = Some(u16::try_from(parent).unwrap());
            mesh.bones
                .push(Bone::from_matrix(String::new(), parent, at(length, 0.0), false).unwrap());
        }
        let chain: Vec<usize> = (1..mesh.bones.len()).collect();
        let effector = *chain.last().unwrap();
        let mut handles = vec![Handle {
            bone: effector,
            kind: TARGET,
            matrix: at(self.target[0], self.target[1]),
        }];
        if let Some([x, y]) = self.pole {
            handles.push(Handle { bone: effector, kind: POLE, matrix: at(x, y) });
        }
        let reach = self.lengths.iter().sum();
        let entry = Entry {
            effector,
            flags: self.flags,
            reach,
            min_distance: 0.0,
            rest: vec![X_AXIS; chain.len() - 1],
            chain,
        };
        let bones = mesh.bones.len();
        let mut joints = vec![Some(Joint::default()); bones];
        joints[effector] = Some(self.effector);
        let parts = Parts {
            handles,
            items: Vec::new(),
            lengths: [0.0, 0.0].into_iter().chain(self.lengths.iter().copied()).collect(),
            sets: vec![Set {
                root: 1,
                links: vec![0],
                groups: vec![Group { root: 1, entries: vec![entry] }],
            }],
            joints,
            chained: (0..bones).map(|bone| bone > 0).collect(),
        };
        mesh.ik = Some(Rig::new(parts, &mesh.bones).unwrap().0);
        mesh.native_bind_inverse = crate::puppet::pose::bind_inverse(&mesh.bones);
        mesh
    }
}

fn solved(mesh: &Mesh, frames: usize) -> Vec<Mat4> {
    let mut simulation = spring::Simulation::of(mesh).unwrap();
    let mut world = Vec::new();
    for _ in 0..frames {
        sampled_world(mesh, &[], &mut world, None).unwrap();
        let frame = spring::Frame { dt: FRAME, owner: &IDENTITY, scale: 1.0, samples: &[] };
        assert!(simulation.step(mesh, &mut world, &frame));
    }
    world
}

fn gap(left: &Mat4, right: &Mat4) -> f32 {
    let (left, right) = (origin(left), origin(right));
    (left[0] - right[0]).hypot(left[1] - right[1]).hypot(left[2] - right[2])
}

fn close(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-3
}

#[test]
fn bind_target_holds() {
    let mesh = Arm::reaching([20.0, 0.0]).mesh();
    let mut bind = Vec::new();
    sampled_world(&mesh, &[], &mut bind, None).unwrap();
    for (world, bind) in solved(&mesh, 3).iter().zip(&bind) {
        let held = world.iter().zip(bind).all(|(left, right)| (left - right).abs() < NORMALIZED);
        assert!(held && close(gap(world, bind), 0.0), "{world:?}");
    }
}

#[test]
fn unreachable_chain_straightens() {
    let mut arm = Arm::reaching([0.0, 40.0]);
    arm.effector.aim = Some(25.0);
    let world = solved(&arm.mesh(), 1);
    assert!(close(gap(&world[2], &at(0.0, 10.0)), 0.0), "{:?}", world[2]);
    assert!(close(gap(&world[3], &at(0.0, 20.0)), 0.0), "{:?}", world[3]);
    let aimed = 0.76 * std::f32::consts::FRAC_PI_2;
    assert!(close(world[3][1].atan2(world[3][0]), aimed), "{:?}", world[3]);
}

#[test]
fn pole_picks_side() {
    for side in [5.0, -5.0] {
        let mut arm = Arm::reaching([14.0, 1.0]);
        arm.pole = Some([7.0, side]);
        let world = solved(&arm.mesh(), 1);
        assert_eq!(world[2][13].signum(), side.signum(), "{:?}", world[2]);
        assert!(close(gap(&world[2], &world[1]), LINK) && close(gap(&world[3], &world[2]), LINK));
        assert!(gap(&world[3], &at(14.0, 1.0)) < 0.1, "{:?}", world[3]);
    }
}

#[test]
fn yuuka_arm_reaches() {
    let mut arm = Arm::reaching([1200.0, 900.0]);
    arm.lengths = vec![958.58, 1090.53];
    arm.pole = Some([200.0, 900.0]);
    for frames in [1, 30] {
        let world = solved(&arm.mesh(), frames);
        assert!(gap(&world[3], &at(1200.0, 900.0)) < 0.1, "{frames}: {:?}", world[3]);
        assert!((gap(&world[2], &world[1]) - 958.58).abs() < 0.01);
        assert!((gap(&world[3], &world[2]) - 1090.53).abs() < 0.01);
    }
}

#[test]
fn chain_starts_at_bind() {
    let mesh = Arm::reaching([20.0, 0.0]).mesh();
    let mut simulation = spring::Simulation::of(&mesh).unwrap();
    let mut world = Vec::new();
    sampled_world(&mesh, &[], &mut world, None).unwrap();
    let bind = world.clone();
    world[2] = at(3.0, 4.0);
    world[3] = at(-5.0, 1.0);
    let frame = spring::Frame { dt: FRAME, owner: &IDENTITY, scale: 1.0, samples: &[] };
    assert!(simulation.step(&mesh, &mut world, &frame));
    assert!(close(gap(&world[2], &bind[2]), 0.0) && close(gap(&world[3], &bind[3]), 0.0));
}

#[test]
fn metadata_joints() {
    let yuuka = joint(YUUKA, false).unwrap();
    assert_eq!(yuuka, Joint { aim: Some(25.0), damping: 0.2 * 0.2, ..Joint::default() });
    let doom = joint(DOOM, false).unwrap();
    assert_eq!(
        doom,
        Joint { stretch: true, mass: Some(500.0), damping: 0.1 * 0.1, ..Joint::default() }
    );
    assert_eq!(joint(r#"{"tf":10}"#, true).unwrap().damping, 10.0);
    assert_eq!(joint(r#"{"tf":400}"#, false).unwrap().damping, 1.0);
    for missing in [r#"{"ikr":true}"#, r#"{"ikce":true,"ikrminl":0}"#, r#"{"ge":true}"#] {
        assert!(joint(missing, false).is_none(), "{missing}");
    }
    assert_eq!(joint(r#"{"ikr":true,"ikrd":0.5}"#, false).unwrap().aim, Some(1.0));
}

#[test]
fn ikce_limit_clamps() {
    let mut arm = Arm::reaching([20.0, 0.0]);
    arm.lengths = vec![LINK, LINK, LINK];
    let mut mesh = arm.mesh();
    let rig = mesh.ik.as_mut().unwrap();
    rig.joints[2].limits = Some([-0.5, 0.5]);
    let solver = Solver::new(rig);
    let limited = solver.limit(rig, &mesh.bones, 2, [0.0, 2.0, 0.0]);
    assert!(close(limited[0], 2.0 * 0.5_f32.cos()) && close(limited[1], 2.0 * 0.5_f32.sin()));
    let free = solver.limit(rig, &mesh.bones, 2, [1.0, 0.25, 0.0]);
    assert_eq!(free, [1.0, 0.25, 0.0]);
}

fn rope(free: bool) -> Mesh {
    let mut arm = Arm::reaching([30.0, 0.0]);
    arm.lengths = vec![LINK; 3];
    arm.flags = TARGETED | ROPE;
    arm.effector = joint(DOOM, false).unwrap();
    arm.effector.free_end = free;
    arm.mesh()
}

#[test]
fn verlet_matches_hand() {
    let mesh = rope(false);
    let drop = 500.0 * FRAME * FRAME;
    let world = solved(&mesh, 1);
    for (bone, x) in [(2, 10.0), (3, 20.0)] {
        assert!(close(world[bone][12], x) && close(world[bone][13], -drop), "{:?}", world[bone]);
    }
    assert!(close(gap(&world[4], &at(30.0, 0.0)), 0.0));
    let world = solved(&mesh, 2);
    let damping = 0.1_f32 * 0.1;
    let second = -2.0 * drop + damping * drop - drop;
    for bone in [2, 3] {
        assert!((world[bone][13] - second).abs() < 1e-4, "{:?}", world[bone]);
    }
}

#[test]
fn relaxation_pins() {
    let mesh = rope(false);
    let rig = mesh.ik.as_ref().unwrap();
    let short = Entry {
        effector: 3,
        flags: TARGETED | ROPE,
        reach: 2.0 * LINK,
        min_distance: 0.0,
        chain: vec![1, 2, 3],
        rest: vec![X_AXIS; 2],
    };
    let mut solver = Solver::new(rig);
    let space = Space { owner: &IDENTITY, inverse: &IDENTITY };
    let start = [[0.0, 0.0, 0.0], [5.0, 5.0, 0.0], [20.0, 0.0, 0.0]];
    for (forward, anchor) in [(false, 2), (true, 0)] {
        for (bone, position) in [1, 2, 3].into_iter().zip(start) {
            solver.knots[bone] = Knot { position, previous: position, seeded: true };
        }
        solver.relax(rig, &short, forward, &space);
        let knots = [1, 2, 3].map(|bone| solver.knots[bone].position);
        assert_eq!((knots[0], knots[2]), (start[0], start[2]), "{forward}");
        let length = (knots[1][0] - knots[anchor][0]).hypot(knots[1][1] - knots[anchor][1]);
        assert!(close(length, LINK), "{forward}: {knots:?}");
    }
}

#[test]
fn free_rope_end() {
    let world = solved(&rope(true), 1);
    let drop = 500.0 * FRAME * FRAME;
    assert!(close(world[4][13], -drop), "{:?}", world[4]);
}

#[test]
fn rope_resets_on_reload() {
    let mesh = rope(false);
    let first = solved(&mesh, 1);
    assert_ne!(solved(&mesh, 2)[2], first[2]);
    assert_eq!(solved(&mesh, 1), first);
}

#[test]
fn handle_weights_blend() {
    let handle = model_matrix([4.0, 2.0, 0.0], [1.0; 3], [0.0, 0.0, 0.3]);
    let source = model_matrix([10.0, -6.0, 0.0], [2.0; 3], [0.0, 0.0, 1.1]);
    let held = blend(&handle, &source, 0.0);
    assert!(held.iter().zip(&handle).all(|(left, right)| close(*left, *right)));
    let half = blend(&handle, &source, 0.5);
    assert_eq!(origin(&half), [7.0, -2.0, 0.0]);
    assert!(close(half[1].atan2(half[0]), 0.7));
    assert!(close(half[0].hypot(half[1]), 1.5));
}

#[test]
fn fixture_rig_parses() {
    let mesh = parse(&crate::puppet::tests::ik_fixture(TARGETED, YUUKA)).unwrap();
    assert_eq!(mesh.skipped_constraints, 0);
    let rig = mesh.ik.as_ref().unwrap();
    assert_eq!(rig.handles(), 2);
    assert_eq!(rig.lengths, [0.0, 0.0, 10.0, 10.0]);
    assert_eq!(
        rig.sets,
        [Set {
            root: 1,
            links: vec![0],
            groups: vec![Group {
                root: 1,
                entries: vec![Entry {
                    effector: 3,
                    flags: TARGETED,
                    reach: 20.0,
                    min_distance: 0.0,
                    chain: vec![1, 2, 3],
                    rest: vec![X_AXIS; 2],
                }],
            }],
        }]
    );
    assert_eq!((rig.targets[3], rig.poles[3]), (Some(0), Some(1)));
    assert_eq!(rig.joints[3].aim, Some(25.0));
    assert_eq!(mesh.animations[0].handles.len(), 2);
}

#[test]
fn handle_track_drives() {
    let mesh = parse(&crate::puppet::tests::ik_fixture(TARGETED, YUUKA)).unwrap();
    let mut simulation = spring::Simulation::of(&mesh).unwrap();
    let layer = AnimationLayer { id: 1, rate: 1.0, blend: 1.0, additive: false, visible: true };
    let samples = [(layer, 1.0 / 30.0)];
    let mut world = Vec::new();
    sampled_world(&mesh, &samples, &mut world, None).unwrap();
    let frame = spring::Frame { dt: FRAME, owner: &IDENTITY, scale: 1.0, samples: &samples };
    assert!(simulation.step(&mesh, &mut world, &frame));
    assert!(gap(&world[3], &at(14.0, 1.0)) < 0.1, "{:?}", world[3]);
    assert!(world[2][13] > 0.0, "{:?}", world[2]);
}

#[test]
fn chain_validation() {
    let mut arm = Arm::reaching([20.0, 0.0]).mesh();
    let rig = arm.ik.take().unwrap();
    let mut sets = rig.sets;
    sets[0].groups[0].entries[0].chain = vec![1, 3];
    let parts = Parts {
        handles: Vec::new(),
        items: Vec::new(),
        lengths: rig.lengths,
        sets,
        joints: vec![None; arm.bones.len()],
        chained: vec![true; arm.bones.len()],
    };
    assert!(Rig::new(parts, &arm.bones).is_err());
}
