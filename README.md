# honest-silence

Tell a quiet stream from a dead one.

Send-on-delta telemetry saves bytes by staying silent inside its deadband.
A receiver that reads silence as "nothing changed" cannot tell a quiet
sensor from a dead one, and reports an outage as calm. `honest-silence`
keeps them apart:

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

## Example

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

## The guarantee, and how it is tested

If every frame arrives within `L` of being sent and the sender's clock
drifts by at most the declared ppm, a live sender is never reported
`NOT-REPORTING`, and a dead one is reported `NOT-REPORTING` exactly `s`
after its newest frame arrived (at most `s + L` after its last send). The
property test drives a sender and a watch through random latencies in
`[0, L]` (so frames reorder), random true drift within the bound, sends only
on ticks, long quiet runs and random deaths, and checks both halves at
every time step. A second property checks that `cost::beacons_in_gap`
equals the beacons the sender actually sends.

## How it meshes

Stamps, certificates (`honest-silence/gate-eps`, `/age`, `/reach`,
`/staleness-bound`), verdicts and provenance labels are `honest-core`
types. The sender side composes with `deadband-link` (transport and byte
ledger) and `csi-snap`; the decide side with `agent-perception` (its
staleness bound is `s`); a watch's outcomes can feed an `e-fixed` process.
Stream states map onto actor-clocks windows when a sensor's own counter is
not synchronised.

## Licence

MIT.
