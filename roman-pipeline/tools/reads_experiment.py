"""Why read each pixel many times (14 in this exposure)? Compare two slope estimators on the same real, corrected ramps:
  - two reads only (last minus first, like a camera that takes one exposure),
  - a straight-line fit through all 14 reads.
Run on the real WFI03 file after the official dq_init, saturation, refpix and linearity steps.

Noise test: in a 600x600 patch of faint pixels (no DQ flags, no jumps, low signal), the spread of slopes across
pixels is sky shot noise (same for both estimators) plus read noise (lower when more reads are used). Robust spread
= 1.4826 * MAD. Jump test: the reel's jump pixel, slope with two reads vs fit on the segment before the jump.

Writes assets/data/reads_experiment.json.
"""
import json, os
os.environ.setdefault('CRDS_SERVER_URL', 'https://roman-crds.stsci.edu')
os.environ.setdefault('CRDS_PATH', os.path.abspath('assets/data/crds'))
import numpy as np
import roman_datamodels as rdm
from romancal.pipeline import ExposurePipeline

RAW = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_uncal.asdf'
pipe = ExposurePipeline()
pipe.refpix.weight_mode = 'default'  # official configuration (CRDS pars-refpixstep_0001)
m = rdm.open(RAW)
for name in ['dq_init', 'saturation', 'refpix', 'dark_decay', 'linearity']:
    m = getattr(pipe, name).run(m)

cube = np.asarray(m.data, dtype=np.float64)          # (14, 4096, 4096) after linearity, DN
n = cube.shape[0]
off = 4 if cube.shape[1] == 4096 else 0
frame_time = float(m.meta.exposure.frame_time)
t = np.arange(n) * frame_time

ys, xs = slice(1800 + off, 2400 + off), slice(1800 + off, 2400 + off)
patch = cube[:, ys, xs].reshape(n, -1)
gdq = np.asarray(m.groupdq)[:, ys, xs].reshape(n, -1)
pdq = np.asarray(m.pixeldq)[ys, xs].reshape(-1)
clean = (gdq.max(axis=0) == 0) & (pdq == 0)

two = (patch[-1] - patch[0]) / (t[-1] - t[0])
tc = t - t.mean()
fit = (tc[:, None] * (patch - patch.mean(axis=0))).sum(axis=0) / (tc ** 2).sum()

# select the fainter half by the 7x7 median of the NEIGHBOURS (independent of each pixel's own noise), so neither
# estimator's distribution is truncated by the selection (selecting by fit itself inflated the ratio to 2.06x)
from scipy.ndimage import median_filter
fp = np.ones((7, 7), bool); fp[3, 3] = False  # neighbours only, centre excluded
ref = median_filter(fit.reshape(600, 600), footprint=fp).reshape(-1)
faint = clean & (ref < np.nanpercentile(ref[clean], 50))
def robust_std(v):
    v = v[np.isfinite(v)]
    return float(1.4826 * np.median(np.abs(v - np.median(v))))

s_two, s_fit = robust_std(two[faint]), robust_std(fit[faint])
s_two_all, s_fit_all = robust_std(two[clean]), robust_std(fit[clean])
# read-noise-only prediction: per-read noise from second differences of the clean ramps
d2 = np.diff(patch[:, faint], n=2, axis=0)
rn = robust_std(d2.reshape(-1)) / np.sqrt(6)
sig_two_rn = np.sqrt(2) * rn / (t[-1] - t[0])
sig_fit_rn = rn / np.sqrt((tc ** 2).sum())

# jump pixel from the reel (science coords 3810, 3648); flagged at resultant index 9 (0-based) in scene_ramp.json
jy, jx = 3810 + off, 3648 + off
ramp = cube[:, jy, jx]
k = 9
jump_two = (ramp[-1] - ramp[0]) / (t[-1] - t[0])
before = np.polyfit(t[:k], ramp[:k], 1)[0]
after = np.polyfit(t[k:], ramp[k:], 1)[0]

out = {
    'input': os.path.basename(RAW), 'steps_applied': ['dq_init', 'saturation', 'refpix', 'dark_decay', 'linearity'],
    'n_reads': n, 'frame_time_s': frame_time, 'patch_science_pixels': [1800, 2400, 1800, 2400],
    'pixels_clean': int(clean.sum()), 'pixels_used_faint_half': int(faint.sum()),
    'median_slope_dn_s_faint': float(np.median(fit[faint])),
    'spread_two_reads_dn_s': round(s_two, 4), 'spread_fit_14_dn_s': round(s_fit, 4),
    'noise_ratio_two_over_fit': round(s_two / s_fit, 2),
    'selection': '7x7 neighbour median, fainter half of clean pixels',
    'spread_two_reads_all_clean_dn_s': round(s_two_all, 4), 'spread_fit_14_all_clean_dn_s': round(s_fit_all, 4),
    'noise_ratio_all_clean': round(s_two_all / s_fit_all, 2),
    'read_noise_per_read_dn': round(rn, 2), 'noise_ratio_read_noise_only_theory': round(sig_two_rn / sig_fit_rn, 2),
    'jump_pixel_science_yx': [3810, 3648], 'jump_pixel_ramp_dn': [round(v, 1) for v in ramp],
    'jump_slope_two_reads_dn_s': round(float(jump_two), 2),
    'jump_slope_fit_before_dn_s': round(float(before), 2), 'jump_slope_fit_after_dn_s': round(float(after), 2),
    'jump_inflation_ratio': round(float(jump_two / ((before + after) / 2)), 2),
}
json.dump(out, open('assets/data/reads_experiment.json', 'w'), indent=1)
print(json.dumps(out, indent=1))
