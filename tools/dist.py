"""운영 배포용 파일을 target/dist에 모은다.

릴리스 빌드를 하고, exe에 버전을 붙여 라이선스 고지와 함께 둔다. 그대로 릴리스에 올리면 된다.
    python tools/dist.py

결과 (버전은 Cargo.toml에서 읽는다):
    target/dist/md_light-v0.0.3-windows-x64.exe
    target/dist/THIRD_PARTY_LICENSES.txt

개발 중에는 cargo run(디버그 빌드, target/debug)을 쓰고, 이 스크립트는 배포할 때만 쓴다.
예전 버전 exe는 지우지 않고 남겨 둔다.
"""

import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "target" / "dist"
LICENSES = ROOT / "THIRD_PARTY_LICENSES.txt"


def main():
    package = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    name, version = package["name"], package["version"]

    # 의존성이 바뀌었을 수 있으니 라이선스 고지를 다시 만든다(저장소의 THIRD_PARTY_LICENSES.txt도 갱신된다).
    subprocess.run([sys.executable, ROOT / "tools" / "third_party_licenses.py"], check=True, cwd=ROOT)
    subprocess.run(["cargo", "build", "--release"], check=True, cwd=ROOT)

    DIST.mkdir(parents=True, exist_ok=True)
    exe = DIST / f"{name}-v{version}-windows-x64.exe"
    shutil.copy2(ROOT / "target" / "release" / f"{name}.exe", exe)
    shutil.copy2(LICENSES, DIST / LICENSES.name)
    print(f"배포 파일: {exe}")
    print(f"라이선스 고지: {DIST / LICENSES.name}")


if __name__ == "__main__":
    sys.exit(main())
