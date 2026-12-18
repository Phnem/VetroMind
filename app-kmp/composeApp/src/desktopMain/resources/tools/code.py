"""Run only inside a disposable, unprivileged, networkless Linux container."""
import signal
signal.alarm(20)
import json, subprocess, sys, os, base64, pathlib
req=json.load(sys.stdin)
os.chdir("/tmp")
os.mkdir("out")
if req.get("input"):
    pathlib.Path("input").write_bytes(base64.b64decode(req["input"]))
cmd = ["python","-I","-B","-"] if req["kind"]=="Python" else ["/bin/bash","--noprofile","--norc","-s"]
def clip(path):
    with open(path,"rb") as f:
        data=f.read(16385)
    return data[:16384].decode("utf-8","replace") + ("\n… вывод сокращён" if len(data)>16384 else "")
with open("stdout","wb") as out, open("stderr","wb") as err:
    task=subprocess.run(cmd,input=req["text"].encode(),stdout=out,stderr=err,env={"HOME":"/tmp","PATH":"/usr/local/bin:/usr/bin:/bin","LANG":"C.UTF-8"})
files={}
for path in pathlib.Path("out").glob("*"):
    if len(files)>=4: break
    if path.is_file() and not path.is_symlink() and path.stat().st_size<=262144:
        with open(path,"rb") as f:
            files[path.name]=base64.b64encode(f.read(262144)).decode()
print("VETRO_RESULT "+json.dumps({"text":clip("stdout"),"error":clip("stderr"),"exit":task.returncode,"files":files}))
