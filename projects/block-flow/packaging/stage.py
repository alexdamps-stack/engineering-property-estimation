"""Stage shared files for the standalone application distributions."""

import argparse
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=Path)
    parser.add_argument("target")
    args = parser.parse_args()
    packaging = Path(__file__).resolve().parent
    root = packaging.parents[2]
    notices = args.stage / "notices"
    notices.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(packaging / "README.md", args.stage / "README.md")
    shutil.copyfile(packaging.parent / "docs" / "quick-start.md", args.stage / "quick-start.md")
    for source, name in [
        ("LICENSE", "LICENSE"),
        (packaging / "NOTICE.txt", "NOTICE.txt"),
        ("data/source-extracts/CoolProp-LICENSE.txt", "CoolProp-LICENSE.txt"),
        ("data/source-extracts/Cantera-License.txt", "Cantera-License.txt"),
        ("data/source-extracts/thermo-LICENSE.txt", "thermo-LICENSE.txt"),
        ("data/source-extracts/gerg/LICENSE", "NIST-GERG-LICENSE.txt"),
        ("data/EOS-CG-2021-NOTICE.md", "EOS-CG-2021-NOTICE.md"),
    ]:
        shutil.copyfile(root / source, notices / name)
    fonts = root / "crates" / "engineering-desktop-style" / "fonts"
    for pattern in ("*.ttf", "*-OFL.txt"):
        for font_file in fonts.glob(pattern):
            shutil.copyfile(font_file, notices / font_file.name)
    tree = subprocess.check_output(
        [
            "cargo", "tree", "--package", "block-balance-desktop", "--locked",
            "--target", args.target, "--edges", "normal", "--prefix", "none",
            "--format", "{p} | {l} | {r}",
        ],
        cwd=root,
        text=True,
    )
    dependencies = sorted({row.removesuffix(" (*)") for row in tree.splitlines()})
    (notices / "THIRD-PARTY-CRATES.txt").write_text(
        "Block Flow Rust dependencies\nPackage | License | Repository\n\n"
        + "\n".join(dependencies) + "\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
