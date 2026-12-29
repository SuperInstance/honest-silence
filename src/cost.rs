//! What honest silence costs in bytes.
//!
//! A deadband saves bytes by not sending; liveness beacons spend some of
//! the saving back. This module counts the beacons a [`Sender`](crate::Sender)
//! sends inside each silent gap, so a recorded send log can be repriced
//! before anyone claims a saving that left the beacons out.

use crate::Liveness;
use honest_core::Value;

/// The period beacons actually fall at: `p` rounded up to whole ticks,
/// because a sender can only send on a tick.
pub const fn effective_period(live: &Liveness) -> u64 {
    let p = live.beacon_period();
    let t = if live.tick() == 0 { 1 } else { live.tick() };
    ((p + t - 1) / t) * t
}

/// Beacons sent inside one silent gap of length `gap` (from one
/// transmission to the next change transmission, both on ticks): the
/// multiples of the effective period strictly inside the gap. A beacon due
/// at the very instant of the next change is not sent, because the change
/// frame already proves liveness.
pub const fn beacons_in_gap(gap: u64, live: &Liveness) -> u64 {
    if gap == 0 {
        return 0;
    }
    (gap - 1) / effective_period(live)
}

/// Beacon count and bytes over a log of silent gaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BeaconCost {
    /// Beacons sent.
    pub beacons: u64,
    /// `beacons × beacon_bytes`.
    pub bytes: u64,
}

impl BeaconCost {
    /// Price every gap in `gaps`.
    pub fn of_gaps<I: IntoIterator<Item = u64>>(
        gaps: I,
        live: &Liveness,
        beacon_bytes: u64,
    ) -> Self {
        let beacons = gaps
            .into_iter()
            .map(|g| beacons_in_gap(g, live))
            .fold(0u64, u64::saturating_add);
        Self {
            beacons,
            bytes: beacons.saturating_mul(beacon_bytes),
        }
    }
}

/// The saving ratio `baseline / (deadband + beacons)` as an exact
/// rational; `None` if the denominator is zero or a value overflows.
pub fn saving_ratio(baseline_bytes: u64, deadband_bytes: u64, beacon_bytes: u64) -> Option<Value> {
    let den = deadband_bytes.checked_add(beacon_bytes)?;
    Value::ratio(i64::try_from(baseline_bytes).ok()?, den)
}
