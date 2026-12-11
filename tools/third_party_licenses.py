"""실행 파일에 들어가는 외부 라이브러리의 라이선스 고지를 THIRD_PARTY_LICENSES.txt로 모은다.

릴리스에 exe와 함께 올린다(MIT·Apache-2.0 등은 바이너리를 배포할 때 라이선스 문구를 함께 제공해야 한다).
의존성이 바뀌면 다시 실행한다:  python tools/third_party_licenses.py

- 대상: Windows 빌드에서 일반 의존성(normal)으로 이어지는 패키지. 빌드 전용(build-dependencies)과 개발 전용은 뺀다.
- 각 패키지 폴더의 LICENSE*, LICENCE*, COPYING*, NOTICE* 파일을 싣는다. 같은 문구는 한 번만 싣고 쓰는 패키지를 나열한다.
- 그런 파일이 없으면 하위 폴더의 라이선스 문서(예: 글꼴의 OFL.txt)를 찾고, 그래도 없으면
  표기된 라이선스(OR이면 하나를 고름)의 표준 문구를 다른 패키지에서 가져와 붙인다.
"""

import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
OUTPUT = Path(__file__).resolve().parent.parent / "THIRD_PARTY_LICENSES.txt"
LICENSE_PREFIXES = ("license", "licence", "copying", "notice")
# 저작권자 이름 없이 그대로 쓸 수 있는 표준 문구를 알아볼 표시. MIT·BSD는 저작권자마다 문구가 달라 쓰지 않는다.
STANDARD_TEXT_MARKERS = {
    "Apache-2.0": "Version 2.0, January 2004",
    "BSL-1.0": "Boost Software License - Version 1.0",
}


def load_metadata():
    output = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET],
        check=True,
        capture_output=True,
    ).stdout
    return json.loads(output)


def shipped_packages(metadata):
    """루트에서 일반 의존성만 따라가며 닿는 패키지 id들. 루트 자신은 뺀다."""
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    seen, stack = set(), [root]
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            is_normal = any(kind["kind"] is None for kind in dep["dep_kinds"])
            if is_normal and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                stack.append(dep["pkg"])
    return seen


def license_files(package):
    directory = Path(package["manifest_path"]).parent
    files = {path for path in directory.iterdir() if path.is_file() and path.name.lower().startswith(LICENSE_PREFIXES)}
    if package.get("license_file"):
        files.add(directory / package["license_file"])
    if not files:
        # 글꼴처럼 하위 폴더에 라이선스 문서를 둔 패키지.
        for path in directory.glob("*/*.txt"):
            head = path.read_text(encoding="utf-8", errors="replace")[:3000].lower()
            if "license" in head or "licence" in head:
                files.add(path)
    return sorted(files)


def standard_text(users_by_text, spdx_id):
    """다른 패키지가 실은 문구 중 spdx_id의 표준 문구. 가장 많이 쓰인 것을 고른다."""
    marker = STANDARD_TEXT_MARKERS[spdx_id]
    candidates = [(len(users), text) for text, users in users_by_text.items() if marker in text]
    return max(candidates)[1] if candidates else None


def chosen_standard_license(expression):
    """"MIT OR Apache-2.0" 같은 표기에서 표준 문구를 붙일 수 있는 라이선스 하나를 고른다. AND가 있으면 고를 수 없다."""
    if not expression or " AND " in expression:
        return None
    for spdx_id in expression.replace("(", " ").replace(")", " ").split(" OR "):
        if spdx_id.strip() in STANDARD_TEXT_MARKERS:
            return spdx_id.strip()
    return None


def main():
    metadata = load_metadata()
    shipped = shipped_packages(metadata)
    packages = sorted(
        (package for package in metadata["packages"] if package["id"] in shipped),
        key=lambda package: (package["name"].lower(), package["version"]),
    )

    users_by_text = defaultdict(list)
    without_files = []
    for package in packages:
        label = f'{package["name"]} {package["version"]} ({package.get("license") or "라이선스 표기 없음"})'
        files = license_files(package)
        if not files:
            without_files.append(package)
        for path in files:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            users_by_text[text].append(label)

    # 파일이 없는 패키지는 다른 패키지가 실은 표준 문구를 붙인다. 모든 패키지를 다 읽은 뒤에 해야 후보가 모인다.
    unresolved = []
    for package in without_files:
        spdx_id = chosen_standard_license(package.get("license"))
        text = spdx_id and standard_text(users_by_text, spdx_id)
        if text:
            users_by_text[text].append(f'{package["name"]} {package["version"]} ({package["license"]} 중 {spdx_id} 선택)')
        else:
            unresolved.append(f'{package["name"]} {package["version"]} ({package.get("license") or "라이선스 표기 없음"})')

    lines = [
        "md_light 실행 파일에 포함된 외부 라이브러리의 라이선스 고지",
        "이 파일은 tools/third_party_licenses.py로 만들었습니다.",
        "",
        "egui_term은 md_light에 맞게 일부 수정해 사용합니다(수정 내용: vendor/egui_term/Cargo.toml).",
        "",
        f"포함된 라이브러리 {len(packages)}개:",
        *(f'  {p["name"]} {p["version"]} - {p.get("license") or "?"}' for p in packages),
        "",
    ]
    for text, users in users_by_text.items():
        lines += ["=" * 80, "다음 라이브러리에 적용:", *(f"  {user}" for user in sorted(set(users))), "-" * 80, text, ""]
    if unresolved:
        lines += [
            "=" * 80,
            "라이선스 문구를 찾지 못한 라이브러리(위 목록의 라이선스 표기를 따릅니다):",
            *(f"  {label}" for label in unresolved),
            "",
        ]
    OUTPUT.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"{OUTPUT.name}: 라이브러리 {len(packages)}개, 라이선스 문구 {len(users_by_text)}종, 문구 못 찾음 {len(unresolved)}개")
    for label in unresolved:
        print("  문구 못 찾음:", label)


if __name__ == "__main__":
    sys.exit(main())
