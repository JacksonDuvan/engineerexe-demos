"""Where and how big are the pixels where my calibrated image differs from the official one?
Writes assets/data/diff_official.json."""
import json
import numpy as np
import roman_datamodels as rdm

CAL = 'r0100902005001006001_0003_wfi03_f158_cal.asdf'
mine, off = rdm.open('assets/data/repeat/run1/' + CAL), rdm.open('assets/data/mast/' + CAL)
a, b, dq = np.array(mine.data), np.array(off.data), np.array(off.dq)
f = np.isfinite(a) & np.isfinite(b)
d = (a != b) & f
ulp = np.abs(a.view(np.int32).astype(np.int64) - b.view(np.int32).astype(np.int64))[d]
rel = np.abs(a - b)[d] / np.abs(b[d])
ys, xs = np.nonzero(d)
out = {'dtype': str(a.dtype), 'pixels': int(f.sum()), 'pixels_different': int(d.sum()),
       'median_rel_difference': float(np.median(rel)), 'p99_rel_difference': float(np.percentile(rel, 99)),
       'max_abs_difference': float(np.abs(a - b)[d].max()), 'median_ulp': float(np.median(ulp)),
       'frac_with_dq_flag_different': float(np.mean(dq[d] > 0)), 'frac_with_dq_flag_all': float(np.mean(dq[f] > 0)),
       'value_percentiles_10_50_90_99_all': np.percentile(b[f], [10, 50, 90, 99]).tolist(),
       'value_percentiles_10_50_90_99_different': np.percentile(b[d], [10, 50, 90, 99]).tolist(),
       'rows_p5_p50_p95': np.percentile(ys, [5, 50, 95]).tolist(), 'cols_p5_p50_p95': np.percentile(xs, [5, 50, 95]).tolist()}
np.save('assets/data/diff_mask.npy', np.packbits(d))
json.dump(out, open('assets/data/diff_official.json', 'w'), indent=1)
print(out)
