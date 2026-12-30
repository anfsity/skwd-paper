mod analysis;
mod artifact;
pub use analysis::{
    ANALYSIS_ENV, ANALYSIS_MANIFEST, ANALYSIS_VERSION, AnalysisManifest, AnalysisTake, MAX_TITLE,
    SUBJECT_FIELD_RANGE, TransitionAnalysis, TransitionTitles, caption,
};
pub use artifact::{DrawingSource, MediaSize, SourceCheck, TransitionReferences};
mod drawing;
pub use drawing::{
    DRAWING_DURATION_MAX, DRAWING_EFFECT, DRAWING_ENV, DRAWING_INK, DRAWING_PAPER,
    DRAWING_SOURCE_ENV, DRAWING_VERSION, DrawingColours, DrawingInk, DrawingManifest,
    DrawingTransition, ENV_ENABLED, PREPARE_HIDDEN_ENV, SIGNAL_MAPPED_ENV, START_MS_ARG,
};
mod strokes;
pub use strokes::DrawingStroke;
mod depth;
pub use depth::{DepthPlane, DepthRange, SKY_CUTOFF};
mod maps;
pub use maps::{
    Corruption, MAPS_VERSION, MapKind, MapsError, Plane, PreparedMaps, STAGE_BYTES, Section, Stage,
    encode as encode_maps,
};
mod background;
pub mod gpu;
mod media;

pub use background::{BACKGROUND_ENV, worker_background};
pub use paper_geom::Background;
mod multi_video;
mod output_target;
pub mod palette;
mod paper_command;
mod playback;
mod playhead;
mod protocol;
pub use playback::{PLAYBACK_ENV, PlaybackState};
pub use playhead::{
    Playhead, UNIT_RATE_PERMILLE, playhead_dir, read_playhead, remove_playhead, sweep_playheads,
    write_playhead,
};
mod scene_clip;
mod scene_thumbnail;
mod socket;
mod stdin_reader;
mod still_command;
pub mod stream;
pub mod transitions;
mod video_start;
pub use transitions::TRANSITION_SOURCES_ENV;
pub mod we_assets;
pub mod we_builtin;
pub mod we_package;
pub mod we_project;
mod widget;

pub use media::{STILL_EXTS, VIDEO_EXTS, is_video_path};
pub use multi_video::MultiVideoEntry;
pub use output_target::OutputTarget;
pub use paper_command::{
    CommandClass, FrameSnapshot, PaperCommand, PointerState, SceneCapture, classify_command,
};
pub use protocol::{
    ALL_OUTPUT, ApplyRequest, ApplyResponse, ApplyResult, Assignment, AssignmentStatus,
    AudioSetRequest, AudioSetResponse, AudioSetResult, CapabilitiesRequest, CapabilitiesResponse,
    CapabilitiesResult, ControlCapabilities, DECODE_ENV, DecodeCapabilities, FillMode,
    HARDWARE_DECODE_REJECTED, Layer, NAMESPACE_ENV, NativeSceneCapabilities, NdjsonError,
    PROTOCOL_NAME, PROTOCOL_VERSION, PauseRequest, PauseResponse, PauseResult, PlasmaAssignment,
    PlaybackControl, RendererCapability, RendererDiscovery, RendererFailed, RendererPolicy,
    RendererPolicyCapabilities, RendererPrimed, RendererReady, RendererShortcut, RendererStarted,
    Request, RequestParams, Response, ResponseBody, ResponseError, RuntimeDependencyStatus,
    SCENE_PROPERTIES_ARG, SOFTWARE_DECODE, SandPolicy, SandQuality, SandScope, SceneClamp,
    ScenePolicy, Source, SourceKind, StartNotice, StatusRequest, StatusResponse, StatusResult,
    StopRequest, StopResponse, StopResult, SurfaceOverridesRequest, SurfacePolicy,
    TRANSITION_UNAVAILABLE, TransitionCapabilities, TransitionPolicy, ValidationError,
    WallpaperEngineCapabilities, decode_ndjson, encode_ndjson,
};
pub use scene_clip::{SceneClipFailure, SceneClipManifest};
pub use scene_thumbnail::{SceneThumbnailRequest, SceneThumbnailResponse};
pub use socket::{
    READY_SOCKET_ENV, RENDERER_STARTUP, ready_socket, relay_shortcut, signal_paper_failed,
    signal_paper_failed_generation_to, signal_paper_mapped, signal_paper_primed,
    signal_paper_ready, signal_paper_ready_generation_to, signal_paper_ready_to,
    signal_paper_shortcut, signal_paper_started, socket_path,
};
pub use stdin_reader::{read_stdin_lines, spawn_stdin_line_reader};
pub use still_command::{
    BLANK_BUDGET, MirrorTarget, ORPHAN_HOLD, ORPHAN_HOLD_ENV, RESPAWN_RETRY, RESTORE_ALLOWANCE,
    REVEAL_DECODE_MULTIPLE, REVEAL_FLOOR, STILL_DECODE_BUDGET, STILL_IMAGE_REFUSAL,
    STILL_SWAP_REFUSAL, StillCommand, SwapAck, reveal_budget,
};
pub use video_start::{ANCHOR_MS_ARG, VideoStart, monotonic_ms, monotonic_ns};
pub use widget::{
    ClockStyle, Depth, Face, Labels, MAX_OUTLINES, MAX_WIDGETS, MONTHS, Palette, Pin, WEEKDAYS,
    WIDGET_HEIGHTS, Widget, WidgetScene,
};
