//! Python bindings for honest-silence.
use ::honest_silence as hs;
use honest_core::{ClockId, Provenance, Stamp};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

mod wire;

fn state(code: &str) -> PyResult<hs::StreamState> {
    hs::StreamState::from_code(code)
        .ok_or_else(|| PyValueError::new_err(format!("unknown stream state {code:?}")))
}

fn cfg(e: hs::ConfigError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn clock(_: hs::WrongClock) -> PyErr {
    PyValueError::new_err("stamp is not on the receiver's clock")
}

/// A deadband gate: d > tau+eps CHANGED, d < tau-eps UNCHANGED-CERTIFIED, else INDETERMINATE.
#[pyclass(module = "honest_silence")]
struct Gate(hs::Gate);

#[pymethods]
impl Gate {
    #[new]
    #[pyo3(signature = (tau, eps, unit="stat"))]
    fn new(tau: i64, eps: u64, unit: &str) -> PyResult<Self> {
        hs::Gate::new(tau, eps, wire::intern(unit))
            .map(Self)
            .map_err(cfg)
    }

    /// Classify an integer statistic.
    fn classify(&self, d: i64) -> &'static str {
        self.0.classify(d).code()
    }

    /// Classify a float statistic (NaN is INDETERMINATE).
    fn classify_float(&self, d: f64) -> &'static str {
        self.0.classify_f64(d).code()
    }

    /// The gate's error band as a certificate.
    fn cert<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        wire::cert(py, &self.0.cert())
    }
}

/// A liveness contract: staleness s, latency L, sender tick, drift ppm.
#[pyclass(module = "honest_silence", frozen)]
#[derive(Clone, Copy)]
struct Liveness(hs::Liveness);

#[pymethods]
impl Liveness {
    #[new]
    #[pyo3(signature = (staleness, latency, tick=1, drift_ppm=0))]
    fn new(staleness: u64, latency: u64, tick: u64, drift_ppm: u32) -> PyResult<Self> {
        hs::Liveness::new(staleness, latency, tick, drift_ppm)
            .map(Self)
            .map_err(cfg)
    }

    /// The beacon period p, on the sender's clock.
    #[getter]
    fn beacon_period(&self) -> u64 {
        self.0.beacon_period()
    }

    /// s + L: the longest a dead sender goes unreported after its last send.
    #[getter]
    fn outage_detection_bound(&self) -> u64 {
        self.0.outage_detection_bound()
    }

    /// Beacons sent strictly inside one silent gap.
    fn beacons_in_gap(&self, gap: u64) -> u64 {
        hs::cost::beacons_in_gap(gap, &self.0)
    }

    /// Total beacons over a list of silent gaps.
    fn beacons_in_gaps(&self, gaps: Vec<u64>) -> u64 {
        hs::cost::BeaconCost::of_gaps(gaps, &self.0, 0).beacons
    }
}

/// The sending side: change frames when the gate says so, beacons when p runs out.
#[pyclass(module = "honest_silence")]
struct Sender(hs::Sender);

#[pymethods]
impl Sender {
    #[new]
    fn new(live: PyRef<'_, Liveness>) -> Self {
        Self(hs::Sender::new(live.0))
    }

    /// One tick at sender time `now`; returns a frame dict or None.
    fn tick<'py>(
        &mut self,
        py: Python<'py>,
        now: i64,
        state_code: &str,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        match self.0.tick(now, state(state_code)?) {
            hs::Send::Quiet => Ok(None),
            hs::Send::Frame(f) => {
                let d = PyDict::new(py);
                d.set_item("seq", f.seq)?;
                d.set_item("state", f.state.code())?;
                d.set_item("beacon", f.beacon)?;
                Ok(Some(d))
            }
        }
    }

    #[getter]
    fn sent(&self) -> u64 {
        self.0.sent()
    }
}

/// The receiving side, on the receiver's own clock.
#[pyclass(module = "honest_silence")]
struct Watch {
    w: hs::Watch,
    clock: u32,
}

#[pymethods]
impl Watch {
    #[new]
    #[pyo3(signature = (live, clock=0, provenance="REAL"))]
    fn new(live: PyRef<'_, Liveness>, clock: u32, provenance: &str) -> PyResult<Self> {
        let p = Provenance::from_code(provenance)
            .ok_or_else(|| PyValueError::new_err("unknown provenance"))?;
        Ok(Self {
            w: hs::Watch::with_provenance(live.0, ClockId(clock), p),
            clock,
        })
    }

    /// Record a frame (a dict from Sender.tick) arriving at receiver time `rx`.
    /// Returns {"arrival": "FRESH"|"LATE", "gap": int}.
    fn on_frame<'py>(
        &mut self,
        py: Python<'py>,
        rx: i64,
        frame: Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let get = |k: &str| -> PyResult<Bound<'py, PyAny>> {
            frame
                .get_item(k)?
                .ok_or_else(|| PyValueError::new_err(format!("frame lacks {k}")))
        };
        let f = hs::Frame {
            seq: get("seq")?.extract()?,
            state: state(&get("state")?.extract::<String>()?)?,
            beacon: get("beacon")?.extract()?,
        };
        let a = self
            .w
            .on_frame(Stamp::new(ClockId(self.clock), rx), f)
            .map_err(clock)?;
        let d = PyDict::new(py);
        match a {
            hs::Arrival::Fresh { gap } => {
                d.set_item("arrival", "FRESH")?;
                d.set_item("gap", gap)?;
            }
            hs::Arrival::Late => {
                d.set_item("arrival", "LATE")?;
                d.set_item("gap", 0)?;
            }
        }
        Ok(d)
    }

    /// The stream state at receiver time `now`.
    fn state_at(&self, now: i64) -> PyResult<&'static str> {
        self.w
            .state_at(Stamp::new(ClockId(self.clock), now))
            .map(|s| s.code())
            .map_err(clock)
    }

    /// The state as a claim: {"value": state, "provenance": label}.
    fn claim_at<'py>(&self, py: Python<'py>, now: i64) -> PyResult<Bound<'py, PyDict>> {
        let c = self
            .w
            .claim_at(Stamp::new(ClockId(self.clock), now))
            .map_err(clock)?;
        let d = PyDict::new(py);
        d.set_item("value", c.value().code())?;
        d.set_item("provenance", c.provenance().code())?;
        Ok(d)
    }

    /// ACCEPT if fresh, else REFUSE-STALE with the age certificate.
    #[pyo3(signature = (now, unit="us"))]
    fn fresh<'py>(&self, py: Python<'py>, now: i64, unit: &str) -> PyResult<Bound<'py, PyDict>> {
        let v = self
            .w
            .fresh(Stamp::new(ClockId(self.clock), now), wire::intern(unit))
            .map_err(clock)?;
        wire::verdict(py, &v)
    }

    /// A "no change" claim: ACCEPT only for UNCHANGED-CERTIFIED.
    fn claim_unchanged<'py>(&self, py: Python<'py>, now: i64) -> PyResult<Bound<'py, PyDict>> {
        wire::verdict(
            py,
            &self.w.claim_unchanged(Stamp::new(ClockId(self.clock), now)),
        )
    }

    #[getter]
    fn missing(&self) -> u64 {
        self.w.missing()
    }

    #[getter]
    fn late(&self) -> u64 {
        self.w.late()
    }

    #[getter]
    fn last_seq(&self) -> u64 {
        self.w.last_seq()
    }
}

/// Reach after `age` at a top rate of num per den, rounded up.
#[pyfunction]
fn reach(age: u64, num: u64, den: u64) -> PyResult<u64> {
    let r =
        hs::ring::Rate::new(num, den).ok_or_else(|| PyValueError::new_err("den must be > 0"))?;
    r.reach(age)
        .ok_or_else(|| PyValueError::new_err("overflow"))
}

#[pymodule]
fn honest_silence(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Gate>()?;
    m.add_class::<Liveness>()?;
    m.add_class::<Sender>()?;
    m.add_class::<Watch>()?;
    m.add_function(wrap_pyfunction!(reach, m)?)?;
    m.add(
        "STATES",
        vec![
            "CHANGED",
            "UNCHANGED-CERTIFIED",
            "INDETERMINATE",
            "NOT-REPORTING",
        ],
    )?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
