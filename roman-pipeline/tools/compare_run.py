"""Compare my local romancal run with the STScI-calibrated file, and time each step from the log."""
import json, re, datetime as dt
import asdf, numpy as np
LOG = 'assets/data/run/pipeline.log'
ts = lambda s: dt.datetime.strptime(s[:23], '%Y-%m-%d %H:%M:%S,%f')
steps, start = {}, None
running = {}
for line in open(LOG):
    m = re.search(r'Step (\w+) running', line)
    if m:
        running[m.group(1)] = ts(line)
        if m.group(1) == 'ExposurePipeline': start = ts(line)
    m = re.search(r'Step (\w+) done', line)
    if m and m.group(1) in running:
        steps[m.group(1)] = round((ts(line) - running[m.group(1)]).total_seconds(), 1)
mine_f = asdf.open('assets/data/run/r0100902005001006001_0003_wfi03_f158_cal.asdf', lazy_load=True)
stsci_f = asdf.open('assets/data/mast/r0100902005001006001_0003_wfi03_f158_cal.asdf', lazy_load=True)
a, b = np.asarray(mine_f['roman']['data']), np.asarray(stsci_f['roman']['data'])
ok = np.isfinite(a) & np.isfinite(b) & (np.abs(b) > 0)
rel = np.abs(a[ok] - b[ok]) / np.abs(b[ok])
both = np.isfinite(a) & np.isfinite(b)
differ = int((a[both] != b[both]).sum())
import pyarrow.parquet as pq
first = last = None
for line in open(LOG):
    if 'Step dq_init running' in line and first is None: first = ts(line)
    if 'Step ExposurePipeline done' in line: last = ts(line)
out = {'step_seconds': steps,
       'pipeline_seconds_total': steps.get('ExposurePipeline'),
       'seconds_until_calibrated_image': round(sum(v for k, v in steps.items() if k in ('dq_init','saturation','refpix','dark_decay','wfi18_transient','linearity','rampfit','dark_current','assign_wcs','photom','flatfield')), 1),
       'jumps_mine': int(np.asarray(mine_f['roman']['jump_indices']).shape[0]),
       'jumps_stsci': int(np.asarray(stsci_f['roman']['jump_indices']).shape[0]),
       'pixels_compared': int(ok.sum()),
       'median_relative_difference': float(np.median(rel)),
       'p99_relative_difference': float(np.percentile(rel, 99)),
       'array_equal': bool(np.array_equal(a, b, equal_nan=True)),
       'finite_pixels_both': int(both.sum()), 'pixels_different': differ,
       'pct_pixels_exact': round(100 * (1 - differ / both.sum()), 2),
       'max_abs_difference': float(np.abs(a[both] - b[both]).max()),
       'max_rel_difference': float(rel.max()),
       'nan_mask_equal': bool(np.array_equal(np.isnan(a), np.isnan(b))),
       'dq_equal': bool(np.array_equal(np.asarray(mine_f['roman']['dq']), np.asarray(stsci_f['roman']['dq']))),
       'jump_indices_equal': bool(np.array_equal(np.asarray(mine_f['roman']['jump_indices']), np.asarray(stsci_f['roman']['jump_indices']))),
       'catalog_sources_mine': pq.read_table('assets/data/run/r0100902005001006001_0003_wfi03_f158_cat.parquet').num_rows,
       'wall_seconds_dq_init_to_pipeline_done_includes_crds_downloads_inside_source_catalog': round((last - first).total_seconds(), 1),
       'note': 'seconds_until_calibrated_image = sum of step times dq_init..flatfield (no CRDS downloads happen in those steps); source_catalog downloaded epsf/apcorr/SFD maps during the run'}
json.dump(out, open('assets/data/pipeline_compare.json', 'w'), indent=1); print(json.dumps(out, indent=1))
