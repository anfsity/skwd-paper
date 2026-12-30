import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
TITLES = ["夜明けの騎士と白い狼", "فارس الفجر الأبيض"]
SOURCES = [
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 0, "NotoSansCJKjp-Bold-subset.otf"),
    ("/usr/share/fonts/noto/NotoKufiArabic-Bold.ttf", 0, "NotoKufiArabic-Bold-subset.ttf"),
]

if __name__ == "__main__":
    text = " ".join(TITLES)
    for source, number, name in SOURCES:
        subprocess.run(
            [
                "pyftsubset",
                source,
                f"--font-number={number}",
                f"--text={text}",
                "--layout-features=*",
                "--name-IDs=*",
                f"--output-file={HERE / 'fonts' / name}",
            ],
            check=True,
        )
