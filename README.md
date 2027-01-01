# honest-silence

Tell a quiet stream from a dead one. A sensor that reports only on change is silent most
of the time; this crate makes sure a receiver never reads that silence as "nothing changed"
unless the sender has proved, on a schedule, that it is still there.

![A sender's change frames and beacons, their arrivals on the receiver's clock, and the watch's state band ending in NOT-REPORTING once the newest arrival is older than s](docs/figures/timeline.svg)

**What it is for.** You run send-on-delta telemetry (a camera tile, a light sensor, a
replica's heartbeat) to save bytes, and somewhere downstream a dashboard or a decision tier
reads the stream. When the stream goes quiet you need to know whether the room is calm or
the sensor is dead, and you need the answer on the receiver's own clock, with a bound you
can state.

**What it is not.** It is not a transport (frames carry a sequence number and a state,
never a value or a sender time; values ride on `deadband-link` or your own layer), and it
is not an adaptive failure detector: the staleness bound `s` is a contract you declare, not
something it learns. One part of its guarantee rests on a reading of the spec that has not
been ruled on yet; see [The open question](#the-open-question-which-clock-counts-the-tick)
and [What this version does and does not do](#what-this-version-does-and-does-not-do).

| State | Meaning |
|---|---|
| `CHANGED` | statistic `d > τ + ε` |
| `UNCHANGED-CERTIFIED` | `d < τ − ε`: the only state that may be called calm |
| `INDETERMINATE` | inside the certified error band, or NaN: treat as changed, count apart |
| `NOT-REPORTING` | no frame inside the staleness bound, by the **receiver's** clock |

- `Gate` classifies a statistic against `τ ± ε` (ε is a certificate).
- `Watch` runs on the receiver's own clock. Frames carry a sequence number,
  not a sender time; reordered or duplicate frames are counted and ignored.
- `Liveness` derives the beacon period from the staleness bound `s`, link
  latency `L`, the sender's tick and its clock drift
  (`p = ⌊(s − L − tick)·(1 − ppm·10⁻⁶)⌋ − 1`), and refuses a contract no
  period can meet. `Sender` sends change frames when the gate says so and
  beacons when the period runs out.
- `Tally` keeps the four counts apart and has no "quiet" total;
  `Watch::claim_unchanged` refuses "no change" about a stream that is not
  reporting (`REFUSE-UNCERTIFIED-CLAIM`); `Watch::fresh` refuses stale
  evidence (`REFUSE-STALE`, with the age as certificate).
- `cost` reprices a send log with its beacons, so a byte saving cannot be
  claimed with the beacons left out.
- `ring` holds a last-seen value still and grows a reach ring (`age × top
  rate`, rounded up) around it instead of guessing where it went.

`no_std`, no allocation, MSRV 1.70, depends only on `honest-core`.

## Quick start

```text
[dependencies]
honest-silence = "0.1"
honest-core = "0.1"
```

```rust
use honest_core::{ClockId, Stamp};
use honest_silence::{cost, Gate, Liveness, Send, Sender, StreamState, Tally, Watch};

let rx = ClockId(0); // receiver's monotonic clock, ms
let live = Liveness::new(5_000, 200, 50, 100).unwrap(); // s = 5 s, L = 200 ms, tick 50 ms, ±100 ppm
let gate = Gate::new(30, 2, "lux").unwrap();
let (mut tx, mut watch) = (Sender::new(live), Watch::new(live, rx));

// the sender sees a steady room; it sends once, then beacons every p
let mut arrivals = 0;
for t in (0..20_000).step_by(50) {
    if let Send::Frame(f) = tx.tick(t, gate.classify(12)) {
        watch.on_frame(Stamp::new(rx, t + 120), f).unwrap();
        arrivals += 1;
    }
}
assert_eq!(arrivals, 5); // the first frame and four beacons in 20 s
let now = Stamp::new(rx, 20_000);
assert_eq!(watch.state_at(now), Ok(StreamState::UnchangedCertified));

// then it dies: five seconds after the last arrival the stream is not calm
let later = Stamp::new(rx, 30_000);
assert_eq!(watch.state_at(later), Ok(StreamState::NotReporting));
assert_eq!(watch.claim_unchanged(later).code(), "REFUSE-UNCERTIFIED-CLAIM");

let mut tally = Tally::default();
tally.add(watch.state_at(later).unwrap());
assert_eq!((tally.unchanged_certified, tally.not_reporting), (0, 1));

// what the beacons cost on a log with one silent hour
let c = cost::BeaconCost::of_gaps([3_600_000], &live, 16);
assert_eq!(c.beacons, 3_600_000 / cost::effective_period(&live));
```

`cargo run --example quick_start` runs the same code with prints:

```text
beacon period p = 4748 ms
sent at      0 ms  seq 1  beacon false
sent at   4750 ms  seq 2  beacon true
sent at   9500 ms  seq 3  beacon true
sent at  14250 ms  seq 4  beacon true
sent at  19000 ms  seq 5  beacon true
at 20,000 ms: UNCHANGED-CERTIFIED
at 30,000 ms: NOT-REPORTING; a "no change" claim gets REFUSE-UNCERTIFIED-CLAIM
NOT-REPORTING from 24121 ms on
one silent hour: 757 beacons, 12112 bytes at 16 bytes each
```

## The idea, from intuition to equations

### The intuition

Think of a night watchman who phones the office only when something happens. A quiet
phone could mean a quiet night or a watchman asleep. The office fixes this with one rule:
"if nothing happens, call anyway every hour". Now silence has a shelf life. For an hour
after the last call, a quiet phone means a quiet night; after that it means "we do not
know", and the office must say so instead of reporting calm.

Three details make the rule honest. The hour is counted on the **office's** clock, because
the watchman's watch may be slow. The watchman must call early enough that the call still
arrives in time after a slow line and a slow watch. And while the phone is quiet, the
office does not guess where things went: it keeps the last report and draws a circle
around it that grows with the report's age.

### Definitions

All times are integers in one unit (here milliseconds).

- **Gate.** A change statistic `d` (an integer the caller computes, for example the
  distance from the last value sent), a threshold `τ`, and a certified error `ε` on `d`.
  `d > τ + ε` is CHANGED, `d < τ − ε` is UNCHANGED-CERTIFIED, anything else (including
  `τ ± ε` itself, and NaN in `classify_f64`) is INDETERMINATE.
- **Liveness contract** `(s, L, tick, ppm)`: `s`, the staleness bound, the oldest evidence
  the receiver will accept, on the receiver's clock; `L`, the bound on send-to-arrival
  delay; `tick`, how often the sender looks (it can send only on a tick); `ppm`, the bound on
  how fast or slow the sender's clock runs. Write `f = 10⁶ / (10⁶ − ppm)` for the most a
  sender-clock interval can stretch in true time.
- **Beacon period**, on the sender's clock:

  ```text
  p = ⌊(s − L − tick) · (10⁶ − ppm) / 10⁶⌋ − 1        refused if p < 1 or s < L + tick
  ```

  Beacons actually fall on ticks, at the **effective period** `P = ⌈p / tick⌉ · tick`.
- **Age** of a watch at receiver time `t`: `t − last_rx`, where `last_rx` is the latest
  arrival of a frame that was newer (higher `seq`) than everything before it.
  **State** at `t`: the newest frame's state if `age ≤ s`, otherwise NOT-REPORTING.
- **Reach ring.** A top rate `ρ = num/den` and a held value seen at stamp `t₀`:
  `reach(age) = ⌈age · ρ⌉`, rounded up so it never understates.

In the fleet's terms ("The mathematics under the fleet"): a held value with its reach ring
is an **honest quantity**, a certified set (the ball of radius `reach`) on a named clock
(the watch's `ClockId`) with a receipt (a certificate of kind `honest-silence/reach`). The
four stream states map onto the **four verdicts** through `Watch::claim_unchanged`:
UNCHANGED-CERTIFIED is accept, INDETERMINATE is inconclusive, CHANGED and NOT-REPORTING
are refused (`REFUSE-UNCERTIFIED-CLAIM`). NOT-REPORTING plays the part of could-not-look:
no amount of precision resolves it, only a new frame.

### The precise statements

**1. The gate is sound** (proven; tested on 5,000 random cases in `tests/states.rs`). If the
true statistic is within `ε` of the measured `d`, CHANGED implies the true value is above `τ`
and UNCHANGED-CERTIFIED implies it is below `τ`. Proof: `d > τ + ε` and `|true − d| ≤ ε`
give `true > τ`; the other case is symmetric. This is the honest order's interval comparison
(the math doc's Propositions 1 and 2) applied to the interval `[d − ε, d + ε]` against `τ`.

**2. The liveness guarantee, with the tick wait in true time** (proven; tested by the
property test in `tests/liveness.rs` on 300 random contracts, and on every contract of two
grids below). If every frame arrives within `L` of being sent, the sender's clock is slow by
at most `ppm`, and the wait for the next tick is measured in true time, then the true gap from
any send to the next arrival is at most `s`. So a live sender is never NOT-REPORTING, and a
dead one is NOT-REPORTING at every receiver time more than `s` after its newest arrival,
which is at most `s + L` after its last send.

*Proof.* The sender beacons at the first tick where its own clock shows at least `p` since its
last send. A clock slow by at most `ppm` advances at least `(10⁶ − ppm)/10⁶` per true unit,
and an integer clock can show up to one unit less, so after `(p + 1)·f` true units it shows at
least `p`. The next tick comes at most `tick` later, and the frame arrives at most `L` after
that:

```text
gap ≤ (p + 1)·f + tick + L ≤ s      because the floor makes  p + 1 ≤ (s − L − tick)(10⁶ − ppm)/10⁶
```

∎ The `−1` in `p` pays for the integer clock. The floor and the `−1` are this crate's
**refusal lean**: the period rounds down, so it can cost beacons, never freshness.

The property test drives a sender and a watch through random latencies in `[0, L]` (so frames
reorder), random true drift within the bound, sends only on ticks, long quiet runs and random
deaths, and checks both halves at every time step. A second property checks that
`cost::beacons_in_gap` equals the beacons the sender actually sends.

### The open question: which clock counts the tick?

**3. Proposition 6 of "The mathematics under the fleet", stated openly** (the finding is
proven; which reading the spec means has **not been ruled on**). The sender ticks on its own
clock. If that clock is slow, the wait for the next tick is slow too, and the bound in
statement 2 becomes

```text
reading A (tick wait in true time):           gap ≤ (p + 1)·f + tick + L
reading B (tick counted on the sender clock): gap ≤ (p + 1 + tick)·f + L  =  reading A + tick · ppm / (10⁶ − ppm)
```

Since reading A never exceeds `s` (statement 2), reading B can overrun `s` by at most
`tick · ppm / (10⁶ − ppm)`, and it does reach that. Both readings, computed with the crate's
own `beacon_period()`:

![Worst gap minus s against tick at 10,000 ppm: reading A stays at or below zero, reading B climbs in steps to 4.01 at tick 397](docs/figures/beacon_readings.svg)

On the math doc's two grids (`cargo run --release --example proving_ground`, section 3), the
crate accepts exactly the 58,644 contracts the doc counted, reading A's worst gap is exactly
`s`, and reading B overruns by 0.3974 units at 1,000 ppm and 4.0101 units at 10,000 ppm
(the doc's "0.40" and "4.0"), both with a tick of 397. Up to 100 ppm the floor and the `−1`
absorb the stretch in both readings:

| grid (the math doc's t2_live) | contracts the crate accepts | reading A: worst gap / s | reading B: worst gap / s | reading B: contracts over s |
|---|---|---|---|---|
| s < 400, L < 60, tick < 40, seven drifts up to 900,000 ppm | 58,644 | 1.0000 | 6.6071 | 22,869 |

| drift | contracts | reading A: worst gap − s | reading B: worst gap − s | reading B worst at s, L, tick (p) | candidate p, reading B: worst gap − s |
|---|---|---|---|---|---|
| 1 ppm | 277,971 | -0.9970 | -0.9970 | 2,998, 0, 1 (2,995) | -0.9970 |
| 50 ppm | 277,971 | -0.8502 | -0.8501 | 2,998, 0, 1 (2,995) | -0.8501 |
| 100 ppm | 277,971 | -0.7004 | -0.7003 | 2,998, 0, 1 (2,995) | -0.7003 |
| 1,000 ppm | 277,971 | 0.0000 | 0.3974 | 1,423, 26, 397 (998) | 0.0000 |
| 10,000 ppm | 277,971 | 0.0000 | 4.0101 | 562, 65, 397 (98) | 0.0000 |

These are worst cases over every phase of the sender's clock. The crate's actual `Sender`,
driven tick by tick (section 4: reading A drives it at true times `k·tick` and lets it read a
clock slowed by the full drift bound; reading B lets it tick at `k·tick` on its own clock and
converts to true time), never overruns under reading A, and under reading B first overruns at
4,750 ppm (the last two tables, printed by the same section):

| drift | contracts simulated | reading A: worst gap + L − s | reading B: worst gap + L − s | reading B: contracts over s |
|---|---|---|---|---|
| 100 ppm | 997,000 | -2.000 | -2.851 | 0 |
| 1,000 ppm | 997,000 | -2.000 | -1.505 | 0 |
| 4,750 ppm | 997,000 | -2.000 | 0.102 | 16 |
| 10,000 ppm | 997,000 | -2.000 | 2.960 | 2,602 |

| search (reading B, L = 0, tick < 500, drift in 250 ppm steps from 2,000) | first drift that overruns | worst excess there | at s, tick (p) |
|---|---|---|---|
| the crate's Sender | 4,750 ppm | 0.316 | 1,961, 488 (1,465) |

| case s, L, tick, drift | p | reading A: true gap | reading B: sender gap | reading B: true gap | s − L |
|---|---|---|---|---|---|
| 1,961, 0, 488, 4,750 ppm | 1,465 | 1,952 | 1,952 | 1961.316 | 1,961 |

**What each reading means for you.** Under reading A (a tick driven by a timer that does not
share the sender clock's drift) the current formula is exact and the guarantee holds as
stated. Under reading B (one oscillator drives both the clock and the tick, which is how most
senders tick) the guarantee holds for quartz-class drift (100 ppm and below: no overrun on
either grid) and can fail by a fraction of a unit to a few units at 1,000 to 10,000 ppm with
long ticks. The math doc gives a period that holds in both readings,

```text
p′ = ⌊(s − L) · (10⁶ − ppm) / 10⁶⌋ − tick − 1
```

with proof: reading B's gap is at most `(p′ + 1 + tick)·f + L`, and the floor makes
`p′ + 1 + tick ≤ (s − L)(10⁶ − ppm)/10⁶`. On the grid above it never exceeds `s` (the last
column), and for the four contracts under "Measured" it gives the same period as the current
formula. This crate does **not** implement `p′`; changing the formula waits for Casey's
ruling on which reading the spec means.

### The free-silence horizon

**4. Silence is free up to `δ/ρ`, with delivery delay** (the math doc's Proposition 3,
now stated with delivery delay; proven there; tested here with the crate's `Gate`, `Sender`,
`Watch`, `Held` and `Rate` on 200 random paths). Let the true value move at speed at most `ρ`,
let the sender send whenever `|x − last sent|` reaches a deadband `δ` (a `Gate` with `τ = δ`,
`ε = 0`, fed `d = |x − last sent|`), and let frames arrive up to `L` after they are sent. Then
(a) consecutive change frames are at least `δ/ρ` apart; (b) at arrival-age `a` the receiver can
certify `|x − v| ≤ ρ·(a + L)` from the speed law alone; (c) a live sender's deadband certifies
only `|x − v| ≤ δ + ρ·L`, because a newer change frame may be in flight. So silence adds nothing
to a live deadband while `a ≤ δ/ρ`, and keeps the radius within `δ` itself only while
`a ≤ δ/ρ − L`. Beacons buy the stretch from there to `s`. With `L = 0` this is the original
statement: if `s ≤ δ/ρ`, beacons buy nothing the physics did not already give.

![Certified radius against age, with no delivery delay (L = 0): the reach ring rises as rho times age, capped at delta from delta/rho = 400 ms to s = 2,000 ms by the beacons, then NOT-REPORTING](docs/figures/horizon.svg)

| setting | value |
|---|---|
| deadband δ | 40 units |
| top rate ρ (`Rate::new(1, 10)`) | 1 unit per 10 ms |
| free-silence horizon δ/ρ | 400 ms |
| reach ring at δ/ρ, `rate.reach(400)` | 40 units |
| staleness bound s | 2,000 ms |
| beacon period p (tick 10 ms, no drift, L = 0) | 1,989 ms |

| latency L, link | shortest gap between change frames | change frames overtaken (Late) | receiver samples (age > δ/ρ) | outside min(reach(age), δ) | outside min(reach(age + L), δ + reach(L)) | outside reach(age + L) |
|---|---|---|---|---|---|---|
| 0 ms, in order | 400 ms | 0 | 4,000,200 (2,033,480) | 0 | 0 | 0 |
| 50 ms, in order | 400 ms | 0 | 3,999,613 (2,078,789) | 1,217,815 | 0 | 0 |
| 50 ms, reordering | 400 ms | 15,194 | 3,999,613 (2,673,999) | 1,706,378 | 868,020 | 0 |

Read the rows in order. With no latency the proposition holds as stated: the shortest gap is
exactly `δ/ρ`, no sample leaves `min(ρ·age, δ)`, and about half the receiver's samples were
older than `δ/ρ`, so in this workload the lease did the work about half the time. With
latency, the receiver stamps the **arrival**, and the value is older than that by up to `L`:
count the age from `arrival − L` and widen the cap by `ρ·L`, and the bound holds again on an
in-order link. On a link that reorders, a change frame overtaken by a later frame is `Late` and ignored, so the
value it carried never reaches the receiver, and (c) fails while (b), the ring `ρ·(a + L)`, stays
sound: that is the last row. The math doc's test t4c_reorder reproduces this (2,545 samples
outside `δ + ρL` in 4,000,000) and shows the fix: a late frame that carries a newer value than
the one held (for example, one overtaken only by beacons, which carry no value) still replaces
it (0 outside). This crate does not do that yet (item 4 below). The math doc now
states Proposition 3 with `L`.

**5. The reach ring never understates** (proven from the ceiling; tested on 3,000 random
cases in `tests/ring.rs`, including that it is the least such integer). The held value never
moves; `Held::update` takes only a strictly newer stamp on the same clock.

![Concentric reach rings at 5, 10, 20 and 30 minutes around a held report that does not move](docs/figures/rings.svg)

| age of the report (min) | reach ring (yd) | held position |
|---|---|---|
| 5 | 428 | (0, 0) (unchanged) |
| 10 | 855 | (0, 0) (unchanged) |
| 15 | 1,283 | (0, 0) (unchanged) |
| 20 | 1,710 | (0, 0) (unchanged) |
| 30 | 2,565 | (0, 0) (unchanged) |
| 60 | 5,130 | (0, 0) (unchanged) |

(From the Gettysburg information model: infantry at quick time, 85.5 yd/min, is
`Rate::new(171, 2)` per minute; a 30-minute-old report carries a ring of 2,565 yd.)

**6. Beacon pricing counts what the sender sends** (read from code; tested on 300 random logs
in `tests/liveness.rs`, and on the three one-hour logs under "Measured"). The beacons strictly
inside a silent gap `g` between two transmissions are `⌊(g − 1)/P⌋` with `P` the effective
period. (The cascade design's §5 test counts `⌊g/p⌋`, which over-counts by one when `p`
divides `g` and ignores the tick.)

### A worked example

The quick start's contract is `s = 5,000`, `L = 200`, `tick = 50`, `ppm = 100` (ms):

```text
p = ⌊(5000 − 200 − 50) · 999,900 / 10⁶⌋ − 1 = ⌊4749.525⌋ − 1 = 4748
P = ⌈4748 / 50⌉ · 50 = 4750                  beacons at 4,750, 9,500, 14,250, 19,000
reading A: (4748 + 1) · 1.0001 + 50 + 200 ≈ 4999.5 ≤ 5000
reading B: (4748 + 1 + 50) · 1.0001 + 200 ≈ 4999.5 ≤ 5000   (at 100 ppm both readings hold)
```

The newest frame arrives at 19,000 + 120 = 19,120 on the receiver's clock. At 20,000 its age
is 880, inside `s`: UNCHANGED-CERTIFIED. The first instant whose age exceeds `s` is 24,121, and
from then on the stream is NOT-REPORTING; at 30,000 a "no change" claim is refused. One
silent hour holds `⌊(3,600,000 − 1)/4,750⌋ = 757` beacons, 12,112 bytes at 16 bytes each.

The timeline at the top is a second run (`proving_ground`, section 2) with a change, a reading
inside the error band, a reordered frame, and a death:

| sent (sender ms) | seq | kind | state carried | arrived (receiver ms) |
|---|---|---|---|---|
| 0 | 1 | change | UNCHANGED-CERTIFIED | 37 |
| 850 | 2 | beacon | UNCHANGED-CERTIFIED | 924 |
| 1,500 | 3 | change | CHANGED | 1,510 |
| 1,550 | 4 | change | CHANGED | 1,597 |
| 1,600 | 5 | change | CHANGED | 1,684 (late: ignored) |
| 1,650 | 6 | change | INDETERMINATE | 1,670 |
| 1,700 | 7 | change | INDETERMINATE | 1,757 |
| 1,750 | 8 | change | UNCHANGED-CERTIFIED | 1,844 |
| 2,600 | 9 | beacon | UNCHANGED-CERTIFIED | 2,630 |
| 3,450 | 10 | beacon | UNCHANGED-CERTIFIED | 3,517 |

| receiver time (ms) | state at the watch |
|---|---|
| 0 to 36 | NOT-REPORTING |
| 37 to 1,509 | UNCHANGED-CERTIFIED |
| 1,510 to 1,669 | CHANGED |
| 1,670 to 1,843 | INDETERMINATE |
| 1,844 to 4,517 | UNCHANGED-CERTIFIED |
| 4,518 to 5,500 | NOT-REPORTING |

| samples every 10 ms | CHANGED | UNCHANGED-CERTIFIED | INDETERMINATE | NOT-REPORTING | treat as changed | frames missing | late frames |
|---|---|---|---|---|---|---|---|
| 551 | 16 | 414 | 18 | 103 | 34 | 1 | 1 |

The sender dies at 3,700 ms; its last beacon arrived at 3,517, and the watch turns
NOT-REPORTING at 4,518, the first millisecond more than `s` after it. Note the last two
columns: seq 6 overtook seq 5, so the watch counted one frame missing when seq 6 arrived and
then counted seq 5 as late; nothing was lost.

## Measured, not claimed

Every number in this README is printed by `cargo run --release --example proving_ground`
(under a second after the build) or `cargo run --example quick_start`, using only the crate's
public API plus the bound formulas of the math doc and the candidate period `p′` as plain
arithmetic. Sections 2 to 6 of its output are above. The rest:

**Four contracts, and one the crate refuses.** "Beacons in a silent hour" is
`cost::beacons_in_gap(3_600_000, ..)`; "candidate p" is `p′` above, arithmetic only.

| contract: s, L, tick, drift | beacon period p | effective period | beacons in a silent hour | dead sender flagged within s + L | candidate p |
|---|---|---|---|---|---|
| 1,000 ms, 100 ms, 50 ms, 100 ppm | 848 ms | 850 ms | 4,235 | 1,100 ms | 848 ms |
| 5,000 ms, 200 ms, 50 ms, 100 ppm | 4,748 ms | 4,750 ms | 757 | 5,200 ms | 4,748 ms |
| 60,000 ms, 500 ms, 1,000 ms, 100 ppm | 58,493 ms | 59,000 ms | 61 | 60,500 ms | 58,493 ms |
| 2,000 ms, 100 ms, 10 ms, 20,000 ppm | 1,851 ms | 1,860 ms | 1,935 | 2,100 ms | 1,851 ms |
| 300 ms, 200 ms, 100 ms, 100 ppm | refused: `NoBeaconPeriod` | - | - | - | - |

**What the beacons cost.** One hour of a sender that ticks every 50 ms (72,000 ticks, 10-byte
frames, `L = 200 ms`, 100 ppm) and sees a change about once every 4,000 ticks. "Change frames"
counts every non-beacon frame: the first, each change, and each return to calm. The baseline
sends a frame every tick; the savings are `cost::saving_ratio`:

| staleness bound s | change frames | beacons sent by `Sender` | beacons priced by `cost` | beacon bytes | saving without beacons | saving with beacons |
|---|---|---|---|---|---|---|
| 1,000 ms | 37 | 4,788 | 4,788 | 47,880 | 1945.9x | 14.9x |
| 5,000 ms | 37 | 748 | 748 | 7,480 | 1945.9x | 91.7x |
| 60,000 ms | 37 | 52 | 52 | 520 | 1945.9x | 809.0x |

A deadband that hides its beacons would claim 1945.9x here; with a one-second staleness bound
the honest figure is 14.9x. The staleness bound, not the deadband, sets the bill.

**Sizes** on the build target (x86_64 here):

| type | bytes |
|---|---|
| `Gate` | 48 |
| `Liveness` | 40 |
| `Sender` | 72 |
| `Watch` | 88 |
| `Frame` on the wire (`to_bytes`) | 10 |

## When to reach for it

- **Send-on-delta streams whose silence is read by someone else**: sensor telemetry, camera
  tiles that report only on change, a replica that gossips only on write. You want "calm" to
  mean certified calm and "dead" to be flagged within a bound you can write down.
- **Decision tiers that must refuse stale evidence**: `Watch::fresh` gives ACCEPT or
  REFUSE-STALE with the age as a certificate, on the receiver's clock.
- **Byte budgets that must count liveness**: `cost` reprices a send log with its beacons before
  anyone quotes a saving.
- **Old reports on a map**: `ring::Held` keeps the last sighting still and grows a reach ring,
  instead of extrapolating.

**Look elsewhere** if you want suspicion that adapts to observed heartbeat jitter (the φ
accrual failure detector of Hayashibara et al.), group membership with gossip and indirect
probes (SWIM), or liveness built into a protocol (MQTT keep-alive and last will, OPC UA
subscription keep-alives). Those learn or negotiate their timing; this crate derives a period
from a declared contract and proves (under reading A) that it is enough.

**Cost.** `no_std`, no allocation, integer arithmetic on every path except `classify_f64`.
Every call is O(1): `Gate::classify`, `Sender::tick`, `Watch::on_frame` and `Watch::state_at`
are a few compares and adds. The structs are a few dozen bytes (table above); a frame is 10
bytes. Python wheels (PyO3, abi3) are built from `python/`.

## How it fits the fleet

Stamps, certificates (`honest-silence/gate-eps`, `/age`, `/reach`,
`/staleness-bound`), verdicts and provenance labels are `honest-core`
types. The sender side composes with `deadband-link` (transport and byte
ledger) and `csi-snap`; the decide side with `agent-perception` (its
staleness bound is `s`); a watch's outcomes can feed an `e-fixed` process.
Stream states map onto actor-clocks windows when a sensor's own counter is
not synchronised.

In "The mathematics under the fleet" this crate implements three of the recurring structures:
the three-way gate with a dead zone (#1), silence that is honest only inside a liveness
contract (#4, a lease in the sense of Gray and Cheriton), and a held value whose reach grows
with age (#5, the prediction step of a set-membership estimator). Its never-rule, "not
reporting is never read as calm", protects the **information order**: silence can only lower
what the receiver claims to know, never raise it. It leans toward refusal twice: the period
rounds down and the ring rounds up (#6). And it is one half of the free-silence horizon, the
other half being a deadband anchored to the last value sent (`deadband-sync`, Proposition 4).

## What this version does and does not do

Checked against honest-silence 0.1.1 (commit ae717dd) on 2027-01-01 with the tests and the
proving ground.

1. **The liveness guarantee is proven only for reading A** (the tick wait in true time). Under
   reading B (the tick on the sender's own slow clock) the true gap can exceed `s` by up to
   `tick · ppm / (10⁶ − ppm)`: 0.3974 units at 1,000 ppm and 4.0101 at 10,000 ppm in the worst
   phase, 0.316 at 4,750 ppm with the crate's own `Sender`. Nothing overruns at 100 ppm. Which
   reading the spec means is pending Casey's ruling; `proving_ground` section 4 prints the
   failing case with the crate's own `Sender` and checks the candidate `p′` as arithmetic. The
   shipped tests do not contain the reading-B case. The property test in
   `tests/liveness.rs` drives ticks in true time with drifts below 2,000 ppm, so it covers
   reading A only.
2. **No speed law on the `Watch`.** The certified radius `min(ρ·age, δ)` of the free-silence
   horizon is not computed by the crate; you combine `ring` (the speed law) and `Watch` (the
   lease) yourself. The math doc suggests an optional speed law on the `Watch`.
3. **A `Held` stamped at arrival understates by up to `ρ·L`.** Frames carry no sender time, so
   the receiver knows only the arrival. With `L = 50 ms`, 1,217,815 receiver samples fell
   outside `min(reach(age), δ)` with the age counted from arrival; counting from
   `arrival − L` fixes it on an in-order link.
4. **Reordering can hide a short change.** A frame overtaken by a newer one is `Late`, counted
   and ignored, by design (its arrival proves nothing recent). The watch's state follows the
   newest frame, so a change that lasts less than the latency spread can show only in `late()`;
   on the reordering link above, 15,194 change frames were overtaken. `missing()` counts a gap
   when a newer frame arrives (SPEC §4: `missing += f.seq − last_seq − 1`), so a frame that is
   merely reordered is counted in both `missing()` and `late()` (the timeline: 1 and 1,
   nothing lost). When no frame is duplicated, `missing() − late()` is the number of skipped
   frames that have not arrived yet (lost, or still in flight); a duplicate is also counted as
   late, so duplicates make that difference too small (read from the code). The math doc's fix for the
   bound `δ + ρL` (test t4c_reorder): when a late frame carries a newer value than the one held,
   because only value-less beacons overtook it, keep its value while leaving the liveness state
   to the newest frame. Not implemented; it changes behaviour, so it waits for a decision.
5. **The gate is not anchored by itself.** `Gate` classifies whatever statistic you give it. If
   `d` compares each sample with the previous one, drift slower than `τ` per sample is never
   seen (the math doc's Proposition 4); feed it the distance from the last value sent.
6. **"Exactly `s` after its newest frame arrived"** (the earlier README's wording) means: at
   every receiver instant whose age exceeds `s`. On an integer clock that is from
   `newest arrival + s + 1` (24,121 in the quick start), as `state_at` treats `age ≤ s` as
   fresh.
7. Frames carry a state, not a value; the free-silence experiment above carries the anchor
   value beside the frame, as a transport layer would.

## Reproduce the numbers and figures

```text
cargo test                                      # 8 tests and 2 doctests (the README's code among them)
cargo run --example quick_start                 # the quick start above
cargo run --release --example proving_ground    # every table in this README
python3 docs/figures/make_figures.py            # redraw every figure from the same run
```

The figure script needs only the Python standard library; `docs/figures/svgkit.py` draws the
SVGs from `proving_ground -- json`.

## References

Cited from memory, not re-checked against the papers.

- C. G. Gray, D. R. Cheriton. Leases: an efficient fault-tolerant mechanism for distributed file cache consistency. *SOSP* 1989.
- T. D. Chandra, S. Toueg. Unreliable failure detectors for reliable distributed systems. *J. ACM* 43(2), 1996.
- C. Dwork, N. Lynch, L. Stockmeyer. Consensus in the presence of partial synchrony. *J. ACM* 35(2), 1988.
- M. Miśkowicz. Send-on-delta concept: an event-based data reporting strategy. *Sensors* 6(1), 2006.
- F. C. Schweppe. Recursive state estimation: unknown but bounded errors and system inputs. *IEEE Trans. Automatic Control* 13(1), 1968.
- N. Hayashibara, X. Défago, R. Yared, T. Katayama. The φ accrual failure detector. *SRDS* 2004.
- A. Das, I. Gupta, A. Motivala. SWIM: scalable weakly-consistent infection-style process group membership protocol. *DSN* 2002.
- Casey, "The mathematics under the fleet" (2026-12-29): Propositions 3 (free-silence horizon), 4 (anchoring) and 6 (beacon period).
- The unified cascade design (2026-12-28), §1.2, S1, S2 and §5; the Gettysburg Stage 3 information model.

## Licence

MIT.
