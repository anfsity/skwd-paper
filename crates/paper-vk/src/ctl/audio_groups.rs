use paper_audio::{AudioClock, Start};
use paper_runtime::wake::Pipe;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub(super) struct Group {
    outputs: Vec<String>,
    source: Option<String>,
    start: Start,
    owner: bool,
    active: bool,
    heard: Option<Arc<AudioClock>>,
    wake: Option<Pipe>,
}

pub struct AudioGroups {
    groups: Mutex<Vec<Group>>,
    revision: AtomicU64,
}

fn start(path: &str) -> Start {
    let planned = crate::decode::planned(path);
    Start { anchor: planned.anchor.or(Some(Instant::now())), ..planned }
}

impl AudioGroups {
    pub fn new(groups: Vec<(Vec<String>, String, bool)>) -> Self {
        let mut starts = HashMap::new();
        let groups = groups
            .into_iter()
            .map(|(outputs, source, owner)| {
                let start = *starts.entry(source.clone()).or_insert_with(|| start(&source));
                Group {
                    outputs,
                    source: Some(source),
                    start,
                    owner,
                    active: true,
                    heard: None,
                    wake: None,
                }
            })
            .collect();
        Self { groups: Mutex::new(groups), revision: AtomicU64::new(0) }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn set_wake(&self, index: usize, wake: Option<Pipe>) {
        self.groups.lock().expect("audio groups lock")[index].wake = wake;
    }

    pub fn owner_source(&self, index: usize) -> Option<(String, Start)> {
        let groups = self.groups.lock().expect("audio groups lock");
        let group = &groups[index];
        group
            .owner
            .then_some(group.source.as_ref())
            .flatten()
            .map(|source| (source.clone(), group.start))
    }

    pub fn is_owner(&self, index: usize) -> bool {
        self.groups.lock().expect("audio groups lock")[index].owner
    }

    pub fn heard(&self, index: usize) -> Option<Arc<AudioClock>> {
        self.groups.lock().expect("audio groups lock")[index].heard.clone()
    }

    pub fn publish(&self, index: usize, heard: Option<Arc<AudioClock>>) {
        let mut groups = self.groups.lock().expect("audio groups lock");
        Self::share_heard(&mut groups, index, heard.as_ref());
    }

    pub fn source(&self, index: usize) -> Option<String> {
        self.groups.lock().expect("audio groups lock")[index].source.clone()
    }

    pub fn swap(
        &self,
        index: usize,
        source: Option<&str>,
        current: Option<Start>,
    ) -> Option<Start> {
        let mut groups = self.groups.lock().expect("audio groups lock");
        Self::sync_owner_start(&mut groups, index, current);
        let next_start = source.map(|source| {
            groups
                .iter()
                .find(|group| group.active && group.source.as_deref() == Some(source))
                .map_or_else(|| start(source), |group| group.start)
        });
        let group = &mut groups[index];
        if group.source.as_deref() != source {
            group.source = source.map(str::to_string);
            group.heard = None;
            if let Some(start) = next_start {
                group.start = start;
            }
            group.owner = false;
        }
        self.assign(&mut groups);
        groups[index].owner.then_some(groups[index].start)
    }

    pub fn loses_outputs(&self, index: usize, outputs: &[String]) -> bool {
        let groups = self.groups.lock().expect("audio groups lock");
        let group = &groups[index];
        group.active && !group.outputs.iter().any(|output| outputs.contains(output))
    }

    pub fn release(&self, index: usize, current: Option<Start>) {
        let mut groups = self.groups.lock().expect("audio groups lock");
        if groups[index].active {
            Self::sync_owner_start(&mut groups, index, current);
            if groups[index].owner {
                Self::share_heard(&mut groups, index, None);
            }
            groups[index].active = false;
            groups[index].owner = false;
            self.assign(&mut groups);
        }
    }

    fn share_heard(groups: &mut [Group], index: usize, heard: Option<&Arc<AudioClock>>) {
        let Some(source) = groups[index].source.clone() else {
            return;
        };
        for group in groups
            .iter_mut()
            .filter(|group| group.active && group.source.as_deref() == Some(&source))
        {
            group.heard = heard.cloned();
        }
    }

    fn sync_owner_start(groups: &mut [Group], index: usize, current: Option<Start>) {
        let Some(start) = current.filter(|_| groups[index].owner) else {
            return;
        };
        let Some(source) = groups[index].source.clone() else {
            return;
        };
        for group in groups
            .iter_mut()
            .filter(|group| group.active && group.source.as_deref() == Some(&source))
        {
            group.start = start;
        }
    }

    fn assign(&self, groups: &mut [Group]) {
        let mut owned = HashSet::new();
        for group in groups.iter_mut() {
            group.owner = group.active
                && group.owner
                && group.source.as_ref().is_some_and(|source| owned.insert(source.clone()));
        }
        for group in groups.iter_mut().filter(|group| group.active && !group.owner) {
            if group.source.as_ref().is_some_and(|source| owned.insert(source.clone())) {
                group.owner = true;
                if let Some(wake) = &group.wake {
                    wake.poke();
                }
            }
        }
        self.revision.fetch_add(1, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
