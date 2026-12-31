use anyhow::{Result, bail};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Pixels {
    #[default]
    Loaded,
    Deferred,
    Mapped,
}

#[derive(Default)]
pub(super) struct StartupReadiness {
    outputs: Option<HashMap<u32, bool>>,
    sync_pending: bool,
    signaled: bool,
    pixels: Pixels,
}

pub(super) struct StartupSync;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Signal {
    Mapped,
    Failed(String),
}

impl StartupReadiness {
    pub(super) fn deferred() -> Self {
        Self { pixels: Pixels::Deferred, ..Self::default() }
    }

    pub(super) fn is_deferred(&self) -> bool {
        self.pixels != Pixels::Loaded
    }

    pub(super) fn finish_mapping<T>(
        &mut self,
        mut signal: impl FnMut(Signal),
        decode: impl FnOnce() -> Result<T>,
    ) -> Result<Option<T>> {
        if self.pixels != Pixels::Deferred || !self.signaled {
            return Ok(None);
        }
        signal(Signal::Mapped);
        self.pixels = Pixels::Mapped;
        let decoded = decode().inspect_err(|err| signal(Signal::Failed(format!("{err:#}"))))?;
        self.pixels = Pixels::Loaded;
        Ok(Some(decoded))
    }

    pub(super) fn take_commands<T>(&self, pending: &Mutex<VecDeque<T>>) -> VecDeque<T> {
        if self.is_deferred() {
            return VecDeque::new();
        }
        std::mem::take(&mut *pending.lock().unwrap())
    }

    pub(super) fn finish_enumeration(&mut self, outputs: impl Iterator<Item = (u32, bool)>) {
        self.outputs = Some(outputs.collect());
    }

    pub(super) fn arm(&mut self, outputs: impl Iterator<Item = u32>) {
        *self = Self { pixels: self.pixels, ..Self::default() };
        self.finish_enumeration(outputs.map(|output| (output, false)));
    }

    pub(super) fn cancel(&mut self) {
        *self = Self { signaled: true, ..Self::default() };
    }

    pub(super) fn all_committed(&self) -> bool {
        self.outputs.as_ref().is_some_and(|outputs| outputs.values().all(|attached| *attached))
    }

    pub(super) fn committed(&mut self, output: u32) {
        if let Some(attached) = self.outputs.as_mut().and_then(|outputs| outputs.get_mut(&output)) {
            *attached = true;
        }
    }

    pub(super) fn removed(&mut self, output: u32) {
        if let Some(outputs) = self.outputs.as_mut() {
            outputs.remove(&output);
        }
    }

    pub(super) fn begin_sync(&mut self) -> Result<bool> {
        if self.signaled {
            return Ok(false);
        }
        let Some(outputs) = &self.outputs else {
            return Ok(false);
        };
        if outputs.is_empty() {
            bail!("no initial wallpaper outputs remain before readiness");
        }
        if self.sync_pending || !outputs.values().all(|attached| *attached) {
            return Ok(false);
        }
        self.sync_pending = true;
        Ok(true)
    }

    pub(super) fn complete_sync(&mut self) -> bool {
        if !std::mem::take(&mut self.sync_pending) || self.signaled {
            return false;
        }
        let ready = self.outputs.as_ref().is_some_and(|outputs| {
            !outputs.is_empty() && outputs.values().all(|attached| *attached)
        });
        self.signaled = ready;
        ready && !self.is_deferred()
    }
}

#[cfg(test)]
#[path = "readiness_tests.rs"]
mod tests;
