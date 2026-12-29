//! # honest-silence
//!
//! Tell a quiet stream from a dead one.
//!
//! Send-on-delta telemetry saves bytes by staying silent while a reading is
//! inside its deadband. A receiver that reads silence as "nothing changed"
//! then cannot tell a quiet sensor from a dead one, and reports an outage as
//! calm. This crate keeps the two apart:
//!
//! - A [`Gate`] reads a change statistic `d` against a threshold `τ` whose
//!   measurement error is certified to be at most `ε`. `d > τ + ε` is
//!   [`StreamState::Changed`], `d < τ − ε` is
//!   [`StreamState::UnchangedCertified`], and anything in between (or a NaN)
//!   is [`StreamState::Indeterminate`].
//! - A [`Watch`] runs on the **receiver's** clock. A stream with no frame
//!   inside its staleness bound `s` is [`StreamState::NotReporting`]. The
//!   sender's clock is never used to measure staleness: frames carry a
//!   sequence number, and the receiver stamps their arrival itself.
//! - [`Liveness`] derives the beacon period that keeps a live stream fresh
//!   from `s`, the link latency bound `L`, the sender's tick and its clock
//!   drift, and refuses a contract no period can meet. A [`Sender`] sends a
//!   change frame when its gate says so and a beacon when the period runs
//!   out.
//! - UNCHANGED-CERTIFIED and NOT-REPORTING are never merged: [`Tally`] keeps
//!   four counts and has no "quiet" total, and [`Watch::claim_unchanged`]
//!   refuses a "no change" claim about a stream that is not reporting.
//!
//! The guarantee (tested as a property over random delays, reordering,
//! drift and outages): if every frame arrives within `L` of being sent and
//! the sender's clock drifts by at most the declared ppm, a live sender is
//! never reported NOT-REPORTING, and a dead one is reported NOT-REPORTING
//! exactly `s` after its newest frame arrived.
//!
//! ```
//! use honest_core::{ClockId, Stamp};
//! use honest_silence::{Frame, Gate, Liveness, Sender, Send, StreamState, Watch};
//!
//! let rx = ClockId(0); // the receiver's monotonic clock, microseconds
//! // staleness 2 s, link latency 100 ms, sender ticks every 10 ms, ±50 ppm
//! let live = Liveness::new(2_000_000, 100_000, 10_000, 50).unwrap();
//! let gate = Gate::new(1_000, 50, "luma").unwrap(); // τ = 1000, ε = 50
//! let mut tx = Sender::new(live);
//! let mut watch = Watch::new(live, rx);
//!
//! // sender, on its own clock: a reading well below τ is certified unchanged
//! let state = gate.classify(400);
//! assert_eq!(state, StreamState::UnchangedCertified);
//! if let Send::Frame(f) = tx.tick(0, state) {
//!     watch.on_frame(Stamp::new(rx, 30_000), f).unwrap(); // arrived 30 ms later
//! }
//! assert_eq!(watch.state_at(Stamp::new(rx, 1_000_000)), Ok(StreamState::UnchangedCertified));
//! // nothing more arrives: after s the stream is NOT-REPORTING, never "calm"
//! assert_eq!(watch.state_at(Stamp::new(rx, 2_030_001)), Ok(StreamState::NotReporting));
//! assert!(!watch.claim_unchanged(Stamp::new(rx, 2_030_001)).accepted());
//! ```
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "std")]
extern crate std;

use honest_core::{Cert, Claim, ClockId, Provenance, Refusal, Stamp, Value, Verdict};

pub mod cost;
pub mod ring;

/// Certificate kind of a gate's error band `ε`.
pub const GATE_CERT_KIND: &str = "honest-silence/gate-eps";
/// Certificate kind of an evidence age (the stale certificate).
pub const AGE_CERT_KIND: &str = "honest-silence/age";
/// Certificate kind of the staleness bound the age was judged against.
pub const BOUND_CERT_KIND: &str = "honest-silence/staleness-bound";

/// What a receiver may say about one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamState {
    /// The statistic is above `τ + ε`: changed, certified.
    Changed,
    /// The statistic is below `τ − ε`: unchanged, certified.
    UnchangedCertified,
    /// Inside the error band, or not a number: treat as changed, count apart.
    Indeterminate,
    /// No frame inside the staleness bound. Not calm; not known.
    NotReporting,
}

impl StreamState {
    /// Stable wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Changed => "CHANGED",
            Self::UnchangedCertified => "UNCHANGED-CERTIFIED",
            Self::Indeterminate => "INDETERMINATE",
            Self::NotReporting => "NOT-REPORTING",
        }
    }

    /// Parse a wire code.
    pub fn from_code(s: &str) -> Option<Self> {
        [
            Self::Changed,
            Self::UnchangedCertified,
            Self::Indeterminate,
            Self::NotReporting,
        ]
        .into_iter()
        .find(|x| x.code() == s)
    }

    /// The only state that may be described as calm.
    pub const fn is_calm(self) -> bool {
        matches!(self, Self::UnchangedCertified)
    }

    /// The byte used in frames and rows.
    pub const fn byte(self) -> u8 {
        self as u8
    }
}

/// A gate's declaration is unusable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfigError {
    /// `τ ± ε` overflows `i64`.
    GateRange,
    /// No beacon period meets the contract: the staleness bound is not
    /// larger than latency plus tick plus drift allowance.
    NoBeaconPeriod,
    /// Drift above 999,999 ppm.
    Drift,
}

impl core::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::GateRange => f.write_str("tau +/- eps overflows i64"),
            Self::NoBeaconPeriod => {
                f.write_str("staleness bound too small for latency, tick and drift")
            }
            Self::Drift => f.write_str("drift must be below 1,000,000 ppm"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ConfigError {}

/// A deadband gate on an integer change statistic, with certified error `ε`.
///
/// Scale a real-valued statistic to integers (for example millilux) to keep
/// the gate exact; [`Gate::classify_f64`] exists for convenience and sends
/// NaN to INDETERMINATE.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Gate {
    tau: i64,
    eps: u64,
    unit: &'static str,
    hi: i64,
    lo: i64,
}

impl Gate {
    /// `τ`, `ε` and the statistic's unit.
    pub fn new(tau: i64, eps: u64, unit: &'static str) -> Result<Self, ConfigError> {
        let e = i64::try_from(eps).map_err(|_| ConfigError::GateRange)?;
        let hi = tau.checked_add(e).ok_or(ConfigError::GateRange)?;
        let lo = tau.checked_sub(e).ok_or(ConfigError::GateRange)?;
        Ok(Self {
            tau,
            eps,
            unit,
            hi,
            lo,
        })
    }

    /// `τ`.
    pub const fn tau(&self) -> i64 {
        self.tau
    }

    /// `ε`.
    pub const fn eps(&self) -> u64 {
        self.eps
    }

    /// Classify a statistic.
    pub const fn classify(&self, d: i64) -> StreamState {
        if d > self.hi {
            StreamState::Changed
        } else if d < self.lo {
            StreamState::UnchangedCertified
        } else {
            StreamState::Indeterminate
        }
    }

    /// Classify a real-valued statistic; NaN is INDETERMINATE.
    pub fn classify_f64(&self, d: f64) -> StreamState {
        if d.is_nan() {
            StreamState::Indeterminate
        } else if d > self.hi as f64 {
            StreamState::Changed
        } else if d < self.lo as f64 {
            StreamState::UnchangedCertified
        } else {
            StreamState::Indeterminate
        }
    }

    /// The gate's certificate: `ε` in the statistic's unit.
    pub fn cert(&self) -> Cert {
        Cert::new(GATE_CERT_KIND, self.unit, Value::int(self.eps as i64))
    }
}

/// The liveness contract of one stream, in one time unit shared by the
/// receiver's clock and the sender's nominal clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Liveness {
    staleness: u64,
    latency: u64,
    tick: u64,
    drift_ppm: u32,
    period: u64,
}

impl Liveness {
    /// `staleness` `s`: the receiver's bound on evidence age. `latency` `L`:
    /// the bound on send-to-arrival delay. `tick`: how often the sender
    /// looks (it can only send on a tick). `drift_ppm`: the bound on how fast
    /// or slow the sender's clock runs against the receiver's.
    ///
    /// The beacon period, on the sender's clock, is
    /// `p = ⌊(s − L − tick) · (10^6 − ppm) / 10^6⌋ − 1`, refused if it is
    /// below 1. The `− 1` allows for the sender's clock being read in whole
    /// units: an integer clock can show `p` elapsed up to one unit late.
    pub fn new(
        staleness: u64,
        latency: u64,
        tick: u64,
        drift_ppm: u32,
    ) -> Result<Self, ConfigError> {
        if drift_ppm >= 1_000_000 {
            return Err(ConfigError::Drift);
        }
        let slack = staleness
            .checked_sub(latency)
            .and_then(|x| x.checked_sub(tick))
            .ok_or(ConfigError::NoBeaconPeriod)?;
        let period = (slack as u128 * (1_000_000 - drift_ppm as u128) / 1_000_000) as u64;
        let period = period.saturating_sub(1);
        if period == 0 {
            return Err(ConfigError::NoBeaconPeriod);
        }
        Ok(Self {
            staleness,
            latency,
            tick,
            drift_ppm,
            period,
        })
    }

    /// `s`.
    pub const fn staleness(&self) -> u64 {
        self.staleness
    }

    /// `L`.
    pub const fn latency(&self) -> u64 {
        self.latency
    }

    /// The sender's tick.
    pub const fn tick(&self) -> u64 {
        self.tick
    }

    /// The drift bound, ppm.
    pub const fn drift_ppm(&self) -> u32 {
        self.drift_ppm
    }

    /// The beacon period `p`, on the sender's clock.
    pub const fn beacon_period(&self) -> u64 {
        self.period
    }

    /// The longest a dead sender can go unreported, counted from its last
    /// send: at most `L` to arrive, then `s` on the receiver's clock.
    pub const fn outage_detection_bound(&self) -> u64 {
        self.staleness + self.latency
    }

    /// The staleness bound as a certificate in `unit`.
    pub fn bound_cert(&self, unit: &'static str) -> Cert {
        Cert::new(BOUND_CERT_KIND, unit, Value::int(self.staleness as i64))
    }
}

/// A frame on the wire: a sequence number and the sender's gate state.
/// It carries no sender time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Frame {
    /// Per-stream sequence number, from 1.
    pub seq: u64,
    /// The sender's state: CHANGED, UNCHANGED-CERTIFIED or INDETERMINATE.
    pub state: StreamState,
    /// Whether this is a liveness beacon (no change to report).
    pub beacon: bool,
}

impl Frame {
    /// Canonical 10 bytes: `seq` u64 LE, state byte, beacon byte.
    pub fn to_bytes(&self) -> [u8; 10] {
        let mut b = [0u8; 10];
        b[..8].copy_from_slice(&self.seq.to_le_bytes());
        b[8] = self.state.byte();
        b[9] = self.beacon as u8;
        b
    }
}

/// What the sender does this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Send {
    /// Transmit this frame.
    Frame(Frame),
    /// Stay silent: inside the deadband and inside the beacon period.
    Quiet,
}

/// The sending side of one stream: change frames when the gate says so,
/// beacons when the period runs out. Runs on the sender's own clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sender {
    live: Liveness,
    last_sent: Option<i64>,
    last_state: Option<StreamState>,
    seq: u64,
}

impl Sender {
    /// A sender that has sent nothing.
    pub const fn new(live: Liveness) -> Self {
        Self {
            live,
            last_sent: None,
            last_state: None,
            seq: 0,
        }
    }

    /// Frames sent so far.
    pub const fn sent(&self) -> u64 {
        self.seq
    }

    /// One tick at sender time `now` with the gate's current state. Sends a
    /// change frame on CHANGED or INDETERMINATE, and on the first tick; a
    /// beacon (carrying the current state) once `now − last_sent ≥ p`.
    /// `NotReporting` as input is treated as INDETERMINATE (a sender cannot
    /// be not reporting to itself).
    pub fn tick(&mut self, now: i64, state: StreamState) -> Send {
        let state = match state {
            StreamState::NotReporting => StreamState::Indeterminate,
            s => s,
        };
        let change =
            !matches!(state, StreamState::UnchangedCertified) || self.last_state != Some(state);
        let due = match self.last_sent {
            None => true,
            Some(t) => now.saturating_sub(t) >= self.live.period as i64,
        };
        if !(change || due) {
            return Send::Quiet;
        }
        self.seq += 1;
        self.last_sent = Some(now);
        self.last_state = Some(state);
        Send::Frame(Frame {
            seq: self.seq,
            state,
            beacon: !change,
        })
    }
}

/// A frame stamped on a clock other than the watch's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WrongClock;

impl core::fmt::Display for WrongClock {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("stamp is not on the receiver's clock")
    }
}

#[cfg(feature = "std")]
impl std::error::Error for WrongClock {}

/// What happened to a frame on arrival.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arrival {
    /// Newest frame so far: state and freshness updated.
    Fresh {
        /// Frames missing between the previous newest and this one.
        gap: u64,
    },
    /// Older than or equal to the newest seen (reordered or duplicated):
    /// counted and ignored, because its arrival proves nothing recent.
    Late,
}

/// The receiving side of one stream, on the receiver's own clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Watch {
    live: Liveness,
    clock: ClockId,
    provenance: Provenance,
    last_rx: Option<i64>,
    last_seq: u64,
    state: StreamState,
    missing: u64,
    late: u64,
}

impl Watch {
    /// A watch that has heard nothing: NOT-REPORTING until a frame arrives.
    /// Its states are labelled `REAL`; use [`Watch::with_provenance`] for a
    /// simulated, shadowed or drawn stream.
    pub const fn new(live: Liveness, clock: ClockId) -> Self {
        Self::with_provenance(live, clock, Provenance::Real)
    }

    /// A watch whose states carry the given provenance label.
    pub const fn with_provenance(live: Liveness, clock: ClockId, provenance: Provenance) -> Self {
        Self {
            live,
            clock,
            provenance,
            last_rx: None,
            last_seq: 0,
            state: StreamState::NotReporting,
            missing: 0,
            late: 0,
        }
    }

    /// Record a frame's arrival, stamped by the receiver.
    pub fn on_frame(&mut self, rx: Stamp, f: Frame) -> Result<Arrival, WrongClock> {
        if rx.clock != self.clock {
            return Err(WrongClock);
        }
        if f.seq <= self.last_seq {
            self.late += 1;
            return Ok(Arrival::Late);
        }
        let gap = f.seq - self.last_seq - 1;
        self.missing += gap;
        self.last_seq = f.seq;
        self.last_rx = Some(match self.last_rx {
            Some(t) if t > rx.at => t,
            _ => rx.at,
        });
        self.state = match f.state {
            StreamState::NotReporting => StreamState::Indeterminate,
            s => s,
        };
        Ok(Arrival::Fresh { gap })
    }

    /// Age of the newest frame at receiver time `now`, or `None` if none.
    pub fn age(&self, now: Stamp) -> Result<Option<u64>, WrongClock> {
        if now.clock != self.clock {
            return Err(WrongClock);
        }
        Ok(self.last_rx.map(|t| now.at.saturating_sub(t).max(0) as u64))
    }

    /// The stream's state at receiver time `now`.
    pub fn state_at(&self, now: Stamp) -> Result<StreamState, WrongClock> {
        Ok(match self.age(now)? {
            Some(a) if a <= self.live.staleness => self.state,
            _ => StreamState::NotReporting,
        })
    }

    /// The state at `now` as a labelled claim.
    pub fn claim_at(&self, now: Stamp) -> Result<Claim<StreamState>, WrongClock> {
        Ok(Claim::new(self.state_at(now)?, self.provenance))
    }

    /// For a decide tier: `ACCEPT` if the evidence is inside the staleness
    /// bound, else `REFUSE-STALE` with the age as its certificate (in `unit`).
    pub fn fresh(&self, now: Stamp, unit: &'static str) -> Result<Verdict, WrongClock> {
        Ok(match self.age(now)? {
            Some(a) if a <= self.live.staleness => Verdict::Accept,
            Some(a) => Verdict::refuse_with(
                Refusal::Stale,
                Cert::new(
                    AGE_CERT_KIND,
                    unit,
                    Value::int(a.min(i64::MAX as u64) as i64),
                ),
            ),
            None => Verdict::refuse(Refusal::Stale),
        })
    }

    /// For a publisher: a "no change" claim is accepted only for
    /// UNCHANGED-CERTIFIED; INDETERMINATE is inconclusive; NOT-REPORTING and
    /// CHANGED are refused (`REFUSE-UNCERTIFIED-CLAIM`). A clock mismatch is
    /// refused as malformed.
    pub fn claim_unchanged(&self, now: Stamp) -> Verdict {
        match self.state_at(now) {
            Ok(StreamState::UnchangedCertified) => Verdict::Accept,
            Ok(StreamState::Indeterminate) => Verdict::Inconclusive,
            Ok(_) => Verdict::refuse(Refusal::UncertifiedClaim),
            Err(WrongClock) => Verdict::refuse(Refusal::Malformed),
        }
    }

    /// Frames missing from the sequence (gaps), so far.
    pub const fn missing(&self) -> u64 {
        self.missing
    }

    /// Late (reordered or duplicate) frames ignored, so far.
    pub const fn late(&self) -> u64 {
        self.late
    }

    /// Newest sequence number seen (0 if none).
    pub const fn last_seq(&self) -> u64 {
        self.last_seq
    }
}

/// Counts of the four states, kept apart. There is deliberately no method
/// that adds UNCHANGED-CERTIFIED and NOT-REPORTING together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tally {
    /// CHANGED.
    pub changed: u64,
    /// UNCHANGED-CERTIFIED.
    pub unchanged_certified: u64,
    /// INDETERMINATE.
    pub indeterminate: u64,
    /// NOT-REPORTING.
    pub not_reporting: u64,
}

impl Tally {
    /// Count one state.
    pub fn add(&mut self, s: StreamState) {
        let c = match s {
            StreamState::Changed => &mut self.changed,
            StreamState::UnchangedCertified => &mut self.unchanged_certified,
            StreamState::Indeterminate => &mut self.indeterminate,
            StreamState::NotReporting => &mut self.not_reporting,
        };
        *c += 1;
    }

    /// Streams that must be treated as changed (CHANGED + INDETERMINATE).
    pub const fn treat_as_changed(&self) -> u64 {
        self.changed + self.indeterminate
    }
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
