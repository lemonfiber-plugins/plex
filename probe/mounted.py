"""Whether a Plex names a folder that is on the machine and not in its container."""
import base64, http.client, json, os, pathlib, subprocess, sys, time

IMAGE = sys.argv[1]
root = pathlib.Path("/srv/here/media")
for folder in ("movies", "tv", "locked"):
    (root / folder).mkdir(parents=True, exist_ok=True)
(root / "movies" / ".lemonfiber").write_text("a line\n")
(root / "afile").write_text("x")
os.chmod(root / "locked", 0)
subprocess.run(["docker", "run", "-d", "--name", "server", "-p", "127.0.0.1:13240:32400", "-v", "/srv/here/media/movies:/data/media/movies", "-e", "ALLOWED_NETWORKS=0.0.0.0/0", IMAGE], check=True, capture_output=True)


def plex(path, method="GET"):
    try:
        conn = http.client.HTTPConnection("127.0.0.1", 13240, timeout=20)
        conn.request(method, path, headers={"Accept": "application/json"})
        got = conn.getresponse()
        return got.status, got.read().decode("utf-8", "replace")
    except Exception as why:
        return 0, type(why).__name__


for _ in range(300):
    status, said = plex("/identity")
    if status == 200 and "startState" not in said:
        break
    time.sleep(1)
print("SEEN started", said[:200], flush=True)
print("SEEN on the machine:", sorted(p.name for p in root.iterdir()), flush=True)
print("SEEN the folder above, asked of Plex:", *plex("/services/browse/" + base64.b64encode(b"/data/media").decode() + "?includeFiles=0"), flush=True)
