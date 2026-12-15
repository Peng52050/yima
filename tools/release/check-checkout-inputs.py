#!/usr/bin/env python3
"""Check literal Rust test-module/asset references and Linux CI test sources."""
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
MODULE = re.compile(
    r'^(?P<attrs>(?:[^\S\n]*#\[[^\n]+\][^\S\n]*\n)*)[^\S\n]*'
    r'(?:pub(?:\([^)]*\))? )?mod (?P<name>\w+);',
    re.MULTILINE,
)
INCLUDE = re.compile(r'^\s*[^/\n]*?include_(?:str|bytes)!\(\s*"([^"]+)"', re.MULTILINE)
PATH_ATTR = re.compile(r'path\s*=\s*"([^"]+)"')


def main() -> int:
    # Include untracked non-ignored files when run locally; all inputs are tracked
    # on CI. This intentionally doesn't interpret computed include! paths.
    inputs = subprocess.check_output(
        ['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard', '*.rs'],
        cwd=ROOT,
    )
    missing = set()
    for name in sorted(set(inputs.decode().split('\0')) - {''}):
        path = ROOT / name
        if not path.is_file():
            missing.add(name)
            continue
        source = path.read_text(encoding='utf-8')
        folder = (
            path.parent
            if path.name in {'mod.rs', 'lib.rs', 'main.rs'}
            or path.parent.name in {'bin', 'examples', 'tests'}
            else path.with_suffix('')
        )
        for match in MODULE.finditer(source):
            override = PATH_ATTR.search(match['attrs'])
            rs_name = match['name']
            choices = (
                [path.parent / override[1]] if override
                else [folder / f'{rs_name}.rs', folder / rs_name / 'mod.rs']
            )
            if not any(candidate.is_file() for candidate in choices):
                missing.add(f'{name}: missing Rust module {rs_name}')
        for match in INCLUDE.finditer(source):
            if not (path.parent / match[1]).is_file():
                missing.add(f'{name}: missing literal include {match[1]}')

    required = {'apps/linux/tests/installation.py', 'apps/linux/tests/surrounding.cpp'}
    cmake = (ROOT / 'apps/linux/fcitx5/CMakeLists.txt').read_text(encoding='utf-8')
    cpp_suite = re.search(r'foreach\(test\s+([^)]*)\)\s*add_executable\(test-\$\{test}', cmake)
    if cpp_suite:
        required |= {f'apps/linux/fcitx5/tests/{test}.cpp' for test in cpp_suite[1].split()}
    else:
        missing.add('Cannot identify the Fcitx5 CMake test group')
    missing |= {name for name in required if not (ROOT / name).is_file()}
    for name in sorted(missing):
        print(name, file=sys.stderr)
    if not missing:
        print('Literal Rust module/includes and Linux CI test inputs are present.')
    return bool(missing)


if __name__ == '__main__':
    sys.exit(main())
