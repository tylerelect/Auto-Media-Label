#!/usr/bin/env python3
"""External FFmpeg transport smoke test; does not execute Rust or Apple Vision."""
import json, subprocess, re, pathlib, sys
root=pathlib.Path(sys.argv[1]);
for name in ['captions.mp4','captions.mkv','short.mp4','vfr.mp4','rotated.mov']:
 p=root/name
 meta=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_format','-show_streams','-of','json',str(p)]))
 v=next(s for s in meta['streams'] if s['codec_type']=='video'); origin=float(meta['format'].get('start_time',0)); duration=float(meta['format']['duration']);
 cmd=['ffmpeg','-nostdin','-v','info','-nostats','-xerror','-copyts','-protocol_whitelist','file,pipe','-i',str(p),'-map',f'0:{v["index"]}','-an','-sn','-dn','-vf','format=bgra,showinfo=checksum=0','-fps_mode','passthrough','-threads:v','1','-c:v','rawvideo','-pix_fmt','bgra','-f','rawvideo','pipe:1']
 # Stream stdout to /dev/null; no retained frame files. Verify exact raw byte count with a pipe reader.
 import threading
 proc=subprocess.Popen(cmd,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
 total=[0]
 def count():
  for block in iter(lambda:proc.stdout.read(1024*1024),b''): total[0]+=len(block)
 worker=threading.Thread(target=count); worker.start(); logs=proc.stderr.read().decode(); rc=proc.wait();worker.join(); assert rc==0, logs[-2000:]
 tb=re.search(r'config in time_base: (\d+)/(\d+)',logs); scale=int(tb[1])/int(tb[2]); pts=[]; dims=[]
 for row in logs.splitlines():
  if 'Parsed_showinfo' not in row or 'pts_time:' not in row or ' n:' not in row: continue
  m=re.search(r' n:\s*(\d+) pts:\s*(-?\d+).*?fmt:bgra.*? s:(\d+)x(\d+)',row); assert m,row
  assert int(m[1])==len(pts); pts.append(int(m[2])*scale-origin);dims.append((int(m[3]),int(m[4])))
 assert all(a<=b for a,b in zip(pts,pts[1:])); assert total[0]==sum(w*h*4 for w,h in dims); assert all(w*h==v['width']*v['height'] for w,h in dims)
 slots=[]
 import math
 for t in range(math.ceil(duration)):
  available=[(i,pt) for i,pt in enumerate(pts) if pt<=t+5e-7 and pt>=-5e-7]; slots.append(round(available[-1][1]*1000) if available else None)
 if name=='rotated.mov': assert dims[0]==(540,960),dims[0]
 assert len(slots)==(1 if name=='short.mp4' else math.ceil(duration)); assert slots[0]==0
 print(name, 'decoded',len(pts),'frames,',total[0],'bytes, sample PTS',slots, 'dimensions',dims[0])
