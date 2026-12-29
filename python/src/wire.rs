//! honest-core wire shapes (SPEC §6), shared by every block's wheel.
use honest_core::{Cert, Verdict};
use pyo3::prelude::*;
use pyo3::types::PyDict;

pub fn cert<'py>(py: Python<'py>, c: &Cert) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("kind", c.kind)?;
    d.set_item("unit", c.unit)?;
    d.set_item("num", c.bound.num())?;
    d.set_item("den", c.bound.den())?;
    d.set_item("rule", c.rule)?;
    Ok(d)
}

pub fn verdict<'py>(py: Python<'py>, v: &Verdict) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("code", v.code())?;
    match v {
        Verdict::Refuse { cert: Some(c), .. } => d.set_item("cert", cert(py, c)?)?,
        _ => d.set_item("cert", py.None())?,
    }
    Ok(d)
}

/// Intern a unit string as `'static` (certificates carry static units).
/// Each distinct unit is leaked once.
pub fn intern(s: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static SET: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut g = SET.lock().unwrap_or_else(|e| e.into_inner());
    let set = g.get_or_insert_with(HashSet::new);
    if let Some(&x) = set.get(s) {
        return x;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}
