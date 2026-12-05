#[cfg(feature = "desktop")]
pub mod desktop;
mod diagnostics;
pub mod engine;
pub mod files;
pub mod metadata;
pub mod model;
pub mod process;
pub mod service;
pub mod store;
pub mod youtube;

pub mod media;
pub mod storage;
pub mod updater;

#[cfg(all(windows, any(test, feature = "windows-compatible-protection")))]
mod broker_extractor_launch;
#[cfg(all(windows, any(test, feature = "windows-compatible-protection")))]
mod broker_sandbox_provision;
#[cfg(all(test, windows))]
mod compatible_windows_probe;

#[cfg(all(windows, feature = "windows-compatible-protection"))]
mod compatible_engine;
#[cfg(all(feature = "windows-compatible-protection", feature = "engine-self-update"))]
compile_error!("Protected mode cannot launch externally updated components");

#[cfg(all(
    windows,
    feature = "desktop",
    not(debug_assertions),
    not(feature = "windows-compatible-protection")
))]
compile_error!("Windows release builds require compatible process protection");
#[cfg(all(windows, feature = "windows-external-engines"))]
mod online_setup;
