"""Run the romancal ExposurePipeline step by step on the real raw WFI03 file, timing each step and keeping
a snapshot of the image after each one (downsampled frame, full-resolution crop and two pixel ramps).

Usage: .venv/bin/python tools/run_steps.py [--dynamic] [--profile]
  without --profile: plain timing run, writes assets/data/steps/*.npy and assets/data/steps.json
  with --profile:    same steps under cProfile, writes assets/data/profile.json (time by package / compiled code)
"""
import cProfile, json, os, platform, pstats, sys, time
os.environ.setdefault('CRDS_SERVER_URL', 'https://roman-crds.stsci.edu')
os.environ.setdefault('CRDS_PATH', os.path.abspath('assets/data/crds'))
import numpy as np
import roman_datamodels as rdm
import romancal, stcal
from romancal.pipeline import ExposurePipeline

RAW = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_uncal.asdf'
OUT = 'assets/data/steps'
STEPS = ['dq_init', 'saturation', 'refpix', 'dark_decay', 'wfi18_transient', 'linearity', 'rampfit',
         'dark_current', 'assign_wcs', 'photom', 'flatfield']
# science-pixel coordinates (4088 frame) of the jump pixel and its clean neighbour from the reel (scene_ramp.json);
# the raw cube carries a 4-pixel reference border, so raw index = science index + 4
PIXELS = {'jump': (3810, 3648), 'normal': (3804, 3642)}
WEIGHT_MODE = 'dynamic' if '--dynamic' in sys.argv else 'default'
CROP = (slice(1800, 2400), slice(1800, 2400))  # 600x600 science-pixel window


def frame_of(model):
    """2-D science image of the model as it is after a step: last read for ramps, slope for images."""
    data = np.asarray(model.data)
    if data.ndim == 3:
        img = data[-1].astype(np.float32)
        if img.shape[0] == 4096:
            img = img[4:-4, 4:-4]
        return img, 'last_read'
    return data.astype(np.float32), 'slope'


def ramps_of(model):
    data = np.asarray(model.data)
    if data.ndim != 3:
        return {k: float(data[y, x]) for k, (y, x) in PIXELS.items()}
    off = 4 if data.shape[1] == 4096 else 0
    return {k: [float(v) for v in data[:, y + off, x + off]] for k, (y, x) in PIXELS.items()}


def block_mean(img, n=4):
    h, w = (img.shape[0] // n) * n, (img.shape[1] // n) * n
    return np.nanmean(img[:h, :w].reshape(h // n, n, w // n, n), axis=(1, 3))


def run(snapshots=True):
    os.makedirs(OUT, exist_ok=True)
    pipe = ExposurePipeline()
    # match the official configuration: CRDS pars-refpixstep_0001 sets weight_mode='default' (code default is 'dynamic')
    pipe.refpix.weight_mode = WEIGHT_MODE
    model = rdm.open(RAW)
    record = []
    if snapshots:
        img, kind = frame_of(model)
        np.save(f'{OUT}/00_raw_small.npy', block_mean(img))
        np.save(f'{OUT}/00_raw_crop.npy', img[CROP])
        record.append({'step': 'raw', 'seconds': 0.0, 'kind': kind, 'ramps': ramps_of(model),
                       'median': float(np.nanmedian(img))})
    for i, name in enumerate(STEPS, 1):
        step = getattr(pipe, name)
        t0 = time.perf_counter()
        model = step.run(model)
        sec = time.perf_counter() - t0
        entry = {'step': name, 'seconds': round(sec, 2)}
        if snapshots:
            img, kind = frame_of(model)
            np.save(f'{OUT}/{i:02d}_{name}_small.npy', block_mean(img))
            np.save(f'{OUT}/{i:02d}_{name}_crop.npy', img[CROP])
            entry.update(kind=kind, ramps=ramps_of(model), median=float(np.nanmedian(img)))
        record.append(entry)
        print(f'{name:16s} {sec:7.2f} s', flush=True)
    return record, model


if __name__ == '__main__':
    meta = {'romancal': romancal.__version__, 'stcal': stcal.__version__, 'numpy': np.__version__,
            'machine': platform.platform(), 'input': os.path.basename(RAW), 'crop_science_pixels': [1800, 2400, 1800, 2400],
            'pixels_science_yx': PIXELS, 'refpix_weight_mode': WEIGHT_MODE}
    if '--profile' in sys.argv:
        prof = cProfile.Profile()
        prof.enable()
        record, _ = run(snapshots=False)
        prof.disable()
        stats = pstats.Stats(prof).stats
        by_pkg, compiled, python = {}, 0.0, 0.0
        for (fname, _line, func), (_cc, _nc, tt, _ct, _callers) in stats.items():
            if fname == '~' or fname.startswith('<'):
                compiled += tt  # built-ins, numpy ufuncs/methods, Cython/C extension functions
                pkg = 'compiled (C / numpy / Cython)'
            else:
                python += tt
                parts = fname.split('site-packages/')
                pkg = parts[1].split('/')[0] if len(parts) > 1 else os.path.basename(fname)
            by_pkg[pkg] = by_pkg.get(pkg, 0.0) + tt
        top = sorted(((v, k) for k, v in by_pkg.items()), reverse=True)[:15]
        funcs = sorted(((v[2], f'{k[0].split("site-packages/")[-1]}:{k[2]}') for k, v in stats.items()), reverse=True)[:25]
        total = compiled + python
        json.dump({**meta, 'steps': record, 'total_tottime_s': round(total, 1),
                   'compiled_s': round(compiled, 1), 'python_s': round(python, 1),
                   'compiled_pct': round(100 * compiled / total, 1),
                   'by_package_s': {k: round(v, 1) for v, k in top},
                   'top_functions_tottime_s': [[f, round(t, 2)] for t, f in funcs]},
                  open('assets/data/profile.json', 'w'), indent=1)
    else:
        record, model = run()
        model.save(f'{OUT}/my_cal_{WEIGHT_MODE}.asdf')
        json.dump({**meta, 'steps': record, 'total_seconds': round(sum(r['seconds'] for r in record), 1)},
                  open(f'assets/data/steps_{WEIGHT_MODE}.json', 'w'), indent=1)
