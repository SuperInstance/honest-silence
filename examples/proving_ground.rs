//! Proving ground: prints every number in the README, using only the crate's
//! public API (plus plain arithmetic for the bound formulas of "The mathematics
//! under the fleet", Proposition 6, and for the candidate period it proposes).
//!
//! ```text
//! cargo run --release --example proving_ground          # the README's tables
//! cargo run --release --example proving_ground -- json  # the data the figures are drawn from
//! ```
//!
//! Everything is deterministic (a fixed-seed SplitMix64), so every run prints
//! the same numbers.

use honest_core::{ClockId, Stamp};
use honest_silence::cost::{self, BeaconCost};
use honest_silence::ring::{Held, Rate};
use honest_silence::{Arrival, Gate, Liveness, Send, Sender, StreamState, Tally, Watch};

const RX: ClockId = ClockId(0);
const MEGA: i128 = 1_000_000;

// ------------------------------------------------------------------ helpers

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// Thousands separators: 3600000 -> "3,600,000".
fn th(n: i128) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// An exact rational num/den with den > 0, for worst-case searches.
#[derive(Clone, Copy)]
struct Q(i128, i128);

impl Q {
    fn gt(self, o: Q) -> bool {
        self.0 * o.1 > o.0 * self.1
    }
    fn f(self) -> f64 {
        self.0 as f64 / self.1 as f64
    }
}

fn state_word(s: StreamState) -> &'static str {
    s.code()
}

// ------------------------------------------------ 1. four liveness contracts

const CONTRACTS: [(u64, u64, u64, u32); 4] = [
    (1_000, 100, 50, 100),
    (5_000, 200, 50, 100),
    (60_000, 500, 1_000, 100),
    (2_000, 100, 10, 20_000),
];

/// The candidate period from Proposition 6 of the fleet math doc:
/// p = floor((s - L)(10^6 - ppm)/10^6) - tick - 1. Arithmetic only: the crate
/// does not implement it.
fn candidate_p(s: u64, l: u64, tick: u64, ppm: u32) -> Option<i128> {
    let base = (s as i128 - l as i128) * (MEGA - ppm as i128) / MEGA;
    let p = base - tick as i128 - 1;
    (p >= 1).then_some(p)
}

fn table_contracts() {
    println!("| contract: s, L, tick, drift | beacon period p | effective period | beacons in a silent hour | dead sender flagged within s + L | candidate p |");
    println!("|---|---|---|---|---|---|");
    for (s, l, t, ppm) in CONTRACTS {
        let live = Liveness::new(s, l, t, ppm).unwrap();
        println!(
            "| {} ms, {} ms, {} ms, {} ppm | {} ms | {} ms | {} | {} ms | {} ms |",
            th(s as i128),
            th(l as i128),
            th(t as i128),
            th(ppm as i128),
            th(live.beacon_period() as i128),
            th(cost::effective_period(&live) as i128),
            th(cost::beacons_in_gap(3_600_000, &live) as i128),
            th(live.outage_detection_bound() as i128),
            th(candidate_p(s, l, t, ppm).unwrap()),
        );
    }
    let refused = Liveness::new(300, 200, 100, 100);
    println!(
        "| 300 ms, 200 ms, 100 ms, 100 ppm | refused: `{:?}` | - | - | - | - |",
        refused.unwrap_err()
    );
}

// ------------------------------------------------------- 2. one timeline

const TL: (u64, u64, u64, u32) = (1_000, 100, 50, 100);
const TL_END: i64 = 5_500;
const TL_DEATH: i64 = 3_700;

struct Ev {
    send: i64,
    seq: u64,
    beacon: bool,
    state: StreamState,
    arrive: i64,
    late: bool,
}

/// The statistic the sender's gate sees (τ = 30, ε = 2): calm, a change, a
/// reading inside the error band, calm again.
fn statistic(t: i64) -> i64 {
    match t {
        1_500..=1_649 => 40,
        1_650..=1_749 => 31,
        _ => 12,
    }
}

struct Timeline {
    live: Liveness,
    events: Vec<Ev>,
    runs: Vec<(i64, i64, StreamState)>,
    tally: Tally,
    missing: u64,
    late: u64,
}

fn timeline() -> Timeline {
    let (s, l, tick, ppm) = TL;
    let live = Liveness::new(s, l, tick, ppm).unwrap();
    let gate = Gate::new(30, 2, "lux").unwrap();
    let mut tx = Sender::new(live);
    let mut w = Watch::new(live, RX);
    let mut flight: Vec<(i64, u64, honest_silence::Frame, usize)> = Vec::new();
    let mut events: Vec<Ev> = Vec::new();
    let mut runs: Vec<(i64, i64, StreamState)> = Vec::new();
    let mut tally = Tally::default();
    for t in 0..=TL_END {
        if t < TL_DEATH && t % tick as i64 == 0 {
            if let Send::Frame(f) = tx.tick(t, gate.classify(statistic(t))) {
                // latency in [0, L], varied so that frames reorder
                let lat = ((f.seq * 37) % (l + 1)) as i64;
                events.push(Ev {
                    send: t,
                    seq: f.seq,
                    beacon: f.beacon,
                    state: f.state,
                    arrive: t + lat,
                    late: false,
                });
                flight.push((t + lat, f.seq, f, events.len() - 1));
            }
        }
        flight.sort_by_key(|x| (x.0, x.1));
        while let Some(&(a, _, f, i)) = flight.first() {
            if a > t {
                break;
            }
            if w.on_frame(Stamp::new(RX, a), f).unwrap() == Arrival::Late {
                events[i].late = true;
            }
            flight.remove(0);
        }
        let st = w.state_at(Stamp::new(RX, t)).unwrap();
        if t % 10 == 0 {
            tally.add(st);
        }
        match runs.last_mut() {
            Some(r) if r.2 == st => r.1 = t,
            _ => runs.push((t, t, st)),
        }
    }
    Timeline {
        live,
        events,
        runs,
        tally,
        missing: w.missing(),
        late: w.late(),
    }
}

fn table_timeline(tl: &Timeline) {
    println!("| sent (sender ms) | seq | kind | state carried | arrived (receiver ms) |");
    println!("|---|---|---|---|---|");
    for e in &tl.events {
        let kind = if e.beacon { "beacon" } else { "change" };
        let late = if e.late { " (late: ignored)" } else { "" };
        println!(
            "| {} | {} | {} | {} | {}{} |",
            th(e.send as i128),
            e.seq,
            kind,
            state_word(e.state),
            th(e.arrive as i128),
            late
        );
    }
    println!();
    println!("| receiver time (ms) | state at the watch |");
    println!("|---|---|");
    for (a, b, st) in &tl.runs {
        println!(
            "| {} to {} | {} |",
            th(*a as i128),
            th(*b as i128),
            state_word(*st)
        );
    }
    println!();
    println!("| samples every 10 ms | CHANGED | UNCHANGED-CERTIFIED | INDETERMINATE | NOT-REPORTING | treat as changed | frames missing | late frames |");
    println!("|---|---|---|---|---|---|---|---|");
    let t = tl.tally;
    println!(
        "| {} | {} | {} | {} | {} | {} | {} | {} |",
        t.changed + t.unchanged_certified + t.indeterminate + t.not_reporting,
        t.changed,
        t.unchanged_certified,
        t.indeterminate,
        t.not_reporting,
        t.treat_as_changed(),
        tl.missing,
        tl.late
    );
}

// ------------------------------- 3. Proposition 6: the two readings, as bounds

/// Worst true gap from a send to the next arrival, as an exact rational.
/// Reading A: the one-tick wait is in true time: (p + 1)·f + tick + L.
/// Reading B: the tick is counted on the sender's slow clock: (p + 1 + tick)·f + L.
/// f = 10^6 / (10^6 − ppm). `p` is the crate's own `beacon_period()`.
fn gaps(live: &Liveness) -> (Q, Q) {
    let (p, t, l) = (
        live.beacon_period() as i128,
        live.tick() as i128,
        live.latency() as i128,
    );
    let den = MEGA - live.drift_ppm() as i128;
    let a = Q((p + 1) * MEGA + (t + l) * den, den);
    let b = Q((p + 1 + t) * MEGA + l * den, den);
    (a, b)
}

fn gaps_with_p(p: i128, t: u64, l: u64, ppm: u32) -> Q {
    let den = MEGA - ppm as i128;
    Q((p + 1 + t as i128) * MEGA + l as i128 * den, den)
}

fn table_bound_grids() {
    // The math doc's t2_live grid.
    let mut n = 0u64;
    let (mut wa, mut wb) = (Q(0, 1), Q(0, 1));
    let mut over = 0u64;
    for s in (2..400u64).step_by(3) {
        for l in (0..60u64).step_by(7) {
            for tick in (0..40u64).step_by(5) {
                for ppm in [0u32, 1, 100, 10_000, 200_000, 500_000, 900_000] {
                    let Ok(live) = Liveness::new(s, l, tick, ppm) else {
                        continue;
                    };
                    n += 1;
                    let (a, b) = gaps(&live);
                    let (ra, rb) = (Q(a.0, a.1 * s as i128), Q(b.0, b.1 * s as i128));
                    if ra.gt(wa) {
                        wa = ra;
                    }
                    if rb.gt(wb) {
                        wb = rb;
                    }
                    if b.gt(Q(s as i128, 1)) {
                        over += 1;
                    }
                }
            }
        }
    }
    println!("| grid (the math doc's t2_live) | contracts the crate accepts | reading A: worst gap / s | reading B: worst gap / s | reading B: contracts over s |");
    println!("|---|---|---|---|---|");
    println!(
        "| s < 400, L < 60, tick < 40, seven drifts up to 900,000 ppm | {} | {:.4} | {:.4} | {} |",
        th(n as i128),
        wa.f(),
        wb.f(),
        th(over as i128)
    );
    println!();

    // The math doc's t2b grid, per drift, in units over s.
    println!("| drift | contracts | reading A: worst gap − s | reading B: worst gap − s | reading B worst at s, L, tick (p) | candidate p, reading B: worst gap − s |");
    println!("|---|---|---|---|---|---|");
    for ppm in [1u32, 50, 100, 1_000, 10_000] {
        let mut n = 0u64;
        let mut wa: Option<Q> = None;
        let mut wb: Option<(Q, (u64, u64, u64, u64))> = None;
        let mut wc: Option<Q> = None;
        for s in (2..3_000u64).step_by(7) {
            for l in (0..200u64).step_by(13) {
                for tick in (1..400u64).step_by(9) {
                    let Ok(live) = Liveness::new(s, l, tick, ppm) else {
                        continue;
                    };
                    n += 1;
                    let (a, b) = gaps(&live);
                    let sq = s as i128;
                    let ea = Q(a.0 - sq * a.1, a.1);
                    let eb = Q(b.0 - sq * b.1, b.1);
                    if wa.map_or(true, |w| ea.gt(w)) {
                        wa = Some(ea);
                    }
                    if wb.map_or(true, |w| eb.gt(w.0)) {
                        wb = Some((eb, (s, l, tick, live.beacon_period())));
                    }
                    if let Some(pc) = candidate_p(s, l, tick, ppm) {
                        let c = gaps_with_p(pc, tick, l, ppm);
                        let ec = Q(c.0 - sq * c.1, c.1);
                        if wc.map_or(true, |w| ec.gt(w)) {
                            wc = Some(ec);
                        }
                    }
                }
            }
        }
        let (eb, (s, l, tick, p)) = wb.unwrap();
        println!(
            "| {} ppm | {} | {:.4} | {:.4} | {}, {}, {} ({}) | {:.4} |",
            th(ppm as i128),
            th(n as i128),
            wa.unwrap().f(),
            eb.f(),
            th(s as i128),
            l,
            tick,
            th(p as i128),
            wc.unwrap().f()
        );
    }
}

// ------------------- 4. Proposition 6 again, with the crate's own Sender

/// Reading A: the sender is driven at true times k·tick and reads a clock that
/// runs slow by the full drift bound. Returns the worst true send-to-send gap.
fn worst_gap_reading_a(live: Liveness, sends: usize) -> i128 {
    let mut tx = Sender::new(live);
    let den = MEGA - live.drift_ppm() as i128;
    let tick = live.tick().max(1) as i128;
    let (mut last, mut worst, mut n) = (None::<i128>, 0i128, 0usize);
    let mut k = 0i128;
    while n < sends {
        let t = k * tick;
        let sender_now = (t * den / MEGA) as i64;
        if let Send::Frame(_) = tx.tick(sender_now, StreamState::UnchangedCertified) {
            if let Some(prev) = last {
                worst = worst.max(t - prev);
            }
            last = Some(t);
            n += 1;
        }
        k += 1;
    }
    worst
}

/// Reading B: the sender ticks every `tick` on its own clock (sender times
/// k·tick), and that clock runs slow by the full drift bound. Returns the worst
/// send-to-send gap in sender units; its true length is gap·10^6/(10^6 − ppm).
fn worst_gap_reading_b(live: Liveness, sends: usize) -> i128 {
    let mut tx = Sender::new(live);
    let tick = live.tick().max(1) as i128;
    let (mut last, mut worst, mut n) = (None::<i128>, 0i128, 0usize);
    let mut k = 0i128;
    while n < sends {
        let now = k * tick;
        if let Send::Frame(_) = tx.tick(now as i64, StreamState::UnchangedCertified) {
            if let Some(prev) = last {
                worst = worst.max(now - prev);
            }
            last = Some(now);
            n += 1;
        }
        k += 1;
    }
    worst
}

struct SimRow {
    ppm: u32,
    n: u64,
    worst_a: Q,
    worst_b: Q,
    over_b: u64,
}

fn sim_grid(ppm: u32) -> SimRow {
    let den = MEGA - ppm as i128;
    let mut row = SimRow {
        ppm,
        n: 0,
        worst_a: Q(-1_000_000_000, 1),
        worst_b: Q(-1_000_000_000, 1),
        over_b: 0,
    };
    for l in [0u64, 50] {
        for tick in 1..=500u64 {
            for s in (l + tick + 3)..(l + tick + 1_000) {
                let Ok(live) = Liveness::new(s, l, tick, ppm) else {
                    continue;
                };
                row.n += 1;
                let sq = s as i128 - l as i128;
                // reading A: true gap + L - s
                let ga = worst_gap_reading_a(live, 4);
                let ea = Q(ga - sq, 1);
                if ea.gt(row.worst_a) {
                    row.worst_a = ea;
                }
                // reading B: gap·10^6/den + L - s
                let gb = worst_gap_reading_b(live, 3);
                let eb = Q(gb * MEGA - sq * den, den);
                if eb.gt(row.worst_b) {
                    row.worst_b = eb;
                }
                if eb.0 > 0 {
                    row.over_b += 1;
                }
            }
        }
    }
    row
}

fn table_sender_sim() {
    println!("| drift | contracts simulated | reading A: worst gap + L − s | reading B: worst gap + L − s | reading B: contracts over s |");
    println!("|---|---|---|---|---|");
    for ppm in [100u32, 1_000, 4_750, 10_000] {
        let r = sim_grid(ppm);
        println!(
            "| {} ppm | {} | {:.3} | {:.3} | {} |",
            th(r.ppm as i128),
            th(r.n as i128),
            r.worst_a.f(),
            r.worst_b.f(),
            th(r.over_b as i128)
        );
    }
    println!();

    // The first drift (in 250 ppm steps) at which reading B overruns, L = 0.
    let mut first = None;
    for ppm in (2_000u32..=10_000).step_by(250) {
        let den = MEGA - ppm as i128;
        let mut worst: Option<(Q, u64, u64, u64)> = None;
        for tick in 1..500u64 {
            for s in (tick + 3)..(tick + 1_500) {
                let Ok(live) = Liveness::new(s, 0, tick, ppm) else {
                    continue;
                };
                let g = worst_gap_reading_b(live, 2);
                let e = Q(g * MEGA - s as i128 * den, den);
                if worst.map_or(true, |w| e.gt(w.0)) {
                    worst = Some((e, s, tick, live.beacon_period()));
                }
            }
        }
        let w = worst.unwrap();
        if w.0 .0 > 0 {
            first = Some((ppm, w));
            break;
        }
    }
    let (ppm, (e, s, tick, p)) = first.unwrap();
    println!("| search (reading B, L = 0, tick < 500, drift in 250 ppm steps from 2,000) | first drift that overruns | worst excess there | at s, tick (p) |");
    println!("|---|---|---|---|");
    println!(
        "| the crate's Sender | {} ppm | {:.3} | {}, {} ({}) |",
        th(ppm as i128),
        e.f(),
        th(s as i128),
        tick,
        th(p as i128)
    );
    println!();

    // The first reading-B overrun found by the search above, both readings.
    let (s, l, tick, ppm) = (1_961u64, 0u64, 488u64, 4_750u32);
    let live = Liveness::new(s, l, tick, ppm).unwrap();
    let ga = worst_gap_reading_a(live, 4);
    let gb = worst_gap_reading_b(live, 3);
    let den = MEGA - ppm as i128;
    println!("| case s, L, tick, drift | p | reading A: true gap | reading B: sender gap | reading B: true gap | s − L |");
    println!("|---|---|---|---|---|---|");
    println!(
        "| {}, {}, {}, {} ppm | {} | {} | {} | {:.3} | {} |",
        th(s as i128),
        l,
        tick,
        th(ppm as i128),
        th(live.beacon_period() as i128),
        th(ga),
        th(gb),
        Q(gb * MEGA, den).f(),
        th((s - l) as i128)
    );
}

// --------------------------------- 5. Proposition 3: the free-silence horizon

const FS_DELTA: i64 = 40; // deadband δ, units
const FS_RATE: (u64, u64) = (1, 10); // ρ: 1 unit per 10 ms
const FS_TICK: u64 = 10;
const FS_S: u64 = 2_000;
const FS_STEPS: i64 = 20_000; // 200 s per path
const FS_PATHS: u64 = 200;

struct FsResult {
    min_change_gap: i64,
    changes_late: u64,
    samples: u64,
    outside_naive: u64,
    outside_shifted: u64,
    outside_ring_only: u64,
    beyond_horizon: u64,
    not_reporting: u64,
}

/// 200 random paths that move at most ρ. The sender gates d = |x − last sent|
/// with the crate's Gate (τ = δ, ε = 0, so d ≥ δ sends) and its Sender; every
/// non-beacon frame carries the anchor value beside it. The receiver keeps it in
/// a `Held`, updated only for frames the Watch calls Fresh, stamped at arrival.
///
/// Checks, at every 10 ms on the receiver clock while the watch is not
/// NOT-REPORTING:
/// - naive: |x − v| ≤ min(reach(age), δ), age from the arrival stamp;
/// - shifted: |x − v| ≤ min(reach(age + L), δ + reach(L));
/// - ring only: |x − v| ≤ reach(age + L).
fn free_silence(latency: u64, fifo: bool) -> FsResult {
    let rate = Rate::new(FS_RATE.0, FS_RATE.1).unwrap();
    let live = Liveness::new(FS_S, latency, FS_TICK, 0).unwrap();
    let gate = Gate::new(FS_DELTA, 0, "units").unwrap();
    let mut rng = Rng(0x5157_3e17 ^ latency);
    let mut r = FsResult {
        min_change_gap: i64::MAX,
        changes_late: 0,
        samples: 0,
        outside_naive: 0,
        outside_shifted: 0,
        outside_ring_only: 0,
        beyond_horizon: 0,
        not_reporting: 0,
    };
    let horizon = FS_DELTA * FS_RATE.1 as i64 / FS_RATE.0 as i64;
    for _ in 0..FS_PATHS {
        let mut tx = Sender::new(live);
        let mut w = Watch::new(live, RX);
        let mut held: Option<Held<i64>> = None;
        let mut flight: Vec<(i64, u64, honest_silence::Frame, i64)> = Vec::new();
        let mut last_arrival = 0i64;
        let (mut x, mut v, mut run) = (0i64, 0i64, 0u64);
        let mut anchor = 0i64;
        let mut last_change: Option<i64> = None;
        let mut xs: Vec<i64> = Vec::with_capacity(FS_STEPS as usize + 1);
        for step in 0..=FS_STEPS {
            let t = step * FS_TICK as i64;
            // speed law: at most one unit per 10 ms; velocity persists for a while
            if step > 0 {
                if run == 0 {
                    v = rng.below(3) as i64 - 1;
                    run = 1 + rng.below(120);
                }
                run -= 1;
                x += v;
            }
            xs.push(x);
            let d = (x - anchor).abs();
            let st = gate.classify(d);
            if let Send::Frame(f) = tx.tick(t, st) {
                // only the frame that moves the anchor (and the very first) carries a value
                let moves_anchor = step == 0 || !matches!(st, StreamState::UnchangedCertified);
                if !matches!(st, StreamState::UnchangedCertified) {
                    anchor = x;
                    if let Some(prev) = last_change {
                        if step > 0 {
                            r.min_change_gap = r.min_change_gap.min(t - prev);
                        }
                    }
                    if step > 0 {
                        last_change = Some(t);
                    }
                }
                let delay = if latency == 0 {
                    0
                } else {
                    rng.below(latency + 1) as i64
                };
                let carried = if moves_anchor { anchor } else { i64::MIN };
                // a FIFO link never lets a frame overtake an earlier one
                let arrive = if fifo {
                    (t + delay).max(last_arrival)
                } else {
                    t + delay
                };
                last_arrival = arrive;
                flight.push((arrive, f.seq, f, carried));
            }
            flight.sort_by_key(|q| (q.0, q.1));
            while let Some(&(a, _, f, val)) = flight.first() {
                if a > t {
                    break;
                }
                let arr = w.on_frame(Stamp::new(RX, a), f).unwrap();
                if arr == Arrival::Late && val != i64::MIN && f.seq > 1 {
                    r.changes_late += 1;
                }
                if matches!(arr, Arrival::Fresh { .. }) && val != i64::MIN {
                    let stamp = Stamp::new(RX, a);
                    match held.as_mut() {
                        Some(h) => {
                            if !h.update(val, stamp) {
                                *h = Held::new(val, stamp);
                            }
                        }
                        None => held = Some(Held::new(val, stamp)),
                    }
                }
                flight.remove(0);
            }
            let now = Stamp::new(RX, t);
            if w.state_at(now).unwrap() == StreamState::NotReporting {
                if step > 0 {
                    r.not_reporting += 1;
                }
                continue;
            }
            let Some(h) = held else { continue };
            let age = h.age(now).unwrap();
            let err = (xs[step as usize] - h.value()).unsigned_abs();
            r.samples += 1;
            if age as i64 > horizon {
                r.beyond_horizon += 1;
            }
            let naive = rate.reach(age).unwrap().min(FS_DELTA as u64);
            let shifted = rate
                .reach(age + latency)
                .unwrap()
                .min(FS_DELTA as u64 + rate.reach(latency).unwrap());
            let ring_only = rate.reach(age + latency).unwrap();
            r.outside_naive += (err > naive) as u64;
            r.outside_shifted += (err > shifted) as u64;
            r.outside_ring_only += (err > ring_only) as u64;
        }
    }
    r
}

fn table_free_silence() {
    let rate = Rate::new(FS_RATE.0, FS_RATE.1).unwrap();
    let horizon = FS_DELTA * FS_RATE.1 as i64 / FS_RATE.0 as i64;
    println!("| setting | value |");
    println!("|---|---|");
    println!("| deadband δ | {FS_DELTA} units |");
    println!("| top rate ρ (`Rate::new(1, 10)`) | 1 unit per 10 ms |");
    println!("| free-silence horizon δ/ρ | {horizon} ms |");
    println!(
        "| reach ring at δ/ρ, `rate.reach({horizon})` | {} units |",
        rate.reach(horizon as u64).unwrap()
    );
    println!("| staleness bound s | {} ms |", th(FS_S as i128));
    println!(
        "| beacon period p (tick 10 ms, no drift, L = 0) | {} ms |",
        th(Liveness::new(FS_S, 0, FS_TICK, 0).unwrap().beacon_period() as i128)
    );
    println!();
    println!("| latency L, link | shortest gap between change frames | change frames overtaken (Late) | receiver samples (age > δ/ρ) | outside min(reach(age), δ) | outside min(reach(age + L), δ + reach(L)) | outside reach(age + L) |");
    println!("|---|---|---|---|---|---|---|");
    for (l, fifo) in [(0u64, true), (50, true), (50, false)] {
        let r = free_silence(l, fifo);
        println!(
            "| {} ms, {} | {} ms | {} | {} ({}) | {} | {} | {} |",
            l,
            if fifo { "in order" } else { "reordering" },
            r.min_change_gap,
            th(r.changes_late as i128),
            th(r.samples as i128),
            th(r.beyond_horizon as i128),
            th(r.outside_naive as i128),
            th(r.outside_shifted as i128),
            th(r.outside_ring_only as i128)
        );
        let _ = r.not_reporting;
    }
}

// ----------------------------------------------- 6. the reach ring, Gettysburg

const RING_AGES: [u64; 6] = [5, 10, 15, 20, 30, 60];

fn table_ring() {
    // 85.5 yd/min = 171 yd per 2 min
    let rate = Rate::new(171, 2).unwrap();
    let c = ClockId(0);
    let h = Held::new((0i64, 0i64), Stamp::new(c, 0));
    println!("| age of the report (min) | reach ring (yd) | held position |");
    println!("|---|---|---|");
    for a in RING_AGES {
        let ring = h.ring(Stamp::new(c, a as i64), rate, "yd").unwrap();
        println!(
            "| {} | {} | {:?} (unchanged) |",
            a,
            th(ring.bound.num() as i128),
            h.value()
        );
    }
}

// ------------------------------------------------------ 7. beacon pricing

/// One hour, sender tick 50 ms, frames of 10 bytes; a change every few minutes.
fn pricing_row(s: u64) -> (u64, u64, u64, u64, f64, f64) {
    let live = Liveness::new(s, 200, 50, 100).unwrap();
    let frame_bytes = 10u64; // Frame::to_bytes is 10 bytes
    let mut rng = Rng(0xbeac_0001);
    let mut tx = Sender::new(live);
    let (mut changes, mut beacons) = (0u64, 0u64);
    let mut gaps = Vec::new();
    let mut last_change = 0i64;
    let ticks = 3_600_000 / 50;
    for k in 0..ticks {
        let t = k * 50;
        // a change on about one tick in 4,000 (every ~3.3 minutes)
        let st = if k > 0 && rng.below(4_000) == 0 {
            StreamState::Changed
        } else {
            StreamState::UnchangedCertified
        };
        if let Send::Frame(f) = tx.tick(t as i64, st) {
            if f.beacon {
                beacons += 1;
            } else {
                changes += 1;
                if k > 0 {
                    gaps.push((t as i64 - last_change) as u64);
                }
                last_change = t as i64;
            }
        }
    }
    // the open tail after the last frame (the hour ends at a tick boundary)
    gaps.push((3_599_950 - last_change) as u64 + 1);
    let priced = BeaconCost::of_gaps(gaps.iter().copied(), &live, frame_bytes);
    let baseline = ticks * frame_bytes;
    let deadband = changes * frame_bytes;
    let claimed = cost::saving_ratio(baseline, deadband, 0).unwrap().to_f64();
    let honest = cost::saving_ratio(baseline, deadband, priced.bytes)
        .unwrap()
        .to_f64();
    (
        changes,
        beacons,
        priced.beacons,
        priced.bytes,
        claimed,
        honest,
    )
}

fn table_pricing() {
    println!("| staleness bound s | change frames | beacons sent by `Sender` | beacons priced by `cost` | beacon bytes | saving without beacons | saving with beacons |");
    println!("|---|---|---|---|---|---|---|");
    for s in [1_000u64, 5_000, 60_000] {
        let (c, b, pb, bytes, claimed, honest) = pricing_row(s);
        println!(
            "| {} ms | {} | {} | {} | {} | {:.1}x | {:.1}x |",
            th(s as i128),
            c,
            th(b as i128),
            th(pb as i128),
            th(bytes as i128),
            claimed,
            honest
        );
    }
}

// ------------------------------------------------------------- figure data

fn json() {
    let tl = timeline();
    let mut o = String::from("{");
    o += &format!(
        "\"timeline\":{{\"s\":{},\"L\":{},\"tick\":{},\"ppm\":{},\"p\":{},\"death\":{},\"end\":{},\"events\":[",
        tl.live.staleness(),
        tl.live.latency(),
        tl.live.tick(),
        tl.live.drift_ppm(),
        tl.live.beacon_period(),
        TL_DEATH,
        TL_END
    );
    for (i, e) in tl.events.iter().enumerate() {
        if i > 0 {
            o += ",";
        }
        o += &format!(
            "{{\"send\":{},\"seq\":{},\"beacon\":{},\"state\":\"{}\",\"arrive\":{},\"late\":{}}}",
            e.send,
            e.seq,
            e.beacon,
            e.state.code(),
            e.arrive,
            e.late
        );
    }
    o += "],\"runs\":[";
    for (i, (a, b, st)) in tl.runs.iter().enumerate() {
        if i > 0 {
            o += ",";
        }
        o += &format!("[{a},{b},\"{}\"]", st.code());
    }
    o += "],\"stat\":[";
    let pts: Vec<String> = (0..TL_DEATH)
        .step_by(50)
        .map(|t| format!("[{t},{}]", statistic(t)))
        .collect();
    o += &pts.join(",");
    o += "]},";

    // free-silence horizon: reach by age, δ, s
    let rate = Rate::new(FS_RATE.0, FS_RATE.1).unwrap();
    let ages: Vec<String> = (0..=2_600u64)
        .step_by(20)
        .map(|a| format!("[{a},{}]", rate.reach(a).unwrap()))
        .collect();
    o += &format!(
        "\"horizon\":{{\"delta\":{},\"rho_num\":{},\"rho_den\":{},\"s\":{},\"reach\":[{}]}},",
        FS_DELTA,
        FS_RATE.0,
        FS_RATE.1,
        FS_S,
        ages.join(",")
    );

    // reach rings
    let rr = Rate::new(171, 2).unwrap();
    let rings: Vec<String> = RING_AGES
        .iter()
        .map(|&a| format!("[{a},{}]", rr.reach(a).unwrap()))
        .collect();
    o += &format!("\"rings\":[{}],", rings.join(","));

    // Proposition 6 by tick, at 10,000 ppm, s = 562 and L = 65 (the t2b worst case's s and L):
    // worst gap - s under both readings as tick varies, from the bound formulas
    let mut pts = Vec::new();
    for tick in 1..=480u64 {
        if let Ok(live) = Liveness::new(562, 65, tick, 10_000) {
            let (a, b) = gaps(&live);
            pts.push(format!(
                "[{tick},{:.4},{:.4}]",
                Q(a.0 - 562 * a.1, a.1).f(),
                Q(b.0 - 562 * b.1, b.1).f()
            ));
        }
    }
    o += &format!(
        "\"prop6\":{{\"s\":562,\"L\":65,\"ppm\":10000,\"pts\":[{}]}}",
        pts.join(",")
    );
    o += "}";
    println!("{o}");
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("json") {
        json();
        return;
    }
    println!("## 1. Four liveness contracts (beacon period from s, L, tick, drift)\n");
    table_contracts();
    println!("\n## 2. One stream, sent, delivered and watched (s = 1,000 ms, L = 100 ms, tick 50 ms, 100 ppm; the sender dies at 3,700 ms)\n");
    let tl = timeline();
    table_timeline(&tl);
    println!("\n## 3. Proposition 6 as bounds, with the crate's beacon_period()\n");
    table_bound_grids();
    println!("\n## 4. Proposition 6 with the crate's Sender, both readings\n");
    table_sender_sim();
    println!("\n## 5. Proposition 3: the free-silence horizon\n");
    table_free_silence();
    println!("\n## 6. The reach ring (Gettysburg: 85.5 yd/min)\n");
    table_ring();
    println!("\n## 7. What the beacons cost (one hour, tick 50 ms, 10-byte frames, L = 200 ms, 100 ppm)\n");
    table_pricing();
    println!("\n## 8. Sizes (this build's target)\n");
    println!("| type | bytes |");
    println!("|---|---|");
    println!("| `Gate` | {} |", std::mem::size_of::<Gate>());
    println!("| `Liveness` | {} |", std::mem::size_of::<Liveness>());
    println!("| `Sender` | {} |", std::mem::size_of::<Sender>());
    println!("| `Watch` | {} |", std::mem::size_of::<Watch>());
    println!(
        "| `Frame` on the wire (`to_bytes`) | {} |",
        honest_silence::Frame {
            seq: 1,
            state: StreamState::Changed,
            beacon: false
        }
        .to_bytes()
        .len()
    );
}
