use super::Manager;
use crate::backend::Worker;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RESPAWN_LIMIT: usize = 3;
const RESPAWN_WINDOW: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Respawns {
    pub(super) socket: Option<PathBuf>,
    recent: BTreeMap<String, Vec<Instant>>,
}

impl Respawns {
    fn admit(&mut self, output: &str, now: Instant) -> bool {
        let recent = self.recent.entry(output.to_owned()).or_default();
        recent.retain(|at| now.duration_since(*at) < RESPAWN_WINDOW);
        if recent.len() >= RESPAWN_LIMIT {
            return false;
        }
        recent.push(now);
        true
    }
}

impl Manager {
    fn trim(&mut self, pid: u32) -> Option<&mut super::reveal::Trim> {
        self.reveals.iter_mut().find_map(|reveal| reveal.trimmed(pid))
    }

    pub(super) fn respawn(&mut self, crashed: &Worker) -> Option<Worker> {
        let socket = self.respawns.socket.clone()?;
        if !self.respawns.admit(&crashed.output, Instant::now()) {
            tracing::error!(
                output = %crashed.output,
                "paper worker crashed {RESPAWN_LIMIT} times in {}s, assignment dropped",
                RESPAWN_WINDOW.as_secs()
            );
            return None;
        }
        let generation = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        let calm = |assignment: &paper_control::Assignment| paper_control::Assignment {
            transition: None,
            ..assignment.clone()
        };
        let members: Vec<_> = crashed.members.iter().map(calm).collect();
        let wide = self.trim(crashed.pid()).map(|trim| trim.previous().clone());
        let (assignment, drawn, output) = wide.clone().unwrap_or_else(|| {
            (crashed.assignment.clone(), crashed.members.clone(), crashed.output.clone())
        });
        let drawn: Vec<_> = drawn.iter().map(calm).collect();
        let spawned = self.backend_paths().for_members(&drawn).spawn(
            calm(&assignment),
            output,
            &socket,
            generation,
            self.policy.as_ref(),
        );
        match spawned {
            Ok(mut worker) => {
                tracing::warn!(output = %crashed.output, pid = worker.pid(), "paper worker respawned");
                if wide.is_some() {
                    if let Some(trim) = self.trim(crashed.pid()) {
                        trim.follow(worker.pid());
                    }
                    worker.assignment = calm(&crashed.assignment);
                    worker.output.clone_from(&crashed.output);
                }
                worker.members = members;
                Some(worker)
            }
            Err(error) => {
                tracing::warn!(output = %crashed.output, error = %format!("{error:#}"), "paper worker respawn failed");
                None
            }
        }
    }
}
