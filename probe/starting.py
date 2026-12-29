"""What a Plex that has just started says of itself and of a library it is asked to make, twice a second until it makes one."""
import http.client, json, pathlib, subprocess, sys, time
from urllib.parse import quote

IMAGE, HOW = sys.argv[1], sys.argv[2]
for folder in ("movies", "tv", "music"):
    pathlib.Path("/srv/here/media", folder).mkdir(parents=True, exist_ok=True)
subprocess.run(["docker", "run", "-d", "--name", "server", "-p", "127.0.0.1:13240:32400", "-v", "/srv/here:/data", "-e", "ALLOWED_NETWORKS=0.0.0.0/0", *(["--cpus", "0.5"] if HOW == "slow" else []), IMAGE], check=True, capture_output=True)
FILMS = "/library/sections?name=Movies&type=movie&agent=tv.plex.agents.movie&scanner=Plex%20Movie&language=en-US&location=" + quote("/data/media/movies", safe="")
SERIES = "/library/sections?name=TV&type=show&agent=tv.plex.agents.series&scanner=Plex%20TV%20Series&language=en-US&location="


def plex(path, method="GET"):
    try:
        conn = http.client.HTTPConnection("127.0.0.1", 13240, timeout=20)
        conn.request(method, path, headers={"Accept": "application/json"})
        got = conn.getresponse()
        body = got.read().decode("utf-8", "replace")
        return got.status, {k: v for k, v in got.getheaders() if k in ("Content-Type", "Retry-After", "X-Plex-Protocol")}, body
    except Exception as why:
        return 0, {}, type(why).__name__


def state():
    status, _, body = plex("/identity")
    try:
        held = json.loads(body)["MediaContainer"]
        return status, held.get("startState", "ABSENT"), held.get("version")
    except Exception:
        return status, body[:200]


def root():
    status, _, body = plex("/")
    try:
        held = json.loads(body)["MediaContainer"]
        return status, held.get("startState", "ABSENT"), held.get("size")
    except Exception:
        return status, body[:120]


began, last, made = time.time(), None, 0
while time.time() - began < 420:
    now = (state(), root(), plex("/library/sections")[0], plex("/:/prefs")[0])
    asked = None
    if now[0][0] == 200 and made < 1:
        said = plex(FILMS, "POST")
        asked = (said[0], said[1], said[2][:500])
        made += said[0] == 201
    if (now, asked and (asked[0], asked[2])) != last:
        print(f"SEEN at {time.time() - began:5.1f} s identity {now[0]} root {now[1]} sections {now[2]} prefs {now[3]} asked {asked} then {state()}", flush=True)
        last = (now, asked and (asked[0], asked[2]))
    if made and "ABSENT" in now[0]:
        break
    time.sleep(0.5)
for what, folder in (("a folder that is not there", "/data/media/nowhere"), ("a folder that is a file", "/etc/hostname"), ("a second library with the same name", "/data/media/tv"), ("the same again", "/data/media/tv")):
    said = plex(SERIES + quote(folder, safe=""), "POST")
    print(f"SEEN once started, {what}: {said[0]} {said[1]} {said[2][:400]}", flush=True)
