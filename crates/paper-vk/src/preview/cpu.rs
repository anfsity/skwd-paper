use std::io::{BufWriter, Stdout, Write};

use anyhow::{Result, ensure};

use crate::vk::{ExportImage, ReadbackBuf, Renderer};

const CHANNELS: usize = 4;
const CACHE_LINE: usize = 64;
const HEADER: &[u8] = b"SKWP";

pub(crate) struct Frames {
    readback: ReadbackBuf,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    venus: bool,
    output: BufWriter<Stdout>,
}

impl Frames {
    pub(crate) fn new(
        renderer: &Renderer,
        width: u32,
        height: u32,
        header: bool,
        venus: bool,
    ) -> Result<Self> {
        let bytes = width as usize * height as usize * CHANNELS;
        let readback = renderer.create_readback_buf(bytes as u64)?;
        let mut output = BufWriter::new(std::io::stdout());
        if header {
            output.write_all(HEADER)?;
            output.write_all(&width.to_le_bytes())?;
            output.write_all(&height.to_le_bytes())?;
        }
        output.flush()?;
        let extra = if venus { CACHE_LINE - 1 } else { 0 };
        Ok(Self { readback, rgba: vec![0; bytes + extra], width, height, venus, output })
    }

    pub(crate) fn capture(&mut self, renderer: &mut Renderer, export: &ExportImage) -> Result<()> {
        renderer.read_export_to(export, &self.readback, self.width, self.height)?;
        let bytes = self.readback.size as usize;
        let bgra = unsafe { std::slice::from_raw_parts(self.readback.ptr, bytes) };
        let span = self.span();
        let rgba = &mut self.rgba[span];
        if !self.venus {
            for (source, target) in bgra.chunks_exact(CHANNELS).zip(rgba.chunks_exact_mut(CHANNELS))
            {
                target.copy_from_slice(source);
                target.swap(0, 2);
            }
            return Ok(());
        }
        let aligned = bytes - bytes % CACHE_LINE;
        if aligned > 0 && bgra.as_ptr().align_offset(CACHE_LINE) == 0 {
            let stride = aligned as isize;
            unsafe {
                ffmpeg_the_third::ffi::av_image_copy_plane_uc_from(
                    rgba.as_mut_ptr(),
                    stride,
                    bgra.as_ptr(),
                    stride,
                    stride,
                    1,
                );
            }
            rgba[aligned..].copy_from_slice(&bgra[aligned..]);
        } else {
            rgba.copy_from_slice(bgra);
        }
        for [red, _, blue, _] in rgba.as_chunks_mut::<CHANNELS>().0 {
            std::mem::swap(red, blue);
        }
        Ok(())
    }

    pub(crate) fn write(&mut self, renderer: &mut Renderer, export: &ExportImage) -> Result<bool> {
        self.capture(renderer, export)?;
        Ok(self.send())
    }

    pub(crate) fn frame(&self) -> &[u8] {
        &self.rgba[self.span()]
    }

    pub(crate) fn send(&mut self) -> bool {
        let span = self.span();
        self.output.write_all(&self.rgba[span]).and_then(|()| self.output.flush()).is_ok()
    }

    fn span(&self) -> std::ops::Range<usize> {
        let start = if self.venus { self.rgba.as_ptr().align_offset(CACHE_LINE) } else { 0 };
        start..start + self.width as usize * self.height as usize * CHANNELS
    }

    pub(crate) fn write_rgba(&mut self, pixels: &[u8]) -> Result<bool> {
        ensure!(
            pixels.len() == self.width as usize * self.height as usize * CHANNELS,
            "CPU stream frame size changed"
        );
        Ok(self.output.write_all(pixels).and_then(|()| self.output.flush()).is_ok())
    }
}

pub(crate) fn video_pixels(
    frame: &ffmpeg_the_third::frame::Video,
    output: (u32, u32),
    mode: paper_geom::FillMode,
) -> Result<Vec<u8>> {
    let source = crate::decode::picture::upright_rgba(
        frame,
        crate::decode::picture::Raster {
            size: crate::decode::picture::shown_size(frame),
            flags: paper_swscale::BILINEAR_EXACT,
        },
    )?;
    let (_, _, pixels) = paper_geom::compose(
        paper_geom::Raster {
            width: source.width(),
            height: source.height(),
            pixels: source.as_raw(),
        },
        [output.0, output.1],
        mode,
        paper_control::worker_background(),
    );
    Ok(pixels)
}

#[cfg(test)]
#[path = "cpu_tests.rs"]
mod tests;
