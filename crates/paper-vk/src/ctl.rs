use paper_control::PaperCommand;
use std::os::fd::RawFd;
use std::sync::Arc;

mod audio_groups;
pub use audio_groups::AudioGroups;

const IDLE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

static STDIN_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_stdin_enabled(enabled: bool) {
    STDIN_ENABLED.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn stdin_enabled() -> bool {
    STDIN_ENABLED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn startup_widgets() -> Option<paper_control::WidgetScene> {
    scene_arg(&std::env::args().collect::<Vec<_>>())
}

fn scene_arg(args: &[String]) -> Option<paper_control::WidgetScene> {
    let [_, text] = args.windows(2).find(|pair| pair[0] == paper_control::stream::WIDGETS)? else {
        return None;
    };
    if text.len() > paper_control::stream::WIDGETS_LIMIT {
        tracing::warn!(bytes = text.len(), "skwd-wall-vk: startup widget scene too large");
        return None;
    }
    let scene: paper_control::WidgetScene = serde_json::from_str(text)
        .inspect_err(
            |error| tracing::warn!(%error, "skwd-wall-vk: startup widget scene unreadable"),
        )
        .ok()?;
    scene
        .validate()
        .inspect_err(|error| tracing::warn!(%error, "skwd-wall-vk: startup widget scene rejected"))
        .ok()?;
    Some(scene)
}

pub struct SwapReq {
    pub drawing: Option<paper_control::DrawingTransition>,
    pub analysis: Option<paper_control::AnalysisTake>,
    pub to: String,
    pub duration_ms: u64,
    pub shader: Option<String>,
    pub colours: Option<paper_control::transitions::TransitionColours>,
    pub properties: Option<serde_json::Map<String, serde_json::Value>>,
    pub not_before_ms: Option<u64>,
}

pub enum AudioSink {
    Media(paper_audio::GatedAudio),
    Scene(paper_audio::GatedScene),
}

impl AudioSink {
    fn media(
        video: &str,
        mute: bool,
        volume: u32,
        playback: paper_control::PlaybackState,
        start: paper_audio::Start,
        clock: &paper_audio::MediaClock,
    ) -> Self {
        let mut audio = paper_audio::GatedAudio::new(video, true, volume);
        audio.set_clock(clock.clone());
        audio.set_start(start);
        audio.set_pause(playback.paused);
        audio.set_duck(playback.ducked);
        audio.set_mute(mute);
        Self::Media(audio)
    }

    pub fn set_mute(&mut self, mute: bool) {
        match self {
            Self::Media(audio) => audio.set_mute(mute),
            Self::Scene(scene) => scene.set_mute(mute),
        }
    }

    pub fn set_volume(&mut self, volume: u32) {
        match self {
            Self::Media(audio) => audio.set_volume(volume),
            Self::Scene(scene) => scene.set_volume(volume),
        }
    }

    pub fn set_pause(&mut self, paused: bool) {
        match self {
            Self::Media(audio) => audio.set_pause(paused),
            Self::Scene(scene) => scene.set_pause(paused),
        }
    }

    pub fn set_duck(&mut self, ducked: bool) {
        match self {
            Self::Media(audio) => audio.set_duck(ducked),
            Self::Scene(scene) => scene.set_duck(ducked),
        }
    }
}

struct FreezeState {
    paused: bool,
    frozen_at: Option<std::time::Instant>,
}

pub struct Ctl {
    pub take_photo: Option<String>,
    pub reveal: bool,
    pub blank: bool,
    pub retained_outputs: Option<Vec<String>>,
    snapshot: Option<paper_control::FrameSnapshot>,
    mirror_frame: Option<(paper_control::MirrorTarget, std::time::Instant)>,
    pub output_pauses: Vec<(String, bool)>,
    route_output_pauses: bool,
    rx: std::sync::mpsc::Receiver<PaperCommand>,
    pub audio: Option<AudioSink>,
    pub clock: paper_audio::MediaClock,
    audio_group: Option<(Arc<AudioGroups>, usize, u64)>,
    pub mute: bool,
    pub volume: u32,
    pub paused: bool,
    pub frozen_at: Option<std::time::Instant>,
    held_until: Option<std::time::Instant>,
    pub ducked: bool,
    freeze: Option<String>,
    freeze_restore: Option<FreezeState>,
    capture: Option<paper_control::SceneCapture>,
    wake: Option<paper_runtime::wake::Pipe>,
    pointer: Option<paper_control::PointerState>,
    pointer_revision: u64,
    surface_changed: bool,
    system_audio: Option<bool>,
    widgets: Option<paper_control::WidgetScene>,
}

pub fn parse_audio_opts(args: &[String]) -> (bool, u32) {
    let mut mute = true;
    let mut volume = 80u32;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg != "-o" {
            continue;
        }
        let Some(val) = it.next() else { break };
        for part in val.split(';') {
            if let Some(text) = part.strip_prefix("mute=") {
                mute = matches!(text, "yes" | "true" | "1");
            }
            if let Some(vol) =
                part.strip_prefix("volume=").and_then(|text| text.parse::<u32>().ok())
            {
                volume = vol.min(100);
            }
        }
    }
    (mute, volume)
}

impl Ctl {
    pub fn render_paused(&self, transitioning: bool) -> bool {
        self.frozen_at.is_some() || (self.paused && !transitioning)
    }

    pub fn start(video: &str, mute: bool, volume: u32, with_audio: bool) -> Self {
        Self::start_opts(video, mute, volume, with_audio, true)
    }

    pub fn start_opts(
        video: &str,
        mute: bool,
        volume: u32,
        with_audio: bool,
        with_stdin: bool,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = paper_runtime::wake::make_pipe();
        if with_stdin && stdin_enabled() {
            let wake_pipe = wake.clone();
            paper_control::spawn_stdin_line_reader("skwd-wall-vk", paper_log::flush, move |line| {
                match serde_json::from_str::<PaperCommand>(line) {
                    Ok(cmd) => {
                        if tx.send(cmd).is_ok()
                            && let Some(wake) = &wake_pipe
                        {
                            wake.poke();
                        }
                    }
                    Err(err) => tracing::info!("skwd-wall-vk: bad command ({err}): {line}"),
                }
            });
        }
        Self::from_channel(rx, wake, video, mute, volume, with_audio)
    }

    #[cfg(test)]
    fn with_receiver(rx: std::sync::mpsc::Receiver<PaperCommand>) -> Self {
        Self {
            rx,
            audio: None,
            clock: paper_audio::MediaClock::default(),
            audio_group: None,
            mute: true,
            volume: 80,
            paused: false,
            frozen_at: None,
            held_until: None,
            ducked: false,
            freeze: None,
            freeze_restore: None,
            snapshot: None,
            mirror_frame: None,
            retained_outputs: None,
            capture: None,
            wake: paper_runtime::wake::make_pipe(),
            output_pauses: Vec::new(),
            route_output_pauses: false,
            pointer: None,
            pointer_revision: 0,
            surface_changed: false,
            system_audio: None,
            widgets: None,
            take_photo: None,
            reveal: false,
            blank: false,
        }
    }

    pub fn from_channel(
        rx: std::sync::mpsc::Receiver<PaperCommand>,
        wake: Option<paper_runtime::wake::Pipe>,
        video: &str,
        mute: bool,
        volume: u32,
        with_audio: bool,
    ) -> Self {
        let wake = wake.or_else(paper_runtime::wake::make_pipe);
        let volume = volume.min(100);
        let playback =
            paper_control::PlaybackState::from_env().expect("invalid playback environment");
        let clock = paper_audio::MediaClock::default();
        clock.set_pause(playback.paused);
        let audio = with_audio.then(|| {
            AudioSink::media(video, mute, volume, playback, crate::decode::planned(video), &clock)
        });
        Self {
            rx,
            audio,
            clock,
            audio_group: None,
            mute,
            volume,
            paused: playback.paused,
            frozen_at: playback.paused.then(std::time::Instant::now),
            held_until: None,
            ducked: playback.ducked,
            freeze: None,
            freeze_restore: None,
            snapshot: None,
            mirror_frame: None,
            retained_outputs: None,
            capture: None,
            wake,
            output_pauses: Vec::new(),
            route_output_pauses: false,
            pointer: None,
            pointer_revision: 0,
            surface_changed: false,
            system_audio: None,
            widgets: None,
            take_photo: None,
            reveal: false,
            blank: false,
        }
    }

    pub fn take_surface_change(&mut self) -> bool {
        std::mem::take(&mut self.surface_changed)
    }

    pub fn seed_widgets(&mut self, scene: Option<paper_control::WidgetScene>) {
        self.widgets = scene;
    }

    pub fn take_widgets(&mut self) -> Option<paper_control::WidgetScene> {
        self.widgets.take()
    }

    pub fn pointer(&self) -> Option<(u64, [f32; 2], [bool; 3])> {
        self.pointer.map(|state| (self.pointer_revision, state.position(), state.pressed()))
    }

    pub fn scene_sound(&mut self, id: &str, op: paper_audio::VoiceOp) {
        if let Some(AudioSink::Scene(scene)) = &mut self.audio {
            scene.voice(id, op);
        }
    }

    pub fn add_scene_voice(
        &mut self,
        voice: paper_audio::Voice,
        tap: Option<paper_audio::PlaybackTap>,
    ) {
        match &mut self.audio {
            Some(AudioSink::Scene(scene)) => scene.add_voice(voice),
            _ => self.set_scene_voices(vec![voice], tap),
        }
    }

    pub fn remove_scene_voice(&mut self, id: &str) {
        if let Some(AudioSink::Scene(scene)) = &mut self.audio {
            scene.remove_voice(id);
        }
    }

    pub fn scene_voice_states(&self) -> Vec<(String, bool)> {
        match &self.audio {
            Some(AudioSink::Scene(scene)) => scene.voice_states(),
            _ => Vec::new(),
        }
    }

    pub fn set_scene_voices(
        &mut self,
        voices: Vec<paper_audio::Voice>,
        tap: Option<paper_audio::PlaybackTap>,
    ) {
        if voices.is_empty() {
            self.audio = None;
            return;
        }
        let config = paper_audio::SceneConfig {
            mute: self.mute,
            volume: self.volume,
            wake: self.wake.clone(),
            tap,
        };
        match &mut self.audio {
            Some(AudioSink::Scene(scene)) => scene.swap(voices, config),
            _ => {
                let mut scene = paper_audio::GatedScene::new(
                    voices,
                    paper_audio::SceneConfig { mute: true, ..config },
                );
                scene.set_pause(self.paused);
                scene.set_duck(self.ducked);
                scene.set_mute(self.mute);
                self.audio = Some(AudioSink::Scene(scene));
            }
        }
    }

    pub fn scene_voice_count(&self) -> usize {
        match &self.audio {
            Some(AudioSink::Scene(scene)) => scene.voice_count(),
            _ => 0,
        }
    }

    pub fn wake_fd(&self) -> Option<RawFd> {
        self.wake.as_ref().map(paper_runtime::wake::Pipe::read_fd)
    }

    pub fn pending(&self) -> bool {
        self.wake.as_ref().is_some_and(paper_runtime::wake::Pipe::ready)
    }

    pub fn poll(&mut self) -> Option<SwapReq> {
        if let Some(wake) = &self.wake {
            wake.drain();
        }
        let mut swap = None;
        while let Ok(cmd) = self.rx.try_recv() {
            if let Some(req) = self.reduce(cmd) {
                swap = Some(req);
            }
        }
        self.end_hold();
        self.refresh_group_audio();
        self.share_group_clock();
        if let Some(AudioSink::Scene(scene)) = &self.audio {
            scene.poll();
        }
        swap
    }

    fn hold(&mut self) {
        self.freeze_restore
            .get_or_insert(FreezeState { paused: self.paused, frozen_at: self.frozen_at });
        self.paused = true;
        self.frozen_at.get_or_insert_with(std::time::Instant::now);
        self.idle(false);
    }

    pub fn set_paused(&mut self, paused: bool) {
        if let Some(previous) = self.freeze_restore.take() {
            self.frozen_at = previous.frozen_at;
        }
        self.paused = paused;
        if !paused && self.held_until.is_none() {
            self.frozen_at = None;
        }
        self.idle(false);
    }

    pub fn await_release(&mut self) {
        self.set_paused(true);
        self.frozen_at.get_or_insert_with(std::time::Instant::now);
    }

    pub fn hold_until(&mut self, at_ms: Option<u64>) -> bool {
        if let Some(lead) = paper_control::transitions::lead(at_ms) {
            let now = std::time::Instant::now();
            self.held_until = self.held_until.max(Some(now + lead));
            self.frozen_at.get_or_insert(now);
            self.idle(false);
        }
        self.held_until.is_some()
    }

    pub fn wake_by(&self) -> std::time::Instant {
        let idle = std::time::Instant::now() + IDLE_WAIT;
        self.held_until.map_or(idle, |until| until.min(idle))
    }

    fn end_hold(&mut self) {
        if self.held_until.is_none_or(|until| std::time::Instant::now() < until) {
            return;
        }
        self.held_until = None;
        match &mut self.freeze_restore {
            Some(previous) if !previous.paused => previous.frozen_at = None,
            None if !self.paused => self.frozen_at = None,
            _ => {}
        }
        self.idle(false);
    }

    pub fn idle(&mut self, idle: bool) {
        let paused = idle || self.paused || self.held_until.is_some();
        self.clock.set_pause(paused);
        if let Some(audio) = &mut self.audio {
            audio.set_pause(paused);
        }
    }

    pub fn freeze_pending(&self) -> bool {
        self.freeze.is_some() || self.snapshot.is_some() || self.mirror_frame.is_some()
    }

    pub fn mirror_pending(&self) -> bool {
        self.mirror_frame.is_some()
    }

    pub fn snapshot_output(&self) -> Option<&str> {
        self.mirror_frame
            .as_ref()
            .map(|(target, _)| target.output.as_str())
            .or_else(|| self.snapshot.as_ref().map(|snapshot| snapshot.output.as_str()))
    }

    pub fn snapshots_surface(&self, name: &str) -> bool {
        self.snapshot_output()
            .is_none_or(|output| output == paper_control::ALL_OUTPUT || output == name)
    }

    pub fn take_mirror(&mut self) -> Option<(paper_control::MirrorTarget, std::time::Instant)> {
        self.mirror_frame.take()
    }

    pub fn take_freeze(&mut self) -> Option<(String, bool)> {
        self.snapshot
            .take()
            .map(|snapshot| (snapshot.path, false))
            .or_else(|| self.freeze.take().map(|path| (path, true)))
    }

    pub fn finish_freeze(&mut self) {
        self.freeze_restore = None;
    }

    pub fn cancel_freeze(&mut self) {
        self.freeze = None;
        if let Some(previous) = self.freeze_restore.take() {
            self.paused = previous.paused;
            self.frozen_at = previous.frozen_at;
            self.idle(false);
        }
    }

    pub fn take_capture(&mut self) -> Option<paper_control::SceneCapture> {
        self.capture.take()
    }

    pub fn route_output_pauses(&mut self) {
        self.route_output_pauses = true;
    }

    pub fn take_output_pauses(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.output_pauses)
    }

    pub fn system_audio(&self) -> Option<bool> {
        self.system_audio
    }

    fn retain_outputs(&mut self, outputs: Vec<String>) {
        if let Some((groups, index, _)) = &self.audio_group
            && groups.loses_outputs(*index, &outputs)
        {
            let start = self.media_start();
            self.audio = None;
            groups.release(*index, start);
        }
        self.retained_outputs = Some(outputs);
    }

    fn reduce(&mut self, mut cmd: PaperCommand) -> Option<SwapReq> {
        if let Some(enabled) = cmd.system_audio.take() {
            self.system_audio = Some(enabled);
        }
        if let Some(photo) = cmd.take_photo.take() {
            self.take_photo = Some(photo);
        }
        if let Some(snapshot) = cmd.snapshot.take() {
            tracing::info!(
                path = snapshot.path,
                output = snapshot.output,
                "skwd-wall-vk: snapshot requested"
            );
            if cmd.pause == Some(true) {
                self.hold();
            }
            self.snapshot = Some(*snapshot);
            return None;
        }
        if cmd.reveal == Some(true) {
            self.reveal = true;
            return None;
        }
        if cmd.blank == Some(true) {
            self.blank = true;
            return None;
        }
        if let Some(capture) = cmd.capture.take() {
            self.capture = Some(capture);
            return None;
        }
        if self.route_output_pauses
            && let Some(paused) = cmd.pause
            && !cmd.to.is_empty()
            && cmd.to != "*"
        {
            self.output_pauses.push((cmd.to, paused));
            return None;
        }
        let start = cmd.not_before_ms;
        match paper_control::classify_command(cmd) {
            paper_control::CommandClass::Mirror(target) => {
                if target.shm && !target.socket.is_empty() {
                    self.mirror_frame = Some((target, std::time::Instant::now()));
                    return None;
                }
                if target.socket.is_empty() {
                    self.mirror_frame.take_if(|(pending, _)| pending.output == target.output);
                }
                crate::wayland::request_mirror(target);
                None
            }
            paper_control::CommandClass::Surface(surface) => {
                if surface.validate().is_ok() {
                    crate::surface::set(&surface);
                    self.surface_changed = true;
                }
                None
            }
            paper_control::CommandClass::Widgets(scene) => {
                self.widgets = Some(*scene);
                None
            }
            paper_control::CommandClass::Pointer(state) => {
                if self.pointer != Some(state) {
                    self.pointer = Some(state);
                    self.pointer_revision = self.pointer_revision.wrapping_add(1);
                }
                None
            }
            paper_control::CommandClass::Freeze(path) => {
                tracing::info!(path, "skwd-wall-vk: freeze frame requested");
                self.hold();
                self.freeze = Some(path);
                None
            }
            paper_control::CommandClass::Pause(paused) => {
                if !paused {
                    self.hold_until(start);
                }
                self.set_paused(paused);
                None
            }
            paper_control::CommandClass::Duck(ducked) => {
                self.ducked = ducked;
                if let Some(audio) = &mut self.audio {
                    audio.set_duck(ducked);
                }
                None
            }
            paper_control::CommandClass::RetainOutputs(outputs) => {
                self.retain_outputs(outputs);
                None
            }
            paper_control::CommandClass::Audio { mute, volume } => {
                if let Some(mute) = mute {
                    self.mute = mute;
                    if let Some(audio) = &mut self.audio {
                        audio.set_mute(mute);
                    }
                }
                if let Some(vol) = volume {
                    self.volume = vol.min(100);
                    if let Some(audio) = &mut self.audio {
                        audio.set_volume(self.volume);
                    }
                }
                None
            }
            paper_control::CommandClass::Swap(swap) => Some(self.swap_request(*swap)),
        }
    }

    fn swap_request(&mut self, swap: PaperCommand) -> SwapReq {
        crate::decode::start_at(
            &swap.to,
            std::time::Duration::from_millis(swap.start_ms.unwrap_or_default()),
            swap.anchor_ms,
            swap.not_before_ms,
        );
        self.mute = swap.mute.unwrap_or(true);
        self.volume = swap.volume.unwrap_or(80).min(100);
        SwapReq {
            drawing: swap.drawing.map(|drawing| *drawing),
            analysis: swap.analysis.map(|analysis| *analysis),
            to: swap.to,
            duration_ms: swap.duration_ms.unwrap_or(0),
            shader: swap.shader,
            colours: swap.colours,
            properties: swap.properties,
            not_before_ms: swap.not_before_ms,
        }
    }

    pub fn swap_audio(&mut self, path: &str, with_audio: bool) {
        let current = self.media_start();
        if let Some((groups, index, _)) = &self.audio_group
            && groups.source(*index).as_deref() != with_audio.then_some(path)
        {
            self.audio = None;
        }
        let start = self.audio_group.as_ref().map_or_else(
            || with_audio.then(|| crate::decode::planned(path)),
            |(groups, index, _)| groups.swap(*index, with_audio.then_some(path), current),
        );
        self.apply_audio(path, start);
    }

    fn apply_audio(&mut self, path: &str, start: Option<paper_audio::Start>) {
        if let Some(start) = start {
            match &mut self.audio {
                Some(AudioSink::Media(audio)) => {
                    audio.swap(path, start, self.mute, self.volume);
                }
                _ => {
                    self.audio = Some(AudioSink::media(
                        path,
                        self.mute,
                        self.volume,
                        paper_control::PlaybackState { paused: self.paused, ducked: self.ducked },
                        start,
                        &self.clock,
                    ));
                }
            }
        } else {
            self.audio = None;
        }
    }

    fn media_start(&self) -> Option<paper_audio::Start> {
        match &self.audio {
            Some(AudioSink::Media(audio)) => Some(audio.start()),
            _ => None,
        }
    }

    pub fn attach_audio_group(&mut self, groups: Arc<AudioGroups>, index: usize) {
        groups.set_wake(index, self.wake.clone());
        self.audio_group = Some((groups, index, u64::MAX));
    }

    fn share_group_clock(&self) {
        let Some((groups, index, _)) = &self.audio_group else {
            return;
        };
        if groups.is_owner(*index) {
            groups.publish(*index, self.clock.heard());
        } else {
            self.clock.listen(groups.heard(*index));
        }
    }

    fn refresh_group_audio(&mut self) {
        let Some((groups, index, revision)) = &mut self.audio_group else {
            return;
        };
        let current = groups.revision();
        if *revision == current {
            return;
        }
        *revision = current;
        let source = groups.owner_source(*index);
        match source {
            Some((path, start)) if self.audio.is_none() => self.apply_audio(&path, Some(start)),
            None => self.audio = None,
            _ => {}
        }
    }
}

impl Drop for Ctl {
    fn drop(&mut self) {
        let start = self.media_start();
        self.audio = None;
        if let Some((groups, index, _)) = &self.audio_group {
            groups.release(*index, start);
        }
    }
}

mod tests;
