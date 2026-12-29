# honest-silence (Python)

Python wheel of the Rust crate [`honest-silence`](https://crates.io/crates/honest-silence):
tell a quiet sensor from a dead one.

- `Gate(tau, eps)`: `CHANGED` above `tau+eps`, `UNCHANGED-CERTIFIED` below `tau-eps`, `INDETERMINATE` between (or NaN)
- `Watch` runs on the receiver's own clock and adds `NOT-REPORTING`; it never merges it with calm
- `Liveness(s, L, tick, drift_ppm)` derives the beacon period that keeps a live stream fresh, or refuses an impossible contract
- `Sender` sends change frames and beacons; frames carry a sequence number, never the sender's time

```python
import honest_silence as hs

live = hs.Liveness(5_000, 200, tick=50, drift_ppm=100)   # milliseconds
gate = hs.Gate(30, 2, unit="lux")
tx, watch = hs.Sender(live), hs.Watch(live, clock=0)

for t in range(0, 20_000, 50):
    frame = tx.tick(t, gate.classify(12))
    if frame:
        watch.on_frame(t + 120, frame)       # arrival stamped by the receiver

assert watch.state_at(20_000) == "UNCHANGED-CERTIFIED"
assert watch.state_at(30_000) == "NOT-REPORTING"          # silent too long: not calm
assert watch.claim_unchanged(30_000)["code"] == "REFUSE-UNCERTIFIED-CLAIM"
```

Verdicts, certificates and provenance labels use the `honest-core` shapes.

MIT licence.
