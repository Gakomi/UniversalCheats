#!/usr/bin/env python3
"""Writes files/LICENSES.txt, which the app shows and our file releases contain.

Run it after a change of the loaders, models or Rust libraries. It takes every
text from the version that we use, and stops if one cannot be found.
"""
import json
import re
import subprocess
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RAW = 'https://raw.githubusercontent.com/'
SPDX = RAW + 'spdx/license-list-data/main/text/'
GPL3 = SPDX + 'GPL-3.0-only.txt'
APACHE = 'https://www.apache.org/licenses/LICENSE-2.0.txt'
SOURCE = 'source beside our copy: https://github.com/Gakomi/UniversalCheats/releases/tag/files-1'

# What it is part of, its name, license and place, and the paths of its texts.
PROJECTS = [
    ('BepInEx 5.4.23.6, loader for Unity Mono games', [
        ('BepInEx 5.4.23.6', 'MIT', 'BepInEx/BepInEx', ['v5.4.23.6/LICENSE']),
        ('UnityDoorstop 4.6.0', 'LGPL-2.1, ' + SOURCE, 'NeighTools/UnityDoorstop',
         ['v4.6.0/LICENSE']),
        ('HarmonyX', 'MIT', 'BepInEx/HarmonyX', ['v2.10.2/LICENSE']),
        ('Harmony', 'MIT', 'pardeike/Harmony', ['master/LICENSE']),
        ('MonoMod', 'MIT', 'MonoMod/MonoMod', ['v22.07.31.01/LICENSE']),
        ('Mono.Cecil', 'MIT', 'jbevain/cecil', ['master/LICENSE.txt']),
    ]),
    ('BepInEx 6.0.0-be.794, loader for Unity IL2CPP games. It also has the parts of BepInEx 5', [
        ('BepInEx 6.0.0-be.794', 'LGPL-2.1, ' + SOURCE, 'BepInEx/BepInEx',
         ['54792c7c5050542a8ae33ff1b4039c49a1fcf99f/LICENSE']),
        ('Il2CppInterop 1.6.0-ci.1191', 'LGPL-3.0, ' + SOURCE, 'BepInEx/Il2CppInterop',
         ['0d422e3339dc68af78ed8c34361f551bf91717b7/LICENSE', GPL3]),
        ('.NET Runtime 6.0.7 and Microsoft.Extensions.Logging', 'MIT', 'dotnet/runtime',
         ['v6.0.7/LICENSE.TXT', 'v6.0.7/THIRD-PARTY-NOTICES.TXT']),
        ('Cpp2IL, LibCpp2IL, WasmDisassembler and StableNameDotNet, also in the app itself',
         'MIT', 'SamboyCoding/Cpp2IL', ['5dceb929917288f7a956618968da4a9a95e9978f/LICENSE']),
        ('Dobby 1.0.5', 'Apache-2.0', 'BepInEx/Dobby', ['v1.0.5/LICENSE']),
        ('AsmResolver', 'MIT', 'Washi1337/AsmResolver', ['master/LICENSE.md']),
        ('Iced', 'MIT', 'icedland/iced', ['master/LICENSE.txt']),
        ('Capstone.NET', 'MIT', '9ee1/Capstone.NET', ['master/LICENSE']),
        ('Capstone', 'BSD-3-Clause', 'capstone-engine/capstone', ['4.0.2/LICENSE.TXT']),
        ('TerraFX.Interop.Windows', 'MIT', 'terrafx/terrafx.interop.windows', ['main/LICENSE.md']),
        ('AssetRipper.Primitives', 'MIT', 'AssetRipper/AssetRipper.Primitives', ['master/License.md']),
        ('AssetRipper.CIL', 'MIT', 'AssetRipper/AssetRipper.CIL', ['main/LICENSE']),
        ('Disarm', 'MIT', 'SamboyCoding/Disarm', ['master/LICENSE']),
        ('SemanticVersioning', 'MIT', 'adamreeve/semver.net', ['master/LICENSE']),
    ]),
    ('UE4SS 4.0.0, loader for Unreal games', [
        ('UE4SS 4.0.0', 'MIT', 'UE4SS-RE/RE-UE4SS', ['v4.0.0/LICENSE']),
        ('Lua', 'MIT', 'UE4SS-RE/RE-UE4SS', ['v4.0.0/deps/first/LuaRaw/LICENSE']),
        ('patternsleuth', 'MIT OR Apache-2.0', 'trumank/patternsleuth', [APACHE]),
        ('PolyHook 2', 'MIT', 'stevemk14ebr/PolyHook_2_0', ['master/LICENSE']),
        ('Zydis', 'MIT', 'zyantific/zydis', ['master/LICENSE']),
        ('Dear ImGui', 'MIT', 'ocornut/imgui', ['master/LICENSE.txt']),
        ('GLFW 3.3.9', 'Zlib', 'glfw/glfw', ['3.3.9/LICENSE.md']),
        ('glad', 'MIT and others', 'Dav1dde/glad', ['glad2/LICENSE']),
        ('fmt', 'MIT', 'fmtlib/fmt', ['master/LICENSE']),
        ('raw_pdb', 'BSD-2-Clause', 'MolecularMatters/raw_pdb', ['main/LICENSE']),
        ('Tracy', 'BSD-3-Clause', 'wolfpld/tracy', ['master/LICENSE']),
    ]),
    ('Translation models, downloaded when they are needed. The files were not changed', [
        ('OPUS-MT ja-en and ko-en by the Language Technology Research Group at the '
         'University of Helsinki', 'Apache-2.0', 'https://huggingface.co/Helsinki-NLP', [APACHE]),
        ('OPUS-MT zh-en by the same group', 'Apache-2.0 and CC-BY-4.0',
         'https://huggingface.co/Helsinki-NLP/opus-mt-zh-en',
         ['https://creativecommons.org/licenses/by/4.0/legalcode.txt']),
        ('Their tokenizer files, converted by Xenova', 'as above',
         'https://huggingface.co/Xenova', []),
    ]),
    ('Other parts of the app', [
        ('GNU Unifont 16.0.04', 'OFL-1.1', 'https://unifoundry.com/unifont/',
         [ROOT / 'assets/OFL-1.1.txt']),
        ('androidx.core 1.20.0, Android only', 'Apache-2.0',
         'https://developer.android.com/jetpack/androidx', [APACHE]),
    ]),
]
MANIFESTS = ['Cargo.toml', 'bridges_src/genome/Cargo.toml', 'bridges_src/ingame/Cargo.toml']
TARGETS = ['x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc', 'aarch64-linux-android']


class Texts:
    """Every text once, with everything it is for."""

    def __init__(self):
        self.found = {}

    def add(self, text, name):
        text = text.replace('\r', '').replace('\ufeff', '').strip('\n')
        entry = self.found.setdefault(re.sub(r'\s+', ' ', text), (text, []))
        if name not in entry[1]:
            entry[1].append(name)


def fetch(place):
    if isinstance(place, Path):
        return place.read_text('utf-8')
    request = urllib.request.Request(place, headers={'User-Agent': 'curl/8'})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read().decode('utf-8', 'replace')


def crates():
    found = {}
    for manifest in MANIFESTS:
        for target in TARGETS:
            command = ['cargo', 'metadata', '--locked', '--format-version', '1',
                       '--manifest-path', manifest, '--filter-platform', target]
            output = subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE)
            for package in json.loads(output.stdout)['packages']:
                if package['source']:
                    found[package['name'], package['version']] = package
    return [found[key] for key in sorted(found)]


def main():
    texts, lines = Texts(), [
        'UniversalCheats contains or downloads these works of others.',
        'The loaders and models are unchanged copies. The texts are below.', '']
    for title, parts in PROJECTS:
        lines += [title + ':', '']
        for name, license, place, paths in parts:
            url = place if '://' in place else 'https://github.com/' + place
            lines.append(f'- {name}: {license}. {url}')
            for path in paths:
                full = path if isinstance(path, Path) or '://' in path else f'{RAW}{place}/{path}'
                texts.add(fetch(full), name)
        lines.append('')
    lines += ['Rust libraries. Their unchanged source is at https://crates.io:', '']
    general = {}
    for crate in crates():
        name = f"{crate['name']} {crate['version']}"
        names = ', '.join(re.sub(r'\s*<.*?>', '', author) for author in crate['authors'])
        license = crate['license'] or 'see its text'
        lines.append(f'- {name}: {license}' + (f'. {names}' if names else ''))
        files = [path for path in sorted(Path(crate['manifest_path']).parent.iterdir())
                 if path.is_file()
                 and re.match(r'(licen[cs]e|copying|notice|unlicense)', path.name, re.I)]
        for path in files:
            texts.add(path.read_text('utf-8', 'replace'), name)
        # Some packages only name their licenses.
        for own in [] if files else re.findall(r'[A-Z][\w.]*-[\w.-]+|MIT|Zlib', license):
            if own not in general:
                general[own] = fetch(f'{SPDX}{own}.txt')
            texts.add(general[own], name)
    for text, names in texts.found.values():
        lines += ['', '=' * 78, 'For ' + ', '.join(names), '=' * 78, '', text]
    (ROOT / 'files/LICENSES.txt').write_text('\n'.join(lines) + '\n', 'utf-8', newline='\n')
    print(f'{len(texts.found)} texts')


if __name__ == '__main__':
    main()
