use super::*;

impl Native {
    pub(super) fn name(&self) -> Option<&str> {
        self.firmware.as_ref().map(|(name, _)| name.as_str())
    }
    pub(super) fn rtt_status(&self) -> Option<bool> {
        self.emu.has_rtt().then_some(self.rtt.is_some())
    }
    pub(super) fn state(&mut self) -> Value {
        let name = self.name().map(str::to_owned);
        let rtt = self.rtt_status();
        let b = &mut self.emu;
        let config = decode(&b.config_json());
        let mut live = decode(&b.boot_info_json());
        live["mmio"] = json!(if b.mmio_policy_live() == Some(MmioPolicy::Lenient) {
            "lenient"
        } else {
            "strict"
        });
        live["components"] = config["components"].clone();
        let target = match self.target {
            Speed::Max => json!("unlimited"),
            Speed::Factor(f) => json!(f),
        };
        let mut v = json!({
        "epoch":self.epoch,"sessionId":self.session,"capabilities":capabilities(true),
        "board":self.board,"loaded":self.loaded,"firmware":name,"resetAvailable":name.is_some(),"project":self.project,
        "config":config,"live":live,"inputs":decode(&b.input_capabilities_json()),"rtt":rtt,
        "tick":b.current_tick(),"sysClkHz":b.sys_clk_hz(),"running":self.running,"speed":self.speed,"targetSpeed":target,
        "halted":b.is_halted(),"haltReason":b.halt_reason(),"bootDrive":b.boot_drive(),"heldPins":b.held_pins(),"gpio":decode(&b.gpio_snapshot_json()),
        "driven":decode(&b.host_gpio_drives_json()),"analog":decode(&b.host_adc_inputs_json()),
        "supported":b.bus_component_support(),"componentStatus":decode(&b.bus_components_json()),
        "ethernet":b.ethernet().is_some_and(|h|h.cable_plugged()),
        "linkMbps":b.ethernet().and_then(|h|h.link()).map_or(0,|link|link.mbps)
        });
        if let Some(usb) = b.usb_state_json() {
            v["usb"] = decode(&usb);
        }
        if let Some(on) = b.led_on() {
            v["ledOn"] = json!(on)
        }
        if let Some((r, g, blue)) = b.led_rgb() {
            v["ledRgb"] = json!({"r":r,"g":g,"b":blue})
        }
        if let Some(mask) = b.led_mask() {
            v["ledMask"] = json!(mask)
        }
        v
    }

    pub(super) fn publish(&mut self) {
        let now = Instant::now();
        let tick = self.emu.current_tick();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.speed = tick.saturating_sub(self.tick) as f64
            / self.emu.sys_clk_hz() as f64
            / elapsed.max(1e-6);
        self.last = now;
        self.tick = tick;
        self.streams[USB].extend(self.emu.drain_usb_tx());
        let recording = self.emu.drain_usb_recording().expect("valid USB actions");
        if self.scenario.is_none() {
            for i in 0..RTT {
                self.streams[i].extend(self.emu.drain_uart_tx(i as u8))
            }
        }
        if let Some(rtt) = &mut self.rtt
            && let Some(mem) = self.emu.rtt_memory()
        {
            rtt.poll(mem);
            self.streams[RTT + usize::from(rtt.has_defmt())].extend(rtt.drain_output());
        }
        self.emu.take_frames();
        for (i, s) in self.streams.iter_mut().enumerate() {
            if s.len() > 2 * TAIL {
                let n = s.len() - TAIL;
                s.drain(..n);
                self.lost |= 1 << i;
                for p in self.peers.values_mut() {
                    p.cursor.pruned(i, n)
                }
            }
        }
        if self.peers.is_empty() {
            return;
        }
        if let Some(f) = self.emu.changed_frame() {
            self.frame = Some(f);
            self.stamp += 1
        }
        let mut base = self.state();
        if !recording.is_empty() {
            base["usbRecording"] = json!(recording);
        }
        let streams: [&[u8]; STREAMS] = std::array::from_fn(|i| self.streams[i].as_slice());
        for (&id, p) in &mut self.peers {
            let Ok(slot) = p.tx.try_reserve() else {
                continue;
            };
            let mut v = base.clone();
            let c = &mut p.cursor;
            let cut = c.cut(&streams, false);
            c.sequence += 1;
            let mut packet = vec![];
            for (i, data) in cut.data.iter().enumerate() {
                if !data.is_empty() {
                    packet.push(binary(i as u8, self.epoch, c.sequence, data))
                }
            }
            if let Some(f) = &self.frame
                && (cut.snapshot || c.frame.map(|s| s.0) != Some(self.stamp))
            {
                c.frame = Some((self.stamp, true, true));
                v["display"] = json!({"width":u16::from_le_bytes([f[0],f[1]]),"height":u16::from_le_bytes([f[2],f[3]]),"flags":f[4]});
                packet.push(binary(IMAGE as u8, self.epoch, c.sequence, &f[5..]));
            }
            if cut.snapshot {
                p.reported = false;
                v["capabilities"]["scenarios"] = json!(true);
                if self.scenario.is_some() {
                    v["scenario"] = json!({"type":"scenario_started"});
                }
            }
            if !p.reported && !self.outcome.is_null() {
                v["scenario"] = self.outcome.clone();
                p.reported = true;
            }
            v["type"] = json!(if cut.snapshot {
                v["inventory"] = inventory::inventory(
                    self.emu.scenario_board_ref(),
                    self.emu.scenario_board_ref().web_profile(),
                );
                v["registered"] = json!(crate::cli::registered_ids());
                v["view"] = json!(crate::cli::board_view(&self.board));
                "connect_snapshot"
            } else {
                "state"
            });
            v["role"] = json!(if self.owner == Some(id) {
                "control"
            } else {
                "observe"
            });
            v["sequence"] = json!(c.sequence);
            v["truncated"] = json!(cut.truncated);
            packet.push(Message::text(v.to_string()));
            slot.send(packet);
        }
    }
}
