use paper_control::transitions::{
    CameraSpec, DEFAULT_DURATION_MS, GrainDensity, Leaving, PHOTO_REVEAL, TakeShape, TakeSpec,
};

const PROBE_OVERFLOW: u32 = 1024;
const PROBE_POINT_SIZE: f32 = 3.0;

const fn probe(id: &'static str, shape: TakeShape) -> TakeSpec {
    TakeSpec {
        id,
        program: id,
        shape,
        analysis: false,
        leaving: Leaving::Analysis,
        duration_ms: DEFAULT_DURATION_MS,
        settled: PHOTO_REVEAL,
    }
}

pub(crate) const PROBES: [TakeSpec; 4] = [
    probe("fullscreen", TakeShape::Fullscreen),
    probe("sprites", TakeShape::Sprites { count: paper_shaders::SPRITE_LIMIT + PROBE_OVERFLOW }),
    TakeSpec {
        analysis: true,
        ..probe(
            "camera",
            TakeShape::Camera(CameraSpec {
                yaw: 0.0,
                pitch: 0.0,
                dolly: paper_shaders::CAMERA_FOCAL,
                lift: 0.0,
                depth_scale: 1.0,
                fog: 0.0,
                light: [0.0, 0.0, 1.0],
                point_size: PROBE_POINT_SIZE,
            }),
        )
    },
    TakeSpec {
        analysis: true,
        leaving: Leaving::Frame,
        ..probe("spelled-out-full", TakeShape::Grains(GrainDensity::Coarse))
    },
];
