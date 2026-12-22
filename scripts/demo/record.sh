#!/bin/bash
# Nimmt im Aufnahme-Container eine Szene auf (Screenshots nach /out/*.png,
# Videos nach /out/*.mp4). Aufruf: record.sh <szene>; Szenen siehe unten.
set -euo pipefail
DIR=$(dirname "$0")
# make-demo-repos.sh legt das startbare Projekt nur für „build“ an.
export DEMO_SCENE=${1:-}
export DISPLAY=:99 WIDTH=${WIDTH:-1280} HEIGHT=${HEIGHT:-800}
bash "$DIR/session.sh" >/tmp/session.log 2>&1 &
for _ in $(seq 100); do [ -s /tmp/wid ] && break; sleep 0.2; done
[ -s /tmp/wid ] || { echo "GitManager-Fenster fehlt:" >&2; cat /tmp/session.log >&2; exit 1; }
sleep 3

# --- Bausteine ---------------------------------------------------------------
pos() { xdotool getmouselocation --shell | sed -n 's/^\([XY]\)=//p' | tr '\n' ' '; }
move() { # move <x> <y> [schritte]: gleitend, damit Videos ruhig wirken
  read -r cx cy <<<"$(pos)"
  local steps=${3:-24} i
  for i in $(seq 1 "$steps"); do
    xdotool mousemove $((cx + ($1 - cx) * i / steps)) $((cy + ($2 - cy) * i / steps))
    sleep 0.012
  done
}
click() { move "$1" "$2"; sleep 0.2; xdotool click 1; }
drag() { # drag <x1> <y1> <x2> <y2>
  # egui braucht je einen Frame mit Zeiger über dem Griff vor Druck und Loslassen
  move "$1" "$2"; sleep 0.4; xdotool mousedown 1; sleep 0.2
  move "$3" "$4" 40; sleep 0.2; xdotool mouseup 1
}
# Fokus vor jeder Tastatureingabe neu setzen (ohne Fenstermanager geht er verloren)
focus() { xdotool windowfocus --sync "$(cat /tmp/wid)" || true; sleep 0.1; }
type_slow() { focus; xdotool type --delay 110 "$1"; }
key() { focus; xdotool key "$@"; }
shot() { sleep 0.6; import -window root -strip "/out/$1.png"; }
FFPID=
rec_start() {
  ffmpeg -nostdin -y -loglevel error -f x11grab -draw_mouse 1 -framerate 30 \
    -video_size "${WIDTH}x${HEIGHT}" -i :99 -c:v libx264 -preset veryfast -crf 18 \
    -pix_fmt yuv420p -movflags +faststart "/out/$1.mp4" &
  FFPID=$!
  sleep 0.8
}
rec_stop() {
  sleep 0.8
  kill -INT "$FFPID"
  # Bei regulärem Abbruch mit SIGINT meldet FFmpeg Status 255.
  wait "$FFPID" || [[ $? == 255 ]]
}

# --- Szenen --------------------------------------------------------------------
TAB_REPOS=(160 21) TAB_MRS=(260 21) TAB_AI=(375 21) TAB_WEEK=(450 21)

scene_shots() {
  move 900 760 1
  shot repo-list
  click 275 169; sleep 0.6; click 296 196; type_slow "fe"; shot repo-branch-search
  key Escape; sleep 0.5
  click 200 95; type_slow "review"; sleep 0.7
  click 1238 244; sleep 0.6; move 1030 230; shot repo-card-menu
  key Escape; sleep 0.5; click 395 95; sleep 0.4

  click "${TAB_AI[@]}"; sleep 0.6; click 216 168; move 1270 780; shot ai-sessions
  click "${TAB_WEEK[@]}"; sleep 1; click 60 279; move 1270 780; shot work-week

  click "${TAB_MRS[@]}"; sleep 1; move 640 760; shot merge-requests
  click 1205 321; sleep 0.5; move 1010 443; shot mr-checkout
  key Escape; sleep 0.5
  click 230 105; sleep 1.5; move 640 760; shot mr-merged
  click 1240 21; sleep 1
  drag 734 573 1244 784; sleep 0.5
  click 786 66; sleep 2; move 1270 795; shot settings-merge-requests
  click 1228 34; sleep 0.6
  click "${TAB_REPOS[@]}"; sleep 0.5
  click 1095 95; sleep 4; move 640 760; shot cleanup
}

scene_build() {
  # Startet die Beispiel-EXE der ersten Karte und zeigt den Laufstatus.
  sleep 2; click 1225 169; sleep 2; move 900 780
  sleep 0.6; import -window root -crop 1264x130+8+142 +repage -strip /out/repo-build.png
}

scene_week() {
  # Zwischen den Karten starten, damit die erste Ansicht frei von Tooltips ist.
  click "${TAB_AI[@]}"; move 585 126; sleep 0.6
  rec_start demo-work-week
  click 216 168; move 461 268; sleep 2
  click "${TAB_WEEK[@]}"; sleep 1.3
  click 60 279; move 545 590; sleep 1.5
  click 360 395
  # Nur den Tooltip zum Fortsetzen zeigen. Kein echter Agent wird gestartet.
  move 1207 407 40; sleep 2
  move 650 620; sleep 0.5
  rec_stop
}

scene_repos() {
  move 640 400 1
  rec_start demo-repos
  # Favorit shop-backend (Klon mit MR !128): Branch suchen und wechseln
  click 275 169; sleep 0.8
  click 296 196; type_slow "fix"; sleep 1
  click 245 258; sleep 1.5
  # web-frontend hat Änderungen → Dialog Stash & Switch / Force Discard
  click 240 298; sleep 0.7
  click 245 326; type_slow "date"; sleep 0.8
  click 226 388; sleep 1.1
  move 137 151; sleep 1.3
  click 50 151; sleep 0.7
  # docs-site als Favorit markieren: rückt nach oben
  move 33 427; sleep 0.5; click 33 427; sleep 1.3
  move 640 400; sleep 0.6
  rec_stop
}

scene_mrs() {
  move 640 400 1
  rec_start demo-merge-requests
  click "${TAB_MRS[@]}"; sleep 1.5
  move 85 349; sleep 1.6
  click 1148 104; sleep 1.2; click 1148 104; sleep 1
  click 955 138; type_slow "refund"; sleep 1.5
  key ctrl+a BackSpace; sleep 1
  click 1205 321; sleep 1; move 1010 443; sleep 1.5; move 1000 493; sleep 1
  key Escape; sleep 0.6
  click 230 105; sleep 2
  move 300 300; sleep 1
  click 166 104; sleep 1
  rec_stop
}

"scene_${1:?Szene fehlt (shots|build|repos|mrs|week)}"
