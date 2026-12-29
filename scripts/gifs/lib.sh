# Keys go to tmux one by one, so the recording shows a person's pace.
keys() {
    local text=$1 i
    for ((i = 0; i < ${#text}; i++)); do
        tmux send-keys -t "$pane" -l -- "${text:i:1}"
        sleep 0.045
    done
}

run() {
    keys "$1"
    sleep 0.35
    tmux send-keys -t "$pane" Enter
}

# Fails when the text does not appear, so that a broken scene is not recorded.
wait_for() {
    local i
    for ((i = 0; i < 150; i++)); do
        tmux capture-pane -p -t "$pane" | grep -qE -- "$1" && return
        sleep 0.1
    done
    echo "'$1' did not appear:" >&2
    tmux capture-pane -p -t "$pane" >&2
    return 1
}
