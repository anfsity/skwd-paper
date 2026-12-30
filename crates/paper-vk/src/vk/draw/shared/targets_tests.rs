use super::*;

#[test]
fn plane_view_formats() {
    let eight = (vk::Format::R8_UNORM, vk::Format::R8G8_UNORM);
    let sixteen = (vk::Format::R16_UNORM, vk::Format::R16G16_UNORM);
    let cases = [
        (vk::Format::G8_B8R8_2PLANE_420_UNORM, eight),
        (vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16, sixteen),
        (vk::Format::G12X4_B12X4R12X4_2PLANE_420_UNORM_3PACK16, sixteen),
        (vk::Format::G16_B16R16_2PLANE_420_UNORM, sixteen),
    ];
    for (format, expected) in cases {
        let (luma, chroma) = plane_formats(format);
        assert_eq!(
            (luma.as_raw(), chroma.as_raw()),
            (expected.0.as_raw(), expected.1.as_raw()),
            "{}",
            format.as_raw()
        );
    }
}
