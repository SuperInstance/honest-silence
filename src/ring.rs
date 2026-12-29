//! Last seen, frozen; and the ring of how far it could have gone.
//!
//! A held reading never moves on its own. When nothing new has been seen,
//! the honest thing to show is the old value with its age and the reach:
//! how far the quantity could have moved since, at its declared top rate.
//! The ring grows with age; the value does not drift toward a guess.
//!
//! (From the Gettysburg information model: a 30-minute-old report of
//! infantry at quick time, 85.5 yd/min, carries a ring of 2,565 yd.)

use honest_core::{Cert, Stamp, Value};

/// Certificate kind of a reach ring.
pub const REACH_CERT_KIND: &str = "honest-silence/reach";

/// A top rate of change: `num` units per `den` clock units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rate {
    num: u64,
    den: u64,
}

impl Rate {
    /// `num / den`; `None` if `den == 0`.
    pub const fn new(num: u64, den: u64) -> Option<Self> {
        if den == 0 {
            None
        } else {
            Some(Self { num, den })
        }
    }

    /// Reach after `age` clock units, rounded up so the ring never
    /// understates. `None` on overflow.
    pub fn reach(&self, age: u64) -> Option<u64> {
        let p = (age as u128).checked_mul(self.num as u128)?;
        let d = self.den as u128;
        let r = (p + d - 1) / d;
        u64::try_from(r).ok()
    }
}

/// A value as last seen, with when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Held<T> {
    value: T,
    seen: Stamp,
}

impl<T: Copy> Held<T> {
    /// Hold `value`, seen at `seen`.
    pub const fn new(value: T, seen: Stamp) -> Self {
        Self { value, seen }
    }

    /// The value as last seen. It never moves.
    pub const fn value(&self) -> T {
        self.value
    }

    /// When it was seen.
    pub const fn seen(&self) -> Stamp {
        self.seen
    }

    /// Replace with a newer sighting; an older or cross-clock one is
    /// ignored (returns `false`).
    pub fn update(&mut self, value: T, seen: Stamp) -> bool {
        match seen.since(self.seen) {
            Some(d) if d > 0 => {
                self.value = value;
                self.seen = seen;
                true
            }
            _ => false,
        }
    }

    /// Age at `now`; `None` across clocks or if `now` is before the sighting.
    pub fn age(&self, now: Stamp) -> Option<u64> {
        now.since(self.seen).and_then(|d| u64::try_from(d).ok())
    }

    /// The reach ring at `now` as a certificate in `unit`.
    pub fn ring(&self, now: Stamp, rate: Rate, unit: &'static str) -> Option<Cert> {
        let r = rate.reach(self.age(now)?)?;
        Some(Cert::new(
            REACH_CERT_KIND,
            unit,
            Value::int(i64::try_from(r).ok()?),
        ))
    }
}
