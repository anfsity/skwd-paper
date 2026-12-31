use super::{State, Translation};
use crate::matrix::{mat4_inverse, mat4_mul, model_matrix};

pub(super) fn close(left: &[f32], right: &[f32]) -> bool {
    left.iter().zip(right).all(|(left, right)| (left - right).abs() < 1e-4)
}

#[test]
fn release_order() {
    let parameters = Translation {
        stiffness: 8.0,
        friction: 2.0,
        inertia: 0.5,
        maximum: 0.0,
        locked: [false; 3],
    };
    let mut state = State::default();
    let first = state.step(parameters, 0.125, &crate::matrix::IDENTITY, [8.0, 0.0, 0.0], 1.0);
    assert!(close(&first, &[3.757_576, 0.0, 0.0]), "{first:?}");
    assert!(close(&state.velocity, &[-2.909_091, 0.0, 0.0]), "{:?}", state.velocity);
    let second = state.step(parameters, 0.125, &crate::matrix::IDENTITY, first, 1.0);
    assert!(close(&second, &[3.177_227, 0.0, 0.0]), "{second:?}");
    assert!(close(&state.velocity, &[-4.782_369, 0.0, 0.0]), "{:?}", state.velocity);
}

#[test]
fn displacement_limit() {
    let parameters = Translation {
        stiffness: 8.0,
        friction: 2.0,
        inertia: 0.5,
        maximum: 2.0,
        locked: [false; 3],
    };
    let mut state = State::default();
    assert_eq!(
        state.step(parameters, 0.125, &crate::matrix::IDENTITY, [8.0, 0.0, 0.0], 1.0),
        [2.0, 0.0, 0.0]
    );
    assert!(close(&state.velocity, &[-2.909_091, 0.0, 0.0]), "{:?}", state.velocity);
}

#[test]
fn clamp_drops_outward_velocity() {
    let parameters = Translation {
        stiffness: 0.0,
        friction: 0.0,
        inertia: 0.0,
        maximum: 2.0,
        locked: [false; 3],
    };
    let mut state = State { offset: [0.0; 3], velocity: [40.0, 30.0, 0.0] };
    let moved = state.step(parameters, 0.125, &crate::matrix::IDENTITY, [0.0; 3], 1.0);
    assert!(close(&moved, &[1.6, 1.2, 0.0]), "{moved:?}");
    assert!(close(&state.velocity, &[0.0; 3]), "{:?}", state.velocity);
    let mut inward = State { offset: [3.0, 0.0, 0.0], velocity: [-1.0, 4.0, 0.0] };
    inward.step(parameters, 0.0, &crate::matrix::IDENTITY, [3.0, 0.0, 0.0], 1.0);
    assert_eq!(inward.offset, [2.0, 0.0, 0.0]);
    assert_eq!(inward.velocity, [-1.0, 4.0, 0.0]);
}

#[test]
fn saturated_damping() {
    let parameters = Translation {
        stiffness: 8.0,
        friction: 16.0,
        inertia: 0.5,
        maximum: 0.0,
        locked: [false; 3],
    };
    let mut state = State::default();
    let moved = state.step(parameters, 0.125, &crate::matrix::IDENTITY, [8.0, 0.0, 0.0], 1.0);
    assert!(close(&moved, &[3.757_576, 0.0, 0.0]), "{moved:?}");
    assert_eq!(state.velocity, [0.0; 3]);
}

#[test]
fn reflected_scale() {
    let matrix = crate::matrix::model_matrix([20.0, 30.0, 40.0], [-2.0, 3.0, 1.0], [0.0; 3]);
    assert_eq!(super::owner_scale(&matrix), 2.0);
    let mut shear = matrix;
    shear[4] = 4.0;
    assert_eq!(super::owner_scale(&shear), 8.0 / 3.0);
}

#[test]
fn resting_hierarchy_storage() {
    let mut mesh = crate::puppet::tests::hierarchy_fixture();
    let definitions = [super::Definition {
        bone: 0,
        translation: Some(Translation {
            stiffness: 8.0,
            friction: 2.0,
            inertia: 0.5,
            maximum: 2.0,
            locked: [false; 3],
        }),
        rotation: None,
        gravity: None,
    }];
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let storage = (spring.particles.as_ptr(), spring.corrections.as_ptr());
    let owner = crate::matrix::model_matrix([100.0, 200.0, 7.0], [2.0, 3.0, 1.0], [0.0; 3]);
    let mut world = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut world, None).unwrap();
    let initial = world.clone();
    for _ in 0..100 {
        world.copy_from_slice(&initial);
        spring.step(
            &mesh,
            &mut world,
            &super::Frame {
                dt: 0.125,
                owner: &owner,
                scale: super::owner_scale(&owner),
                samples: &[],
            },
        );
        assert_eq!(world, initial);
        assert_eq!((spring.particles.as_ptr(), spring.corrections.as_ptr()), storage);
    }
}

#[test]
fn damping_overflow_rejected() {
    let mut mesh = crate::puppet::tests::hierarchy_fixture();
    let definitions = [super::Definition {
        bone: 0,
        translation: Some(Translation {
            stiffness: 8.0,
            friction: -f32::MAX,
            inertia: 0.5,
            maximum: 2.0,
            locked: [false; 3],
        }),
        rotation: None,
        gravity: None,
    }];
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    spring.particles[0].basis =
        Some(crate::matrix::model_matrix([80.0, 0.0, 0.0], [1.0; 3], [0.0; 3]));
    let owner = crate::matrix::model_matrix([0.0; 3], [1.0; 3], [0.0; 3]);
    let mut world = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut world, None).unwrap();
    assert!(!spring.step(
        &mesh,
        &mut world,
        &super::Frame { dt: 0.125, owner: &owner, scale: 1.0, samples: &[] }
    ));
    assert!(spring.particles[0].state.offset.iter().all(|value| value.is_finite()));
    assert!(spring.particles[0].state.velocity.iter().any(|value| !value.is_finite()));
}

#[test]
fn animated_spring_rates() {
    use crate::puppet::{AnimationLayer, layer_samples, sampled_world, skin_samples};
    let mut mesh = crate::puppet::parse(&crate::puppet::tests::fixture()).unwrap();
    let definitions = [super::Definition {
        bone: 0,
        translation: Some(Translation {
            stiffness: 0.0,
            friction: 0.0,
            inertia: 0.5,
            maximum: 0.0,
            locked: [false; 3],
        }),
        rotation: None,
        gravity: None,
    }];
    let owner = crate::matrix::model_matrix([0.0; 3], [1.0; 3], [0.0; 3]);
    for (rate, expected) in [(0.0, 0.0), (0.5, 2.5), (2.0, 10.0)] {
        let layers = [AnimationLayer { visible: true, id: 1, rate, blend: 1.0, additive: true }];
        mesh.springs = definitions.to_vec();
        let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
        let mut world = Vec::new();
        for time in [0.0, 1.0 / 60.0] {
            let samples: Vec<_> = layer_samples(&layers, time).collect();
            let mut pose = skin_samples(&mesh, &samples);
            sampled_world(&mesh, &samples, &mut world, None).unwrap();
            assert!(spring.step(
                &mesh,
                &mut world,
                &super::Frame { dt: 1.0 / 60.0, owner: &owner, scale: 1.0, samples: &[] }
            ));
            assert!(spring.skin(&mesh, &mut pose));
            if time > 0.0 {
                assert!((world[0][12] - expected * 0.5).abs() < 0.001);
                assert!((pose.positions[0][0] - (1.0 + expected * 0.5)).abs() < 0.001);
            }
        }
    }
}

#[test]
fn changed_owner_scope() {
    let mut mesh = crate::puppet::tests::hierarchy_fixture();
    let definitions = [super::Definition {
        bone: 0,
        translation: Some(Translation {
            stiffness: 8.0,
            friction: 2.0,
            inertia: 0.5,
            maximum: 2.0,
            locked: [false; 3],
        }),
        rotation: None,
        gravity: None,
    }];
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let mut world = Vec::new();
    for (angles, supported) in [
        ([0.0; 3], true),
        ([0.25, 0.0, 0.0], false),
        ([0.0, 0.25, 0.0], false),
        ([0.0, 0.0, 0.25], true),
    ] {
        let owner = crate::matrix::model_matrix([100.0, 200.0, 7.0], [2.0, 3.0, 1.0], angles);
        crate::puppet::sampled_world(&mesh, &[], &mut world, None).unwrap();
        assert_eq!(super::owner_supported(&owner), supported);
        assert!(spring.step(
            &mesh,
            &mut world,
            &super::Frame {
                dt: 0.125,
                owner: &owner,
                scale: super::owner_scale(&owner),
                samples: &[]
            }
        ));
    }
    let mut projective = crate::matrix::IDENTITY;
    projective[3] = 0.5;
    let before = world.clone();
    assert!(!spring.step(
        &mesh,
        &mut world,
        &super::Frame { dt: 0.125, owner: &projective, scale: 1.0, samples: &[] }
    ));
    assert_eq!(world, before);
}

#[test]
fn invalid_owner_basis() {
    let singular = crate::matrix::model_matrix([0.0; 3], [0.0, 1.0, 1.0], [0.0; 3]);
    assert!(!super::owner_supported(&singular));
    let mut invalid = crate::matrix::model_matrix([0.0; 3], [1.0; 3], [0.0; 3]);
    invalid[12] = f32::INFINITY;
    assert!(!super::owner_supported(&invalid));
}

#[test]
fn engine_switch_rules() {
    let translation = serde_json::json!({"se":true,"t":true,"ts":200,"tf":10,"ti":30,"tm":200});
    let with = |extra: serde_json::Value| {
        let mut metadata = translation.clone();
        metadata.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        super::constraint(&metadata.to_string())
    };
    for inert in [
        r#"{"r":true}"#,
        r#"{"se":true}"#,
        r#"{"ge":true}"#,
        r#"{"ge":true,"gd":"0 -1 0","m":20}"#,
        r#"{"se":true,"ge":true,"gd":"0 -1 0","m":20}"#,
        r#"{"se":false,"t":true,"r":false,"re":false}"#,
        r#"{"re":true,"ge":true,"la":true,"lt":true}"#,
        r#"{"r":true,"ikg":true,"ikr":true,"ikse":true,"raz":true,"tax":true}"#,
        r#"{"ik":true}"#,
        r#"{"ikce":true}"#,
    ] {
        assert!(matches!(super::constraint(inert), super::Constraint::Inactive), "{inert}");
    }
    assert!(matches!(super::constraint(r#"{"se":true,"t":true}"#), super::Constraint::Unsupported));
    for extra in [
        serde_json::json!({"future":true,"la":true,"lt":true,"ikg":true}),
        serde_json::json!({"tax":false,"tay":null,"taz":true}),
        serde_json::json!({"tax":false,"tay":true}),
        serde_json::json!({"ik":true,"ikse":true}),
        serde_json::json!({"ikce":true}),
        serde_json::json!({"tax":false,"tay":true,"taz":true}),
    ] {
        assert!(
            matches!(
                with(extra.clone()),
                super::Constraint::Spring { translation: Some(_), rotation: None, gravity: None }
            ),
            "{extra}"
        );
    }
    for extra in [
        serde_json::json!({"r":true}),
        serde_json::json!({"ge":true}),
        serde_json::json!({"ge":true,"gd":"1 2"}),
    ] {
        assert!(matches!(with(extra.clone()), super::Constraint::Unsupported), "{extra}");
    }
    for missing in ["ts", "tf", "ti", "tm"] {
        let mut metadata = translation.clone();
        metadata.as_object_mut().unwrap().remove(missing);
        assert!(matches!(super::constraint(&metadata.to_string()), super::Constraint::Unsupported));
    }
}

#[test]
fn inertia_clamps() {
    for (inertia, expected) in [(150, 0.0), (-50, 1.0), (30, 0.7)] {
        let metadata = serde_json::json!({
            "se":true,"t":true,"ts":200,"tf":10,"ti":inertia,"tm":200,
            "r":true,"rs":50,"rf":40,"ri":inertia,"tp":"0 1000 0"
        });
        let super::Constraint::Spring {
            translation: Some(translation),
            rotation: Some(rotation),
            ..
        } = super::constraint(&metadata.to_string())
        else {
            panic!("{metadata}")
        };
        assert!((translation.inertia - expected).abs() < 1e-6, "{inertia}");
        assert!((rotation.inertia - expected).abs() < 1e-6, "{inertia}");
    }
}

fn swing_metadata(extra: &serde_json::Value) -> super::Constraint {
    let mut metadata = serde_json::json!({
        "se":true,"r":true,"rs":50,"rf":40,"ri":9,"tp":"0 1000 0",
        "rax":false,"ray":false,"raz":true,"lamin":"0 0 -1","lamax":"0 0 1"
    });
    metadata.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    super::constraint(&metadata.to_string())
}

#[test]
fn rotation_spring_parse() {
    let rotation = |extra| match swing_metadata(&extra) {
        super::Constraint::Spring { translation: None, rotation: Some(rotation), .. } => rotation,
        _ => panic!("{extra}"),
    };
    assert_eq!(
        rotation(serde_json::json!({})),
        super::Rotation {
            stiffness: 50.0,
            friction: 40.0,
            inertia: 1.0 - 9.0 / 100.0,
            tip: [0.0, 1000.0, 0.0],
            locked: [true, true, false],
            limits: None,
            torque: None,
            rigid: false,
        }
    );
    assert_eq!(
        rotation(serde_json::json!({"la":true})).limits,
        Some([[0.0, 0.0, -1.0], [0.0, 0.0, 1.0]])
    );
    assert_eq!(rotation(serde_json::json!({"ray":null})).locked, [false; 3]);
    let both = serde_json::json!({"t":true,"ts":200,"tf":10,"ti":30,"tm":200});
    assert!(matches!(
        swing_metadata(&both),
        super::Constraint::Spring { translation: Some(_), rotation: Some(_), .. }
    ));
}

#[test]
fn rotation_spring_rejects() {
    for extra in [
        serde_json::json!({"la":true,"lamin":null}),
        serde_json::json!({"tp":"0 1000"}),
        serde_json::json!({"rs":null}),
    ] {
        assert!(matches!(swing_metadata(&extra), super::Constraint::Unsupported), "{extra}");
    }
}

fn swing_rig(translation: Option<Translation>) -> (crate::puppet::Mesh, [super::Definition; 1]) {
    let definition = super::Definition {
        bone: 0,
        translation,
        rotation: Some(super::Rotation {
            stiffness: 50.0,
            friction: 10.0,
            inertia: 0.9,
            tip: [10.0, 0.0, 0.0],
            locked: [true, true, false],
            limits: None,
            torque: None,
            rigid: false,
        }),
        gravity: None,
    };
    (crate::puppet::tests::hierarchy_fixture(), [definition])
}

fn lifted(rest: &[crate::matrix::Mat4]) -> Vec<crate::matrix::Mat4> {
    let lift = model_matrix([0.0, 30.0, 0.0], [1.0; 3], [0.0; 3]);
    rest.iter()
        .enumerate()
        .map(|(index, matrix)| if index < 2 { mat4_mul(&lift, matrix) } else { *matrix })
        .collect()
}

const FRAME: super::Frame<'static> =
    super::Frame { dt: 1.0 / 60.0, owner: &crate::matrix::IDENTITY, scale: 1.0, samples: &[] };

#[test]
fn swinging_hierarchy() {
    let (mut mesh, definitions) = swing_rig(None);
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let mut rest = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut rest, None).unwrap();
    let mut world = rest.clone();
    assert!(spring.step(&mesh, &mut world, &FRAME));
    assert_eq!(world, rest);
    let lifted = lifted(&rest);
    world.clone_from(&lifted);
    assert!(spring.step(&mesh, &mut world, &FRAME));
    assert!(world[0][1] < 0.0);
    assert!(close(&world[0][12..15], &lifted[0][12..15]));
    let local = mat4_mul(&mat4_inverse(&lifted[0]).unwrap(), &lifted[1]);
    assert!(close(&world[1], &mat4_mul(&world[0], &local)));
    assert_eq!(world[2], lifted[2]);
    let mut palette: Vec<_> = lifted
        .iter()
        .zip(&mesh.native_bind_inverse)
        .map(|(pose, bind)| {
            Some(crate::puppet::BonePose::Spatial(mat4_mul(pose, bind.as_ref().unwrap())))
        })
        .collect();
    assert!(spring.palette(&mut palette));
    for ((pose, simulated), bind) in palette.iter().zip(&world).zip(&mesh.native_bind_inverse) {
        let expected = mat4_mul(simulated, bind.as_ref().unwrap());
        assert!(close(&pose.unwrap().matrix(), &expected));
    }
}

#[test]
fn combined_bone_motion() {
    let translation = Translation {
        stiffness: 8.0,
        friction: 2.0,
        inertia: 0.5,
        maximum: 0.0,
        locked: [false; 3],
    };
    let (mut mesh, definitions) = swing_rig(Some(translation));
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let mut rest = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut rest, None).unwrap();
    let mut world = rest.clone();
    assert!(spring.step(&mesh, &mut world, &FRAME));
    let lifted = lifted(&rest);
    world.clone_from(&lifted);
    assert!(spring.step(&mesh, &mut world, &FRAME));
    assert!(world[0][1] < 0.0);
    assert!((0.0..lifted[0][13]).contains(&world[0][13]), "{:?}", &world[0][12..15]);
    let local = mat4_mul(&mat4_inverse(&lifted[0]).unwrap(), &lifted[1]);
    assert!(close(&world[1], &mat4_mul(&world[0], &local)));
}

#[test]
fn recorded_teleport_rests() {
    let (mut mesh, definitions) = swing_rig(None);
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let mut rest = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut rest, None).unwrap();
    let mut world = rest.clone();
    assert!(spring.step(&mesh, &mut world, &FRAME));
    let lifted = lifted(&rest);
    spring.record(&definitions, 0, &lifted[0]);
    world.clone_from(&lifted);
    assert!(spring.step(&mesh, &mut world, &FRAME));
    assert_eq!(world, lifted);
}

#[test]
fn singular_bone_passes() {
    let (mut mesh, definitions) = swing_rig(None);
    mesh.springs = definitions.to_vec();
    let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
    let mut rest = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut rest, None).unwrap();
    let mut world = rest.clone();
    assert!(spring.step(&mesh, &mut world, &FRAME));
    let mut hidden = rest.clone();
    hidden[0] = mat4_mul(&hidden[0], &model_matrix([0.0; 3], [1.0, 0.0, 1.0], [0.0; 3]));
    for _ in 0..2 {
        let mut world = hidden.clone();
        assert!(spring.step(&mesh, &mut world, &FRAME));
        assert_eq!(world[0], hidden[0]);
    }
    let shown = lifted(&rest);
    for _ in 0..2 {
        let mut world = shown.clone();
        assert!(spring.step(&mesh, &mut world, &FRAME));
        assert_eq!(world, shown);
    }
}

#[test]
fn correction_reaches_matrices() {
    let mut simulation = super::Simulation::new(2, &[]);
    simulation.corrections[1] =
        Some(crate::matrix::model_matrix([3.0, 0.0, 0.0], [1.0; 3], [0.0; 3]));
    let mut matrices = [crate::matrix::IDENTITY; 2];
    assert!(simulation.correct(&mut matrices));
    assert_eq!(matrices[0], crate::matrix::IDENTITY);
    assert_eq!(matrices[1][12], 3.0);
    simulation.corrections[0] = Some([f32::NAN; 16]);
    assert!(!simulation.correct(&mut matrices));
}

#[test]
fn attachments_follow_correction() {
    const SHIFT: f32 = 5.0;
    let mut mesh = crate::puppet::tests::hierarchy_fixture();
    let identity =
        crate::puppet::Transform { translation: [0.0; 3], rotation: [0.0; 3], scale: [1.0; 3] };
    mesh.attachments.push(crate::puppet::Attachment {
        name: "probe".into(),
        bone: 0,
        transform: identity,
        matrix: crate::matrix::IDENTITY,
    });
    let mut pose = crate::puppet::skin(&mesh, &[], 0.0);
    pose.attachments.resize(1, identity.into());
    let mut world = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut world, None).unwrap();
    let before = world[0][12];
    world[0][12] += SHIFT;
    crate::puppet::refresh_attachments(&mesh, &world, &mut pose);
    assert!((pose.attachments[0].affine.x - before - SHIFT).abs() < 0.001);
}

#[test]
fn gravity_rigid_metadata() {
    let parse = |extra: &str| {
        let base = r#""t":true,"ts":300,"tf":20,"ti":30,"tm":200,"#;
        super::constraint(&format!("{{{base}{extra}}}"))
    };
    let super::Constraint::Spring { translation: Some(translation), gravity, .. } =
        parse(r#""se":true,"ge":true,"gd":"0 -1 0","m":20"#)
    else {
        panic!("gravity spring");
    };
    assert_eq!(translation.stiffness, 300.0);
    assert_eq!(gravity, Some(super::Gravity { direction: [0.0, -1.0, 0.0], mass: 20.0 }));
    let super::Constraint::Spring { translation: Some(translation), gravity: None, .. } =
        parse(r#""re":true"#)
    else {
        panic!("rigid translation");
    };
    assert_eq!(translation.stiffness, 0.0);
}

#[test]
fn gravity_accelerates_offset() {
    let parameters = Translation {
        stiffness: 0.0,
        friction: 0.0,
        inertia: 0.0,
        maximum: 0.0,
        locked: [false; 3],
    };
    let mut state = State::default();
    let gravity = super::Gravity { direction: [0.0, -1.0, 0.0], mass: 2.0 };
    state.fall(gravity, 0.5);
    assert_eq!(state.velocity, [0.0, -1000.0, 0.0]);
    let moved = state.step(parameters, 0.5, &crate::matrix::IDENTITY, [0.0; 3], 1.0);
    assert_eq!(moved, [0.0, -500.0, 0.0]);
}

#[test]
fn gravity_ignores_scale() {
    let owner = model_matrix([0.0; 3], [2.0; 3], [0.0; 3]);
    let (mut mesh, [mut definition]) = swing_rig(Some(Translation {
        stiffness: 0.0,
        friction: 0.0,
        inertia: 0.5,
        maximum: 0.0,
        locked: [false; 3],
    }));
    let rotation = definition.rotation.as_mut().unwrap();
    rotation.stiffness = 0.0;
    rotation.friction = 0.0;
    rotation.locked = [false; 3];
    rotation.rigid = true;
    definition.gravity = Some(super::Gravity { direction: [0.0, -1.0, 0.0], mass: 3.0 });
    let definitions = [definition];
    mesh.springs = definitions.to_vec();
    let mut rest = Vec::new();
    crate::puppet::sampled_world(&mesh, &[], &mut rest, None).unwrap();
    let swing = |scale: f32| {
        let frame = super::Frame { dt: 1.0 / 60.0, owner: &owner, scale, samples: &[] };
        let mut spring = super::Simulation::new(mesh.bones.len(), &definitions);
        let mut world = rest.clone();
        assert!(spring.step(&mesh, &mut world, &frame));
        let mut world = rest.clone();
        assert!(spring.step(&mesh, &mut world, &frame));
        world[0]
    };
    let world = swing(2.0);
    assert_eq!(world, swing(1.0));
    assert!(close(&[world[1], world[13]], &[0.023_751_9, -0.416_666_7]), "{world:?}");
}

#[test]
fn locked_axes_project() {
    let turned = model_matrix([0.0; 3], [1.0; 3], [0.0, 0.0, std::f32::consts::FRAC_PI_2]);
    for (locked, kept) in [
        ([true, false, false], [0.0, 2.0, 3.0]),
        ([false, true, true], [1.0, 0.0, 0.0]),
        ([true, true, true], [0.0, 0.0, 0.0]),
    ] {
        let mut state = State { offset: [1.0, 2.0, 3.0], velocity: [1.0, 2.0, 3.0] };
        state.lock(locked, &crate::matrix::IDENTITY);
        assert_eq!(state.offset, kept, "{locked:?}");
        assert_eq!(state.velocity, kept, "{locked:?}");
    }
    let mut state = State { offset: [1.0, 2.0, 3.0], velocity: [0.0; 3] };
    state.lock([true, false, false], &turned);
    assert!(close(&state.offset, &[1.0, 0.0, 3.0]), "{:?}", state.offset);
}

#[test]
fn locked_spring_parse() {
    let metadata = r#"{"se":true,"t":true,"ts":300,"tf":5,"ti":30,"tm":200,"tax":false,"tay":true,"taz":true}"#;
    let super::Constraint::Spring { translation: Some(translation), .. } =
        super::constraint(metadata)
    else {
        panic!("{metadata}");
    };
    assert_eq!(translation.locked, [true, false, false]);
}

#[derive(serde::Deserialize)]
struct Vector {
    name: String,
    meta: serde_json::Value,
    dt: f32,
    child_bind_translation: [f32; 3],
    rows: Vec<VectorRow>,
}

#[derive(serde::Deserialize)]
struct VectorRow {
    owner: [f32; 3],
    euler: [f32; 3],
    velocity: [f32; 4],
}

#[test]
fn we_spring_vectors() {
    const TOLERANCE: f32 = 2e-6;
    let near = |left: &[f32], right: &[f32]| {
        left.iter().zip(right).all(|(left, right)| (left - right).abs() < TOLERANCE)
    };
    let vectors: Vec<Vector> =
        serde_json::from_str(include_str!("../../fixtures/rotation-spring.json")).unwrap();
    for vector in vectors {
        let super::Constraint::Spring { translation, rotation, gravity } =
            super::constraint(&vector.meta.to_string())
        else {
            panic!("{}", vector.name);
        };
        let definition = super::Definition { bone: 1, translation, rotation, gravity };
        let start = model_matrix(vector.child_bind_translation, [1.0; 3], [0.0; 3]);
        let mut particle = super::Particle::default();
        for (step, row) in vector.rows.iter().enumerate() {
            let owner = model_matrix(row.owner, [1.0; 3], [0.0; 3]);
            let frame = super::Frame { dt: vector.dt, owner: &owner, scale: 1.0, samples: &[] };
            assert!(particle.settle(&definition, &start, &frame).is_some());
            let swing = &particle.swing;
            assert!(
                near(&swing.euler, &row.euler) && near(&swing.velocity, &row.velocity),
                "{} step {step}: {:?} {:?}",
                vector.name,
                swing.euler,
                swing.velocity
            );
        }
    }
}

#[test]
fn impulse_targets_bone() {
    let definitions = [1, 3].map(|bone| super::Definition {
        bone,
        translation: None,
        rotation: None,
        gravity: None,
    });
    let mut simulation = super::Simulation::new(4, &definitions);
    let push = super::Impulse { linear: [1.0, 2.0, 3.0], angular: [0.0, 0.0, 90.0] };
    simulation.impulse(&definitions, Some(3), push);
    assert_eq!(simulation.particles[0].state.velocity, [0.0; 3]);
    assert_eq!(simulation.particles[1].state.velocity, [1.0, 2.0, 3.0]);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert!(close(&simulation.particles[1].swing.velocity, &[half, 0.0, 0.0, half]));
    simulation.impulse(&definitions, None, push);
    assert_eq!(simulation.particles[0].state.velocity, [1.0, 2.0, 3.0]);
    assert_eq!(simulation.particles[1].state.velocity, [2.0, 4.0, 6.0]);
    assert!(close(&simulation.particles[1].swing.velocity, &[0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn reset_keeps_basis() {
    let definitions =
        [super::Definition { bone: 2, translation: None, rotation: None, gravity: None }];
    let mut simulation = super::Simulation::new(3, &definitions);
    simulation.record(&definitions, 2, &crate::matrix::IDENTITY);
    simulation.impulse(
        &definitions,
        None,
        super::Impulse { linear: [1.0; 3], angular: [10.0, 20.0, 30.0] },
    );
    simulation.particles[0].state.offset = [4.0; 3];
    simulation.particles[0].swing.euler = [0.5; 3];
    simulation.reset(&definitions, Some(1));
    assert_eq!(simulation.particles[0].state.velocity, [1.0; 3]);
    simulation.reset(&definitions, Some(2));
    let particle = &simulation.particles[0];
    assert_eq!(particle.state.velocity, [0.0; 3]);
    assert_eq!(particle.state.offset, [0.0; 3]);
    assert_eq!(particle.swing.velocity, super::rotation::IDENTITY);
    assert_eq!(particle.swing.euler, [0.0; 3]);
    assert_eq!(particle.basis, Some(crate::matrix::IDENTITY));
}

#[test]
fn torque_defaults_closed() {
    let super::Constraint::Spring { rotation: Some(rotation), .. } =
        swing_metadata(&serde_json::json!({"lt":true}))
    else {
        panic!("lt without ltmax rejected");
    };
    assert_eq!(rotation.torque, Some(0.0));
    let mut swing = super::rotation::Swing {
        velocity: [0.966, 0.0, 0.0, 0.259],
        ..super::rotation::Swing::default()
    };
    swing.step(&rotation, 1.0 / 60.0, [0.0; 3], None);
    assert_eq!(swing.euler, [0.0; 3]);
}
