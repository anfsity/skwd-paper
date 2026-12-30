#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraSpec {
    pub yaw: f32,
    pub pitch: f32,
    pub dolly: f32,
    pub lift: f32,
    pub depth_scale: f32,
    pub fog: f32,
    pub light: [f32; 3],
    pub point_size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrainDensity {
    Coarse,
    Pixel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TakeShape {
    Fullscreen,
    Sprites { count: u32 },
    Camera(CameraSpec),
    Grains(GrainDensity),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    Analysis,
    StillAnalysis,
    Frame,
}

impl Leaving {
    pub const fn reads_still(self) -> bool {
        !matches!(self, Self::Frame)
    }

    pub const fn reads_media(self) -> bool {
        matches!(self, Self::Analysis)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TakeSpec {
    pub id: &'static str,
    pub program: &'static str,
    pub shape: TakeShape,
    pub analysis: bool,
    pub leaving: Leaving,
    pub duration_ms: u64,
    pub settled: f32,
}

pub const TOPO_LINES: &str = "topo-lines";
pub const PAPERCUT: &str = "papercut";
pub const ORBIT: &str = "orbit";
pub const DRAW_ON_DEPTH: &str = "draw-on-depth";
pub const PRODUCTION: &str = "production";
pub const VECTOR_PATH: &str = "vector-path";
pub const COVER: &str = "cover";
pub const OUTLINE_TYPE: &str = "outline-type";
pub const SCULPT: &str = "sculpt";
pub const SPELLED_OUT: &str = "spelled-out";
pub const WAVE: &str = "wave";
pub const SCULPT_ULTRA: &str = "sculpt-ultra";
pub const SPELLED_OUT_ULTRA: &str = "spelled-out-ultra";
pub const PUNCH_IN: &str = "punch-in";
pub const POP_OUT: &str = "pop-out";
pub const COLOURING_BOOK: &str = "colouring-book";
pub const TAPE: &str = "tape";
pub const CEL_LAYERS: &str = "cel-layers";

pub const PHOTO_REVEAL: f32 = 2.0 / 3.0;

const TOPO_MS: u64 = 3400;
const PAPERCUT_MS: u64 = 3000;
const ORBIT_MS: u64 = 2600;
const DRAWING_TAKE_MS: u64 = 3600;
const VECTOR_PATH_MS: u64 = 3800;
const COVER_MS: u64 = 3200;
const OUTLINE_TYPE_MS: u64 = 3400;
const SCULPT_MS: u64 = 3800;
const SPELLED_OUT_MS: u64 = 3600;
const WAVE_MS: u64 = 3400;
const PUNCH_IN_MS: u64 = 1800;
const POP_OUT_MS: u64 = 2000;
const TAPE_MS: u64 = 3600;
const CEL_LAYERS_MS: u64 = 4200;

const DESIGN_END: f32 = 1.0;
const PUNCH_IN_SETTLED: f32 = 0.97;
const COLOURING_BOOK_SETTLED: f32 = 0.93;
const CEL_LAYERS_SETTLED: f32 = 0.94;

const fn fullscreen(id: &'static str, duration_ms: u64) -> TakeSpec {
    TakeSpec {
        id,
        program: id,
        shape: TakeShape::Fullscreen,
        analysis: true,
        leaving: Leaving::Analysis,
        duration_ms,
        settled: PHOTO_REVEAL,
    }
}

const fn still_analysed(id: &'static str, duration_ms: u64) -> TakeSpec {
    TakeSpec { leaving: Leaving::StillAnalysis, ..fullscreen(id, duration_ms) }
}

const fn framed(id: &'static str, duration_ms: u64) -> TakeSpec {
    TakeSpec { leaving: Leaving::Frame, ..fullscreen(id, duration_ms) }
}

const fn grains(id: &'static str, duration_ms: u64) -> TakeSpec {
    TakeSpec {
        id,
        program: id,
        shape: TakeShape::Grains(GrainDensity::Coarse),
        analysis: true,
        leaving: Leaving::Frame,
        duration_ms,
        settled: PHOTO_REVEAL,
    }
}

const fn ultra(id: &'static str, base: TakeSpec) -> TakeSpec {
    TakeSpec { id, shape: TakeShape::Grains(GrainDensity::Pixel), ..base }
}

const fn settles(settled: f32, base: TakeSpec) -> TakeSpec {
    TakeSpec { settled, ..base }
}

pub const TAKES: [TakeSpec; 18] = [
    fullscreen(TOPO_LINES, TOPO_MS),
    still_analysed(PAPERCUT, PAPERCUT_MS),
    still_analysed(ORBIT, ORBIT_MS),
    fullscreen(DRAW_ON_DEPTH, DRAWING_TAKE_MS),
    fullscreen(PRODUCTION, DRAWING_TAKE_MS),
    settles(DESIGN_END, fullscreen(VECTOR_PATH, VECTOR_PATH_MS)),
    fullscreen(COVER, COVER_MS),
    fullscreen(OUTLINE_TYPE, OUTLINE_TYPE_MS),
    grains(SCULPT, SCULPT_MS),
    grains(SPELLED_OUT, SPELLED_OUT_MS),
    grains(WAVE, WAVE_MS),
    ultra(SCULPT_ULTRA, grains(SCULPT, SCULPT_MS)),
    ultra(SPELLED_OUT_ULTRA, grains(SPELLED_OUT, SPELLED_OUT_MS)),
    settles(PUNCH_IN_SETTLED, framed(PUNCH_IN, PUNCH_IN_MS)),
    settles(DESIGN_END, framed(POP_OUT, POP_OUT_MS)),
    settles(COLOURING_BOOK_SETTLED, fullscreen(COLOURING_BOOK, DRAWING_TAKE_MS)),
    settles(DESIGN_END, fullscreen(TAPE, TAPE_MS)),
    settles(CEL_LAYERS_SETTLED, fullscreen(CEL_LAYERS, CEL_LAYERS_MS)),
];

pub fn take(id: &str) -> Option<&'static TakeSpec> {
    TAKES.iter().find(|spec| spec.id == id)
}

pub fn needs_analysis(id: &str) -> bool {
    take(id).is_some_and(|spec| spec.analysis)
}

pub fn leaving(id: &str) -> Leaving {
    take(id).map_or(Leaving::Analysis, |spec| spec.leaving)
}
