"""Offline numerical evaluation. Supply the DUTS-TE archive and a local model."""
import sys, time, random, zipfile, io, csv
import numpy as np
import onnxruntime as ort
import psutil
from PIL import Image, ImageFilter

archive, model, report = sys.argv[1:]
small = 'u2netp' in model
n = 320 if small else 1024
opts = ort.SessionOptions()
opts.intra_op_num_threads = 6
session = ort.InferenceSession(model, opts, providers=['CPUExecutionProvider'])
z = zipfile.ZipFile(archive)
rows = []
for path in random.Random(213).sample(sorted(p for p in z.namelist() if p.endswith('.jpg')),100):
    src = Image.open(io.BytesIO(z.read(path))).convert('RGB')
    mask = Image.open(io.BytesIO(z.read(path.replace('-Image/', '-Mask/')[:-4]+'.png'))).convert('L')
    target = np.asarray(mask)>127
    border = np.asarray(mask.filter(ImageFilter.MaxFilter(7))) != np.asarray(mask.filter(ImageFilter.MinFilter(7)))
    x = np.asarray(src.resize((n,n),Image.Resampling.BILINEAR), dtype=np.float32)
    x /= max(x.max(),1)
    if small:
        x -= [.485,.456,.406]
        x /= [.229,.224,.225]
    else:
        x -= .5
    data = {session.get_inputs()[0].name:np.ascontiguousarray(x.transpose(2,0,1)[None])}
    start = time.perf_counter()
    y = session.run(None,data)[0][0,0]
    ms = (time.perf_counter()-start)*1000
    y = (y-y.min())/max(float(np.ptp(y)),1e-6)
    pred = np.asarray(Image.fromarray(y).resize(mask.size,Image.Resampling.BILINEAR))
    sel = pred>=.5
    err = abs(pred-target.astype(float))
    rows.append([path,ms,(sel&target).sum()/max(1,(sel|target).sum()),err.mean(),err[border].mean()])
    if len(rows)%10==0: print(len(rows),flush=True)
with open(report,'w',newline='') as f:
    out=csv.writer(f)
    out.writerow(['file','ms','iou','mae','edge_mae'])
    out.writerows(rows)
values = np.asarray([r[1:] for r in rows])
print(ort.__version__,values.mean(0), np.percentile(values[:,0],[50,95]),psutil.Process().memory_info().peak_wset/2**20)
