"""Which question tells whether a Plex sees a folder."""
import base64, http.client, json, os, pathlib, subprocess, sys, time

IMAGE = sys.argv[1]
root = pathlib.Path("/srv/here/media")
for folder in ("movies", "tv", "locked"):
    (root / folder).mkdir(parents=True, exist_ok=True)
(root / "movies" / ".lemonfiber").write_text("a line\n")
(root / "afile").write_text("x")
os.chmod(root / "locked", 0)
subprocess.run(["docker", "run", "-d", "--name", "server", "-p", "127.0.0.1:13240:32400", "-v", "/srv/here:/data", "-e", "ALLOWED_NETWORKS=0.0.0.0/0", IMAGE], check=True, capture_output=True)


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
for path in ("/data/media/movies", "/data/media/tv", "/data/media/nowhere", "/data/media/afile", "/data/media/locked", "/data/media", "/data/media/movies/"):
    for name, coded in (("standard", base64.b64encode(path.encode()).decode()), ("url-safe, unpadded", base64.urlsafe_b64encode(path.encode()).decode().rstrip("="))):
        for more in ("?includeFiles=0", "?includeFiles=1"):
            print(f"SEEN browse {path} {name} {more}:", *[str(x)[:500] for x in plex(f"/services/browse/{coded}{more}")], flush=True)
print("SEEN browse the root:", plex("/services/browse")[1][:600], flush=True)
