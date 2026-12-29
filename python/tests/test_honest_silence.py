import math
import pathlib
import random

import honest_silence as hs
import pytest


def test_gate_trichotomy():
    g = hs.Gate(100, 5)
    assert [g.classify(d) for d in (106, 105, 100, 95, 94)] == [
        "CHANGED", "INDETERMINATE", "INDETERMINATE", "INDETERMINATE", "UNCHANGED-CERTIFIED"]
    assert g.classify_float(math.nan) == "INDETERMINATE"
    assert g.cert()["kind"] == "honest-silence/gate-eps"


def test_liveness_contract():
    assert hs.Liveness(2_000_000, 100_000, 10_000, 50).beacon_period == 1_889_904
    with pytest.raises(ValueError):
        hs.Liveness(100, 100)


def test_live_never_not_reporting_dead_flagged():
    rng = random.Random(3)
    for _ in range(40):
        L, tick = rng.randint(0, 300), rng.randint(1, 30)
        s = L + tick + rng.randint(10, 3000)
        live = hs.Liveness(s, L, tick, 0)
        tx, w = hs.Sender(live), hs.Watch(live)
        death = rng.randint(s, 8 * s)
        flight, last_send = [], None
        for t in range(0, 10 * s):
            flight.sort(key=lambda x: x[0])
            while flight and flight[0][0] <= t:
                w.on_frame(*flight.pop(0))
            alive = t < death
            if alive and t % tick == 0:
                f = tx.tick(t, "UNCHANGED-CERTIFIED" if rng.random() > 0.002 else "CHANGED")
                if f:
                    flight.append((t + rng.randint(0, L), f))
                    last_send = t
            st = w.state_at(t)
            if alive and w.last_seq > 0:
                assert st != "NOT-REPORTING"
            if not alive and t > last_send + L + s:
                assert st == "NOT-REPORTING"


def test_claims_and_provenance():
    live = hs.Liveness(1000, 100, 10)
    w = hs.Watch(live, clock=3, provenance="SIMULATED")
    assert w.fresh(0)["code"] == "REFUSE-STALE"
    w.on_frame(100, {"seq": 1, "state": "UNCHANGED-CERTIFIED", "beacon": False})
    assert w.claim_unchanged(1100)["code"] == "ACCEPT"
    v = w.fresh(1101, "ms")
    assert v["code"] == "REFUSE-STALE" and v["cert"]["num"] == 1001 and v["cert"]["unit"] == "ms"
    assert w.claim_at(0) == {"value": "UNCHANGED-CERTIFIED", "provenance": "SIMULATED"}
    assert w.on_frame(200, {"seq": 1, "state": "CHANGED", "beacon": False})["arrival"] == "LATE"


def test_reach_ring():
    assert hs.reach(30, 171, 2) == 2565  # 30 min at 85.5 yd/min


def test_readme_example():
    text = (pathlib.Path(__file__).resolve().parents[1] / "README.md").read_text()
    exec(compile(text.split("```python")[1].split("```")[0], "README.md", "exec"), {})
