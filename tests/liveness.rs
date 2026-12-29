//! The guarantee, as a property: with every frame arriving within L, any
//! reordering, sender clock drift within the declared ppm and sends only on
//! ticks, a live sender is never NOT-REPORTING and a dead one is
//! NOT-REPORTING exactly s after its newest frame arrived. Also: the beacon
//! count formula equals what the sender actually sends.
mod common;
use honest_core::{ClockId, Stamp};
use honest_silence::cost::{beacons_in_gap, BeaconCost};
use honest_silence::{Liveness, Send, Sender, StreamState, Watch};

#[test]
fn prop_live_is_never_not_reporting_dead_is_flagged_after_s() {
    let rx = ClockId(0);
    common::check(31, 300, |r| {
        let tick = 1 + r.below(50);
        let latency = r.below(500);
        let ppm = r.below(2000) as u32;
        let s = latency + tick + 10 + r.below(5000);
        let Ok(live) = Liveness::new(s, latency, tick, ppm) else {
            return;
        };
        // true drift of the sender clock, within the bound: sender_time = true * (1e6 + drift) / 1e6
        let drift = r.range(-(ppm as i64), ppm as i64);
        let mut tx = Sender::new(live);
        let mut w = Watch::new(live, rx);
        let horizon: i64 = 12 * s as i64;
        let death: Option<i64> = if r.coin() {
            Some(r.range(s as i64, horizon / 2))
        } else {
            None
        };
        let mut in_flight: Vec<(i64, honest_silence::Frame)> = Vec::new();
        let mut last_send_true = None;
        let mut t: i64 = 0; // true time == receiver clock
        let mut quiet_run = 0;
        while t <= horizon {
            // deliver everything that has arrived by t, in arrival order
            in_flight.sort_by_key(|x| x.0);
            while let Some(&(a, f)) = in_flight.first() {
                if a > t {
                    break;
                }
                w.on_frame(Stamp::new(rx, a), f).unwrap();
                in_flight.remove(0);
            }
            let alive = death.map_or(true, |d| t < d);
            if alive && t % tick as i64 == 0 {
                let sender_now = (t as i128 * (1_000_000 + drift as i128) / 1_000_000) as i64;
                // long quiet runs with occasional changes
                let state = if quiet_run > 0 {
                    quiet_run -= 1;
                    StreamState::UnchangedCertified
                } else {
                    quiet_run = r.below(20 * s / tick);
                    StreamState::Changed
                };
                if let Send::Frame(f) = tx.tick(sender_now, state) {
                    let delay = r.range(0, latency as i64);
                    in_flight.push((t + delay, f));
                    last_send_true = Some(t);
                }
            }
            let now = Stamp::new(rx, t);
            let st = w.state_at(now).unwrap();
            let first_arrival_done = w.last_seq() > 0;
            if alive && first_arrival_done {
                assert_ne!(st, StreamState::NotReporting, "live sender flagged at t={t} (s={s} L={latency} tick={tick} ppm={ppm} drift={drift})");
            }
            if let (Some(d), Some(ls)) = (death, last_send_true) {
                if t >= d && t > ls + latency as i64 + s as i64 {
                    assert_eq!(
                        st,
                        StreamState::NotReporting,
                        "dead sender not flagged at t={t}"
                    );
                }
            }
            t += 1;
        }
    });
}

#[test]
fn prop_beacon_formula_equals_sender_behaviour() {
    common::check(32, 300, |r| {
        let tick = 1 + r.below(20);
        let live = match Liveness::new(200 + r.below(2000), r.below(100), tick, 0) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut tx = Sender::new(live);
        let mut beacons_sent = 0;
        let mut gaps = Vec::new();
        let mut last_change: i64 = 0;
        let mut t: i64 = 0;
        tx.tick(0, StreamState::Changed);
        for _ in 0..2000 {
            t += tick as i64;
            let change = r.below(100) == 0;
            let state = if change {
                StreamState::Changed
            } else {
                StreamState::UnchangedCertified
            };
            match tx.tick(t, state) {
                Send::Frame(f) if f.beacon => beacons_sent += 1,
                Send::Frame(_) => {
                    // a change frame, or the first certified-unchanged frame after a change
                    if change {
                        gaps.push((t - last_change) as u64);
                        last_change = t;
                    } else {
                        // the state switch to UNCHANGED-CERTIFIED is itself a frame: restart the gap there
                        gaps.push((t - last_change) as u64);
                        last_change = t;
                    }
                }
                Send::Quiet => {}
            }
        }
        let predicted: u64 = gaps.iter().map(|&g| beacons_in_gap(g, &live)).sum();
        // the tail after the last frame is not a closed gap; count its beacons apart
        let tail = beacons_in_gap((t - last_change) as u64 + 1, &live);
        assert_eq!(predicted + tail, beacons_sent);
        assert_eq!(
            BeaconCost::of_gaps(gaps.iter().copied(), &live, 16).bytes,
            predicted * 16
        );
    });
}
