size=96x26

scene() {
    tmux split-window -v -t 0 -l 20
    tmux select-pane -t 0
    pane=0
    run 'mimop run ./blink.elf --board nucleo-h743zi2 --bmp 2345'
    wait_for 'waiting for connection'
    sleep 0.8
    tmux select-pane -t 1
    pane=1
    run 'probe-rs run --probe 1d50:6018:127.0.0.1:2345 --protocol swd --chip STM32H743ZITx ./blink.elf'
    wait_for 'LED off'
    sleep 4
    tmux send-keys -t 1 C-c
    wait_for 'Exited'
    sleep 1
}
