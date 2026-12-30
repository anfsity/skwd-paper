import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


PACKAGING = Path(__file__).resolve().parents[2] / "packaging"
PROBE_SCRIPT = "test-ffmpeg-runtime.sh"
CAPABILITIES = "runtime-capabilities.json"
LIBRARY_VERSIONS = {"avcodec": 63, "avformat": 63, "avutil": 61, "swresample": 7, "swscale": 10}
UNKNOWN = "no_such"
STUB_HEADERS = {
    "libavutil/avutil.h": "const char *av_version_info(void);\n",
    "libavutil/hwcontext.h": """
enum AVHWDeviceType {
    AV_HWDEVICE_TYPE_NONE, AV_HWDEVICE_TYPE_CUDA, AV_HWDEVICE_TYPE_VAAPI, AV_HWDEVICE_TYPE_VULKAN
};
enum AVHWDeviceType av_hwdevice_find_type_by_name(const char *name);
enum AVHWDeviceType av_hwdevice_iterate_types(enum AVHWDeviceType previous);
const char *av_hwdevice_get_type_name(enum AVHWDeviceType type);
""",
    "libavcodec/avcodec.h": """
#include <libavutil/hwcontext.h>
typedef struct { int id; } AVCodec;
typedef struct { enum AVHWDeviceType device_type; } AVCodecHWConfig;
const AVCodecHWConfig *avcodec_get_hw_config(const AVCodec *codec, int index);
const AVCodec *avcodec_find_decoder_by_name(const char *name);
const AVCodec *avcodec_find_encoder_by_name(const char *name);
""",
    "libavformat/avformat.h": "const void *av_guess_format(const char *name, const char *file, const char *mime);\n",
}
STUB_SOURCE = f"""
#include <string.h>
#include <libavcodec/avcodec.h>
static const AVCodec codec;
static const AVCodecHWConfig configs[] = {{
    {{AV_HWDEVICE_TYPE_CUDA}}, {{AV_HWDEVICE_TYPE_VAAPI}}, {{AV_HWDEVICE_TYPE_VULKAN}}
}};
static const char *const devices[] = {{"", "cuda", "vaapi", "vulkan"}};
static int known(const char *name) {{ return strncmp(name, "{UNKNOWN}", strlen("{UNKNOWN}")) != 0; }}
const char *av_version_info(void) {{ return "stub"; }}
const char *av_hwdevice_get_type_name(enum AVHWDeviceType type) {{ return devices[type]; }}
enum AVHWDeviceType av_hwdevice_iterate_types(enum AVHWDeviceType previous) {{
    return previous < AV_HWDEVICE_TYPE_VULKAN ? previous + 1 : AV_HWDEVICE_TYPE_NONE;
}}
enum AVHWDeviceType av_hwdevice_find_type_by_name(const char *name) {{
    for (int type = AV_HWDEVICE_TYPE_CUDA; type <= AV_HWDEVICE_TYPE_VULKAN; type++) {{
        if (!strcmp(devices[type], name)) return type;
    }}
    return AV_HWDEVICE_TYPE_NONE;
}}
const AVCodecHWConfig *avcodec_get_hw_config(const AVCodec *unused, int index) {{
    return index < AV_HWDEVICE_TYPE_VULKAN ? &configs[index] : 0;
}}
const AVCodec *avcodec_find_decoder_by_name(const char *name) {{ return known(name) ? &codec : 0; }}
const AVCodec *avcodec_find_encoder_by_name(const char *name) {{ return known(name) ? &codec : 0; }}
const void *av_guess_format(const char *name, const char *file, const char *mime) {{
    return known(name) ? &codec : 0;
}}
"""


def stub_prefix(prefix: Path) -> None:
    for name, text in STUB_HEADERS.items():
        header = prefix / "include" / name
        header.parent.mkdir(parents=True, exist_ok=True)
        header.write_text(f"#pragma once\n{text}", encoding="utf-8")
    libraries = prefix / "lib"
    libraries.mkdir()
    source = prefix / "stub.c"
    source.write_text(STUB_SOURCE, encoding="utf-8")
    for name, version in LIBRARY_VERSIONS.items():
        library = libraries / f"lib{name}.so"
        code = [str(source)] if name == "avcodec" else ["-x", "c", "/dev/null"]
        subprocess.run(
            ["cc", "-shared", "-fPIC", f"-I{prefix / 'include'}", *code, "-o", str(library)],
            check=True,
        )
        (libraries / f"{library.name}.{version}").symlink_to(library.name)


class RuntimeProbeTests(unittest.TestCase):
    def probe(self, change=lambda manifest: None) -> subprocess.CompletedProcess:
        manifest = json.loads((PACKAGING / CAPABILITIES).read_text(encoding="utf-8"))
        change(manifest)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            stub_prefix(root / "prefix")
            shutil.copy(PACKAGING / PROBE_SCRIPT, root)
            (root / CAPABILITIES).write_text(json.dumps(manifest), encoding="utf-8")
            return subprocess.run(
                ["bash", str(root / PROBE_SCRIPT), str(root / "prefix")],
                check=False,
                capture_output=True,
                text=True,
            )

    def test_checks_every_encoder(self):
        result = self.probe()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        encoders = json.loads((PACKAGING / CAPABILITIES).read_text(encoding="utf-8"))["encoders"]
        for name in encoders:
            self.assertIn(f"encoder {name}\n", result.stdout)

    def test_refuses_last_encoder(self):
        result = self.probe(lambda manifest: manifest["encoders"].append(f"{UNKNOWN}_encoder"))
        self.assertEqual(result.returncode, 1)
        self.assertIn(f"FAIL no {UNKNOWN}_encoder encoder", result.stdout)

    def test_refuses_decoder_device(self):
        def change(manifest):
            list(manifest["decoders"].values())[-1]["av1"].append(f"{UNKNOWN}_device")

        result = self.probe(change)
        self.assertEqual(result.returncode, 1)
        self.assertIn(f"FAIL no {UNKNOWN}_device hwdevice", result.stdout)

    def test_refuses_empty_manifest(self):
        def change(manifest):
            manifest.update(decoders={}, muxers=[], encoders=[])

        result = self.probe(change)
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL malformed expectations", result.stdout)


if __name__ == "__main__":
    unittest.main()
