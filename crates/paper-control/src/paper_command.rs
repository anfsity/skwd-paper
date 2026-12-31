use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaperCommand {
    #[serde(default, alias = "drawing_photo", skip_serializing_if = "Option::is_none")]
    pub take_photo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Box<FrameSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<Box<crate::DrawingTransition>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<Box<crate::AnalysisTake>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Box<crate::SurfacePolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widgets: Option<Box<crate::WidgetScene>>,
    #[serde(default, alias = "path")]
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<SceneCapture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colours: Option<crate::transitions::TransitionColours>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Box<crate::MirrorTarget>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameSnapshot {
    pub path: String,
    pub output: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerState {
    pub x: u16,
    pub y: u16,
    #[serde(default)]
    pub buttons: u8,
}

impl PointerState {
    #[must_use]
    pub fn from_normalized(x: f32, y: f32, buttons: [bool; 3]) -> Self {
        let quantize = |value: f32| (value.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        Self {
            x: quantize(x),
            y: quantize(y),
            buttons: buttons
                .iter()
                .enumerate()
                .map(|(index, pressed)| u8::from(*pressed) << index)
                .sum(),
        }
    }

    #[must_use]
    pub fn position(&self) -> [f32; 2] {
        [f32::from(self.x) / f32::from(u16::MAX), f32::from(self.y) / f32::from(u16::MAX)]
    }

    #[must_use]
    pub fn pressed(&self) -> [bool; 3] {
        std::array::from_fn(|index| self.buttons & (1 << index) != 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneCapture {
    pub source: String,
    pub path: String,
}

impl PaperCommand {
    pub fn take_photo(path: &str) -> Self {
        Self { take_photo: Some(path.into()), ..Self::audio(None, None) }
    }

    pub fn capture_scene(source: &str, path: &str) -> Self {
        let mut command = Self::audio(None, None);
        command.capture = Some(SceneCapture { source: source.into(), path: path.into() });
        command
    }

    #[must_use]
    pub fn with_start(mut self, start: Option<crate::VideoStart>) -> Self {
        self.start_ms = start.map(|start| start.start_ms);
        self.anchor_ms = start.and_then(|start| start.anchor_ms);
        self
    }

    #[must_use]
    pub fn with_properties(
        mut self,
        properties: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> Self {
        self.properties = properties;
        self
    }

    #[must_use]
    pub fn with_colours(mut self, colours: crate::transitions::TransitionColours) -> Self {
        self.colours = Some(colours);
        self
    }

    #[must_use]
    pub fn not_before(mut self, at_ms: Option<u64>) -> Self {
        self.not_before_ms = at_ms;
        self
    }

    pub fn swap_video(to: &str, mute: bool, volume: u32) -> Self {
        Self { to: to.into(), ..Self::audio(Some(mute), Some(volume)) }
    }

    pub fn swap_paper(to: &str, shader: &str, duration_ms: u64, mute: bool, volume: u32) -> Self {
        Self {
            shader: Some(shader.into()),
            duration_ms: Some(duration_ms),
            ..Self::swap_video(to, mute, volume)
        }
    }

    pub fn audio(mute: Option<bool>, volume: Option<u32>) -> Self {
        Self {
            take_photo: None,
            surface: None,
            widgets: None,
            system_audio: None,
            drawing: None,
            analysis: None,
            reveal: None,
            blank: None,
            snapshot: None,
            to: String::new(),
            mute,
            volume: volume.map(|value| value.min(100)),
            pause: None,
            duck: None,
            capture: None,
            freeze: None,
            shader: None,
            duration_ms: None,
            colours: None,
            outputs: None,
            properties: None,
            pointer: None,
            mirror: None,
            start_ms: None,
            anchor_ms: None,
            not_before_ms: None,
        }
    }

    pub fn audio_for(outputs: &[String], mute: Option<bool>, volume: Option<u32>) -> Self {
        let mut command = Self::audio(mute, volume);
        command.outputs = Some(outputs.to_vec());
        command
    }

    pub fn pointer(x: f32, y: f32, buttons: [bool; 3]) -> Self {
        let mut command = Self::audio(None, None);
        command.pointer = Some(PointerState::from_normalized(x, y, buttons));
        command
    }

    pub fn pause(paused: bool) -> Self {
        Self { pause: Some(paused), ..Self::audio(None, None) }
    }

    pub fn duck(ducked: bool) -> Self {
        Self { duck: Some(ducked), ..Self::audio(None, None) }
    }

    pub fn snapshot(path: &str, output: &str) -> Self {
        let mut command = Self::audio(None, None);
        command.snapshot =
            Some(Box::new(FrameSnapshot { path: path.into(), output: output.into() }));
        command
    }

    pub fn freeze(path: &str) -> Self {
        Self { freeze: Some(path.to_string()), ..Self::audio(None, None) }
    }

    pub fn retain_outputs(outputs: &[String]) -> Self {
        Self { outputs: Some(outputs.to_vec()), ..Self::audio(None, None) }
    }

    pub fn mirror(target: &crate::MirrorTarget) -> Self {
        let mut command = Self::audio(None, None);
        command.outputs = Some(vec![target.output.clone()]);
        command.mirror = Some(Box::new(target.clone()));
        command
    }

    pub fn line(&self) -> String {
        crate::encode_ndjson(self).expect("PaperCommand serializes")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommandClass {
    Mirror(crate::MirrorTarget),
    Surface(crate::SurfacePolicy),
    Widgets(Box<crate::WidgetScene>),
    Pointer(PointerState),
    Freeze(String),
    Pause(bool),
    Duck(bool),
    RetainOutputs(Vec<String>),
    Audio { mute: Option<bool>, volume: Option<u32> },
    Swap(Box<PaperCommand>),
}

pub fn classify_command(command: PaperCommand) -> CommandClass {
    if let Some(mirror) = command.mirror {
        return CommandClass::Mirror(*mirror);
    }
    if let Some(surface) = command.surface {
        return CommandClass::Surface(*surface);
    }
    if let Some(widgets) = command.widgets {
        return CommandClass::Widgets(widgets);
    }
    if let Some(pointer) = command.pointer {
        return CommandClass::Pointer(pointer);
    }
    if let Some(path) = command.freeze {
        return CommandClass::Freeze(path);
    }
    if let Some(paused) = command.pause {
        return CommandClass::Pause(paused);
    }
    if let Some(ducked) = command.duck {
        return CommandClass::Duck(ducked);
    }
    if command.to.is_empty()
        && command.mute.is_none()
        && command.volume.is_none()
        && let Some(outputs) = command.outputs
    {
        return CommandClass::RetainOutputs(outputs);
    }
    if command.to.is_empty() {
        return CommandClass::Audio { mute: command.mute, volume: command.volume };
    }
    CommandClass::Swap(Box::new(command))
}

#[cfg(test)]
#[path = "paper_command_tests.rs"]
mod tests;
