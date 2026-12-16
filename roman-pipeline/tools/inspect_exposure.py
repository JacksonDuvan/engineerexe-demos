"""Measure facts about one real Roman WFI exposure (raw L1 + STScI-calibrated L2) downloaded from MAST."""
import io, json, os
import asdf, numpy as np
from astropy.io import fits

BASE = 'assets/data/mast/r0100902005001006001_0003_wfi03_f158_'
F_RAW = asdf.open(BASE + 'uncal.asdf', lazy_load=True)
raw = F_RAW['roman']
F_CAL = asdf.open(BASE + 'cal.asdf', lazy_load=True)
cal = F_CAL['roman']
reads = np.asarray(raw['data'])
exp = raw['meta']['exposure']

def rice_bytes(arr):
    """Lossless RICE_1 tile compression (astropy FITS); returns compressed bytes after a round-trip equality check."""
    hdu = fits.CompImageHDU(arr, compression_type='RICE_1')
    buf = io.BytesIO(); fits.HDUList([fits.PrimaryHDU(), hdu]).writeto(buf)
    size = buf.tell(); buf.seek(0)
    with fits.open(buf) as h:
        assert np.array_equal(np.asarray(h[1].data), arr), 'Rice round-trip is not lossless'
    return size

# Rice on the raw reads, and on read-to-read differences (what a ramp mostly carries)
raw_bytes = reads.nbytes
rice_reads = sum(rice_bytes(r) for r in reads)
diffs = np.diff(reads.astype(np.int32), axis=0)  # int32: no clipping, fully lossless
rice_diffs = rice_bytes(reads[0]) + sum(rice_bytes(d) for d in diffs)

jumps = np.asarray(cal['jump_indices'])  # rows = (resultant, y, x): one flagged jump per pixel per read
from scipy import ndimage
groups = 0
for r in np.unique(jumps[:, 0]):
    m = np.zeros((4088, 4088), bool); sel = jumps[jumps[:, 0] == r]
    m[sel[:, 1].clip(0, 4087), sel[:, 2].clip(0, 4087)] = True
    groups += ndimage.label(m, structure=np.ones((3, 3)))[1]
dq = np.asarray(cal['dq'])
cat = cal['meta'].get('source_catalog', {})
out = {
    'file_uncal_bytes': os.path.getsize(BASE + 'uncal.asdf'),
    'file_cal_bytes': os.path.getsize(BASE + 'cal.asdf'),
    'detector': raw['meta']['instrument']['detector'],
    'filter': raw['meta']['instrument']['optical_element'],
    'start_time': str(exp['start_time']), 'exposure_time_s': float(exp['exposure_time']),
    'frame_time_s': float(exp['frame_time']), 'n_reads': int(reads.shape[0]),
    'read_shape': list(reads.shape[1:]), 'dtype': str(reads.dtype),
    'raw_reads_bytes_uncompressed': int(raw_bytes),
    'raw_reads_bytes_rice': int(rice_reads), 'rice_ratio_reads': round(raw_bytes / rice_reads, 2),
    'raw_reads_bytes_rice_on_diffs': int(rice_diffs), 'rice_ratio_diffs': round(raw_bytes / rice_diffs, 2),
    'cal_shape': list(np.asarray(cal['data']).shape),
    'jump_indices_count': int(jumps.shape[0]),
    'jump_unique_pixels': int(len({(int(y), int(x)) for _, y, x in jumps})),
    'jump_connected_groups_8conn_per_resultant': int(groups),
    'astropy_version': __import__('astropy').__version__, 'numpy_version': np.__version__,
    'pixels_with_any_dq_flag': int((dq != 0).sum()),
    'calibration_software_version': str(cal['meta']['calibration_software_version']),
    'origin': str(cal['meta']['origin']),
    'cal_steps': dict(cal['meta']['cal_step']),
    'source_catalog_meta': {k: str(v) for k, v in dict(cat).items()} if hasattr(cat, 'keys') else str(cat),
}
json.dump(out, open('assets/data/exposure.json', 'w'), indent=1)
print(json.dumps(out, indent=1))
