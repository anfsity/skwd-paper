use super::model::{App, SurfaceUi};
use crate::dmabuf::BYTES_PER_PIXEL;
use paper_control::MirrorTarget;
use paper_geom::FillMode;
use paper_runtime::mirror::{Layout, Link, MAX_PLANES, Memory, Message, Plane, XB24};
use std::borrow::Cow;
use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd, RawFd};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_shm;
use wayland_client::{Proxy, protocol::wl_buffer::WlBuffer};

const REPLACED: &str = "replaced";
const RESIZED: &str = "presentation resized";
const STALLED: &str = "consumer did not release its frames";
const HOLD_LIMIT: Duration = Duration::from_millis(250);
const UNCLAIMED_LIMIT: Duration = Duration::from_secs(2);

static REQUESTS: Mutex<Vec<(MirrorTarget, Instant)>> = Mutex::new(Vec::new());
static STILLS: Mutex<Vec<Still>> = Mutex::new(Vec::new());

pub(crate) struct Still {
    pub(crate) target: MirrorTarget,
    pub(crate) asked: Instant,
    pub(crate) image: image::RgbaImage,
    pub(crate) source: Option<[u32; 4]>,
}

pub(crate) fn refuse_still(target: &MirrorTarget) {
    let refused =
        Link::connect(std::path::Path::new(&target.socket)).and_then(|link| link.refuse());
    if let Err(error) = refused {
        tracing::warn!(output = %target.output, %error, "skwd-wall-vk: mirror refusal not sent");
    }
}

pub(crate) fn offer_still(still: Still) {
    STILLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(still);
}

pub(crate) fn claim_stills(owns: impl Fn(&str) -> bool) -> Vec<Still> {
    claim(&STILLS, owns, |still| (&still.target.output, still.asked))
}

fn claim<T>(
    queue: &Mutex<Vec<T>>,
    owns: impl Fn(&str) -> bool,
    key: impl Fn(&T) -> (&str, Instant),
) -> Vec<T> {
    let mut queue = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if queue.is_empty() {
        return Vec::new();
    }
    let (taken, kept): (Vec<T>, Vec<T>) =
        std::mem::take(&mut *queue).into_iter().partition(|item| owns(key(item).0));
    *queue = kept
        .into_iter()
        .filter(|item| {
            let (output, at) = key(item);
            let fresh = at.elapsed() < UNCLAIMED_LIMIT;
            if !fresh {
                tracing::warn!(output, "skwd-wall-vk: mirror for unknown output");
            }
            fresh
        })
        .collect();
    taken
}

fn placed(
    frame: &image::RgbaImage,
    surface: (u32, u32),
    mode: FillMode,
    background: paper_geom::Background,
) -> (Cow<'_, image::RgbaImage>, [u32; 4]) {
    let (width, height) = frame.dimensions();
    let (scale, offset) = paper_geom::fill_uv_remap(width, height, surface.0, surface.1, mode);
    let span = |size: u32, axis: usize| {
        let size = f64::from(size);
        let start = (f64::from(offset[axis]) * size).round() as i64;
        (start, ((f64::from(scale[axis]) * size).round() as i64).max(1))
    };
    let ((x, w), (y, h)) = (span(width, 0), span(height, 1));
    if x >= 0 && y >= 0 && x + w <= i64::from(width) && y + h <= i64::from(height) {
        return (Cow::Borrowed(frame), [x as u32, y as u32, w as u32, h as u32]);
    }
    let (w, h) = surface;
    let fitted = |size: u32, axis: usize| {
        let (size, span) = (f64::from(size), f64::from(scale[axis]));
        (
            (-f64::from(offset[axis]) * size / span).round() as i64,
            ((size / span).round() as u32).max(1),
        )
    };
    let ((left, fitted_w), (top, fitted_h)) = (fitted(w, 0), fitted(h, 1));
    let scaled = if (fitted_w, fitted_h) == (width, height) {
        Cow::Borrowed(frame)
    } else {
        Cow::Owned(image::imageops::resize(
            frame,
            fitted_w,
            fitted_h,
            image::imageops::FilterType::Triangle,
        ))
    };
    let mut canvas = if background.blur {
        let bars = paper_geom::blurred_background(frame.as_raw(), width, height, w, h, false);
        image::RgbaImage::from_raw(w, h, bars).expect("blurred background size")
    } else {
        image::RgbaImage::from_pixel(w, h, image::Rgba(background.rgba()))
    };
    if mode == FillMode::Tile {
        image::imageops::tile(&mut canvas, scaled.as_ref());
    } else {
        image::imageops::overlay(&mut canvas, scaled.as_ref(), left, top);
    }
    (Cow::Owned(canvas), [0, 0, w, h])
}

pub fn request(target: MirrorTarget) {
    REQUESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((target, Instant::now()));
}

fn take_requests(owns: impl Fn(&str) -> bool) -> Vec<MirrorTarget> {
    claim(&REQUESTS, owns, |(target, at)| (&target.output, *at))
        .into_iter()
        .map(|(target, _)| target)
        .collect()
}

pub(super) fn dmabuf_layout(
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
    planes: &[Plane],
) -> Layout {
    let mut padded = [Plane::default(); MAX_PLANES];
    padded[..planes.len()].copy_from_slice(planes);
    Layout {
        width,
        height,
        fourcc,
        modifier,
        memory: Memory::Dmabuf,
        planes: padded,
        plane_count: planes.len() as u8,
    }
}

pub(super) fn shm_fourcc(format: wl_shm::Format) -> u32 {
    match format {
        wl_shm::Format::Argb8888 => paper_runtime::mirror::AR24,
        wl_shm::Format::Xrgb8888 => paper_runtime::mirror::XR24,
        other => other.into(),
    }
}

struct Shared {
    buffer: WlBuffer,
    serial: u64,
    fds: Vec<OwnedFd>,
    layout: Layout,
}

#[derive(Default)]
pub struct Buffers {
    by_buffer: Vec<Shared>,
    serial: u64,
}

impl Buffers {
    pub(super) fn record(&mut self, buffer: &WlBuffer, fds: &[RawFd], layout: Layout) {
        self.by_buffer.retain(|shared| shared.buffer.is_alive());
        let fds = fds
            .iter()
            .filter_map(|&fd| unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned().ok())
            .collect::<Vec<_>>();
        if fds.len() == usize::from(layout.plane_count) {
            self.serial += 1;
            self.by_buffer.push(Shared {
                buffer: buffer.clone(),
                serial: self.serial,
                fds,
                layout,
            });
        }
    }

    pub(super) fn retire(&mut self, buffer: &WlBuffer) {
        self.by_buffer.retain(|shared| shared.buffer != *buffer);
    }

    fn find(&self, buffer: &WlBuffer) -> Option<&Shared> {
        self.by_buffer.iter().find(|shared| shared.buffer == *buffer && buffer.is_alive())
    }

    fn live(&self, serial: u64) -> bool {
        self.by_buffer.iter().any(|shared| shared.serial == serial && shared.buffer.is_alive())
    }
}

pub struct SurfaceMirror {
    socket: String,
    link: Link,
    sent: HashMap<u64, u8>,
    held: HashMap<u8, usize>,
    deferred: Vec<(usize, Instant)>,
}

impl SurfaceMirror {
    fn holds(&self, bi: usize) -> bool {
        self.held.values().any(|&held| held == bi)
    }

    fn stalled(&self, now: Instant) -> bool {
        self.deferred.iter().any(|&(_, since)| now - since >= HOLD_LIMIT)
    }

    fn settle(&mut self, free: &mut Vec<usize>) {
        let held = &self.held;
        self.deferred.retain(|&(bi, _)| {
            let keep = held.values().any(|&id_bi| id_bi == bi);
            if !keep && !free.contains(&bi) {
                free.push(bi);
            }
            keep
        });
    }
}

impl SurfaceUi {
    pub(super) fn give_back(&mut self, bi: usize) {
        if let Some(mirror) = self.mirror.as_mut()
            && mirror.holds(bi)
        {
            if !mirror.deferred.iter().any(|&(deferred, _)| deferred == bi) {
                mirror.deferred.push((bi, Instant::now()));
            }
            return;
        }
        if !self.free_buffers.contains(&bi) {
            self.free_buffers.push(bi);
        }
    }

    fn end_mirror(&mut self, reason: &dyn std::fmt::Display) {
        let Some(mirror) = self.mirror.take() else { return };
        tracing::info!(output = %self.name, %reason, "skwd-wall-vk: mirror ended");
        for (bi, _) in mirror.deferred {
            if !self.free_buffers.contains(&bi) {
                self.free_buffers.push(bi);
            }
        }
    }

    fn source_for(&self, layout: &Layout) -> [u32; 4] {
        self.source.unwrap_or([0, 0, layout.width, layout.height])
    }

    fn send_still(&self, still: &Still) {
        let (image, source) = match still.source.or(self.source) {
            Some(source) => (Cow::Borrowed(&still.image), source),
            None => placed(
                &still.image,
                (self.width, self.height),
                crate::fill::fill_mode(),
                paper_control::worker_background(),
            ),
        };
        let (width, height) = image.dimensions();
        let layout =
            Layout::shm(width, height, XB24, Plane { stride: width * BYTES_PER_PIXEL, offset: 0 });
        let sent = Link::connect(std::path::Path::new(&still.target.socket))
            .and_then(|mut link| link.send_still(layout, source, image.as_raw()));
        match sent {
            Ok(()) => tracing::info!(
                output = %self.name,
                width,
                height,
                waited = ?still.asked.elapsed(),
                "skwd-wall-vk: mirror still sent"
            ),
            Err(error) => {
                tracing::warn!(output = %self.name, %error, "skwd-wall-vk: mirror still not sent");
                refuse_still(&still.target);
            }
        }
    }
}

impl App {
    pub(super) fn end_mirrors_for_resize(&mut self) {
        for surface in &mut self.surfaces {
            surface.end_mirror(&RESIZED);
        }
    }

    pub(super) fn apply_mirror_requests(&mut self) {
        let names: Vec<String> = self.surfaces.iter().map(|surf| surf.name.clone()).collect();
        for target in take_requests(|output| names.iter().any(|name| name == output)) {
            let Some(si) = self.surfaces.iter().position(|surf| surf.name == target.output) else {
                continue;
            };
            if !target.socket.is_empty()
                && self.surfaces[si]
                    .mirror
                    .as_ref()
                    .is_some_and(|mirror| mirror.socket == target.socket)
            {
                continue;
            }
            self.surfaces[si].end_mirror(&REPLACED);
            if target.socket.is_empty() {
                continue;
            }
            match Link::connect(std::path::Path::new(&target.socket)) {
                Ok(link) => {
                    tracing::info!(output = %target.output, "skwd-wall-vk: mirror connected");
                    self.surfaces[si].mirror = Some(SurfaceMirror {
                        socket: target.socket.clone(),
                        link,
                        sent: HashMap::new(),
                        held: HashMap::new(),
                        deferred: Vec::new(),
                    });
                    if let Some((buffer, _)) = self.surfaces[si].attached.clone() {
                        self.publish_mirror(si, &buffer);
                    }
                }
                Err(error) => {
                    tracing::warn!(output = %target.output, %error, "skwd-wall-vk: mirror connect failed");
                }
            }
        }
    }

    pub(super) fn send_stills(&self) {
        let owned = |output: &str| self.surfaces.iter().any(|surf| surf.name == output);
        for still in claim_stills(owned) {
            if let Some(surf) = self.surfaces.iter().find(|surf| surf.name == still.target.output) {
                surf.send_still(&still);
            }
        }
    }

    pub(super) fn service_mirrors(&mut self) {
        let now = Instant::now();
        for surf in &mut self.surfaces {
            let Some(mirror) = surf.mirror.as_mut() else { continue };
            match mirror.link.drain() {
                Ok(released) => {
                    for id in released {
                        mirror.held.remove(&id);
                    }
                    mirror.settle(&mut surf.free_buffers);
                    if surf.free_buffers.is_empty() && mirror.stalled(now) {
                        surf.end_mirror(&STALLED);
                    }
                }
                Err(error) => surf.end_mirror(&error),
            }
        }
    }

    pub(super) fn publish_mirror(&mut self, si: usize, buffer: &WlBuffer) {
        let Some(shared) = self.mirror_buffers.find(buffer) else { return };
        let Some(surf) = self.surfaces.get_mut(si) else { return };
        let source = surf.source_for(&shared.layout);
        let Some(mirror) = surf.mirror.as_mut() else { return };
        let bi = buffer.data::<(usize, usize, u64)>().map_or(usize::MAX, |&(_, bi, _)| bi);
        let buffers = &self.mirror_buffers;
        let forgotten: Vec<u8> = mirror
            .sent
            .iter()
            .filter(|&(&serial, _)| !buffers.live(serial))
            .map(|(_, &id)| id)
            .collect();
        mirror.sent.retain(|&serial, _| buffers.live(serial));
        for id in &forgotten {
            mirror.held.remove(id);
        }
        mirror.settle(&mut surf.free_buffers);
        let result = forgotten
            .iter()
            .try_for_each(|&id| mirror.link.send(&Message::Forget { id }, &[]))
            .and_then(|()| {
                let id = if let Some(&id) = mirror.sent.get(&shared.serial) {
                    id
                } else {
                    let id = mirror.link.next_id();
                    let fds: Vec<BorrowedFd<'_>> = shared.fds.iter().map(AsFd::as_fd).collect();
                    mirror.link.send(&Message::Buffer { id, layout: shared.layout }, &fds)?;
                    mirror.sent.insert(shared.serial, id);
                    id
                };
                mirror.link.send(&Message::Show { id, source }, &[])?;
                mirror.held.insert(id, bi);
                Ok(())
            });
        if let Err(error) = result {
            surf.end_mirror(&error);
        }
    }

    pub(super) fn mirror_fds(&self) -> impl Iterator<Item = RawFd> + '_ {
        self.surfaces.iter().filter_map(|surf| Some(surf.mirror.as_ref()?.link.fd()))
    }
}

#[cfg(test)]
mod tests;
