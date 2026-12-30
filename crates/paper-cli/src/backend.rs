use anyhow::{Context, Result, anyhow};
use paper_control::we_project::WE_ASSETS_ENV;
use paper_control::{
    Assignment, FillMode, Layer, NAMESPACE_ENV, PaperCommand, PlasmaAssignment, RendererCapability,
    RendererDiscovery, RendererPolicy, RuntimeDependencyStatus, SandQuality, SandScope,
    ScenePolicy, Source, SourceKind, StillCommand, TransitionAnalysis,
    transitions::{self, TakeTiming},
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin, Command};

const SPECTRUM_MODE_ENV: &str = "SKWD_VK_AUDIO_MODE";
const SYSTEM_SPECTRUM: &str = "system";
const WALLPAPER_SPECTRUM: &str = "wallpaper";

fn spectrum_mode(assignment: &Assignment) -> &'static str {
    if assignment.system_audio.unwrap_or(true) { SYSTEM_SPECTRUM } else { WALLPAPER_SPECTRUM }
}

pub(crate) const EXIT_GRACE: Duration = Duration::from_millis(500);

pub(crate) fn capture_scenes() -> Result<()> {
    let backends = BackendPaths::discover();
    let executable = backends.vk.require_headless("Wallpaper Engine thumbnail capture")?;
    paper_log::flush();
    let error = StdCommand::new(executable).arg("--scene-thumbnail-worker").exec();
    Err(error).context("start scene thumbnail worker")
}

#[derive(Debug)]
pub(crate) struct RendererUnavailable {
    message: String,
}

impl std::fmt::Display for RendererUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RendererUnavailable {}

pub(crate) struct OverlaySpec {
    pub(crate) assignment: Assignment,
    pub(crate) snapshot: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapSignal {
    Off,
    Pending,
    Received,
}

pub(crate) struct Worker {
    pub(crate) members: Vec<Assignment>,
    pub(crate) assignment: Assignment,
    pub(crate) output: String,
    pub(crate) generation: u64,
    pub(crate) child: Child,
    pub(crate) map_signal: MapSignal,
    pid: u32,
    physical_dynamic: bool,
    pub(crate) take_hold: Option<Arc<tempfile::TempDir>>,
    pub(crate) pending_photos: Vec<Arc<tempfile::TempDir>>,
    freeze_capable: bool,
    surface_policy: bool,
    stdin: Option<ChildStdin>,
    freeze_directories: Vec<Arc<tempfile::TempDir>>,
    playheads: Option<PathBuf>,
    spawned: Instant,
    decoded: Duration,
}

impl Worker {
    pub(crate) fn assignments(&self) -> &[Assignment] {
        if self.members.is_empty() { std::slice::from_ref(&self.assignment) } else { &self.members }
    }

    pub(crate) fn control_file(&self) -> Result<std::fs::File> {
        use std::os::fd::AsFd;
        let stdin = self.stdin.as_ref().ok_or_else(|| anyhow!("Paper worker stdin unavailable"))?;
        Ok(std::fs::File::from(stdin.as_fd().try_clone_to_owned()?))
    }

    pub(crate) fn retain_snapshot(&mut self, directory: Arc<tempfile::TempDir>) {
        self.freeze_directories.push(directory);
    }

    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(crate) fn exited(&mut self) -> Result<Option<std::process::ExitStatus>> {
        self.child.try_wait().context("query Paper worker")
    }

    pub(crate) fn dynamic(&self) -> bool {
        self.physical_dynamic
    }

    pub(crate) fn narrows(&self) -> bool {
        self.physical_dynamic && self.assignment.fill_mode != FillMode::Span
    }

    pub(crate) fn note_ready(&mut self) {
        self.decoded = self.spawned.elapsed();
    }

    pub(crate) fn reveal_budget(&self) -> Duration {
        if self.dynamic() {
            return paper_control::STILL_DECODE_BUDGET;
        }
        paper_control::reveal_budget(self.decoded)
    }

    pub(crate) async fn snapshot(&mut self, path: &Path, output: &str, hold: bool) -> Result<()> {
        let path = path.display().to_string();
        let mut command = PaperCommand::snapshot(&path, output);
        if hold && self.dynamic() {
            command.pause = Some(true);
        }
        self.send(&command).await
    }

    pub(crate) fn held_overlay(&self) -> bool {
        self.take_hold.is_none() && self.assignment.held_take()
    }

    pub(crate) fn freeze_capable(&self) -> bool {
        self.freeze_capable
    }

    pub(crate) fn pause_freeze_capable(&self) -> bool {
        self.freeze_capable && !self.surface_policy && self.members.len() < 2
    }

    pub(crate) async fn send_audio(
        &mut self,
        request: &paper_control::AudioSetRequest,
    ) -> Result<()> {
        if request.duck == Some(true) {
            self.send(&PaperCommand::duck(true)).await?;
        }
        if request.mute.is_some() || request.volume.is_some() || request.system_audio.is_some() {
            let mut command = PaperCommand::audio(request.mute, request.volume);
            command.system_audio = request.system_audio;
            self.send(&command).await?;
        }
        if request.duck == Some(false) {
            self.send(&PaperCommand::duck(false)).await?;
        }
        Ok(())
    }

    pub(crate) async fn send(&mut self, command: &PaperCommand) -> Result<()> {
        self.send_line(&command.line()).await
    }

    pub(crate) async fn mirror(&mut self, target: &paper_control::MirrorTarget) -> Result<()> {
        if self.dynamic() {
            self.send(&PaperCommand::mirror(target)).await
        } else {
            self.send_line(&StillCommand::mirror(&target.output, &target.socket).line()).await
        }
    }

    pub(crate) async fn set_surface(
        &mut self,
        surface: &paper_control::SurfacePolicy,
    ) -> Result<()> {
        if self.dynamic() {
            let mut command = PaperCommand::audio(None, None);
            command.surface = Some(Box::new(surface.clone()));
            self.send(&command).await
        } else {
            let mut command = StillCommand::new("");
            command.surface = Some(surface.clone());
            self.send_line(&command.line()).await
        }
    }

    pub(crate) async fn set_widgets(&mut self, scene: &paper_control::WidgetScene) -> Result<()> {
        if self.dynamic() {
            let mut command = PaperCommand::audio(None, None);
            command.widgets = Some(Box::new(scene.clone()));
            return self.send(&command).await;
        }
        let mut command = StillCommand::new("");
        command.widgets = Some(scene.clone());
        self.send_line(&command.line()).await
    }

    pub(crate) async fn reveal(&mut self) -> Result<()> {
        if self.dynamic() {
            let mut command = PaperCommand::audio(None, None);
            command.reveal = Some(true);
            self.send(&command).await
        } else {
            self.send_line(&StillCommand::reveal().line()).await
        }
    }

    pub(crate) async fn blank(&mut self) -> Result<()> {
        self.send_line(&StillCommand::blank().line()).await
    }

    async fn send_line(&mut self, line: &str) -> Result<()> {
        if self.exited()?.is_some() {
            return Err(anyhow!("Paper worker exited"));
        }
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow!("Paper worker stdin unavailable"))?;
        stdin.write_all(line.as_bytes()).await.context("write Paper worker command")?;
        stdin.flush().await.context("flush Paper worker command")
    }

    pub(crate) async fn stop(mut self) {
        self.halt().await;
        self.release();
    }

    pub(crate) async fn drop_surfaces(&mut self, dropped: &[String]) -> Result<()> {
        self.send(&PaperCommand::retain_outputs(&self.assignment.outputs.clone())).await?;
        if let Some(dir) = &self.playheads {
            for output in dropped {
                paper_control::remove_playhead(dir, self.pid, Some(output));
            }
        }
        Ok(())
    }

    pub(crate) fn narrow(&mut self, outputs: &[String], output: String) {
        self.assignment.outputs.retain(|name| outputs.contains(name));
        self.members.retain_mut(|member| {
            member.outputs.retain(|name| outputs.contains(name));
            !member.outputs.is_empty()
        });
        self.output = output;
    }

    pub(crate) fn release(&self) {
        paper_runtime::scratch::release(self.pid);
        let Some(dir) = &self.playheads else { return };
        paper_control::remove_playhead(dir, self.pid, None);
        for output in self.assignments().iter().flat_map(|assignment| &assignment.outputs) {
            paper_control::remove_playhead(dir, self.pid, Some(output));
        }
    }

    fn terminate(&self) {
        let Some(pid) = self.child.id() else { return };
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }

    fn close(&mut self) {
        if !self.dynamic() {
            self.terminate();
        }
        self.stdin.take();
    }

    async fn halt(&mut self) {
        self.close();
        if matches!(tokio::time::timeout(EXIT_GRACE, self.child.wait()).await, Ok(Ok(_))) {
            return;
        }
        self.terminate();
        if matches!(tokio::time::timeout(EXIT_GRACE, self.child.wait()).await, Ok(Ok(_))) {
            return;
        }
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    pub(crate) async fn kill(mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
        self.release();
    }

    pub(crate) fn stop_blocking(mut self) {
        self.halt_blocking();
        self.release();
    }

    fn halt_blocking(&mut self) {
        self.close();
        if wait_for_exit(&mut self.child, EXIT_GRACE) {
            return;
        }
        self.terminate();
        if wait_for_exit(&mut self.child, EXIT_GRACE) {
            return;
        }
        let _ = self.child.start_kill();
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

#[derive(Clone)]
struct BackendExecutable {
    path: Option<PathBuf>,
    capability: RendererCapability,
}

#[derive(Clone)]
pub(crate) struct BackendPaths {
    transition_sources: BTreeMap<String, String>,
    pub(crate) pause: crate::manager::playback::Control,
    pub(crate) duck: crate::manager::playback::Control,
    pub(crate) surface_overrides: paper_control::SurfaceOverridesRequest,
    pub(crate) signal_mapped: bool,
    vk: BackendExecutable,
    still: BackendExecutable,
}

impl BackendPaths {
    pub(crate) fn discover() -> Self {
        let wayland = wayland_dependencies();
        Self {
            transition_sources: BTreeMap::new(),
            pause: crate::manager::playback::Control::default(),
            duck: crate::manager::playback::Control::default(),
            surface_overrides: paper_control::SurfaceOverridesRequest::default(),
            signal_mapped: false,
            vk: discover_backend(
                "SKWD_PAPER_VK_BIN",
                "skwd-wall-vk",
                &[SourceKind::Video, SourceKind::WallpaperEngine],
                vk_dependencies(wayland.clone()),
            ),
            still: discover_backend(
                "SKWD_PAPER_STILL_BIN",
                "skwd-wall-still",
                &[SourceKind::Static],
                wayland,
            ),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_executables(vk: PathBuf, still: PathBuf) -> Self {
        Self {
            transition_sources: BTreeMap::new(),
            pause: crate::manager::playback::Control::default(),
            duck: crate::manager::playback::Control::default(),
            surface_overrides: paper_control::SurfaceOverridesRequest::default(),
            signal_mapped: false,
            vk: injected_backend(
                "skwd-wall-vk",
                vk,
                &[SourceKind::Video, SourceKind::WallpaperEngine],
            ),
            still: injected_backend("skwd-wall-still", still, &[SourceKind::Static]),
        }
    }

    pub(crate) fn capabilities(&self) -> Vec<RendererCapability> {
        [&self.vk, &self.still].into_iter().map(|backend| backend.capability.clone()).collect()
    }

    pub(crate) fn for_members(&self, members: &[Assignment]) -> Self {
        let mut backends = self.clone();
        backends.transition_sources = members
            .iter()
            .filter(|member| !overlay_transition(member))
            .flat_map(|member| {
                member
                    .transition
                    .as_ref()
                    .and_then(|transition| transition.from.as_ref())
                    .into_iter()
                    .flat_map(|from| {
                        member.outputs.iter().map(move |output| (output.clone(), from.clone()))
                    })
            })
            .collect();
        backends
    }

    pub(crate) fn spawn(
        &self,
        assignment: Assignment,
        output: String,
        socket: &Path,
        generation: u64,
        policy: Option<&RendererPolicy>,
    ) -> Result<Worker> {
        let mut physical = assignment.clone();
        if assignment.source.kind != SourceKind::Static && overlay_transition(&assignment) {
            physical.transition = None;
            physical.mute = true;
        }
        self.spawn_as(&physical, assignment, output, socket, generation, policy, None, false)
    }

    pub(crate) fn spawn_overlay(
        &self,
        spec: OverlaySpec,
        output: String,
        socket: &Path,
        generation: u64,
        policy: Option<&RendererPolicy>,
    ) -> Result<Worker> {
        let assignment = spec.assignment;
        let mut physical = assignment.clone();
        let source = spec.snapshot.map_or_else(
            || transition_source(&assignment.source),
            |path| Ok(path.display().to_string()),
        )?;
        physical.source = Source::video(source);
        physical.mute = true;
        let drawing_policy =
            assignment.transition.as_ref().filter(|transition| transition.drawing.is_some()).map(
                |_| RendererPolicy {
                    transitions_enabled: Some(true),
                    ..policy.cloned().unwrap_or_default()
                },
            );
        self.spawn_as(
            &physical,
            assignment,
            output,
            socket,
            generation,
            drawing_policy.as_ref().or(policy),
            None,
            true,
        )
    }

    pub(crate) fn spawn_frozen(
        &self,
        logical: Assignment,
        snapshot: &Path,
        output: String,
        socket: &Path,
        generation: u64,
        policy: Option<&RendererPolicy>,
        freeze_directory: Arc<tempfile::TempDir>,
    ) -> Result<Worker> {
        let mut physical = logical.clone();
        physical.source = Source::static_file(snapshot.display().to_string());
        physical.transition = None;
        self.spawn_as(
            &physical,
            logical,
            output,
            socket,
            generation,
            policy,
            Some(freeze_directory),
            false,
        )
    }

    fn spawn_as(
        &self,
        assignment: &Assignment,
        logical: Assignment,
        output: String,
        socket: &Path,
        generation: u64,
        policy: Option<&RendererPolicy>,
        freeze_directory: Option<Arc<tempfile::TempDir>>,
        overlay: bool,
    ) -> Result<Worker> {
        let source = &assignment.source;
        let physical_dynamic = source.kind != SourceKind::Static;
        let start = if overlay { Vec::new() } else { start_args(&logical, true) };
        let (mut command, freeze_capable) = match source.kind {
            SourceKind::Static => {
                let executable = self.still.require("static image")?;
                let mut command = Command::new(executable);
                command
                    .arg(&output)
                    .arg(&source.path)
                    .arg("--persist")
                    .arg("--fill-mode")
                    .arg(assignment.fill_mode.as_str())
                    .arg("--layer")
                    .arg(layer(assignment.layer));
                (command, false)
            }
            SourceKind::Video => {
                let executable = self.vk.require("video")?;
                let mut command = Command::new(executable);
                command.arg(&output).arg(&source.path).args(&start);
                command.env_remove("SKWD_VK_PATH");
                (command, true)
            }
            SourceKind::WallpaperEngine => match crate::we_source::resolve(&source.path)? {
                crate::we_source::WeTarget::Scene(path) => {
                    let executable = self.vk.require("Wallpaper Engine scene")?;
                    let mut command = Command::new(executable);
                    command.arg(&output).arg(&path).arg("--scene").arg(path);
                    command.args(start_args(&logical, false));
                    if let Some(properties) = scene_properties_arg(source) {
                        command.arg(paper_control::SCENE_PROPERTIES_ARG).arg(properties);
                    }
                    command.env_remove("SKWD_VK_PATH");
                    (command, true)
                }
                crate::we_source::WeTarget::Video(path) => {
                    let executable = self.vk.require("Wallpaper Engine video")?;
                    let mut command = Command::new(executable);
                    command.arg(&output).arg(path).args(&start);
                    command.env_remove("SKWD_VK_PATH");
                    (command, true)
                }
            },
        };
        if source.kind != SourceKind::Static {
            command
                .arg(if overlay { transitions::HOLD_ARG } else { "--persist" })
                .arg("--fill-mode")
                .arg(assignment.fill_mode.as_str())
                .arg("--mute")
                .arg(assignment.mute.to_string())
                .arg("--volume")
                .arg(assignment.volume.to_string())
                .arg("--layer")
                .arg(layer(assignment.layer));
            if let Some(transition) = &assignment.transition
                && let Some(from) = &transition.from
            {
                command
                    .arg("--transition-from")
                    .arg(from)
                    .arg(transitions::SHADER_ARG)
                    .arg(transition.effect())
                    .arg(transitions::DURATION_ARG)
                    .arg(transition.duration_ms().to_string());
                if let Some(at_ms) = transition.not_before_ms {
                    if !overlay {
                        command.arg(transitions::HOLD_ARG);
                    }
                    command.arg(transitions::NOT_BEFORE_ARG).arg(at_ms.to_string());
                }
            }
        }
        let playback = paper_control::PlaybackState {
            paused: self.pause.outputs(&logical.outputs),
            ducked: self.duck.outputs(&logical.outputs),
        };
        command.env(paper_control::PLAYBACK_ENV, serde_json::to_string(&playback)?);
        command.env_remove(paper_control::DRAWING_SOURCE_ENV);
        if let Some(transition) =
            assignment.transition.as_ref().filter(|transition| transition.drawing.is_some())
        {
            command.env(paper_control::DRAWING_SOURCE_ENV, drawing_source(transition, &logical));
        }
        command.env_remove(paper_control::DRAWING_ENV);
        if let Some(drawing) =
            assignment.transition.as_ref().and_then(|transition| transition.drawing.as_ref())
        {
            command.env(paper_control::DRAWING_ENV, serde_json::to_string(drawing)?);
        }
        let transition = assignment.transition.as_ref();
        let timing = TakeTiming::for_snapshot(logical.source.kind, transition.filter(|_| overlay));
        analysis_env(command.as_std_mut(), transition, timing)?;
        transition_colours_env(command.as_std_mut(), assignment.transition.as_ref())?;
        command.env(paper_control::BACKGROUND_ENV, serde_json::to_string(&assignment.background)?);
        command.env_remove(paper_control::TRANSITION_SOURCES_ENV);
        if self.transition_sources.len() > 1 {
            command.env(
                paper_control::TRANSITION_SOURCES_ENV,
                serde_json::to_string(&self.transition_sources)?,
            );
        }
        command.env_remove(paper_control::PREPARE_HIDDEN_ENV);
        command.env_remove(paper_control::SIGNAL_MAPPED_ENV);
        command.env_remove(paper_control::ORPHAN_HOLD_ENV);
        if !physical_dynamic {
            command.env(paper_control::ORPHAN_HOLD_ENV, paper_control::ENV_ENABLED);
        }
        if !overlay && overlay_transition(&logical) {
            command.env(paper_control::PREPARE_HIDDEN_ENV, paper_control::ENV_ENABLED);
        }
        let map_signal = if !overlay && self.signal_mapped && plain_static_transition(&logical) {
            command.env(paper_control::SIGNAL_MAPPED_ENV, paper_control::ENV_ENABLED);
            MapSignal::Pending
        } else {
            MapSignal::Off
        };
        command.env(SPECTRUM_MODE_ENV, spectrum_mode(assignment));
        clear_policy_env(command.as_std_mut());
        let mut launch_policy = policy.cloned();
        if let Some(surface) = self.surface_overrides.surfaces.get(&logical.source.kind) {
            launch_policy.get_or_insert_with(RendererPolicy::default).surface =
                Some(Box::new(surface.clone()));
        }
        if overlay
            && logical.held_take()
            && let Some(surface) = launch_policy.as_mut().and_then(|policy| policy.surface.as_mut())
        {
            surface.blur = 0;
            surface.dim = 0;
        }
        if let Some(policy) = &launch_policy {
            apply_policy(&mut command, policy);
        }
        if let Some(fps) = assignment.transition.as_ref().and_then(|transition| transition.fps) {
            command.env(TRANSITION_FPS_ENV, fps.to_string());
        }
        command
            .env("SKWD_PAPER_READY_SOCKET", socket)
            .env("SKWD_PAPER_GENERATION", generation.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        let mut child = command.spawn().with_context(|| {
            format!(
                "start {:?} media capability worker {} for {output}",
                assignment.source.kind,
                command.as_std().get_program().to_string_lossy()
            )
        })?;
        let pid = child.id().ok_or_else(|| anyhow!("Paper worker PID unavailable"))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("Paper worker stdin unavailable"))?;
        Ok(Worker {
            members: Vec::new(),
            take_hold: None,
            pending_photos: Vec::new(),
            assignment: logical,
            output,
            generation,
            child,
            map_signal,
            pid,
            physical_dynamic,
            freeze_capable: freeze_capable && !overlay,
            surface_policy: policy.is_some_and(|policy| policy.surface.is_some()),
            stdin: Some(stdin),
            freeze_directories: freeze_directory.into_iter().collect(),
            playheads: socket.parent().map(Path::to_path_buf),
            spawned: Instant::now(),
            decoded: Duration::ZERO,
        })
    }
}

const SPAN_TAKE: &str = "Plasma transition skipped: a take cannot span several monitors";
const STREAM_CONNECTOR: &str = "connector";
const STREAM_LOGICAL: &str = "logical";
const STILL_STREAM_OUTPUT: &str = "--stream-output";
const ALL_STREAM_OUTPUTS: &str = "*";
const SCENE_ARG: &str = "--scene";
const PRELUDE_EPOCH: u16 = 1;
const PRESENTER_EPOCH: u16 = 2;
const PRESENTER_WARM_LEAD: Duration = Duration::from_secs(1);
const EMPTY_CONNECTOR: &str = "empty stream connector";
const EMPTY_LOGICAL_SIZE: &str = "empty stream logical size";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlasmaStream {
    pub(crate) fd: i32,
    pub(crate) frame_fd: i32,
    pub(crate) size: String,
    pub(crate) fps: u32,
    pub(crate) output: String,
    pub(crate) connector: Option<String>,
    pub(crate) logical: Option<String>,
    pub(crate) paused: bool,
}

impl PlasmaStream {
    fn place(&self, command: &mut StdCommand) {
        command
            .arg(paper_control::stream::CONNECTOR)
            .arg(self.connector.as_ref().unwrap_or(&self.output))
            .arg(paper_control::stream::LOGICAL)
            .arg(self.logical.as_ref().unwrap_or(&self.size));
    }
}

pub(crate) fn parse_plasma_stream(spec: &str, paused: bool) -> Result<PlasmaStream> {
    let mut stream = PlasmaStream {
        fd: -1,
        frame_fd: -1,
        size: String::new(),
        fps: 30,
        output: String::new(),
        connector: None,
        logical: None,
        paused,
    };
    for item in spec.split(',').filter(|item| !item.is_empty()) {
        let (key, value) =
            item.split_once('=').ok_or_else(|| anyhow!("stream field {item} needs key=value"))?;
        match key {
            "fd" => stream.fd = value.parse().with_context(|| format!("stream fd {value}"))?,
            "frame_fd" => {
                stream.frame_fd =
                    value.parse().with_context(|| format!("stream frame fd {value}"))?;
            }
            "size" => stream.size = value.to_string(),
            "fps" => stream.fps = value.parse().with_context(|| format!("stream fps {value}"))?,
            "output" => stream.output = value.to_string(),
            STREAM_CONNECTOR => {
                anyhow::ensure!(!value.is_empty(), EMPTY_CONNECTOR);
                stream.connector = Some(value.to_owned());
            }
            STREAM_LOGICAL => {
                let (width, height) = parse_stream_size(value)?;
                anyhow::ensure!(width > 0 && height > 0, EMPTY_LOGICAL_SIZE);
                stream.logical = Some(value.to_owned());
            }
            "paused" => stream.paused = paused || matches!(value, "1" | "true"),
            other => anyhow::bail!("unknown stream field {other}"),
        }
    }
    anyhow::ensure!(stream.fd >= 0, "stream {spec} needs fd=N");
    anyhow::ensure!(stream.size.contains('x'), "stream {spec} needs size=WxH");
    Ok(stream)
}

pub(crate) fn plasma_streams(args: &crate::cli::PresentPlasmaArgs) -> Result<Vec<PlasmaStream>> {
    let mut streams = Vec::new();
    if let (Some(size), Some(fps)) = (&args.stream_size, args.stream_fps) {
        streams.push(PlasmaStream {
            fd: args.stream_fd.unwrap_or(-1),
            frame_fd: -1,
            size: size.clone(),
            fps,
            output: String::new(),
            connector: args.stream_output.clone(),
            logical: args.stream_logical.clone(),
            paused: args.paused,
        });
    }
    for spec in &args.streams {
        streams.push(parse_plasma_stream(spec, args.paused)?);
    }
    anyhow::ensure!(
        !streams.is_empty(),
        "present-plasma needs --stream or --stream-size/--stream-fps/--stream-fd"
    );
    anyhow::ensure!(
        streams.len() == 1 || streams.iter().all(|stream| stream.fd >= 0),
        "shared Plasma streams each need a frame socket"
    );
    Ok(streams)
}

fn stream_fd_list(streams: &[PlasmaStream]) -> String {
    streams
        .iter()
        .filter(|stream| stream.fd >= 0)
        .map(|stream| stream.fd.to_string())
        .collect::<Vec<_>>()
        .join(paper_runtime::plasma::LIST_SEPARATOR)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlasmaRoute {
    pub(crate) prelude_gpu: bool,
    pub(crate) presenter_gpu: bool,
}

impl PlasmaRoute {
    pub(crate) fn new(still: bool, gpu_import: bool) -> Self {
        Self { prelude_gpu: gpu_import, presenter_gpu: gpu_import && !still }
    }

    pub(crate) fn presenter_writes_header(self, prefaced: bool) -> bool {
        !prefaced || self.prelude_gpu
    }

    pub(crate) fn presenter_rebases_stream(self, prefaced: bool) -> bool {
        self.presenter_gpu || (self.prelude_gpu && prefaced)
    }
}

fn plasma_gpu_env(plasma: &PlasmaAssignment) -> Vec<(&'static str, String)> {
    let lookup = |name: &str| std::env::var(name).ok();
    let gpus = paper_control::gpu::gpus();
    paper_control::gpu::plasma_target(&gpus, plasma.pinned_gpu.as_deref(), &lookup)
        .map(|gpu| gpu.env(&lookup))
        .unwrap_or_default()
}

pub(crate) fn present_plasma(plasma: &PlasmaAssignment, streams: &[PlasmaStream]) -> Result<()> {
    let assignment = &plasma.assignment;
    let backends = BackendPaths::discover();
    let still = assignment.source.kind == SourceKind::Static;
    let route = PlasmaRoute::new(
        still,
        std::env::var("SKWD_PAPER_PLASMA_GPU_STREAM").as_deref() == Ok("1"),
    );
    let gpu_stream = route.presenter_gpu;
    let gpu_env = plasma_gpu_env(plasma);
    if streams.len() > 1 {
        if still {
            anyhow::ensure!(
                streams.iter().all(|stream| stream.frame_fd >= 0),
                "shared still streams each need a frame pipe"
            );
        } else {
            anyhow::ensure!(gpu_stream, "a shared Plasma presenter needs the GPU frame stream");
        }
    }
    let mut preludes = Vec::new();
    let mut prefaced = false;
    let held = assignment.held_take();
    let widgets = std::env::var(paper_control::stream::WIDGETS_ENV).ok().filter(|scene| {
        let fits = scene.len() <= paper_control::stream::WIDGETS_LIMIT;
        if !fits {
            tracing::warn!(bytes = scene.len(), "Plasma widget scene too large for the renderers");
        }
        fits
    });
    let prelude_streams = if refuses_span(assignment, streams.len()) {
        tracing::warn!(SPAN_TAKE);
        &[][..]
    } else {
        streams
    };
    for stream in prelude_streams {
        if route.prelude_gpu && stream.paused {
            continue;
        }
        let hidden = held && stream.paused;
        let own = plasma.on_output(stream.connector.as_deref());
        let shown = shown_on(&own, stream);
        let transition = plasma_transition_command(
            &backends,
            shown.as_ref().unwrap_or(&own),
            &stream.size,
            stream.fps,
        )
        .inspect_err(|error| tracing::warn!(%error, "Plasma transition prelude unavailable"))
        .ok()
        .flatten();
        let Some(mut transition) = transition else { continue };
        transition.envs(gpu_env.clone());
        if held && let Some(scene) = &plasma.scene {
            scene_size_policy(&mut transition, scene);
        }
        paper_runtime::die_with_parent(&mut transition);
        stream.place(&mut transition);
        if let Some(scene) = &widgets {
            transition.arg(paper_control::stream::WIDGETS).arg(scene);
            for (flag, picture) in paper_control::stream::WIDGET_GROUNDS.iter().zip(stills(&own)) {
                if let Some(picture) = picture {
                    transition.arg(flag).arg(picture);
                }
            }
        }
        if route.prelude_gpu {
            paper_runtime::plasma::begin_stream(stream.fd, PRELUDE_EPOCH)?;
            transition.arg("--stream-fd").arg(stream.fd.to_string());
            transition.env("SKWD_PAPER_STREAM_EPOCH", PRELUDE_EPOCH.to_string());
        } else if stream.frame_fd >= 0 {
            write_stream_header_to(
                &mut paper_runtime::plasma::frame_pipe(stream.frame_fd)?,
                &stream.size,
            )?;
            transition.stdout(Stdio::from(paper_runtime::plasma::frame_pipe(stream.frame_fd)?));
        } else {
            write_stream_header(&stream.size)?;
        }
        if hidden {
            prefaced = true;
            continue;
        }
        match transition.spawn() {
            Ok(child) => {
                prefaced = true;
                preludes.push(child);
            }
            Err(error) => tracing::warn!(%error, "Plasma transition prelude failed to start"),
        }
    }
    let mut command =
        plasma_command(&backends, assignment, streams, route.presenter_writes_header(prefaced))?;
    if let Some(scene) = &widgets {
        command.arg(paper_control::stream::WIDGETS).arg(scene);
    }
    clear_policy_env(&mut command);
    if let Some(scene) = &plasma.scene {
        apply_scene_policy(&mut command, scene);
    }
    let takes_over = route.presenter_gpu
        && !preludes.is_empty()
        && !command.get_args().any(|arg| arg == SCENE_ARG);
    if takes_over {
        let duration = assignment
            .transition
            .as_ref()
            .map_or(Duration::ZERO, |transition| Duration::from_millis(transition.duration_ms()));
        let timing =
            TakeTiming::for_snapshot(assignment.source.kind, assignment.transition.as_ref());
        let lead = assignment
            .transition
            .as_ref()
            .and_then(|transition| transitions::lead(transition.not_before_ms))
            .unwrap_or_default();
        let duration = lead + timing.duration(duration);
        let pids: Vec<u32> = preludes.iter().map(std::process::Child::id).collect();
        if let Err(error) =
            paper_runtime::plasma::await_exits(&pids, duration.saturating_sub(PRESENTER_WARM_LEAD))
        {
            tracing::warn!(%error, "Plasma transition prelude wait failed");
        }
        let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
        command.env(
            paper_runtime::plasma::PRELUDES_ENV,
            pids.join(paper_runtime::plasma::LIST_SEPARATOR),
        );
    } else {
        for mut child in preludes {
            match child.wait() {
                Ok(status) if status.success() => {}
                Ok(status) => tracing::warn!(%status, "Plasma transition prelude exited early"),
                Err(error) => tracing::warn!(%error, "Plasma transition prelude did not finish"),
            }
        }
    }
    if route.presenter_rebases_stream(prefaced) {
        if !takes_over {
            for stream in streams {
                paper_runtime::plasma::begin_stream(stream.fd, PRESENTER_EPOCH)?;
            }
        }
        command.env("SKWD_PAPER_STREAM_EPOCH", PRESENTER_EPOCH.to_string());
    }
    if still {
        command.env("SKWD_PAPER_PLASMA_GPU_STREAM", "0");
    }
    command.env("SKWD_PAPER_PLASMA_FD", stream_fd_list(streams)).envs(gpu_env);
    let executable = command.get_program().to_string_lossy().into_owned();
    paper_log::flush();
    let error = command.exec();
    Err(error).with_context(|| format!("start Plasma presenter {executable}"))
}

fn plasma_command(
    backends: &BackendPaths,
    assignment: &Assignment,
    streams: &[PlasmaStream],
    write_header: bool,
) -> Result<StdCommand> {
    let source = &assignment.source;
    if streams.is_empty() {
        return Err(anyhow!("Plasma presenter needs a stream"));
    }
    let all_paused = streams.iter().all(|stream| stream.paused);
    let (executable, uses_vk) = match source.kind {
        SourceKind::Static => {
            (backends.still.require_headless("Plasma static image presentation")?, false)
        }
        SourceKind::Video => (backends.vk.require_headless("Plasma video presentation")?, true),
        SourceKind::WallpaperEngine => {
            (backends.vk.require_headless("Plasma Wallpaper Engine presentation")?, true)
        }
    };
    let mut command = StdCommand::new(executable);
    command.env(paper_control::BACKGROUND_ENV, serde_json::to_string(&assignment.background)?);
    match source.kind {
        SourceKind::Static => {
            command.arg("*").arg(&source.path);
            for stream in streams {
                command.arg("--frame-stream").arg(&stream.size);
                let connector = stream.connector.as_deref().unwrap_or(&stream.output);
                command.arg(STILL_STREAM_OUTPUT).arg(if connector.is_empty() {
                    ALL_STREAM_OUTPUTS
                } else {
                    connector
                });
                command
                    .arg(paper_control::stream::LOGICAL)
                    .arg(stream.logical.as_ref().unwrap_or(&stream.size));
                if stream.frame_fd >= 0 {
                    command.arg("--frame-fd").arg(stream.frame_fd.to_string());
                }
            }
            command.arg("--fill-mode").arg(assignment.fill_mode.as_str());
            if !write_header {
                command.arg("--stream-no-header");
            }
        }
        SourceKind::Video => {
            command.arg("--video-stream").arg(&source.path).args(start_args(assignment, true));
        }
        SourceKind::WallpaperEngine => match crate::we_source::resolve(&source.path)? {
            crate::we_source::WeTarget::Scene(path) => {
                command.arg("--video-stream").arg(&path).arg(SCENE_ARG);
                command.args(start_args(assignment, false));
                if let Some(properties) = scene_properties_arg(source) {
                    command.arg(paper_control::SCENE_PROPERTIES_ARG).arg(properties);
                }
            }
            crate::we_source::WeTarget::Video(path) => {
                command.arg("--video-stream").arg(path).args(start_args(assignment, true));
            }
        },
    }
    if uses_vk {
        let gpu_stream = std::env::var("SKWD_PAPER_PLASMA_GPU_STREAM").as_deref() != Ok("0");
        for stream in streams {
            command
                .arg("--stream-size")
                .arg(&stream.size)
                .arg("--stream-fps")
                .arg(stream.fps.clamp(1, 240).to_string());
            stream.place(&mut command);
            if gpu_stream {
                command.arg("--stream-fd").arg(stream.fd.to_string());
            }
            if !stream.output.is_empty() {
                command.arg("--stream-output").arg(&stream.output);
                if stream.paused && !all_paused {
                    command.arg("--stream-paused").arg(&stream.output);
                }
            }
        }
        command
            .arg("--fill-mode")
            .arg(assignment.fill_mode.as_str())
            .arg("--mute")
            .arg(assignment.mute.to_string())
            .arg("--volume")
            .arg(assignment.volume.min(100).to_string());
        if all_paused {
            command.arg("--paused");
        }
        if !write_header {
            command.arg("--stream-no-header");
        }
    }
    command.env(SPECTRUM_MODE_ENV, spectrum_mode(assignment));
    Ok(command)
}

fn shown_on(assignment: &Assignment, stream: &PlasmaStream) -> Option<Assignment> {
    let frame = assignment.transition.as_ref()?.shown.get(stream.connector.as_deref()?)?;
    let mut shown = assignment.clone();
    shown.transition.as_mut()?.start_from(frame, || None);
    Some(shown)
}

fn plasma_transition_command(
    backends: &BackendPaths,
    assignment: &Assignment,
    stream_size: &str,
    stream_fps: u32,
) -> Result<Option<StdCommand>> {
    let Some(transition) = assignment.transition.as_ref() else { return Ok(None) };
    let Some(from) = prelude_from(transition) else { return Ok(None) };
    let references = &transition.references;
    let from_reference = scene_reference(&from, references.from.as_deref());
    let referenced = [from_reference.is_some(), false];
    let from = from_reference.map_or_else(|| transition_media(&from), Ok)?;
    let (to, referenced) = match (&transition.drawing, &transition.analysis) {
        (Some(_), _) => (drawing_source(transition, assignment).display().to_string(), referenced),
        (None, Some(TransitionAnalysis { to_source: Some(source), .. })) => {
            (source.display().to_string(), referenced)
        }
        _ => match scene_reference(&assignment.source.path, references.to.as_deref()) {
            Some(reference) => (reference, [referenced[0], true]),
            None => (transition_source(&assignment.source)?, referenced),
        },
    };
    if from == to && !assignment.held_take() {
        return Ok(None);
    }
    let executable = backends.vk.require_headless("Plasma transition presentation")?;
    let mut command = StdCommand::new(executable);
    clear_policy_env(&mut command);
    command.env(paper_control::BACKGROUND_ENV, serde_json::to_string(&assignment.background)?);
    command.env_remove(paper_control::DRAWING_ENV).env_remove(paper_control::DRAWING_SOURCE_ENV);
    if let Some(drawing) = &transition.drawing {
        command
            .env(paper_control::DRAWING_ENV, serde_json::to_string(drawing)?)
            .env(paper_control::DRAWING_SOURCE_ENV, &to);
    }
    let timing = TakeTiming::for_snapshot(assignment.source.kind, Some(transition));
    analysis_env(&mut command, Some(transition), timing)?;
    transition_colours_env(&mut command, Some(transition))?;
    command
        .arg("--preview-stream")
        .arg(to)
        .arg("--transition-from")
        .arg(from)
        .arg(transitions::SHADER_ARG)
        .arg(transition.effect())
        .arg(transitions::DURATION_ARG)
        .arg(transition.duration_ms().to_string())
        .arg("--preview-size")
        .arg(stream_size)
        .arg("--preview-fps")
        .arg(transition.fps.unwrap_or(stream_fps).clamp(1, 1000).to_string())
        .arg("--fill-mode")
        .arg(assignment.fill_mode.as_str())
        .arg("--preview-once")
        .arg("--stream-no-header")
        .stdin(Stdio::null());
    if let Some(at_ms) = transition.not_before_ms {
        command.arg(transitions::NOT_BEFORE_ARG).arg(at_ms.to_string());
    }
    media_args(&mut command, assignment, transition, referenced);
    let looks = side_looks(assignment, transition);
    if !looks.is_empty() {
        command.arg(paper_control::transitions::LOOKS_ARG).arg(serde_json::to_string(&looks)?);
    }
    Ok(Some(command))
}

fn side_looks(
    assignment: &Assignment,
    transition: &paper_control::TransitionPolicy,
) -> paper_control::transitions::SideLooks {
    let scene = |path: &Path| {
        matches!(
            crate::we_source::resolve(&path.to_string_lossy()),
            Ok(crate::we_source::WeTarget::Scene(_))
        )
    };
    let canonical = |path: &Path| std::fs::canonicalize(path).ok();
    let from = transition.references.from_look.clone().filter(|look| {
        let shown = transition.from.as_deref().map(Path::new).and_then(canonical);
        scene(&look.scene)
            && shown
                .zip(canonical(&look.scene))
                .is_some_and(|(shown, item)| shown.starts_with(item))
    });
    let source = &assignment.source;
    let to = source
        .properties
        .as_ref()
        .filter(|properties| {
            source.kind == SourceKind::WallpaperEngine
                && !properties.is_empty()
                && scene(Path::new(&source.path))
        })
        .map(|properties| paper_control::transitions::SceneLook {
            scene: source.path.clone().into(),
            properties: properties.clone(),
        });
    paper_control::transitions::SideLooks { from, to }
}

fn scene_reference(path: &str, artifact: Option<&Path>) -> Option<String> {
    let artifact = artifact?;
    if !matches!(crate::we_source::resolve(path), Ok(crate::we_source::WeTarget::Scene(_))) {
        return None;
    }
    paper_control::TransitionReferences::reference(artifact)
        .inspect_err(|error| tracing::warn!(%error, "Plasma prelude keeps the scene preview"))
        .ok()
        .map(|reference| reference.display().to_string())
}

fn media_args(
    command: &mut StdCommand,
    assignment: &Assignment,
    transition: &paper_control::TransitionPolicy,
    [from_referenced, to_referenced]: [bool; 2],
) {
    let analysis = transition.analysis.as_ref();
    if (from_referenced || analysis.is_some_and(|analysis| analysis.from_source.is_some()))
        && let Some(from) = transition.from.as_deref().filter(|from| moving(from))
        && let Some(media) = shown_media(from)
    {
        command.arg(paper_control::transitions::FROM_MEDIA_ARG).arg(media);
    }
    let referenced = to_referenced
        || match &transition.drawing {
            Some(_) => transition.drawing_source.is_some(),
            None => analysis.is_some_and(|analysis| analysis.to_source.is_some()),
        };
    let source = &assignment.source;
    if source.kind == SourceKind::Static || !referenced {
        return;
    }
    let Some(media) = shown_media(&source.path) else { return };
    command.arg(paper_control::transitions::TO_MEDIA_ARG).arg(media);
    if let Some(properties) = scene_properties_arg(source) {
        command.arg(paper_control::SCENE_PROPERTIES_ARG).arg(properties);
    }
}

fn shown_media(path: &str) -> Option<PathBuf> {
    if !Path::new(path).is_dir() {
        return Some(path.into());
    }
    let resolved = crate::we_source::resolve(path)
        .inspect_err(|error| tracing::warn!(%error, "Plasma prelude media unavailable"));
    match resolved.ok()? {
        crate::we_source::WeTarget::Scene(media) | crate::we_source::WeTarget::Video(media) => {
            Some(media)
        }
    }
}

fn stills(assignment: &Assignment) -> [Option<&str>; 2] {
    let from = assignment.transition.as_ref().and_then(|transition| transition.from.as_deref());
    let to = &assignment.source;
    [from.filter(|from| !moving(from)), (to.kind == SourceKind::Static).then_some(to.path.as_str())]
}

fn moving(path: &str) -> bool {
    paper_control::is_video_path(path) || Path::new(path).is_dir()
}

fn analysis_env(
    command: &mut StdCommand,
    transition: Option<&paper_control::TransitionPolicy>,
    timing: TakeTiming,
) -> Result<()> {
    use paper_control::transitions::HANDOFF_EFFECT_ENV;

    command.env_remove(HANDOFF_EFFECT_ENV);
    if let Some(transition) = transition.filter(|_| timing != TakeTiming::Full) {
        command.env(HANDOFF_EFFECT_ENV, transition.effect());
    }
    command.env_remove(paper_control::ANALYSIS_ENV);
    if let Some(take) = transition.and_then(paper_control::TransitionPolicy::analysis_take) {
        command.env(paper_control::ANALYSIS_ENV, serde_json::to_string(&take)?);
    }
    Ok(())
}

fn transition_colours_env(
    command: &mut StdCommand,
    transition: Option<&paper_control::TransitionPolicy>,
) -> Result<()> {
    command.env_remove(paper_control::transitions::TRANSITION_COLOURS_ENV);
    if let Some(colours) = transition.and_then(|transition| transition.colours.as_ref()) {
        command.env(
            paper_control::transitions::TRANSITION_COLOURS_ENV,
            serde_json::to_string(colours)?,
        );
    }
    Ok(())
}

fn start_args(assignment: &Assignment, resumes: bool) -> Vec<String> {
    let drawn = assignment.transition.as_ref().and_then(|transition| transition.start_ms);
    let start = match (drawn, resumes) {
        (Some(start_ms), _) => paper_control::VideoStart::new(Some(start_ms), None),
        (None, true) => paper_control::VideoStart::new(assignment.start_ms, assignment.anchor_ms),
        (None, false) => None,
    };
    start
        .filter(|start| start.start_ms > 0 || start.anchor_ms.is_some())
        .map(paper_control::VideoStart::args)
        .unwrap_or_default()
}

fn refuses_span(assignment: &Assignment, streams: usize) -> bool {
    assignment.held_take()
        && assignment.fill_mode == FillMode::Span
        && (streams > 1 || assignment.outputs.len() > 1)
}

fn prelude_from(transition: &paper_control::TransitionPolicy) -> Option<String> {
    let from = transition.from.as_deref();
    let reference =
        transition.analysis.as_ref().and_then(|analysis| analysis.from_source.as_deref());
    let live = from.is_none_or(moving);
    match reference {
        Some(reference) if live => Some(reference.display().to_string()),
        _ => from.map(str::to_owned),
    }
}

fn transition_media(path: &str) -> Result<String> {
    if Path::new(path).is_dir() {
        return Ok(crate::we_source::transition_media(path)?.display().to_string());
    }
    Ok(path.to_string())
}

fn write_stream_header(size: &str) -> Result<()> {
    write_stream_header_to(&mut std::io::stdout().lock(), size)
}

fn parse_stream_size(size: &str) -> Result<(u32, u32)> {
    let (width, height) = size
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)))
        .ok_or_else(|| anyhow!("Plasma stream size must be WIDTHxHEIGHT"))?;
    Ok((width, height))
}

fn write_stream_header_to(output: &mut dyn Write, size: &str) -> Result<()> {
    let (width, height) = parse_stream_size(size)?;
    output.write_all(b"SKWP")?;
    output.write_all(&width.to_le_bytes())?;
    output.write_all(&height.to_le_bytes())?;
    output.flush()?;
    Ok(())
}

fn scene_properties_arg(source: &Source) -> Option<String> {
    let properties = source.properties.as_ref().filter(|map| !map.is_empty())?;
    serde_json::to_string(properties).ok()
}

const POLICY_ENV: [&str; 22] = [
    NAMESPACE_ENV,
    DYNAMIC_EFFECTS_ENV,
    BLUR_ENV,
    DIM_ENV,
    IDLE_SEC_ENV,
    TRANSITIONS_ENV,
    LOAD_TIMEOUT_ENV,
    SAND_QUALITY_ENV,
    SAND_SCOPE_ENV,
    SAND_PRIMARY_ENV,
    SAND_SHARP_ENV,
    SAND_FPS_ENV,
    TRANSITION_FPS_ENV,
    WE_FPS_ENV,
    WE_PARTICLES_ENV,
    WE_ASSETS_ENV,
    SCENE_MAX_ENV,
    SCENE_FX_ENV,
    SCENE_PASSES_ENV,
    SCENE_STRICT_ENV,
    SCENE_CLAMP_ENV,
    OUTPUT_FPS_ENV,
];

fn clear_policy_env(command: &mut StdCommand) {
    for key in POLICY_ENV {
        command.env_remove(key);
    }
}

pub(crate) fn transition_source(source: &Source) -> Result<String> {
    match source.kind {
        SourceKind::Static | SourceKind::Video => Ok(source.path.clone()),
        SourceKind::WallpaperEngine => {
            Ok(crate::we_source::transition_media(&source.path)?.display().to_string())
        }
    }
}

const DYNAMIC_EFFECTS_ENV: &str = "SKWD_PAPER_DYNAMIC_EFFECTS";
const BLUR_ENV: &str = "SKWD_PAPER_BLUR";
const DIM_ENV: &str = "SKWD_PAPER_DIM";
const IDLE_SEC_ENV: &str = "SKWD_PAPER_IDLE_SEC";
const TRANSITIONS_ENV: &str = "SKWD_PAPER_TRANSITIONS";
const LOAD_TIMEOUT_ENV: &str = "SKWD_PAPER_LOAD_TIMEOUT_MS";
const SAND_QUALITY_ENV: &str = "SKWD_PAPER_SAND_QUALITY";
const SAND_SCOPE_ENV: &str = "SKWD_PAPER_SAND_SCOPE";
const SAND_PRIMARY_ENV: &str = "SKWD_PAPER_SAND_PRIMARY";
const SAND_SHARP_ENV: &str = "SKWD_PAPER_SAND_SHARP";
const SAND_FPS_ENV: &str = "SKWD_PAPER_SAND_FPS";
const TRANSITION_FPS_ENV: &str = "SKWD_PAPER_TRANSITION_FPS";
const OUTPUT_FPS_ENV: &str = "SKWD_PAPER_OUTPUT_FPS";
const WE_FPS_ENV: &str = "SKWD_PAPER_WE_FPS";
const WE_PARTICLES_ENV: &str = "SKWD_PAPER_WE_DISABLE_PARTICLES";
const SCENE_MAX_ENV: &str = "SKWD_VK_SCENE_MAX";
const SCENE_FX_ENV: &str = "SKWD_VK_SCENE_FX";
const SCENE_PASSES_ENV: &str = "SKWD_VK_FX_PASSES";
const SCENE_STRICT_ENV: &str = "SKWD_VK_SCENE_STRICT";
const SCENE_CLAMP_ENV: &str = "SKWD_VK_SCENE_CLAMP";

fn apply_scene_policy(command: &mut StdCommand, scene: &ScenePolicy) {
    if let Some(fps) = scene.fps {
        command.env(WE_FPS_ENV, fps.to_string());
    }
    if let Some(disabled) = scene.disable_particles {
        command.env(WE_PARTICLES_ENV, if disabled { "1" } else { "0" });
    }
    scene_size_policy(command, scene);
    if let Some(chains) = scene.max_effect_chains {
        command.env(SCENE_FX_ENV, chains.to_string());
    }
    if let Some(passes) = scene.max_effect_passes {
        command.env(SCENE_PASSES_ENV, passes.to_string());
    }
    if let Some(strict) = scene.strict {
        command.env(SCENE_STRICT_ENV, if strict { "1" } else { "0" });
    }
    if let Some(clamp) = scene.clamp {
        let mode = match clamp {
            paper_control::SceneClamp::Clamp => "clamp",
            paper_control::SceneClamp::Border => "border",
            paper_control::SceneClamp::Repeat => "repeat",
        };
        command.env(SCENE_CLAMP_ENV, mode);
    }
}

fn scene_size_policy(command: &mut StdCommand, scene: &ScenePolicy) {
    if let Some(assets) = &scene.assets_dir {
        command.env(WE_ASSETS_ENV, assets);
    }
    if let Some(dimension) = scene.max_dimension {
        command.env(SCENE_MAX_ENV, dimension.to_string());
    }
}

fn apply_policy(command: &mut Command, policy: &RendererPolicy) {
    if let Some(timeout) = policy.load_timeout_ms {
        command.env(LOAD_TIMEOUT_ENV, timeout.to_string());
    }
    if let Some(surface) = &policy.surface {
        command.env("SKWD_VK_INPUT", "passthrough");
        command.env_remove("SKWD_VK_LAYER");
        command.env(NAMESPACE_ENV, &surface.namespace);
        command.env(DYNAMIC_EFFECTS_ENV, "1");
        command.env(BLUR_ENV, surface.blur.to_string());
        command.env(DIM_ENV, surface.dim.to_string());
        command.arg("--namespace").arg(&surface.namespace);
        command.arg("--blur").arg(surface.blur.to_string());
        command.arg("--dim").arg(surface.dim.to_string());
    }
    if let Some(seconds) = policy.idle_seconds {
        command.env(IDLE_SEC_ENV, seconds.to_string());
    }
    if let Some(enabled) = policy.transitions_enabled {
        command.env(TRANSITIONS_ENV, if enabled { "1" } else { "0" });
    }
    if let Some(fps) = policy.transition_fps {
        command.env(TRANSITION_FPS_ENV, fps.to_string());
    }
    if let Some(sand) = &policy.sand {
        if let Some(quality) = sand.quality {
            command.env(SAND_QUALITY_ENV, sand_quality(quality));
        }
        if let Some(scope) = sand.scope {
            command.env(SAND_SCOPE_ENV, sand_scope(scope));
        }
        if let Some(primary) = &sand.primary {
            command.env(SAND_PRIMARY_ENV, primary);
        }
        if let Some(sharp) = sand.sharp {
            command.env(SAND_SHARP_ENV, if sharp { "1" } else { "0" });
        }
        if let Some(fps) = sand.fps {
            command.env(SAND_FPS_ENV, fps.to_string());
        }
    }
    if let Some(scene) = &policy.scene {
        apply_scene_policy(command.as_std_mut(), scene);
    }
    if policy.software_decode == Some(true) {
        command.env(paper_control::DECODE_ENV, paper_control::SOFTWARE_DECODE);
    }
    if !policy.output_fps.is_empty() {
        let output_fps = policy
            .output_fps
            .iter()
            .map(|(output, fps)| format!("{output}={fps}"))
            .collect::<Vec<_>>()
            .join(";");
        command.env(OUTPUT_FPS_ENV, output_fps);
    }
}

impl BackendExecutable {
    fn require(&self, media: &str) -> Result<&Path> {
        self.require_with(media, false)
    }

    fn require_headless(&self, media: &str) -> Result<&Path> {
        self.require_with(media, true)
    }

    fn require_with(&self, media: &str, headless: bool) -> Result<&Path> {
        if !self.capability.executable_file {
            return Err(RendererUnavailable {
                message: format!(
                    "{media} media capability requires {}: {}",
                    self.capability.executable,
                    self.capability
                        .diagnostic
                        .as_deref()
                        .unwrap_or("renderer executable is unavailable")
                ),
            }
            .into());
        }
        if let Some(dependency) = self
            .capability
            .dependencies
            .iter()
            .find(|item| !item.available && (!headless || item.name != "wayland_connection"))
        {
            return Err(RendererUnavailable {
                message: format!(
                    "{media} media capability requires {} runtime dependency {}: {}",
                    self.capability.executable, dependency.name, dependency.detail
                ),
            }
            .into());
        }
        self.path.as_deref().ok_or_else(|| {
            RendererUnavailable {
                message: format!(
                    "{media} media capability requires {}, but its resolved path is unavailable",
                    self.capability.executable
                ),
            }
            .into()
        })
    }
}

fn discover_backend(
    env_key: &str,
    name: &'static str,
    source_kinds: &[SourceKind],
    dependencies: Vec<RuntimeDependencyStatus>,
) -> BackendExecutable {
    let configured = std::env::var_os(env_key).map(|path| (env_key.to_string(), path.into()));
    select_backend(name, source_kinds, configured, discovery_candidates(name), dependencies)
}

fn select_backend(
    name: &'static str,
    source_kinds: &[SourceKind],
    configured: Option<(String, PathBuf)>,
    candidates: Vec<(PathBuf, RendererDiscovery)>,
    dependencies: Vec<RuntimeDependencyStatus>,
) -> BackendExecutable {
    if let Some((key, path)) = configured {
        return inspect_backend(
            name,
            path,
            RendererDiscovery::Configured,
            source_kinds,
            dependencies,
            Some(&key),
        );
    }
    let mut invalid = None;
    for (path, discovery) in candidates {
        let backend =
            inspect_backend(name, path, discovery, source_kinds, dependencies.clone(), None);
        if backend.capability.executable_file {
            return backend;
        }
        if backend.capability.present && invalid.is_none() {
            invalid = Some(backend);
        }
    }
    invalid.unwrap_or_else(|| {
        unresolved_backend(
            name,
            source_kinds,
            format!("{name} was not found next to skwd-paper or on PATH"),
        )
        .with_dependencies(dependencies)
    })
}

fn discovery_candidates(name: &str) -> Vec<(PathBuf, RendererDiscovery)> {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        candidates.push((parent.join(name), RendererDiscovery::Sibling));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&path)
                .map(|directory| (directory.join(name), RendererDiscovery::Path)),
        );
    }
    candidates
}

#[cfg(test)]
fn injected_backend(
    name: &'static str,
    path: PathBuf,
    source_kinds: &[SourceKind],
) -> BackendExecutable {
    inspect_backend(name, path, RendererDiscovery::Injected, source_kinds, Vec::new(), None)
}

fn inspect_backend(
    name: &'static str,
    path: PathBuf,
    discovery: RendererDiscovery,
    source_kinds: &[SourceKind],
    dependencies: Vec<RuntimeDependencyStatus>,
    configured_by: Option<&str>,
) -> BackendExecutable {
    let metadata = path.metadata().ok();
    let present = metadata.is_some();
    let executable = metadata
        .as_ref()
        .is_some_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0);
    let diagnostic =
        (!executable).then(|| backend_diagnostic(name, &path, metadata.as_ref(), configured_by));
    let resolved = present.then(|| std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone()));
    let selected = resolved.clone().unwrap_or(path);
    BackendExecutable {
        path: Some(selected.clone()),
        capability: RendererCapability {
            executable: name.into(),
            source_kinds: source_kinds.to_vec(),
            path: Some(selected.display().to_string()),
            discovery,
            present,
            executable_file: executable,
            dependencies,
            diagnostic,
        },
    }
}

fn backend_diagnostic(
    name: &str,
    path: &Path,
    metadata: Option<&std::fs::Metadata>,
    configured_by: Option<&str>,
) -> String {
    let source = configured_by.map_or_else(String::new, |key| format!(" configured by {key}"));
    match metadata {
        None => format!("{name}{source} does not exist at {}", path.display()),
        Some(metadata) if !metadata.is_file() => {
            format!("{name}{source} is not a regular file at {}", path.display())
        }
        Some(_) => format!("{name}{source} is not executable at {}", path.display()),
    }
}

fn unresolved_backend(
    name: &'static str,
    source_kinds: &[SourceKind],
    diagnostic: String,
) -> BackendExecutable {
    BackendExecutable {
        path: None,
        capability: RendererCapability {
            executable: name.into(),
            source_kinds: source_kinds.to_vec(),
            path: None,
            discovery: RendererDiscovery::Unresolved,
            present: false,
            executable_file: false,
            dependencies: Vec::new(),
            diagnostic: Some(diagnostic),
        },
    }
}

impl BackendExecutable {
    fn with_dependencies(mut self, dependencies: Vec<RuntimeDependencyStatus>) -> Self {
        self.capability.dependencies = dependencies;
        self
    }
}

fn wayland_dependencies() -> Vec<RuntimeDependencyStatus> {
    vec![wayland_dependency(
        std::env::var_os("WAYLAND_SOCKET"),
        std::env::var_os("WAYLAND_DISPLAY"),
        std::env::var_os("XDG_RUNTIME_DIR"),
    )]
}

fn wayland_dependency(
    socket: Option<OsString>,
    display: Option<OsString>,
    runtime: Option<OsString>,
) -> RuntimeDependencyStatus {
    if let Some(socket) = socket {
        let value = socket.to_string_lossy();
        let available = value.parse::<i32>().is_ok_and(connected_wayland_fd);
        return RuntimeDependencyStatus {
            name: "wayland_connection".into(),
            available,
            detail: if available {
                format!("WAYLAND_SOCKET={value} is a connected Unix socket")
            } else {
                format!("WAYLAND_SOCKET={value} is not a connected Unix socket descriptor")
            },
        };
    }
    let Some(display) = display.filter(|value| !value.is_empty()) else {
        return RuntimeDependencyStatus {
            name: "wayland_connection".into(),
            available: false,
            detail: "WAYLAND_DISPLAY and WAYLAND_SOCKET are unset".into(),
        };
    };
    let display_path = PathBuf::from(&display);
    let resolved = if display_path.is_absolute() {
        Some(display_path)
    } else {
        runtime
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .map(|dir| dir.join(display_path))
    };
    let available = resolved
        .as_deref()
        .is_some_and(|path| std::os::unix::net::UnixStream::connect(path).is_ok());
    RuntimeDependencyStatus {
        name: "wayland_connection".into(),
        available,
        detail: match resolved {
            Some(path) if available => {
                format!("Wayland compositor is reachable at {}", path.display())
            }
            Some(path) => format!("Wayland compositor is not reachable at {}", path.display()),
            None => format!(
                "WAYLAND_DISPLAY={} is relative but XDG_RUNTIME_DIR is unset",
                display.to_string_lossy()
            ),
        },
    }
}

fn connected_wayland_fd(fd: i32) -> bool {
    if fd < 0 || unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1 {
        return false;
    }
    let mut address: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let connected = unsafe {
        libc::getpeername(fd, std::ptr::addr_of_mut!(address).cast::<libc::sockaddr>(), &mut length)
    };
    connected == 0 && i32::from(address.ss_family) == libc::AF_UNIX
}

fn vk_dependencies(mut dependencies: Vec<RuntimeDependencyStatus>) -> Vec<RuntimeDependencyStatus> {
    let handle = unsafe {
        libc::dlopen(c"libvulkan.so.1".as_ptr().cast(), libc::RTLD_LAZY | libc::RTLD_LOCAL)
    };
    let available = !handle.is_null();
    if available {
        unsafe {
            libc::dlclose(handle);
        }
    }
    dependencies.push(RuntimeDependencyStatus {
        name: "vulkan_loader".into(),
        available,
        detail: if available {
            "libvulkan.so.1 is loadable".into()
        } else {
            "libvulkan.so.1 is not loadable".into()
        },
    });
    dependencies
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait().ok().flatten().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

const fn layer(layer: Layer) -> &'static str {
    match layer {
        Layer::Background => "background",
        Layer::Bottom => "bottom",
        Layer::Top => "top",
        Layer::Overlay => "overlay",
    }
}

const fn sand_quality(quality: SandQuality) -> &'static str {
    match quality {
        SandQuality::Auto => "auto",
        SandQuality::Full => "full",
        SandQuality::Low => "low",
    }
}

const fn sand_scope(scope: SandScope) -> &'static str {
    match scope {
        SandScope::All => "all",
        SandScope::Primary => "primary",
    }
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;

pub(crate) fn drawing_source<'a>(
    transition: &'a paper_control::TransitionPolicy,
    logical: &'a Assignment,
) -> &'a Path {
    transition.drawing_source.as_deref().unwrap_or(Path::new(&logical.source.path))
}

pub(crate) fn overlay_transition(assignment: &Assignment) -> bool {
    let held = assignment.held_take();
    (assignment.source.kind == SourceKind::Static || held)
        && assignment
            .transition
            .as_ref()
            .and_then(|transition| transition.from.as_ref())
            .is_some_and(|from| held || *from != assignment.source.path)
}

pub(crate) fn plain_static_transition(assignment: &Assignment) -> bool {
    assignment.source.kind == SourceKind::Static
        && assignment.transition.as_ref().is_some_and(|transition| !transition.takes_photos())
        && overlay_transition(assignment)
}
