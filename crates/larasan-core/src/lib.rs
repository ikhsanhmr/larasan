//! Logika inti Larasan.
//!
//! Crate ini sengaja tidak bergantung pada Tauri, sehingga seluruh aturan
//! penting (service, port, hosts, virtual host, unduhan, backup) bisa dites
//! tanpa membuka jendela aplikasi.

pub mod backup;
pub mod bootstrap;
pub mod catalog;
pub mod checksum;
pub mod download;
pub mod engine;
pub mod error;
pub mod hosts;
pub mod instance;
pub mod logs;
pub mod ngrok;
pub mod paths;
pub mod phpini;
pub mod platform;
pub mod ports;
pub mod process;
pub mod procfile;
pub mod profiles;
pub mod quicksite;
pub mod ssl;
pub mod state;
pub mod version;
pub mod vhost;

pub use error::{Error, Result};
pub use paths::Layout;
pub use state::{Settings, State};
