//! Pictures of everything in the game that is not a planet: ships, buildings,
//! defences, research, icons and the sign of the game.
//!
//! Models are distance fields, the light is path traced on the CPU, and the
//! same input gives the same bytes on every system. The pictures are the same
//! for all players, so they are drawn once into files.
#![forbid(unsafe_code)]

pub mod detail;
pub mod eclipse;
pub mod material;
pub mod math;
pub mod models;
pub mod picture;
pub mod plan;
pub mod render;
pub mod shape;
pub mod sheet;
mod smooth;
pub mod space;
pub mod volume;
