use super::*;
use crate::decode::tests::turned_clip;

#[test]
fn frames_carry_turn() {
    let directory = tempfile::tempdir().unwrap();
    for (degrees, expected) in
        [(0, Turn::Upright), (90, Turn::Right), (180, Turn::Half), (270, Turn::Left)]
    {
        let path = turned_clip(directory.path(), degrees);
        let mut decoder = crate::decode::SwDecoder::open(path.to_str().unwrap()).unwrap();
        let (converted, _) = decoder.next().unwrap();
        assert_eq!(Picture::of(&converted).turn, expected, "{degrees} converted");
        let (raw, _) = decoder.next_raw().unwrap();
        assert_eq!(Picture::of(&raw).turn, expected, "{degrees} raw");
        let kept = crate::decode::retain_frame(&raw).unwrap();
        assert_eq!(Picture::of(&kept).turn, expected, "{degrees} retained");
    }
}

#[test]
fn range_survives_conversion() {
    ff::init().unwrap();
    for (format, range, full) in [
        (Pixel::YUV420P, ff::ffi::AVColorRange::JPEG, true),
        (Pixel::YUVJ420P, ff::ffi::AVColorRange::JPEG, false),
        (Pixel::RGB24, ff::ffi::AVColorRange::JPEG, false),
        (Pixel::YUV420P, ff::ffi::AVColorRange::MPEG, false),
    ] {
        let mut from = ff::frame::Video::new(format, 4, 4);
        unsafe { (*from.as_mut_ptr()).color_range = range };
        let mut to = ff::frame::Video::new(Pixel::NV12, 4, 4);
        carry(&from, &mut to).unwrap();
        assert_eq!(Picture::of(&to).full_range, full, "{format:?}");
    }
}

#[test]
fn flags_match_glsl() {
    let glsl = include_str!("../../../../paper-shaders/glsl/picture.glsl");
    for (name, value) in [
        ("PICTURE_FULL_RANGE", FULL_RANGE),
        ("PICTURE_TURN_SHIFT", TURN_SHIFT),
        ("TURN_RIGHT", Turn::Right as i32),
        ("TURN_HALF", Turn::Half as i32),
        ("TURN_LEFT", Turn::Left as i32),
    ] {
        assert!(glsl.contains(&format!("const int {name} = {value};")), "{name}");
    }
}

const VIEW: (u32, u32) = (160, 160);
const GREY: u8 = 24;
const GREY_SLOP: u8 = 4;

#[derive(Clone, Copy, Debug)]
enum Draw {
    Present,
    Fade,
    Effect,
    Sand,
}

struct Screen {
    shared: std::sync::MutexGuard<'static, crate::shared::SharedDevice>,
}

impl Screen {
    fn decoders(&self, path: &str) -> Vec<(&'static str, crate::decode::AnyDecoder)> {
        use crate::decode::{AnyDecoder, SwDecoder, VaapiDecoder, VulkanDecoder};
        let mut found = vec![("software", AnyDecoder::Sw(SwDecoder::open(path).unwrap()))];
        match VulkanDecoder::open_with(path, self.shared.hwdev) {
            Ok(decoder) => found.push(("vulkan", AnyDecoder::Vk(decoder))),
            Err(error) => println!("vulkan decode not covered: {error:#}"),
        }
        match VaapiDecoder::open(path, self.shared.render_node.as_deref()) {
            Ok(decoder) => found.push(("vaapi", AnyDecoder::Vaapi(decoder))),
            Err(error) => println!("vaapi decode not covered: {error:#}"),
        }
        found
    }

    fn render(&self, decoder: &mut crate::decode::AnyDecoder, draw: Draw) -> image::RgbImage {
        use crate::vk::Src;
        let (width, height) = VIEW;
        let mut renderer = crate::shared::renderer(&self.shared, width, height).unwrap();
        renderer.ensure_scene_pool(4).unwrap();
        let (frame, _) = decoder.next().unwrap();
        let hardware = frame.format() == Pixel::VULKAN;
        let upload = renderer.create_upload_path(frame.width(), frame.height()).unwrap();
        let src = if hardware {
            Src::Avvk(&frame)
        } else {
            renderer.upload_video(&upload, &frame).unwrap();
            Src::Views(upload.luma_view, upload.chroma_view, Picture::of(&frame))
        };
        let (shown_width, shown_height) = shown_size(&frame);
        let uv = crate::fill::mode_uv(shown_width, shown_height, shown_width, shown_height);
        let mut export = renderer.create_export_image_opts(width, height, false).unwrap();
        let target = renderer.create_export_target(&export, width, height).unwrap();
        let effect = |name| paper_shaders::effect_index(name).unwrap();
        let other = [0, 0, 0, u8::MAX].repeat(4);
        let other = renderer.create_scene_texture(2, 2, &other).unwrap();
        let last = Src::Rgba(other.view);
        match draw {
            Draw::Present => renderer.render_to(&target, &mut export, &src, uv),
            Draw::Fade => renderer.render_fade_to(&target, &mut export, &src, uv, &last, uv, 0.0),
            Draw::Sand => {
                renderer.render_sand_to(&target, &mut export, &src, uv, &last, uv, 0.0, 0)
            }
            Draw::Effect => {
                let crossfade = effect("crossfade");
                renderer.render_effect_to(&target, &mut export, &src, uv, &last, uv, 0.0, crossfade)
            }
        }
        .unwrap();
        let bytes = u64::from(width) * u64::from(height) * 4;
        let readback = renderer.create_readback_buf(bytes).unwrap();
        renderer.read_export_to(&export, &readback, width, height).unwrap();
        let bgra = unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize).to_vec() };
        renderer.wait_render().unwrap();
        renderer.destroy_upload_path(upload);
        renderer.destroy_scene_texture(other);
        image::RgbImage::from_fn(width, height, |x, y| {
            let at = ((y * width + x) * 4) as usize;
            image::Rgb([bgra[at + 2], bgra[at + 1], bgra[at]])
        })
    }
}

const DRAWS: [Draw; 4] = [Draw::Present, Draw::Fade, Draw::Effect, Draw::Sand];

#[test]
#[ignore = "requires a Vulkan device"]
fn gpu_honours_picture() {
    let directory = tempfile::tempdir().unwrap();
    let grey = directory.path().join("full.mp4");
    let source = format!("color=c=0x{GREY:02x}{GREY:02x}{GREY:02x}:s=160x90:r=10:d=1");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(source)
        .args(["-vf", "format=rgb24,scale=out_color_matrix=bt709:out_range=full,format=yuv420p"])
        .args(["-c:v", "libx264", "-color_range", "pc"])
        .arg(&grey)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let screen = Screen { shared: crate::shared::test_device() };
    for degrees in [0, 90, 180, 270] {
        let path = turned_clip(directory.path(), degrees);
        for (name, mut decoder) in screen.decoders(path.to_str().unwrap()) {
            for draw in DRAWS {
                println!("{degrees} {name} {draw:?}");
                crate::decode::tests::assert_quads(&screen.render(&mut decoder, draw), degrees);
            }
        }
    }
    for (name, mut decoder) in screen.decoders(grey.to_str().unwrap()) {
        for draw in DRAWS {
            let found = screen.render(&mut decoder, draw).get_pixel(80, 80).0;
            assert!(
                found.iter().all(|value| value.abs_diff(GREY) <= GREY_SLOP),
                "{name} {draw:?} {found:?}"
            );
        }
    }
}
