//! Core types shared by every Sandchart crate.
//!
//! Prices and quantities are integers in ticks (`i64`); see [`decimal`].

pub mod agent;
pub mod aggregate;
pub mod alert;
pub mod decimal;
pub mod drawing;
pub mod marks;
pub mod model;
pub mod module;
pub mod orders;
pub mod position;
pub mod replay;
pub mod settings;
pub mod timeframe;

pub use decimal::{
    DecimalError, JS_SAFE_MAX, format_scaled, parse_scaled, parse_scaled_rounded, scale_from_step,
};
pub use drawing::{Anchor, Drawing, DrawingBody, Style};
pub use model::{Candle, Instrument, InstrumentId};
pub use position::{Outcome, PositionBody, Side, Status};
pub use timeframe::Timeframe;
