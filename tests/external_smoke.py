"""Actual external-tool tests, not execution of Rust. Leaves all test artifacts intact."""
import hashlib, json, pathlib, sqlite3, subprocess, tempfile, tomllib, wave
ROOT = pathlib.Path(__file__).resolve().parents[1]
work = pathlib.Path(tempfile.mkdtemp(prefix='photoprism-smoke-'))

def run(*args, success=True):
    p = subprocess.run(args, capture_output=True, text=True)
    assert (p.returncode == 0) == success, (args, p.returncode, p.stderr)
    return p.stdout

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

config = tomllib.loads((ROOT/'config.example.toml').read_text())
assert not config['auto_audio'] and not config['auto_transcribe'] and not config['auto_classify']
with wave.open(str(ROOT/'fixtures/silence.wav')) as f:
    assert (f.getnchannels(), f.getsampwidth(), f.getframerate(), f.getnframes()) == (1, 2, 16000, 32000)
print('PASS config parses; automation off; fixture 2 s mono PCM16 16 kHz')
video = work/'video.mp4'; audio = work/'audio.wav'
run('ffmpeg','-nostdin','-n','-v','error','-f','lavfi','-i','color=c=black:s=160x120:r=10:d=2','-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=2','-c:v','mpeg4','-c:a','aac','-shortest',str(video))
original = digest(video)
run('ffmpeg','-nostdin','-n','-v','error','-xerror','-i',str(video),'-map','0:a:0','-vn','-ac','1','-ar','16000','-c:a','pcm_s16le',str(audio))
print('PASS real video-to-WAV conversion')
probe = json.loads(run('ffprobe','-v','error','-show_format','-show_streams','-of','json',str(audio)))
s = probe['streams'][0]
assert (s['codec_name'],s['sample_rate'],s['channels']) == ('pcm_s16le','16000',1)
assert abs(float(s['duration'])-2)<0.1
run('ffmpeg','-nostdin','-v','error','-xerror','-i',str(audio),'-map','0:a:0','-f','null','-')
print('PASS FFprobe encoding/duration and complete decode validation')
audio_hash = digest(audio)
collision = subprocess.run(['ffmpeg','-nostdin','-n','-v','error','-i',str(video),str(audio)],capture_output=True,text=True)
assert 'already exists' in collision.stderr or collision.returncode != 0
print('INFO collision exit status:',collision.returncode,'(application must reject stderr errors even if zero)')
assert digest(audio)==audio_hash and digest(video)==original
print('PASS FFmpeg -n refuses overwrite; source and output SHA-256 unchanged')
bad=work/'invalid.wav'; bad.write_bytes(b'not a WAV')
run('ffmpeg','-nostdin','-v','error','-xerror','-i',str(bad),'-f','null','-',success=False)
assert bad.read_bytes()==b'not a WAV'
print('PASS invalid WAV rejected and preserved')
exclusive = work/'exclusive.txt'
with exclusive.open('xb') as f: f.write(b'original')
try:
    with exclusive.open('xb') as f: f.write(b'new')
except FileExistsError: pass
else: raise AssertionError('exclusive creation did not fail')
assert exclusive.read_bytes()==b'original'
print('PASS exclusive-create filesystem behavior (Python analogue of Rust create_new)')
db=sqlite3.connect(':memory:');db.executescript('CREATE TABLE old(key TEXT PRIMARY KEY, revision TEXT); CREATE TABLE new(key TEXT PRIMARY KEY, revision TEXT);');db.executemany('INSERT INTO old VALUES (?,?)',[('a','1'),('b','1'),('c','1')]);db.executemany('INSERT INTO new VALUES (?,?)',[('a','2'),('b','1'),('d','1')]);queries=['SELECT count(*) FROM new LEFT JOIN old USING(key) WHERE old.key IS NULL','SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision != old.revision','SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision = old.revision','SELECT count(*) FROM old LEFT JOIN new USING(key) WHERE new.key IS NULL'];assert [db.execute(q).fetchone()[0] for q in queries]==[1,1,1,1]
print('PASS SQLite change-detection queries (Python SQLite, not Rust)')
print('All external smoke tests passed. Test files retained:',work)
