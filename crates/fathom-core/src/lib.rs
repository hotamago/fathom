//! Metric sources of Fathom.
//!
//! [`Engine`] finds the hardware, reads what is asked for and never blocks for long: every piece of hardware is a
//! [`unit::Unit`] that runs in a lane (see [`lanes`]), so a sensor that hangs only loses its own values.

pub mod engine;
pub mod history;
pub mod lanes;
pub mod metric;
pub mod probe;
pub mod unit;
pub mod units;

pub use engine::{Engine, Options};
pub use metric::{Group, Kind, Metric};
pub use probe::Roots;
