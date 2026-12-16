"""Count non-blank lines per language in the cloned Roman ground-software repos and fetch GitHub language bytes."""
import json, os, subprocess, urllib.request, datetime

REPOS = {
    'romancal': 'spacetelescope/romancal',
    'roman_datamodels': 'spacetelescope/roman_datamodels',
    'rad': 'spacetelescope/rad',
    'stcal': 'spacetelescope/stcal',
    'romanisim': 'spacetelescope/romanisim',
    'corgidrp': 'roman-corgi/corgidrp',
    'GalSim': 'GalSim-developers/GalSim',
}
EXT = {'.py': 'Python', '.pyx': 'Cython', '.pxd': 'Cython', '.c': 'C', '.h': 'C/C++ header',
       '.cpp': 'C++', '.hpp': 'C++', '.cc': 'C++', '.yaml': 'YAML', '.rs': 'Rust'}
ROOT = 'assets/data/repos'


def count(path):
    out = {}
    for dp, dn, fn in os.walk(path):
        dn[:] = [d for d in dn if d not in ('.git', 'docs', 'node_modules')]
        for f in fn:
            lang = EXT.get(os.path.splitext(f)[1])
            if not lang:
                continue
            try:
                n = sum(1 for l in open(os.path.join(dp, f), errors='ignore') if l.strip())
            except OSError:
                continue
            out[lang] = out.get(lang, 0) + n
    return out


def github_languages(slug):
    req = urllib.request.Request(f'https://api.github.com/repos/{slug}/languages', headers={'User-Agent': 'code-stats'})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)


result = {'checked': datetime.date.today().isoformat(), 'repos': {}}
for name, slug in REPOS.items():
    p = os.path.join(ROOT, name)
    commit = subprocess.run(['git', '-C', p, 'log', '-1', '--format=%h %cs'], capture_output=True, text=True).stdout.strip()
    try:
        gh = github_languages(slug)
    except Exception as e:  # rate limit or network
        gh = {'error': str(e)}
    total = sum(v for v in gh.values() if isinstance(v, int)) or 1
    result['repos'][name] = {
        'slug': slug, 'commit': commit, 'lines_nonblank': count(p),
        'github_bytes': gh,
        'github_pct': {k: round(100 * v / total, 1) for k, v in gh.items() if isinstance(v, int)},
    }
json.dump(result, open('assets/data/code_stats.json', 'w'), indent=1)
for n, r in result['repos'].items():
    print(n, r['commit'], r['lines_nonblank'], r['github_pct'])
