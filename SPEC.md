# honest-silence 0.1 specification

Source: the unified cascade design (2026-12-28), §1.2 stream states, S1
GATE, S2 TICK-AND-TIME and §5 "silence is free"; the Gettysburg Stage 3
information model (last-seen freeze, age ring).

## 1. Gate

`Gate::new(τ, ε, unit)` refuses `τ ± ε` outside `i64`. For integer `d`:
`d > τ + ε` → CHANGED; `d < τ − ε` → UNCHANGED-CERTIFIED; otherwise
INDETERMINATE (the boundaries `τ ± ε` themselves are INDETERMINATE).
`classify_f64` is the same with NaN → INDETERMINATE. The gate's certificate
is `{kind: "honest-silence/gate-eps", unit, bound: ε}`.

## 2. Liveness contract

`Liveness::new(s, L, tick, ppm)`, all in one time unit:

- refuses `ppm ≥ 10^6`, and `s < L + tick`;
- `p = ⌊(s − L − tick) · (10^6 − ppm) / 10^6⌋ − 1`, refused if `p < 1`.

Why each term: a frame can take `L` to arrive; a sender can only send on a
tick, so a due beacon can leave up to one tick late; a sender clock running
slow by `ppm` stretches `p` in true time by up to `10^6/(10^6 − ppm)`; an
integer clock can show `p` elapsed up to one unit late. With these, the true
gap between a frame's send and the next frame's arrival never exceeds `s`.

`outage_detection_bound() = s + L`, counted from the dead sender's last send.

## 3. Sender

`tick(now, state)` on the sender's own clock. A frame is sent when the state
is CHANGED or INDETERMINATE, when the state differs from the last frame's,
on the first tick, or when `now − last_sent ≥ p` (a beacon, `beacon = true`,
carrying the current state). Otherwise `Quiet`. Frames carry `seq` (from 1),
the state and the beacon flag; canonical bytes are `seq` u64 LE, state byte,
beacon byte. No sender time is sent.

## 4. Watch

On the receiver's clock (`ClockId` fixed at construction; any other clock is
`WrongClock`).

- `on_frame(rx, f)`: if `f.seq ≤ last_seq` the frame is Late: counted,
  ignored. Otherwise `missing += f.seq − last_seq − 1`, `last_seq = f.seq`,
  `last_rx = max(last_rx, rx)`, state = `f.state`.
- `age(now) = now − last_rx` (floored at 0); `state_at(now)` is the last
  state if `age ≤ s`, else NOT-REPORTING (also before any frame).
- `fresh(now)`: ACCEPT if `age ≤ s`; else REFUSE-STALE with
  `{kind: "honest-silence/age", bound: age}` (no cert before any frame).
- `claim_unchanged(now)`: ACCEPT for UNCHANGED-CERTIFIED, INCONCLUSIVE for
  INDETERMINATE, REFUSE-UNCERTIFIED-CLAIM for CHANGED and NOT-REPORTING.
- `claim_at(now)`: the state as a `Claim` with the watch's provenance
  (REAL unless constructed otherwise).

## 5. Tally

Four separate counters; `treat_as_changed = changed + indeterminate`. No
operation adds UNCHANGED-CERTIFIED and NOT-REPORTING.

## 6. Beacon cost

`effective_period = ⌈p / tick⌉ · tick` (`tick = 0` treated as 1).
`beacons_in_gap(g) = ⌊(g − 1) / effective_period⌋` for `g ≥ 1`, 0 for
`g = 0`: the beacons strictly inside a silent gap between two
transmissions. (The cascade design's §5 test counts `⌊g / p⌋`, which
over-counts by one when `p` divides `g` and ignores the tick.)
`saving_ratio(baseline, deadband, beacons) = baseline / (deadband + beacons)`
as an exact rational.

## 7. Reach ring

`Rate::new(num, den)`: `num` units per `den` clock units. `reach(age) =
⌈age · num / den⌉` (never understates). `Held<T>` keeps the value and the
stamp it was seen at; `update` accepts only a strictly newer stamp on the
same clock; `ring(now, rate, unit)` is the reach as
`{kind: "honest-silence/reach"}`. The held value never moves.
