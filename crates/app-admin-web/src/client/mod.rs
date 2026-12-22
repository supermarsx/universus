//! The admin script, assembled from one file per area.
//!
//! Each area lists its own files in its `mod.rs`. There are no scripts yet, and
//! only the own-port shell includes this one.

use std::sync::LazyLock;

mod configuration;
mod people;

pub(crate) static CLIENT_JS: LazyLock<String> =
    LazyLock::new(|| [people::SCRIPT, configuration::SCRIPT].concat());
