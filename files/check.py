#!/usr/bin/env python3
"""Tells which files of other projects have a newer version. Changes nothing.

Run it before every instruction on the project, as AGENTS.md says. Whatever cannot be reached stays as it
is, since the app and its builds use our own copies.
"""
import json
import re
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The state of the repositories when the models were copied.
MODELS = {
    'Helsinki-NLP/opus-mt-ja-en': 'f274100e09b7bea805e51cb807452c2e51366f6a',
    'Helsinki-NLP/opus-mt-zh-en': '98e1ce19b0864c30237324fcf01b91217f3b81e1',
    'Helsinki-NLP/opus-mt-ko-en': 'a96286129cc32e334f987c61046124c9c9da1eb7',
    'Xenova/opus-mt-ja-en': '1a906cfaaf7c8f4193f67f5885c082aa6dbd9d16',
    'Xenova/opus-mt-zh-en': '39d480d52a9ea3065a1f117adfe4dbc55de10e6f',
    'Xenova/opus-mt-ko-en': 'd9fa1ac6008242100fecb4fff9b0a5917a1be81f',
}


def get(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'curl/8'})
    with urllib.request.urlopen(request, timeout=20) as response:
        return response.geturl(), response.read().decode('utf-8', 'replace')


def ours(file, pattern):
    return re.search(pattern, (ROOT / file).read_text('utf-8')).group(1)


def github(repo):
    return get(f'https://github.com/{repo}/releases/latest')[0].rsplit('/', 1)[1]


def bepinex_6():
    page = get('https://builds.bepinex.dev/projects/bepinex_be')[1]
    return max(re.findall(r'/projects/bepinex_be/(\d+)/', page), key=int)


def cpp2il():
    index = json.loads(get('https://nuget.samboy.dev/v3/index.json')[1])
    base = next(r['@id'] for r in index['resources']
                if r['@type'].startswith('PackageBaseAddress'))
    url = f"{base.rstrip('/')}/samboy063.libcpp2il/index.json"
    versions = json.loads(get(url)[1])['versions']
    return max(versions, key=lambda v: [int(n) for n in re.findall(r'\d+', v)])


def core():
    base = 'https://dl.google.com/dl/android/maven2/androidx/core/core'
    versions = re.findall(r'<version>([\d.]+)</version>', get(f'{base}/maven-metadata.xml')[1])
    return max(versions, key=lambda v: [int(n) for n in v.split('.')])


def model(name):
    return json.loads(get(f'https://huggingface.co/api/models/{name}')[1])['sha']


SUMS = 'files/SHA256SUMS'
CHECKS = [
    ('BepInEx 5 (Unity Mono)', ours(SUMS, r'win_x64_(5[\d.]+)\.zip'),
     lambda: github('BepInEx/BepInEx').lstrip('v')),
    ('BepInEx 6 (Unity IL2CPP), build', ours(SUMS, r'be\.(\d+)\.zip'), bepinex_6),
    ('UE4SS (Unreal)', ours(SUMS, r'UE4SS_v([\d.]+)\.zip'),
     lambda: github('UE4SS-RE/RE-UE4SS').lstrip('v')),
    ('Cpp2IL (Unity IL2CPP)',
     ours('bridges_src/unity/Cpp2IL-LICENSE.txt', r'build (\S+)'), cpp2il),
    ('androidx.core (Android)', ours('android/build.sh', r'core-([\d.]+)\.aar'), core),
    ('GameNative Proton (Android)',
     ours('src/android_proton.rs', r'const CURRENT: &str = "([^"]+)"'),
     lambda: github('GameNative/proton-wine')),
] + [(f'Model {name}', sha, lambda name=name: model(name)) for name, sha in MODELS.items()]


def check(entry):
    name, own, latest = entry
    try:
        found = latest()
    except Exception as error:
        return f'?  {name}: no answer ({error}). {own[:26]} stays.'
    if found == own:
        return f'   {name}: {own[:26]} is the latest'
    return f'!  {name}: {found[:40]} is out, we have {own[:26]}'


if __name__ == '__main__':
    with ThreadPoolExecutor() as pool:
        print('\n'.join(pool.map(check, CHECKS)))
