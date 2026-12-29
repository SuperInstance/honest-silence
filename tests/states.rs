//! Gate trichotomy, the never-merge rule, claims and freshness verdicts.
mod common;
use honest_core::{ClockId, Provenance, Stamp};
use honest_silence::{ConfigError, Frame, Gate, Liveness, StreamState, Tally, Watch, WrongClock};

#[test]
fn prop_gate_is_a_trichotomy_around_tau() {
    common::check(21, 5000, |r| {
        let tau = r.range(-1 << 40, 1 << 40);
        let eps = r.below(1 << 20);
        let g = Gate::new(tau, eps, "u").unwrap();
        let d = tau + r.range(-(2 << 20), 2 << 20);
        let s = g.classify(d);
        let e = eps as i64;
        let want = if d > tau + e {
            StreamState::Changed
        } else if d < tau - e {
            StreamState::UnchangedCertified
        } else {
            StreamState::Indeterminate
        };
        assert_eq!(s, want);
        assert_eq!(g.classify_f64(d as f64), want);
    });
    let g = Gate::new(0, 0, "u").unwrap();
    assert_eq!(
        g.classify(0),
        StreamState::Indeterminate,
        "the boundary is not certified"
    );
    assert_eq!(g.classify_f64(f64::NAN), StreamState::Indeterminate);
    assert_eq!(Gate::new(i64::MAX, 1, "u"), Err(ConfigError::GateRange));
    assert_eq!(g.cert().kind, honest_silence::GATE_CERT_KIND);
}

#[test]
fn only_certified_unchanged_is_calm_and_tallies_stay_apart() {
    let all = [
        StreamState::Changed,
        StreamState::UnchangedCertified,
        StreamState::Indeterminate,
        StreamState::NotReporting,
    ];
    for s in all {
        assert_eq!(s.is_calm(), s == StreamState::UnchangedCertified);
        assert_eq!(StreamState::from_code(s.code()), Some(s));
    }
    let mut t = Tally::default();
    for s in all {
        t.add(s);
    }
    t.add(StreamState::NotReporting);
    assert_eq!(
        (t.unchanged_certified, t.not_reporting, t.treat_as_changed()),
        (1, 2, 2)
    );
}

#[test]
fn liveness_refuses_impossible_contracts() {
    assert_eq!(
        Liveness::new(100, 100, 0, 0),
        Err(ConfigError::NoBeaconPeriod)
    );
    assert_eq!(
        Liveness::new(100, 60, 40, 0),
        Err(ConfigError::NoBeaconPeriod)
    );
    assert_eq!(
        Liveness::new(100, 10, 10, 1_000_000),
        Err(ConfigError::Drift)
    );
    let l = Liveness::new(2_000_000, 100_000, 10_000, 50).unwrap();
    // ⌊(2,000,000 − 100,000 − 10,000) · (1 − 50e-6)⌋ − 1 = 1,889,905 − 1
    assert_eq!(l.beacon_period(), 1_889_904);
    assert_eq!(l.outage_detection_bound(), 2_100_000);
}

#[test]
fn watch_never_reads_another_clock_and_claims_are_honest() {
    let rx = ClockId(7);
    let l = Liveness::new(1000, 100, 10, 0).unwrap();
    let mut w = Watch::new(l, rx);
    let f = |seq, state| Frame {
        seq,
        state,
        beacon: false,
    };
    assert_eq!(
        w.on_frame(Stamp::new(ClockId(8), 5), f(1, StreamState::Changed)),
        Err(WrongClock)
    );
    assert_eq!(
        w.state_at(Stamp::new(rx, 0)),
        Ok(StreamState::NotReporting),
        "nothing heard yet"
    );
    assert_eq!(
        w.claim_unchanged(Stamp::new(rx, 0)).code(),
        "REFUSE-UNCERTIFIED-CLAIM"
    );
    assert_eq!(
        w.fresh(Stamp::new(rx, 0), "us").unwrap().code(),
        "REFUSE-STALE"
    );
    w.on_frame(Stamp::new(rx, 100), f(1, StreamState::UnchangedCertified))
        .unwrap();
    assert!(
        w.claim_unchanged(Stamp::new(rx, 1100)).accepted(),
        "age 1000 = s is still fresh"
    );
    assert_eq!(
        w.claim_unchanged(Stamp::new(rx, 1101)).code(),
        "REFUSE-UNCERTIFIED-CLAIM"
    );
    let v = w.fresh(Stamp::new(rx, 1101), "us").unwrap();
    match v {
        honest_core::Verdict::Refuse { cert: Some(c), .. } => {
            assert_eq!(c.bound, honest_core::Value::int(1001))
        }
        other => panic!("{other:?}"),
    }
    w.on_frame(Stamp::new(rx, 1200), f(4, StreamState::Indeterminate))
        .unwrap();
    assert_eq!(w.missing(), 2);
    assert_eq!(
        w.claim_unchanged(Stamp::new(rx, 1200)),
        honest_core::Verdict::Inconclusive
    );
    assert_eq!(
        w.on_frame(Stamp::new(rx, 1300), f(3, StreamState::UnchangedCertified)),
        Ok(honest_silence::Arrival::Late)
    );
    assert_eq!(
        w.state_at(Stamp::new(rx, 1300)),
        Ok(StreamState::Indeterminate),
        "a late frame changes nothing"
    );
    let sim = Watch::with_provenance(l, rx, Provenance::Simulated);
    assert_eq!(
        sim.claim_at(Stamp::new(rx, 0)).unwrap().provenance(),
        Provenance::Simulated
    );
}
