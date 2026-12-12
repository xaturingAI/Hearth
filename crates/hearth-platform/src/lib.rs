//! Facts about the machine Hearth runs on: OS, kernel modules, sysctls,
//! mounts, users and groups, Vulkan and controllers.
//!
//! Every OS-specific call is behind `cfg(target_os = ...)`; on other systems
//! the functions report "unknown" instead of failing to build.

pub mod input;
pub mod kernel;
pub mod mounts;
pub mod os;
pub mod users;
pub mod vulkan;
