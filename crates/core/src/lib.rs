//! Everything that doesn't depend on Windows: hotkey logic, audio clips, the speech engine,
//! model installation and text cleanup.

pub mod chord;
pub mod clip;
pub mod engine;
mod fetch;
pub mod learn;
pub mod library;
pub mod meeting;
pub mod model;
pub mod notes;
pub mod text;
