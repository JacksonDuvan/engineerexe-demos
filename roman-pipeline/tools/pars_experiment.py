"""Effect of the CRDS parameter file roman_wfi_pars-refpixstep_0001 (weight_mode='default') and extra checks:
compares the step-by-step runs (weight_mode default / dynamic) with the full official-config run (run1) and the
official STScI product, including NaN masks, DQ and jump_indices; records software versions.
Writes assets/data/pars_experiment.json."""
import json
import numpy as np
import roman_datamodels as rdm, romancal, stcal, crds

CAL = 'r0100902005001006001_0003_wfi03_f158_cal.asdf'
P = {'step_default': 'assets/data/steps/my_cal_default.asdf', 'step_dynamic': 'assets/data/steps/my_cal_dynamic.asdf',
     'run1': 'assets/data/repeat/run1/' + CAL, 'run2': 'assets/data/repeat/run2/' + CAL, 'official': 'assets/data/mast/' + CAL}
M = {k: rdm.open(v) for k, v in P.items()}


def cmp(a, b):
    x, y = np.array(M[a].data), np.array(M[b].data)
    f = np.isfinite(x) & np.isfinite(y)
    out = {'pixels': int(f.sum()), 'pixels_different': int((x[f] != y[f]).sum()),
           'pct_exact': round(100 * float(np.mean(x[f] == y[f])), 3),
           'nan_mask_equal': bool(np.array_equal(np.isnan(x), np.isnan(y))),
           'dq_equal': bool(np.array_equal(np.array(M[a].dq), np.array(M[b].dq)))}
    return out


def jumps(k):
    m = M[k]
    for path in ('jump_indices',):
        if path in m:
            return np.array(m[path])
    return None


out = {'versions': {'romancal': romancal.__version__, 'stcal': stcal.__version__, 'numpy': np.__version__,
                    'crds_client': crds.__version__},
       'official_meta': {'calibration_software_version': str(M['official'].meta.calibration_software_version),
                         'crds': dict(M['official'].meta.ref_file)['crds']},
       'pars_refpix': {'file': 'roman_wfi_pars-refpixstep_0001.asdf', 'date': '2026-12-01T16:01:37', 'weight_mode': 'default',
                       'code_default': 'dynamic'}}
for a, b in [('step_dynamic', 'official'), ('step_default', 'official'), ('step_default', 'run1'), ('step_dynamic', 'run1'),
             ('run1', 'run2'), ('run1', 'official')]:
    out[f'{a}_vs_{b}'] = cmp(a, b)
ji = {k: jumps(k) for k in ('run1', 'run2', 'official')}
if all(v is not None for v in ji.values()):
    out['jump_indices_rows'] = {k: int(len(v)) for k, v in ji.items()}
    out['jump_indices_equal_run1_official'] = bool(np.array_equal(ji['run1'], ji['official']))
    out['jump_indices_equal_run1_run2'] = bool(np.array_equal(ji['run1'], ji['run2']))
json.dump(out, open('assets/data/pars_experiment.json', 'w'), indent=1, default=str)
print(json.dumps(out, indent=1, default=str))
