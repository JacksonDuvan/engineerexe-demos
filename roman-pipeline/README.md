# I calibrated a real Roman Space Telescope image on my Mac

> **Disclaimer.** Our own experiment, made for a video of the Engineer.exe channel. The pipeline is
> [romancal](https://github.com/spacetelescope/romancal), the official Roman calibration pipeline from STScI
> (installed with pip, BSD-3 license); the scripts here only run it, time it and compare its output. Nothing here is
> STScI or NASA code.

We downloaded one real raw exposure from the public [MAST](https://mast.stsci.edu) archive
(`r0100902005001006001_0003_wfi03_f158`: detector WFI03, filter F158, 27 Oct 2026, 14 reads of 4096×4096 uint16,
514 MB), calibrated it with `romancal` on an Apple Silicon Mac and compared the result with the official calibrated
file, pixel by pixel.

| Question | Result | Script → file |
| --- | --- | --- |
| How long does it take? | First run 1,997 s (33 min), almost all of it downloading 2.4 GB of calibration files from CRDS. With everything on disk: 124.6 s and 120.1 s | `run_pipeline.py`, `repeat_runs.py` → `pipeline_run.json`, `repeat_runs.json` |
| Where does the time go? | ramp fit 39.7 s, source catalog 35.6 s, linearity 26.1 s, all other steps 19.6 s. In the calibration steps (dq_init…flatfield), the function with the most self time is `numpy.interp` (17.9 s, the INL lookup in linearity) | `run_steps.py [--profile]` → `steps_default.json`, `profile.json` |
| Is my image the same as the official one? | Bit-for-bit identical in 99.817 % of 16,703,164 pixels; 30,591 differ (median relative difference 4.8e-6). Same DQ mask, same 56,896 jumps | `repeat_runs.py`, `diff_official.py`, `pars_experiment.py` |
| Is it deterministic? | Three full runs on the same Mac give exactly the same pixels | `repeat_runs.py` |
| Does configuration matter? | Running the steps without the CRDS parameter file `pars-refpixstep_0001` (`weight_mode=dynamic`, the code default) gives 234,466 pixels different from the official image; with it, 0 different from the full run | `run_steps.py [--dynamic]`, `pars_experiment.py` |
| Why read each pixel many times? (this exposure: 14 reads) | Slope from first and last read only: 1.46× the noise of a line fit through all 14 (faint clean sky pixels). One pixel in this exposure hit by a cosmic ray looks twice as bright with two reads (121.6 vs ~60 DN/s) | `reads_experiment.py` → `reads_experiment.json` |
| How big is the calibration? | 15 reference files, 2,403.8 MB (4.7× the raw file); linearity + inverse linearity alone 1.4 GB | `ref_files.py` → `ref_files.json` |
| Lossless compression of the reads | Rice (astropy RICE_1) on the first read plus the 13 read-to-read differences: 2.54× smaller. Not the exact on-board scheme (on board, averaged resultants are compressed) | `inspect_exposure.py` → `exposure.json` |

Our most likely explanation for the 30,591 pixels is single-precision rounding with a different CPU or library
build; the files do not carry enough information to prove it.

## Run it

```bash
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
.venv/bin/python tools/download_mast.py      # raw + official calibrated file (~1 GB) into assets/data/mast/
.venv/bin/python tools/run_pipeline.py       # first run: downloads the CRDS reference files (~2.4 GB)
.venv/bin/python tools/repeat_runs.py        # two more runs, offline, timed per step
.venv/bin/python tools/run_steps.py          # step by step (add --dynamic or --profile)
.venv/bin/python tools/compare_run.py && .venv/bin/python tools/diff_official.py && .venv/bin/python tools/pars_experiment.py
.venv/bin/python tools/reads_experiment.py && .venv/bin/python tools/ref_files.py && .venv/bin/python tools/inspect_exposure.py
```

Run everything from this folder. The scripts write to `assets/data/` (ignored by git); `results/` holds the JSON from
our runs (romancal 1.2.0, stcal 1.21.0, numpy 2.5.5, CRDS context `roman_0104.pmap`, macOS on Apple Silicon).
`count_code.py` (language share of the Roman ground-software repos) expects clones of those repos in
`assets/data/repos/`.

`results/profile.json` was recorded before `run_steps.py` pinned `weight_mode=default`, so its refpix step ran
with `dynamic` (13.3 s instead of ~6 s); the other functions, including `numpy.interp` and stcal, are unaffected.

Your times will differ; the pixel comparison with the official file is the interesting part to reproduce.
