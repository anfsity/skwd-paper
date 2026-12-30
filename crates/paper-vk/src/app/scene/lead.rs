use super::Group;
use anyhow::Result;
use std::ops::Range;
use std::time::Duration;

const FPS: f32 = 30.0;
const MILLIS: f32 = 1000.0;
pub(super) const CAPTURE_FRAMES: u32 = 60;
pub(super) const FRAME_LIMIT: u32 = 330;

pub(super) fn frames_for(start_ms: u64) -> u32 {
    let last = (start_ms as f32 * FPS / MILLIS).round() as u32;
    last.saturating_add(1).min(FRAME_LIMIT)
}

pub(super) fn moment_ms(frames: u32) -> u64 {
    (frames.saturating_sub(1) as f32 * MILLIS / FPS).round() as u64
}

impl Group {
    pub(super) fn play_frames(&mut self, frames: Range<u32>) -> Result<()> {
        for frame in frames {
            self.compose(frame as f32 / FPS, FPS.recip())?;
        }
        Ok(())
    }

    pub(super) fn lead_in(&mut self, start_ms: Option<u64>) -> Result<Option<Duration>> {
        let Some(start) =
            start_ms.map(|start| moment_ms(frames_for(start))).filter(|&start| start > 0)
        else {
            return Ok(None);
        };
        let moment = Duration::from_millis(start);
        let began = std::time::Instant::now();
        self.compose(moment.as_secs_f32(), moment.as_secs_f32())?;
        tracing::info!(
            start_ms = start,
            elapsed_ms = began.elapsed().as_millis(),
            "skwd-wall-vk: scene led in"
        );
        Ok(Some(moment))
    }
}

#[cfg(test)]
mod tests;
