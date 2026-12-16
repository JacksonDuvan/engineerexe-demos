"""Run the official Roman ExposurePipeline (romancal) on one real raw WFI exposure from MAST, and time it."""
import json, os, platform, time
from importlib.metadata import version
os.environ.setdefault('CRDS_SERVER_URL', 'https://roman-crds.stsci.edu')
os.environ.setdefault('CRDS_PATH', os.path.abspath('assets/data/crds'))
import romancal
from romancal.pipeline import ExposurePipeline

RAW = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_uncal.asdf'
t0 = time.perf_counter()
ExposurePipeline.call(RAW, save_results=True, output_dir='assets/data/run')
elapsed = time.perf_counter() - t0
out = {'romancal': romancal.__version__, 'input': os.path.basename(RAW), 'seconds_including_crds_download': round(elapsed, 1),
       'machine': platform.platform(), 'cpu': platform.processor(),
       'versions': {p: version(p) for p in ('romancal', 'roman_datamodels', 'stcal', 'crds', 'asdf', 'numpy', 'astropy', 'scipy')}}
json.dump(out, open('assets/data/pipeline_run.json', 'w'), indent=1)
print(out)
