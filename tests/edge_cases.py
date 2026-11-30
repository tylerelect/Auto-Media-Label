"""Exercise actual FFmpeg and OS primitives; Python bridge is a protocol analogue, not Rust integration."""
import http.server, threading, subprocess, pathlib, tempfile, hashlib, struct, json, re, wave, os, fcntl
root=pathlib.Path(__file__).resolve().parents[1]
work=pathlib.Path(tempfile.mkdtemp(prefix='photoprism-edge-'))
def run(*args, ok=True):
    p=subprocess.run(args,capture_output=True,text=True,timeout=30)
    if ok: assert p.returncode==0 and not p.stderr.strip(),(args,p.returncode,p.stderr)
    return p
# A moov-at-end MP4 makes seeking necessary. No original is copied to a client-side cache.
video=work/'seek.mp4'
run('ffmpeg','-nostdin','-n','-v','error','-f','lavfi','-i','color=c=black:s=320x240:r=25:d=3','-f','lavfi','-i','sine=frequency=523:sample_rate=44100:duration=3','-c:v','mpeg4','-c:a','aac','-shortest',str(video))
blob=video.read_bytes(); etag='"'+hashlib.sha256(blob).hexdigest()+'"'; ranges=[]
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path!='/test-token':self.send_error(404);return
        value=self.headers.get('Range'); a,b=0,len(blob)-1
        if value:
            match=re.fullmatch(r'bytes=(\d+)-(\d*)',value)
            assert match,value
            a=int(match[1]);b=min(int(match[2]),b) if match[2] else b
            if a>b:self.send_error(416);return
            ranges.append((a,b));self.send_response(206);self.send_header('Content-Range',f'bytes {a}-{b}/{len(blob)}')
        else:self.send_response(200)
        self.send_header('Content-Length',str(b-a+1));self.send_header('Accept-Ranges','bytes');self.send_header('ETag',etag);self.send_header('Connection','close');self.end_headers()
        try:self.wfile.write(blob[a:b+1])
        except (BrokenPipeError,ConnectionResetError):pass
    def log_message(self,*args):pass
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_port}/test-token'; wav=work/'stream.wav'; formats='mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpegts,mpeg,flv,asf'
try:
    info=run('ffprobe','-v','error','-protocol_whitelist','http,tcp','-format_whitelist',formats,'-show_streams','-of','json',url)
    assert any(x['codec_type']=='audio' for x in json.loads(info.stdout)['streams'])
    run('ffmpeg','-nostdin','-n','-v','error','-xerror','-protocol_whitelist','http,tcp','-format_whitelist',formats,'-i',url,'-map','0:a:0','-vn','-ac','1','-ar','16000','-c:a','pcm_s16le','-rf64','auto',str(wav))
    assert ranges
finally:server.shutdown();server.server_close()
assert video.read_bytes()==blob
print('PASS real FFprobe and FFmpeg local HTTP range streaming with restricted input protocols; range requests:',len(ranges))
# Physical RIFF length validation catches corruption even if FFprobe infers usable duration.
def riff_samples(p):
    data=p.read_bytes();assert data[:4]==b'RIFF' and data[8:12]==b'WAVE';assert struct.unpack_from('<I',data,4)[0]+8==len(data)
    i=12;pcm=None
    while i<len(data):
        assert i+8<=len(data);kind,n=struct.unpack_from('<4sI',data,i);end=i+8+n+(n%2);assert end<=len(data)
        if kind==b'data':assert n>0 and n%2==0;pcm=n//2
        i=end
    assert pcm is not None;return pcm
samples=riff_samples(wav);assert 47000<=samples<=50000
print('PASS RF64-auto small file is valid RIFF, exact physical length and PCM sample count')
trunc=work/'truncated.wav';trunc.write_bytes(wav.read_bytes()[:-40])
try:riff_samples(trunc)
except AssertionError:pass
else:raise AssertionError('truncated WAV accepted')
print('PASS truncated WAV rejected by equivalent physical-container invariant; file retained')
# Force RF64 even for a small file and check ds64 lengths.
rf=work/'forced-rf64.wav';run('ffmpeg','-nostdin','-n','-v','error','-i',str(wav),'-c:a','pcm_s16le','-rf64','always',str(rf));b=rf.read_bytes();assert b[:4]==b'RF64' and b[12:16]==b'ds64';rs,ds,sc=struct.unpack_from('<QQQ',b,20);assert rs+8==len(b) and ds==samples*2 and sc==samples
print('PASS real FFmpeg RF64 ds64 length and sample count')
noaudio=work/'no-audio.mp4';run('ffmpeg','-nostdin','-n','-v','error','-f','lavfi','-i','color=c=black:s=160x120:r=5:d=1','-c:v','mpeg4','-an',str(noaudio));j=json.loads(run('ffprobe','-v','error','-show_streams','-of','json',str(noaudio)).stdout);assert not any(s['codec_type']=='audio' for s in j['streams'])
print('PASS no-audio media distinguished by real FFprobe')
lock=work/'lock';a=lock.open('a+b');b=lock.open('a+b');fcntl.flock(a,fcntl.LOCK_EX|fcntl.LOCK_NB)
try:fcntl.flock(b,fcntl.LOCK_EX|fcntl.LOCK_NB)
except BlockingIOError:pass
else:raise AssertionError('concurrent lock accepted')
a.close();fcntl.flock(b,fcntl.LOCK_EX|fcntl.LOCK_NB);b.close();assert lock.exists()
print('PASS OS advisory lock rejects second owner, releases on close, retains sentinel')
assert hashlib.sha256(video.read_bytes()).hexdigest()==hashlib.sha256(blob).hexdigest()
print('All six external edge-case groups passed; test files retained:',work)
