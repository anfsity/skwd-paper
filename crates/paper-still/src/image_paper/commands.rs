use super::buffer_set::BufferSet;
use super::decode::decode_image;
use super::model::{App, ReadyBuffer, SlideAnim};
use super::shm_pixels::{choose_shm_format, pack_pixels};
use super::slide::{compose_tall, ease_out_cubic, slide_source_y};
use crate::fill_mode::{FillMode, apply_fill_mode};
use anyhow::{Result, anyhow};
use paper_control::{STILL_IMAGE_REFUSAL, STILL_SWAP_REFUSAL, SwapAck};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use wayland_client::Proxy;

impl App {
    pub(super) fn current_dims(&self) -> (u32, u32) {
        self.distinct_targets()
            .first()
            .copied()
            .or_else(|| self.buffers.keys().copied().next())
            .unwrap_or((0, 0))
    }

    pub(super) fn make_ready(&mut self, path: &str) -> Result<ReadyBuffer> {
        let (sw, sh) = self.current_dims();
        if sw == 0 || sh == 0 {
            return Err(anyhow!("no surface dimensions yet"));
        }
        let (rw, rh, raw) = decode_image(path, self.blur, self.dim)?;
        let (bw, bh, pixels) = apply_fill_mode(rw, rh, &raw, sw, sh, self.fill_mode);
        let buffer =
            BufferSet::new(&self.shm, &self.qh, bw, bh, self.surfaces.len(), |canvas, format| {
                pack_pixels(canvas, &pixels, format);
            })?;
        Ok(ReadyBuffer { buffer, image: (rw, rh), for_w: sw, for_h: sh })
    }

    pub(super) fn do_preload(&mut self, paths: &[String]) {
        if self.fill_mode == FillMode::Span {
            return;
        }
        let keep: HashSet<&String> = paths.iter().collect();
        let cur = self.path.clone();
        self.preloaded.retain(|key, _| keep.contains(key) || *key == cur);
        let (sw, sh) = self.current_dims();
        if sw == 0 || sh == 0 {
            tracing::info!("preload: no surface dimensions yet, deferring");
            self.pending_preload = paths.to_vec();
            return;
        }
        self.pending_preload.clear();
        for path in paths.iter().take(8) {
            if self.preloaded.get(path).is_some_and(|ready| ready.for_w == sw && ready.for_h == sh)
            {
                continue;
            }
            let t0 = Instant::now();
            match self.make_ready(path) {
                Ok(ready) => {
                    tracing::info!(path = %path, ms = t0.elapsed().as_millis() as u64, "preloaded");
                    self.preloaded.insert(path.clone(), ready);
                }
                Err(err) => tracing::warn!(error = %err, path = %path, "preload failed"),
            }
        }
        #[cfg(target_env = "gnu")]
        unsafe {
            libc::malloc_trim(0)
        };
    }

    pub(super) fn ensure_cached(&mut self, path: &str) -> Result<()> {
        let (sw, sh) = self.current_dims();
        if self.preloaded.get(path).is_some_and(|ready| ready.for_w == sw && ready.for_h == sh) {
            return Ok(());
        }
        let ready = self.make_ready(path)?;
        self.preloaded.insert(path.to_string(), ready);
        Ok(())
    }

    pub(super) fn cached_bytes(&mut self, path: &str) -> Option<(u32, u32, Vec<u8>)> {
        let (sw, sh) = self.current_dims();
        let ready = self.preloaded.get_mut(path)?;
        if ready.for_w != sw || ready.for_h != sh {
            return None;
        }
        let (w, h) = ready.buffer.dimensions();
        ready.buffer.canvas().map(|canvas| (w, h, canvas.to_vec()))
    }

    pub(super) fn decode_packed(&self, path: &str) -> Result<(u32, u32, Vec<u8>)> {
        let (sw, sh) = self.current_dims();
        if sw == 0 || sh == 0 {
            return Err(anyhow!("no surface dimensions yet"));
        }
        let (rw, rh, raw) = decode_image(path, self.blur, self.dim)?;
        let (w, h, pixels) = apply_fill_mode(rw, rh, &raw, sw, sh, self.fill_mode);
        let mut packed = vec![0; pixels.len()];
        pack_pixels(&mut packed, &pixels, choose_shm_format(self.shm.formats()));
        Ok((w, h, packed))
    }

    pub(super) fn attach_from_cache(&mut self, path: &str) -> bool {
        if self.distinct_targets().len() > 1 {
            return false;
        }
        let (sw, sh) = self.current_dims();
        let Some(ready) = self.preloaded.get_mut(path) else {
            return false;
        };
        if ready.for_w != sw || ready.for_h != sh {
            return false;
        }
        let (w, h) = ready.buffer.dimensions();
        for (idx, surf) in self.surfaces.iter_mut().enumerate() {
            if surf.width == 0 || surf.height == 0 {
                continue;
            }
            surf.viewport.set_source(0.0, 0.0, f64::from(w), f64::from(h));
            surf.viewport.set_destination(surf.width as i32, surf.height as i32);
            ready.buffer.attach_to(idx, &surf.surface);
            surf.surface.damage_buffer(0, 0, w as i32, h as i32);
            surf.surface.commit();
            surf.show(&ready.buffer, super::mirror::full(w, h));
            self.startup_readiness.committed(surf.output.id().protocol_id());
        }
        (self.raw_w, self.raw_h) = ready.image;
        self.retire_current();
        self.path = path.to_string();
        self.raw_pixels = Vec::new();
        true
    }

    pub(super) fn start_slide(
        &mut self,
        path: &str,
        dir: &str,
        duration_ms: u64,
        deadline: Instant,
    ) -> Result<bool> {
        if self.fill_mode == FillMode::Span {
            tracing::info!("slide: span mode, falling back to instant swap");
            return Ok(false);
        }
        if self.slide.is_some() {
            self.finish_slide();
        }
        let t0 = Instant::now();
        let cur = self.path.clone();
        let dims = self.current_dims();
        let old = self.cached_bytes(&cur).or_else(|| {
            let buffer = self.buffers.get_mut(&dims)?;
            let (w, h) = buffer.dimensions();
            buffer.canvas().map(|canvas| (w, h, canvas.to_vec()))
        });
        let old = old.or_else(|| match self.decode_packed(&cur) {
            Ok(bytes) => Some(bytes),
            Err(err) => {
                tracing::warn!(error = %err, path = %cur, "slide: rebuilding current image failed");
                None
            }
        });
        let Some((ow, oh, old_bytes)) = old else {
            tracing::info!("slide: current image unavailable, instant swap");
            return Ok(false);
        };
        if let Err(err) = self.ensure_cached(path) {
            tracing::warn!(error = %err, path = %path, "slide: building target failed");
            return Ok(false);
        }
        within_budget(deadline)?;
        let Some((w, h, new_bytes)) = self.cached_bytes(path) else {
            tracing::warn!("slide: target buffer canvas unavailable, instant swap");
            return Ok(false);
        };
        if w != ow || h != oh {
            tracing::info!(
                new_w = w,
                new_h = h,
                cur_w = ow,
                cur_h = oh,
                "slide: buffer dims differ (fill mode keeps aspect), instant swap"
            );
            return Ok(false);
        }
        let dir_up = dir != "down";
        let buffer =
            match BufferSet::new(&self.shm, &self.qh, w, h * 2, self.surfaces.len(), |canvas, _| {
                compose_tall(canvas, &old_bytes, &new_bytes, dir_up);
            }) {
                Ok(buffer) => buffer,
                Err(err) => {
                    tracing::warn!(error = %err, "slide: tall pool failed");
                    return Ok(false);
                }
            };
        let y0 = slide_source_y(dir_up, h, 0.0);
        let qh = self.qh.clone();
        let mut buffer = buffer;
        for (idx, surf) in self.surfaces.iter_mut().enumerate() {
            if surf.width == 0 || surf.height == 0 {
                continue;
            }
            surf.viewport.set_source(0.0, y0, f64::from(w), f64::from(h));
            surf.viewport.set_destination(surf.width as i32, surf.height as i32);
            buffer.attach_to(idx, &surf.surface);
            surf.surface.damage_buffer(0, 0, w as i32, (h * 2) as i32);
            if idx == 0 {
                surf.surface.frame(&qh, surf.surface.clone());
            }
            surf.surface.commit();
            surf.show(&buffer, [0, y0 as u32, w, h]);
            self.startup_readiness.committed(surf.output.id().protocol_id());
        }
        tracing::info!(
            path = %path, dir = %dir, duration_ms,
            setup_ms = t0.elapsed().as_millis() as u64,
            "slide: started"
        );
        self.slide = Some(SlideAnim {
            buffer,
            w,
            h,
            dir_up,
            started: Instant::now(),
            duration: Duration::from_millis(duration_ms.clamp(50, 2000)),
            target: path.to_string(),
        });
        Ok(true)
    }

    pub(super) fn slide_tick(&mut self) {
        let Some(anim) = &self.slide else {
            return;
        };
        let t = anim.started.elapsed().as_secs_f32() / anim.duration.as_secs_f32();
        let (dir_up, w, h) = (anim.dir_up, anim.w, anim.h);
        if t >= 1.0 {
            self.finish_slide();
            return;
        }
        let y = slide_source_y(dir_up, h, ease_out_cubic(t));
        let qh = self.qh.clone();
        for (idx, surf) in self.surfaces.iter_mut().enumerate() {
            if surf.width == 0 || surf.height == 0 {
                continue;
            }
            surf.viewport.set_source(0.0, y, f64::from(w), f64::from(h));
            surf.surface.damage_buffer(0, 0, w as i32, (h * 2) as i32);
            if idx == 0 {
                surf.surface.frame(&qh, surf.surface.clone());
            }
            surf.surface.commit();
            surf.move_source([0, y.round() as u32, w, h]);
        }
    }

    pub(super) fn finish_slide(&mut self) {
        let Some(anim) = self.slide.take() else {
            return;
        };
        let target = anim.target;
        if !self.attach_from_cache(&target) {
            tracing::warn!(path = %target, "slide: target vanished from cache, decoding");
            self.path.clone_from(&target);
            self.raw_pixels = Vec::new();
            self.retire_current();
            for idx in 0..self.surfaces.len() {
                self.attach_to(idx);
            }
        }
        if anim.buffer.has_active_buffers() {
            self.retired.push(anim.buffer);
        }
        #[cfg(target_env = "gnu")]
        unsafe {
            libc::malloc_trim(0)
        };
        tracing::info!(path = %self.path, "slide: finished");
    }

    pub(super) fn try_consume_pending_cmd(&mut self) {
        if !self.persist {
            return;
        }
        let commands = self.startup_readiness.take_commands(&self.pending_cmd);
        for (received, cmd) in commands {
            self.consume_command(&cmd, received);
        }
    }

    fn consume_command(&mut self, cmd: &paper_control::StillCommand, received: Instant) {
        if let Some(target) = &cmd.mirror {
            self.set_mirror(target);
            return;
        }
        if let Some(scene) = &cmd.widgets {
            self.set_widgets(scene.clone());
        }
        if let Some(surface) = &cmd.surface
            && let Err(error) = self.set_surface_effects(surface)
        {
            tracing::warn!(%error, "surface effects failed");
        }
        if let Some(snapshot) = &cmd.snapshot {
            self.snapshot(snapshot);
            return;
        }
        if !cmd.path.is_empty() {
            self.effect_cache = None;
        }
        if cmd.reveal {
            self.reveal_prepared();
        }
        if cmd.blank {
            self.blank();
            return;
        }
        let previous_fill = self.fill_mode;
        let refill = cmd
            .fill
            .as_deref()
            .and_then(|name| name.parse::<FillMode>().ok())
            .is_some_and(|mode| std::mem::replace(&mut self.fill_mode, mode) != mode);
        if refill {
            self.effect_cache = None;
            self.preloaded.clear();
            tracing::info!(fill_mode = ?self.fill_mode, "image persist: fill mode changed");
        }
        if cmd.path.is_empty() {
            if !cmd.preload.is_empty() {
                self.do_preload(&cmd.preload);
            }
            return;
        }
        let shown = self
            .surfaces
            .iter()
            .filter(|surf| surf.width > 0 && surf.height > 0)
            .map(|surf| surf.output.id().protocol_id())
            .collect::<Vec<_>>();
        let budget = cmd.ack.map_or(paper_control::STILL_DECODE_BUDGET, SwapAck::budget);
        self.swap_token = cmd.ack.map(|ack| ack.token);
        let swapped = if shown.is_empty() {
            Err(anyhow!("no configured output to show it on"))
        } else {
            self.startup_readiness.arm(shown.into_iter());
            self.swap(cmd, refill, received + budget)
        };
        let failure = swapped.and_then(|()| {
            anyhow::ensure!(self.startup_readiness.all_committed(), "an output kept the old image");
            Ok(())
        });
        if let Err(error) = failure {
            self.startup_readiness.cancel();
            self.fill_mode = previous_fill;
            tracing::error!(error = %format!("{error:#}"), path = %cmd.path, "image persist: swap failed");
            let (code, reason) = failure_reason(&cmd.path, &error);
            crate::ipc::signal_failed(self.swap_token.take(), code, &reason);
        }
    }

    fn swap(
        &mut self,
        cmd: &paper_control::StillCommand,
        refill: bool,
        deadline: Instant,
    ) -> Result<()> {
        if let Some(dir) = cmd.slide.as_deref()
            && self.start_slide(&cmd.path, dir, cmd.duration_ms.unwrap_or(300), deadline)?
        {
            return Ok(());
        }
        if self.slide.is_some() {
            self.finish_slide();
        }
        if !refill && self.attach_from_cache(&cmd.path) {
            #[cfg(target_env = "gnu")]
            unsafe {
                libc::malloc_trim(0)
            };
            tracing::info!(path = %cmd.path, "image persist: swapped (preloaded)");
            return Ok(());
        }
        let (new_w, new_h, new_bytes) = decode_image(&cmd.path, self.blur, self.dim)?;
        within_budget(deadline)?;
        self.raw_w = new_w;
        self.raw_h = new_h;
        self.raw_pixels = new_bytes;
        self.path.clone_from(&cmd.path);
        if self.fill_mode == FillMode::Span {
            self.attach_all_span();
            #[cfg(target_env = "gnu")]
            unsafe {
                libc::malloc_trim(0)
            };
            tracing::info!(path = %cmd.path, w = new_w, h = new_h, "image persist: swapped (span)");
            return Ok(());
        }
        self.retire_current();
        for idx in 0..self.surfaces.len() {
            self.attach_to(idx);
        }
        #[cfg(target_env = "gnu")]
        unsafe {
            libc::malloc_trim(0)
        };
        tracing::info!(path = %cmd.path, w = new_w, h = new_h, "image persist: swapped");
        Ok(())
    }
}

const LATE_DECODE: &str = "decoding ran past the swap budget";

#[derive(Debug)]
struct LateDecode;

impl std::fmt::Display for LateDecode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(LATE_DECODE)
    }
}

impl std::error::Error for LateDecode {}

fn within_budget(deadline: Instant) -> Result<()> {
    if Instant::now() > deadline {
        return Err(LateDecode.into());
    }
    Ok(())
}

fn failure_reason(path: &str, error: &anyhow::Error) -> (&'static str, String) {
    let name = std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
    if error.is::<LateDecode>() {
        return (STILL_IMAGE_REFUSAL, format!("{name} took too long to decode"));
    }
    match error.chain().find_map(|cause| cause.downcast_ref::<image::ImageError>()) {
        Some(image::ImageError::Limits(_)) => {
            (STILL_IMAGE_REFUSAL, format!("{name} is too large to decode"))
        }
        Some(_) => (STILL_IMAGE_REFUSAL, format!("{name} is not a readable image")),
        None if error
            .chain()
            .find_map(|cause| cause.downcast_ref::<std::io::Error>())
            .is_some() =>
        {
            (STILL_IMAGE_REFUSAL, format!("{name} could not be read"))
        }
        None => (STILL_SWAP_REFUSAL, format!("{name} could not be shown")),
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
