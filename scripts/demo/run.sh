#!/bin/bash
# Aufruf aus dem Repo-Wurzelordner: scripts/demo/run.sh [shots|build|repos|mrs|week …]
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${DEMO_OUT:-assets/media}
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/input" "$stage/out" "$out"

# Nur das Linux-Binary und die expliziten Demo-Dateien gelangen in die Aufnahme.
docker build -q -t gm-capture-isolated - < scripts/demo/Dockerfile
docker compose run --rm --no-deps -T dev cargo build --locked --release
docker compose run --rm --no-deps -T dev cat target/release/gitmanager > "$stage/input/gitmanager"
chmod +x "$stage/input/gitmanager"
cp scripts/demo/{record.sh,session.sh,config.json,make-demo-repos.sh,make-demo-sessions.py,fake-glab.py} "$stage/input/"

capture() {
  docker run --rm --network none --user "$(id -u):$(id -g)" \
    --tmpfs /home/demo:rw,exec,mode=1777 -v "$stage/input:/demo:ro" -v "$stage/out:/out" \
    gm-capture-isolated "$@"
}
for scene in "${@:-shots build repos mrs week}"; do
  for s in $scene; do
    echo "== $s"
    capture bash /demo/record.sh "$s"
  done
done
# Ausschließlich Videos aus diesem Lauf in kurze GIF-Schleifen umwandeln.
shopt -s nullglob
for video in "$stage/out"/*.mp4; do
  name=$(basename "$video" .mp4)
  capture ffmpeg -y -loglevel error -i "/out/$name.mp4" \
    -vf "fps=12,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=bayer:bayer_scale=4" \
    "/out/$name.gif"
done
cp "$stage/out/"* "$out/"
ls -lh "$out"
