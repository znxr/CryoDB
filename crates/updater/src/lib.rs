pub mod desktop;
pub mod download;
pub mod feed;
pub mod install;
pub mod legacy;
pub mod manifest;
pub mod trust;

pub use feed::{Check, Release};
pub use install::Install;
