use super::dmabuf_present::{StartupReadiness, run_shared_dmabuf_with};
use super::model::StartFade;
use super::readiness::signal_ready;
use crate::{ctl, shared, wayland};
use anyhow::{Context, Result, anyhow};
use paper_control::{FillMode, MultiVideoEntry, PaperCommand};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) fn parse_manifest(spec: &str) -> Vec<MultiVideoEntry> {
    serde_json::from_str::<Vec<MultiVideoEntry>>(spec)
        .unwrap_or_default()
        .into_iter()
        .map(MultiVideoEntry::normalized)
        .filter(|entry| !entry.output.is_empty() && !entry.video.is_empty())
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct Group {
    video: String,
    outputs: Vec<String>,
    transition_from: Option<String>,
    mute: bool,
    volume: u32,
    with_audio: bool,
}

fn group_entries(entries: &[MultiVideoEntry], mode: FillMode) -> Vec<Group> {
    let mut entries = entries.to_vec();
    entries.sort_by(|lhs, rhs| lhs.output.cmp(&rhs.output));

    let mut audio = BTreeMap::<String, (bool, u32)>::new();
    for entry in &entries {
        let state = audio.entry(entry.video.clone()).or_insert((true, entry.volume));
        if !entry.mute && state.0 {
            *state = (false, entry.volume);
        }
    }

    let mut groups = Vec::<Group>::new();
    for entry in entries.iter().cloned() {
        let transition_from = entry.transition_from.filter(|from| from != &entry.video);
        let mixed = mode == FillMode::Span
            && entries.iter().filter(|candidate| candidate.video == entry.video).any(|candidate| {
                candidate.transition_from.as_deref().filter(|from| *from != candidate.video)
                    != transition_from.as_deref()
            });
        let transition_from = transition_from.filter(|_| !mixed);
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.video == entry.video && group.transition_from == transition_from)
        {
            group.outputs.push(entry.output);
            continue;
        }
        let (mute, volume) = audio[&entry.video];
        groups.push(Group {
            video: entry.video,
            outputs: vec![entry.output],
            transition_from,
            mute,
            volume,
            with_audio: false,
        });
    }
    let mut audio_owners = HashSet::new();
    for group in &mut groups {
        group.with_audio = audio_owners.insert(group.video.clone());
    }
    groups
}

fn routed_to(outputs: &[String], command: &PaperCommand) -> bool {
    if let Some(snapshot) = &command.snapshot {
        return outputs.contains(&snapshot.output);
    }
    if matches!(
        paper_control::classify_command(command.clone()),
        paper_control::CommandClass::RetainOutputs(_)
    ) {
        return true;
    }
    command
        .outputs
        .as_ref()
        .is_none_or(|wanted| wanted.iter().any(|name| outputs.iter().any(|output| output == name)))
}

#[derive(Default)]
struct Blanks(AtomicUsize);

impl Blanks {
    fn requested(&self, groups: usize) {
        self.0.store(groups, Ordering::SeqCst);
    }

    fn answered(&self) -> bool {
        self.0.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1)) == Ok(1)
    }
}

fn group_ctl(
    group: &Group,
    rx: std::sync::mpsc::Receiver<PaperCommand>,
    wake: Option<paper_runtime::wake::Pipe>,
    audio: &Arc<ctl::AudioGroups>,
    index: usize,
) -> ctl::Ctl {
    let mut ctl =
        ctl::Ctl::from_channel(rx, wake, &group.video, group.mute, group.volume, group.with_audio);
    ctl.attach_audio_group(Arc::clone(audio), index);
    ctl
}

fn audio_groups(groups: &[Group]) -> Arc<ctl::AudioGroups> {
    Arc::new(ctl::AudioGroups::new(
        groups
            .iter()
            .map(|group| (group.outputs.clone(), group.video.clone(), group.with_audio))
            .collect(),
    ))
}

#[derive(Clone, Copy)]
pub(super) struct Fade<'a> {
    pub(super) shader: Option<&'a str>,
    pub(super) duration_ms: u64,
    pub(super) held: bool,
    pub(super) not_before_ms: Option<u64>,
}

pub(super) fn run_multi(
    entries: &[MultiVideoEntry],
    layer: Option<&str>,
    idle_secs: u32,
    fade: Fade<'_>,
) -> Result<()> {
    for entry in entries {
        if let Some(start) = entry.start_ms {
            crate::decode::start_at(
                &entry.video,
                Duration::from_millis(start),
                entry.anchor_ms,
                fade.not_before_ms,
            );
        }
    }
    let sd = Arc::new(shared::create(std::ptr::null_mut()).context("shared device")?);
    let groups = group_entries(entries, crate::fill::fill_mode());
    let audio = audio_groups(&groups);
    tracing::info!(
        outputs = entries.len(),
        groups = groups.len(),
        "skwd-wall-vk: consolidated video VkDevice up"
    );

    let mut fanout = Vec::new();
    let mut ctls: Vec<ctl::Ctl> = Vec::new();
    let with_stdin = ctl::stdin_enabled();
    let blanks = Arc::new(Blanks::default());
    let relay = Arc::clone(&blanks);
    for (index, group) in groups.iter().enumerate() {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake_pipe = if with_stdin { paper_runtime::wake::make_pipe() } else { None };
        let wake_owner = wake_pipe.clone();
        fanout.push((group.outputs.clone(), tx, wake_pipe));
        ctls.push(group_ctl(group, rx, wake_owner, &audio, index));
    }
    if with_stdin {
        paper_control::spawn_stdin_line_reader("skwd-wall-vk", paper_log::flush, move |line| {
            match serde_json::from_str::<PaperCommand>(line) {
                Ok(cmd) => {
                    if let paper_control::CommandClass::RetainOutputs(outputs) =
                        paper_control::classify_command(cmd.clone())
                    {
                        wayland::Target::retain_reexec_outputs(&outputs);
                    }
                    if cmd.blank == Some(true) {
                        relay.requested(fanout.len());
                    }
                    for (outputs, tx, wake_pipe) in &fanout {
                        if !routed_to(outputs, &cmd) {
                            continue;
                        }
                        if tx.send(cmd.clone()).is_ok()
                            && let Some(wake) = wake_pipe
                        {
                            wake.poke();
                        }
                    }
                }
                Err(err) => tracing::info!("skwd-wall-vk: bad command ({err}): {line}"),
            }
        });
    }

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
    let mut handles = Vec::new();
    for (group, group_ctl) in groups.into_iter().zip(ctls) {
        let sd = Arc::clone(&sd);
        let ready = ready_tx.clone();
        let layer = layer.map(String::from);
        let shader = fade.shader.map(String::from);
        let Fade { duration_ms, held, not_before_ms, .. } = fade;
        handles.push(std::thread::spawn(move || -> Result<()> {
            let spec = group.outputs.join(",");
            let mut target =
                wayland::setup(&spec, layer.as_deref()).context("multi wayland setup")?;
            target.set_content_type(
                wayland_protocols::wp::content_type::v1::client::wp_content_type_v1::Type::Video,
            );
            for surf in &target.app.surfaces {
                tracing::info!(
                    w = surf.width,
                    h = surf.height,
                    output = %surf.name,
                    video = %group.video,
                    "vk consolidated surface"
                );
            }
            if idle_secs > 0 {
                target.arm_idle(idle_secs);
            }
            let start_fade = group.transition_from.map(|from| StartFade {
                from,
                shader,
                duration_ms,
                overlay: false,
                held,
                reports_end: false,
                not_before_ms,
                from_still: None,
                to_still: None,
            });
            let result = run_shared_dmabuf_with(
                &mut target,
                &group.video,
                group.mute,
                group.volume,
                start_fade,
                &sd,
                Some(group_ctl),
                &move || {
                    let _ = ready.send(());
                },
                StartupReadiness::Committed,
            );
            if let Err(err) = &result {
                tracing::error!("skwd-wall-vk: consolidated group [{spec}] failed: {err:#}");
            }
            result
        }));
    }
    drop(ready_tx);

    let total = handles.len();
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut up = 0usize;
    while up < total {
        let left = deadline.saturating_duration_since(Instant::now());
        match ready_rx.recv_timeout(left) {
            Ok(()) => up += 1,
            Err(_) => break,
        }
    }
    if up == total {
        tracing::info!("skwd-wall-vk: consolidated video ready ({up}/{total} groups)");
        signal_ready();
    } else {
        tracing::error!("skwd-wall-vk: consolidated video incomplete ({up}/{total} groups)");
    }
    std::thread::spawn(move || {
        for () in ready_rx {
            if blanks.answered() {
                signal_ready();
            }
        }
    });

    let mut first_err: Option<anyhow::Error> = None;
    for handle in handles {
        match handle.join() {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                first_err.get_or_insert(err);
            }
            Err(_) => {
                first_err.get_or_insert(anyhow!("multi group thread panicked"));
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
