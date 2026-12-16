"""Run the full official ExposurePipeline (as STScI runs it: ExposurePipeline.call, which also loads the CRDS
parameter files) twice on the same raw file, with every reference file already cached, to:
  - time every step without downloads (the reel's first run downloaded catalog files inside source_catalog),
  - check whether two runs on the same Mac give identical pixels (determinism),
  - compare each run with the official STScI product.
Writes assets/data/repeat_runs.json; outputs in assets/data/repeat/run{1,2}/.
"""
import json, logging, os, re, time
os.environ.setdefault('CRDS_SERVER_URL', 'https://roman-crds.stsci.edu')
os.environ.setdefault('CRDS_PATH', os.path.abspath('assets/data/crds'))
os.environ['CRDS_MODE'] = 'local'   # no network: everything must already be cached
import numpy as np
import roman_datamodels as rdm
from romancal.pipeline import ExposurePipeline

RAW = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_uncal.asdf'
OFFICIAL = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_cal.asdf'
STEP_RE = re.compile(r'Step (\w+) done.*?(\d+\.\d+)|Step (\w+) running')


class StepTimer(logging.Handler):
    """Wall time per step from the stpipe log ('Step X running' ... 'Step X done')."""
    def __init__(self):
        super().__init__()
        self.start, self.seconds = {}, {}

    def emit(self, record):
        msg = record.getMessage()
        m = re.match(r'Step (\w+) running', msg)
        if m:
            self.start[m.group(1)] = record.created
        m = re.match(r'Step (\w+) done', msg)
        if m and m.group(1) in self.start:
            self.seconds[m.group(1)] = round(record.created - self.start[m.group(1)], 2)


def compare(a_path, b_path):
    a, b = rdm.open(a_path), rdm.open(b_path)
    x, y = np.asarray(a.data), np.asarray(b.data)
    f = np.isfinite(x) & np.isfinite(y)
    diff = x[f] != y[f]
    rel = np.abs(x[f] - y[f]) / np.maximum(np.abs(y[f]), 1e-12)
    return {'pixels': int(f.sum()), 'pixels_different': int(diff.sum()), 'pct_exact': round(100 * (1 - diff.mean()), 3),
            'max_rel_difference': float(rel.max()), 'dq_equal': bool(np.array_equal(np.asarray(a.dq), np.asarray(b.dq)))}


out = {'runs': []}
for i in (1, 2):
    d = f'assets/data/repeat/run{i}'
    os.makedirs(d, exist_ok=True)
    timer = StepTimer()
    logging.getLogger('stpipe').addHandler(timer)
    t0 = time.perf_counter()
    ExposurePipeline.call(RAW, save_results=True, output_dir=d)
    wall = time.perf_counter() - t0
    logging.getLogger('stpipe').removeHandler(timer)
    out['runs'].append({'run': i, 'wall_seconds': round(wall, 1), 'step_seconds': timer.seconds})
    print(i, round(wall, 1), timer.seconds, flush=True)

cal = 'r0100902005001006001_0003_wfi03_f158_cal.asdf'
out['run1_vs_run2'] = compare(f'assets/data/repeat/run1/{cal}', f'assets/data/repeat/run2/{cal}')
out['run1_vs_official'] = compare(f'assets/data/repeat/run1/{cal}', OFFICIAL)
out['run2_vs_official'] = compare(f'assets/data/repeat/run2/{cal}', OFFICIAL)
if os.path.exists(f'assets/data/run/{cal}'):  # earlier run_pipeline.py output, if present
    out['first_run_vs_run1'] = compare(f'assets/data/run/{cal}', f'assets/data/repeat/run1/{cal}')
json.dump(out, open('assets/data/repeat_runs.json', 'w'), indent=1)
print(json.dumps({k: v for k, v in out.items() if k != 'runs'}, indent=1))
