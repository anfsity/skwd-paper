use super::{ApplyTransaction, Manager};
use crate::backend::{Worker, overlay_transition};
use paper_control::{
    BLANK_BUDGET, PaperCommand, REVEAL_FLOOR, RendererPolicy, STILL_DECODE_BUDGET,
    SurfaceOverridesRequest, transitions,
};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Overlays,
    Stills,
    Blanking,
}

pub(super) struct Previous {
    pub(super) policy: Option<RendererPolicy>,
    pub(super) surface_overrides: SurfaceOverridesRequest,
}

pub(super) struct Trim {
    pid: u32,
    dropped: Vec<String>,
    previous: (paper_control::Assignment, Vec<paper_control::Assignment>, String),
}

impl Trim {
    pub(super) fn narrow(worker: &mut Worker, dropped: Vec<String>) -> Self {
        let previous = (worker.assignment.clone(), worker.members.clone(), worker.output.clone());
        let kept: Vec<String> = worker
            .assignment
            .outputs
            .iter()
            .filter(|output| !dropped.contains(output))
            .cloned()
            .collect();
        worker.narrow(&kept, kept.join(super::OUTPUT_SEPARATOR));
        Self { pid: worker.pid(), dropped, previous }
    }

    pub(super) fn previous(
        &self,
    ) -> &(paper_control::Assignment, Vec<paper_control::Assignment>, String) {
        &self.previous
    }

    pub(super) fn follow(&mut self, pid: u32) {
        self.pid = pid;
    }
}

pub(super) struct Reveal {
    generation: u64,
    stage: Stage,
    pending: BTreeSet<u32>,
    hidden: BTreeSet<u32>,
    budget: Duration,
    deadline: Instant,
    blank_started: Instant,
    failed: bool,
    previous: Previous,
    superseded: Vec<Reveal>,
    pub(super) retired: Vec<Worker>,
    pub(super) replaced: Vec<Worker>,
    pub(super) trims: Vec<Trim>,
}

impl Reveal {
    pub(super) fn new(transaction: &ApplyTransaction, previous: Previous) -> Self {
        let longest = transaction
            .overlays
            .iter()
            .filter_map(|overlay| overlay.assignment.transition.as_ref())
            .map(|transition| {
                Duration::from_millis(transition.duration_ms())
                    + transitions::lead(transition.not_before_ms).unwrap_or_default()
            })
            .max()
            .unwrap_or_default();
        let hidden: Vec<&Worker> = transaction
            .candidates
            .iter()
            .filter(|worker| overlay_transition(&worker.assignment))
            .collect();
        Self {
            generation: transaction.generation,
            stage: Stage::Overlays,
            pending: transaction.overlays.iter().map(Worker::pid).collect(),
            hidden: hidden.iter().copied().map(Worker::pid).collect(),
            budget: hidden
                .iter()
                .copied()
                .map(Worker::reveal_budget)
                .fold(REVEAL_FLOOR, Duration::max),
            deadline: Instant::now() + longest + STILL_DECODE_BUDGET,
            blank_started: Instant::now(),
            failed: false,
            previous,
            superseded: Vec::new(),
            retired: Vec::new(),
            replaced: Vec::new(),
            trims: Vec::new(),
        }
    }

    pub(super) fn trimmed(&mut self, pid: u32) -> Option<&mut Trim> {
        if let Some(trim) = self.trims.iter_mut().find(|trim| trim.pid == pid) {
            return Some(trim);
        }
        self.superseded.iter_mut().find_map(|nested| nested.trimmed(pid))
    }

    pub(super) fn hides(&self, pid: u32) -> bool {
        self.hidden.contains(&pid)
    }

    fn waits(&self) -> bool {
        !self.pending.is_empty() || !self.hidden.is_empty()
    }

    fn retirees(&mut self) -> Vec<&mut Worker> {
        let mut workers: Vec<&mut Worker> =
            self.retired.iter_mut().chain(&mut self.replaced).collect();
        for nested in &mut self.superseded {
            workers.extend(nested.retirees());
        }
        workers
    }

    pub(super) fn into_retirees(self) -> Vec<Worker> {
        self.into_parts().0
    }

    fn into_parts(self) -> (Vec<Worker>, Vec<Trim>) {
        let (mut workers, mut trims) = (self.retired, self.trims);
        workers.extend(self.replaced);
        for nested in self.superseded {
            let (retired, trimmed) = nested.into_parts();
            workers.extend(retired);
            trims.extend(trimmed);
        }
        (workers, trims)
    }
}

impl Manager {
    pub(super) async fn retire(&mut self, mut reveal: Reveal, mut retired: Vec<Worker>) {
        for mut pending in std::mem::take(&mut self.reveals) {
            if retired.iter().any(|worker| pending.hidden.contains(&worker.pid())) {
                self.fade(std::mem::take(&mut pending.replaced)).await;
                reveal.superseded.push(pending);
            } else {
                self.reveals.push(pending);
            }
        }
        if !reveal.waits() {
            let (earlier, trims) = reveal.into_parts();
            retired.extend(earlier);
            for worker in retired {
                worker.stop().await;
            }
            self.drop_surfaces(trims).await;
            return;
        }
        for worker in
            retired.iter_mut().chain(&mut reveal.replaced).filter(|worker| worker.dynamic())
        {
            if let Err(error) = worker.send(&PaperCommand::pause(true)).await {
                tracing::warn!(pid = worker.pid(), error = %format!("{error:#}"), "reveal: retiring worker kept playing");
            }
        }
        reveal.retired = retired;
        self.reveals.push(reveal);
        self.settle().await;
    }

    async fn fade(&mut self, overlays: Vec<Worker>) {
        let until = Instant::now() + BLANK_BUDGET;
        for mut overlay in overlays {
            if overlay.blank().await.is_ok() {
                self.fading.push((overlay, until));
            } else {
                overlay.stop().await;
            }
        }
    }

    pub(crate) fn reveal_deadline(&self) -> Option<Instant> {
        let fading = self.fading.iter().map(|(_, until)| *until);
        self.reveals.iter().map(|reveal| reveal.deadline).chain(fading).min()
    }

    pub(crate) fn note_ready(&mut self, ready: &paper_control::RendererReady) {
        for reveal in &mut self.reveals {
            reveal.pending.remove(&ready.pid);
        }
        for (_, until) in self.fading.iter_mut().filter(|(worker, _)| worker.pid() == ready.pid) {
            *until = Instant::now();
        }
    }

    pub(crate) fn note_failed(&mut self, pid: u32) {
        for reveal in &mut self.reveals {
            reveal.failed |= reveal.stage == Stage::Stills && reveal.pending.contains(&pid);
        }
    }

    pub(super) async fn abandon(&mut self, stopped: &BTreeSet<u32>) {
        for reveal in std::mem::take(&mut self.reveals) {
            if reveal.hidden.is_subset(stopped) {
                self.finish(reveal).await;
            } else {
                self.reveals.push(reveal);
            }
        }
    }

    pub(crate) async fn settle(&mut self) {
        let now = Instant::now();
        let (faded, fading): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.fading).into_iter().partition(|(_, until)| *until <= now);
        self.fading = fading;
        for (worker, _) in faded {
            worker.stop().await;
        }
        for reveal in std::mem::take(&mut self.reveals) {
            if let Some(reveal) = self.advance(reveal).await {
                self.reveals.push(reveal);
            }
        }
    }

    async fn advance(&mut self, mut reveal: Reveal) -> Option<Reveal> {
        loop {
            let expired = Instant::now() >= reveal.deadline;
            match reveal.stage {
                Stage::Overlays => {
                    reveal
                        .pending
                        .retain(|pid| self.overlays.iter().any(|overlay| overlay.pid() == *pid));
                    if !reveal.pending.is_empty() && !expired {
                        return Some(reveal);
                    }
                    reveal.pending.clear();
                    for worker in &mut self.workers {
                        if !reveal.hidden.contains(&worker.pid()) {
                            continue;
                        }
                        match worker.reveal().await {
                            Ok(()) => {
                                reveal.pending.insert(worker.pid());
                            }
                            Err(error) => {
                                tracing::warn!(pid = worker.pid(), error = %format!("{error:#}"), "reveal: worker did not take the reveal");
                                reveal.failed = true;
                            }
                        }
                    }
                    reveal.stage = Stage::Stills;
                    reveal.deadline = Instant::now() + reveal.budget;
                }
                Stage::Stills => {
                    let gone = reveal
                        .hidden
                        .iter()
                        .any(|pid| self.workers.iter().all(|worker| worker.pid() != *pid));
                    if reveal.failed || gone || (expired && !reveal.pending.is_empty()) {
                        self.restore(reveal).await;
                        return None;
                    }
                    if !reveal.pending.is_empty() {
                        return Some(reveal);
                    }
                    let mut blanked = BTreeSet::new();
                    for worker in reveal.retirees() {
                        if worker.blank().await.is_ok() {
                            blanked.insert(worker.pid());
                        }
                    }
                    reveal.pending = blanked;
                    reveal.stage = Stage::Blanking;
                    reveal.blank_started = Instant::now();
                    reveal.deadline = reveal.blank_started + BLANK_BUDGET;
                }
                Stage::Blanking => {
                    if !reveal.pending.is_empty() && !expired {
                        return Some(reveal);
                    }
                    if reveal.pending.is_empty() {
                        tracing::info!(
                            ms = reveal.blank_started.elapsed().as_millis(),
                            "reveal: retiring renderers blanked"
                        );
                    } else {
                        tracing::info!(
                            unanswered = reveal.pending.len(),
                            "reveal: blank budget passed"
                        );
                    }
                    self.finish(reveal).await;
                    return None;
                }
            }
        }
    }

    async fn finish(&mut self, reveal: Reveal) {
        let generation = reveal.generation;
        let (finished, overlays) = std::mem::take(&mut self.overlays)
            .into_iter()
            .partition(|overlay| overlay.generation == generation);
        self.overlays = overlays;
        let (retired, trims) = reveal.into_parts();
        for worker in finished.into_iter().chain(retired) {
            worker.stop().await;
        }
        self.drop_surfaces(trims).await;
        if let Err(error) = self.refresh() {
            tracing::warn!(error = %format!("{error:#}"), "reveal: refresh after handoff failed");
        }
    }

    pub(super) async fn drop_surfaces(&mut self, trims: Vec<Trim>) {
        for trim in trims {
            let Some(worker) = self.workers.iter_mut().find(|worker| worker.pid() == trim.pid)
            else {
                continue;
            };
            if let Err(error) = worker.drop_surfaces(&trim.dropped).await {
                tracing::warn!(pid = trim.pid, error = %format!("{error:#}"), "reveal: worker kept its retired outputs");
            }
        }
    }

    async fn restore(&mut self, reveal: Reveal) {
        tracing::warn!(
            generation = reveal.generation,
            "reveal: still failed, restoring the previous composition"
        );
        let generation = reveal.generation;
        let (failed, workers): (Vec<Worker>, Vec<Worker>) = std::mem::take(&mut self.workers)
            .into_iter()
            .partition(|worker| worker.generation == generation);
        let (overlays, kept): (Vec<Worker>, Vec<Worker>) = std::mem::take(&mut self.overlays)
            .into_iter()
            .partition(|overlay| overlay.generation == generation);
        self.workers = workers;
        self.overlays = kept;
        for mut worker in reveal.retired {
            if worker.dynamic() {
                let paused = self.paused || self.playback_pause.effective(&worker);
                if let Err(error) = worker.send(&PaperCommand::pause(paused)).await {
                    tracing::warn!(pid = worker.pid(), error = %format!("{error:#}"), "reveal: restored worker kept its pause");
                }
            }
            self.workers.push(worker);
        }
        for trim in reveal.trims {
            if let Some(worker) = self.workers.iter_mut().find(|worker| worker.pid() == trim.pid) {
                (worker.assignment, worker.members, worker.output) = trim.previous;
            }
        }
        self.reveals.extend(reveal.superseded);
        self.policy = reveal.previous.policy;
        self.surface_overrides = reveal.previous.surface_overrides;
        for worker in failed.into_iter().chain(overlays).chain(reveal.replaced) {
            if reveal.hidden.contains(&worker.pid()) {
                worker.kill().await;
            } else {
                worker.stop().await;
            }
        }
        self.reconnect_mirrors().await;
    }
}
