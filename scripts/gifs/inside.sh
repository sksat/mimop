#!/usr/bin/env bash
# Runs in the container: plays one scene and writes its GIF to /out.
set -euo pipefail
name=$1
export LANG=C.UTF-8 PATH=/bin-host:$PATH TERM=xterm-256color
. /gifs/lib.sh
. "/gifs/scenes/$name.sh"
cd /fw

cast=/tmp/$name.cast
tmux -f /gifs/tmux.conf new-session -d -s demo -x "${size%x*}" -y "${size#*x}"
sleep 0.5
script -qfc "asciinema rec --quiet --window-size $size --idle-time-limit 2 --command 'tmux attach -t demo' $cast" /dev/null >/dev/null &
sleep 1.2
scene
# Leave out what tmux prints when the session ends.
cp "$cast" "$cast.done"
tmux kill-session -t demo
wait || true
agg --quiet --font-family 'JetBrains Mono' --font-size 15 --fps-cap 15 --last-frame-duration 3 "$cast.done" "/out/$name.gif"
