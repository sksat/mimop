size=96x26

scene() {
    tmux split-window -v -t 0 -l 20
    tmux select-pane -t 0
    pane=0
    run 'mimop run ./zephyr-shell.elf --board nucleo-h743zi2 --uart 0=pty:/tmp/uart'
    wait_for 'waiting for a peer'
    sleep 0.6
    tmux select-pane -t 1
    pane=1
    run 'picocom -q -b 115200 /tmp/uart'
    wait_for 'uart:~'
    sleep 0.8
    run 'kernel version'
    wait_for 'Zephyr version'
    sleep 1.2
    run 'kernel uptime'
    wait_for 'Uptime'
    sleep 1.2
    keys 'dev'
    sleep 0.4
    tmux send-keys -t 1 Tab
    sleep 1.2
    run 'ice list'
    wait_for 'READY'
    sleep 1.5
}
