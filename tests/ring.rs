//! The reach ring: the held value never moves, the ring grows with age and
//! is never understated.
mod common;
use honest_core::{ClockId, Stamp, Value};
use honest_silence::ring::{Held, Rate};

#[test]
fn gettysburg_worked_case() {
    // 85.5 yd/min = 171 yd per 2 min; 30 minutes old -> 2,565 yd
    let rate = Rate::new(171, 2).unwrap();
    assert_eq!(rate.reach(30), Some(2565));
    let c = ClockId(0);
    let h = Held::new((10i64, 20i64), Stamp::new(c, 0));
    let ring = h.ring(Stamp::new(c, 30), rate, "yd").unwrap();
    assert_eq!(ring.bound, Value::int(2565));
    assert_eq!(h.value(), (10, 20));
    assert_eq!(
        h.ring(Stamp::new(ClockId(1), 30), rate, "yd"),
        None,
        "across clocks"
    );
}

#[test]
fn prop_ring_never_understates_and_updates_only_forward() {
    common::check(41, 3000, |r| {
        let (num, den) = (r.below(10_000), 1 + r.below(1000));
        let rate = Rate::new(num, den).unwrap();
        let age = r.below(1 << 30);
        let reach = rate.reach(age).unwrap() as u128;
        let p = age as u128 * num as u128;
        assert!(reach * den as u128 >= p, "never understates");
        assert!(
            (reach - (reach > 0) as u128) * (den as u128) < p.max(1),
            "the least such integer"
        );
        let c = ClockId(0);
        let mut h = Held::new(1u8, Stamp::new(c, 100));
        assert!(!h.update(2, Stamp::new(c, 100)));
        assert!(!h.update(2, Stamp::new(c, 99)));
        assert!(h.update(3, Stamp::new(c, 101)));
        assert_eq!(h.value(), 3);
    });
}
