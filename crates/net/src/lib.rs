//! bambu-net: everything Bambu Studio does over the network, re-implemented natively.
//!
//! Modules land incrementally; see `docs/net.md` for the protocol notes and evidence.
//!
//! - [`cloud`]: cloud HTTP API (login, saved session, profile, devices, history, presets).
//! - [`cloud_print`]: upload pipeline (works) and dispatch payloads (dispatch needs the genuine app).
//! - [`tls`]: BBL CA verification for printer TLS (MQTT 8883, FTPS 990, camera 6000).
//! - [`model`]: printer model table (serial prefix → model, series, camera transport).
//! - [`local_config`]: read-only access to the official app's config (LAN access codes).
//! - [`json`]: JSON helpers (nlohmann-compatible key order, Bambu's merge rules).

pub mod cloud;
pub mod cloud_print;
pub mod error;
pub mod json;
pub mod local_config;
pub mod model;
pub mod tls;

pub use error::{Error, Result};
pub use model::PrinterModel;
