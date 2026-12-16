"""List the CRDS reference files my calibrated image used, with their size on disk and detector.
Writes assets/data/ref_files.json."""
import json, os
import roman_datamodels as rdm

CRDS = 'assets/data/crds/references/roman/wfi/'
cal = rdm.open('assets/data/repeat/run1/r0100902005001006001_0003_wfi03_f158_cal.asdf')
files = []
for kind, ref in dict(cal.meta.ref_file).items():
    if isinstance(ref, str) and ref.startswith('crds://'):
        name = ref[len('crds://'):]
        m = rdm.open(CRDS + name)
        files.append({'type': kind, 'file': name, 'mb': round(os.path.getsize(CRDS + name) / 1e6, 1),
                      'detector': str(m.meta.instrument.get('detector', '')),
                      'description': str(m.meta.get('description', ''))[:300]})
total = sum(f['mb'] for f in files)
lin = sum(f['mb'] for f in files if f['type'] in ('linearity', 'inverselinearity'))
coeffs = list(rdm.open(CRDS + next(f['file'] for f in files if f['type'] == 'linearity')).coeffs.shape)
out = {'n_files': len(files), 'total_mb': round(total, 1), 'linearity_pair_mb': round(lin, 1),
       'linearity_coeffs_shape': coeffs, 'raw_mb': 514.2, 'ratio_to_raw': round(total / 514.2, 2), 'files': files}
json.dump(out, open('assets/data/ref_files.json', 'w'), indent=1)
print({k: v for k, v in out.items() if k != 'files'})
