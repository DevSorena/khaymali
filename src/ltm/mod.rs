//! Linux Tunnel Manager — classic kernel tunnels + Peyvand Light.
//!
//! Integrated into the main Peyvand binary:
//!   peyvand tunnels              interactive menu
//!   peyvand tunnels-restore      boot-time restore
//!   peyvand tunnels-clean        remove temporary interfaces
//!   peyvand tunnels-bench        auto benchmark (iperf3 / TCP fallback)
//!   peyvand light                run Peyvand Light data plane
//!
//! Uses [`crate::sysrun`] for all kernel commands so dry-run / --plan works.

pub mod config;
pub mod registry;
pub mod drivers;
pub mod cleanup;
pub mod persistence;
pub mod menu;
pub mod peyvand_light;
pub mod benchmark;
pub mod qos;

pub use menu::{run_control_center, run_menu};
pub use persistence::restore_all;
pub use cleanup::auto_cleanup;
