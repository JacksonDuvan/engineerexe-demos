"""Download the raw (L1 uncal) and the official calibrated (L2 cal) Roman WFI03 exposure from the public MAST archive."""
import os, urllib.request

NAME = 'r0100902005001006001_0003_wfi03_f158_'
URL = 'https://mast.stsci.edu/api/v0.1/Download/file?uri=mast:ROMAN/product/'
OUT = 'assets/data/mast'

os.makedirs(OUT, exist_ok=True)
for kind in ('uncal', 'cal'):
    name = f'{NAME}{kind}.asdf'
    path = os.path.join(OUT, name)
    if not os.path.exists(path):
        print('downloading', name, flush=True)
        urllib.request.urlretrieve(URL + name, path)
    print(name, os.path.getsize(path), 'bytes')
