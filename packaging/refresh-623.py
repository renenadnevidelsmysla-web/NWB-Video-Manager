"""One-time in-place refresh of the existing 6.2.3 release, after packaging."""
from pathlib import Path
import hashlib
import json
import os
import subprocess

tag = "v6.2.3"
old = "eddccd9628bdc258a601b72f9cc0c40802fe785a"
new = os.environ["GITHUB_SHA"]
repo = os.environ["GITHUB_REPOSITORY"]

def api(path, method="GET", **fields):
    cmd = ["gh", "api", "-X", method, f"repos/{repo}/{path}"]
    for key, value in fields.items():
        cmd.extend(["-f", f"{key}={value}"])
    return json.loads(subprocess.check_output(cmd) or b"null")

release = api(f"releases/tags/{tag}")
rid = release["id"]
assert rid == 500456300 and not release.get("immutable")
assert api(f"git/ref/tags/{tag}")["object"]["sha"] == old
assets = {a["name"]: a for a in release["assets"]}
files = sorted(Path.cwd().glob("NWB_VIDEO_6_2_3_*"))
assert len(files) == 4 and set(assets) == {p.name for p in files}
def rename(asset, name):
    api(f"releases/assets/{asset['id']}", "PATCH", name=name)

staged, swapped = {}, []
try:
    for p in files:
        tmp = p.with_name("pending-" + p.name)
        p.rename(tmp)
        subprocess.run(["gh", "release", "upload", tag, str(tmp), "--repo", repo], check=True)
        a = next(x for x in api(f"releases/{rid}/assets") if x["name"] == tmp.name)
        staged[p.name] = a
        assert a["digest"] == "sha256:" + hashlib.sha256(tmp.read_bytes()).hexdigest()
    assert api(f"git/ref/tags/{tag}")["object"]["sha"] == old
    for name, a in staged.items():
        rename(assets[name], "previous-" + name)
        swapped.append(name)
        rename(a, name)
    # This is a fast-forward from the previous release commit.
    api(f"git/refs/tags/{tag}", "PATCH", sha=new)
except Exception:
    if api(f"git/ref/tags/{tag}")["object"]["sha"] == old:
        for a in staged.values():
            api(f"releases/assets/{a['id']}", "DELETE")
        for name in swapped:
            rename(assets[name], name)
    raise
api(f"releases/{rid}", "PATCH", body=release["body"] +
    "\n\nОбновление 6.2.3: при первом запуске выбран English. Ранее сохранённый язык не меняется. Файлы и SHA-256 обновлены.")
for a in assets.values():
    api(f"releases/assets/{a['id']}", "DELETE")
