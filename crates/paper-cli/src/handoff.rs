use super::{ALL_OUTPUT, Manager, TransitionRefused, freeze_parent, one_named, wait_snapshots};
use crate::backend::{Worker, transition_source};
use anyhow::{Context, Result};
use paper_control::{Assignment, FillMode, PaperCommand, SourceKind, TransitionPolicy};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

const DIRECTORY_PREFIX: &str = "handoff-";
const ERROR_EXTENSION: &str = "ppm.error";
const NAMED_OUTPUTS: &str = "a held transition handoff requires matching named outputs";

pub(super) struct Handoff {
    pub(super) directory: Arc<tempfile::TempDir>,
    controls: Vec<(File, bool)>,
}

impl Handoff {
    pub(super) fn disarm(&mut self) {
        self.controls.clear();
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        for (control, paused) in &mut self.controls {
            let _ = control.write_all(PaperCommand::pause(*paused).line().as_bytes());
        }
    }
}

impl Manager {
    pub(super) async fn capture_overlays(
        &mut self,
        assignments: &mut [(Assignment, String)],
    ) -> Result<Option<Handoff>> {
        let mut sources = BTreeMap::new();
        for (assignment, _) in assignments.iter_mut() {
            adopt_shown(assignment, &self.workers);
        }
        let touched: BTreeSet<&String> =
            assignments.iter().flat_map(|(assignment, _)| &assignment.outputs).collect();
        let kept: Vec<bool> = self
            .workers
            .iter()
            .map(|worker| {
                worker.narrows()
                    && worker
                        .assignment
                        .outputs
                        .iter()
                        .any(|output| output != ALL_OUTPUT && !touched.contains(output))
            })
            .collect();
        for (position, (assignment, _)) in assignments.iter().enumerate() {
            if assignment.transition.is_none() || shown_frame(assignment).is_some() {
                continue;
            }
            if let Some(index) = running_take(assignment, &self.overlays)? {
                sources.insert(position, (true, index));
                continue;
            }
            let held = assignment.held_take() || analysed_media(assignment, &self.workers);
            let live = self
                .workers
                .iter()
                .enumerate()
                .filter(|(_, worker)| {
                    (worker.freeze_capable() || held) && overlaps(assignment, worker)
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            if held && live.len() > 1 {
                return Err(TransitionRefused(NAMED_OUTPUTS).into());
            }
            if !held && !frame_fits(assignment, &self.workers, &live) {
                continue;
            }
            if let Some(&index) = live.first() {
                sources.insert(position, (false, index));
            }
        }
        if sources.is_empty() {
            return Ok(None);
        }
        let parent = self.freeze_parent.clone().map_or_else(freeze_parent, Ok)?;
        let directory =
            Arc::new(tempfile::Builder::new().prefix(DIRECTORY_PREFIX).tempdir_in(parent)?);
        let mut handoff = Handoff { directory, controls: Vec::new() };
        let mut paths = BTreeMap::new();
        for (&position, &(overlay, index)) in &sources {
            let workers = if overlay { &mut self.overlays } else { &mut self.workers };
            let worker = &mut workers[index];
            let paused =
                self.paused || self.playback_pause.effective(worker) || worker.take_hold.is_some();
            if worker.dynamic() {
                handoff.controls.push((worker.control_file()?, paused));
            }
            let path = handoff.directory.path().join(format!("{}-{position}.ppm", worker.pid()));
            let output = assignments[position].0.outputs.first().map_or(ALL_OUTPUT, String::as_str);
            let photographed = assignments[position]
                .0
                .transition
                .as_ref()
                .is_some_and(TransitionPolicy::takes_photos);
            let leaves_span = worker.assignment.fill_mode == FillMode::Span
                && assignments[position].0.fill_mode != FillMode::Span;
            let shared_view = leaves_span
                || (!same_outputs(&assignments[position].0, worker)
                    && assignments[position].0.outputs != [ALL_OUTPUT]);
            let capture = if photographed || shared_view {
                worker.snapshot(&path, output, overlay || !kept[index]).await
            } else {
                worker.send(&PaperCommand::freeze(&path.display().to_string())).await
            }
            .context("capture take handoff");
            let capture = match capture {
                Ok(()) => wait_snapshots(workers, &[index], std::slice::from_ref(&path)).await,
                Err(error) => Err(error),
            };
            if let Err(error) = capture {
                let error_path = path.with_extension(ERROR_EXTENSION);
                if !path.exists()
                    && !error_path.exists()
                    && workers[index].exited()?.is_some_and(|status| status.success())
                {
                    continue;
                }
                return Err(error);
            }
            paths.insert(position, path);
        }
        for (position, path) in &paths {
            let (overlay, index) = sources[position];
            let worker = if overlay { &self.overlays[index] } else { &self.workers[index] };
            let transition = assignments[*position].0.transition.as_mut().unwrap();
            transition.start_from(path, || shown_source(worker));
        }
        if paths.is_empty() {
            return Ok(None);
        }
        Ok(Some(handoff))
    }
}

fn shown_frame(assignment: &Assignment) -> Option<&PathBuf> {
    let [output] = assignment.outputs.as_slice() else { return None };
    assignment.transition.as_ref()?.shown.get(output)
}

fn adopt_shown(assignment: &mut Assignment, workers: &[Worker]) {
    let Some(frame) = shown_frame(assignment).cloned() else { return };
    let outgoing = workers.iter().find(|worker| overlaps(assignment, worker));
    if let Some(transition) = &mut assignment.transition {
        transition.start_from(&frame, || outgoing.and_then(shown_source));
    }
}

fn running_take(assignment: &Assignment, overlays: &[Worker]) -> Result<Option<usize>> {
    let running = overlays
        .iter()
        .enumerate()
        .filter(|(_, worker)| {
            worker.assignment.transition.as_ref().is_some_and(TransitionPolicy::takes_photos)
                && overlaps(assignment, worker)
        })
        .collect::<Vec<_>>();
    let needs_photo = one_named(assignment)
        || assignment.transition.as_ref().is_some_and(TransitionPolicy::takes_photos);
    match running.as_slice() {
        [] => Ok(None),
        [(index, worker)]
            if one_named(&worker.assignment) && worker.assignment.outputs == assignment.outputs =>
        {
            Ok(Some(*index))
        }
        takes if needs_photo && takes.iter().any(|(_, worker)| worker.assignment.held_take()) => {
            Err(TransitionRefused(NAMED_OUTPUTS).into())
        }
        _ => Ok(None),
    }
}

fn analysed_media(assignment: &Assignment, workers: &[Worker]) -> bool {
    assignment.transition.as_ref().is_some_and(|transition| transition.analysis.is_some())
        && workers.iter().any(|worker| worker.freeze_capable() && overlaps(assignment, worker))
}

fn shown_source(worker: &Worker) -> Option<PathBuf> {
    let running = worker.assignment.transition.as_ref();
    if let Some(reference) = running
        .and_then(|running| running.analysis.as_ref())
        .and_then(|running| running.to_source.clone())
    {
        return Some(reference);
    }
    (worker.assignment.source.kind == SourceKind::Static)
        .then(|| transition_source(&worker.assignment.source).ok().map(Into::into))
        .flatten()
}

fn frame_fits(assignment: &Assignment, workers: &[Worker], live: &[usize]) -> bool {
    let Some(first) = live.first().map(|&index| &workers[index]) else { return false };
    if assignment.fill_mode == FillMode::Span {
        return live.len() == 1
            && first.assignment.fill_mode == FillMode::Span
            && same_outputs(assignment, first);
    }
    live.len() == 1
        || workers
            .iter()
            .filter(|worker| overlaps(assignment, worker))
            .all(|worker| worker.assignment.source.path == first.assignment.source.path)
}

fn same_outputs(assignment: &Assignment, worker: &Worker) -> bool {
    let requested = assignment.outputs.iter().collect::<BTreeSet<_>>();
    requested == worker.assignment.outputs.iter().collect()
}

fn overlaps(assignment: &Assignment, worker: &Worker) -> bool {
    assignment.outputs.iter().any(|output| output == ALL_OUTPUT)
        || worker
            .assignment
            .outputs
            .iter()
            .any(|output| output == ALL_OUTPUT || assignment.outputs.contains(output))
}
