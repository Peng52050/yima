mod capabilities;
mod display;
mod event;
mod identity;
mod request;
#[cfg(target_os = "linux")]
mod socket;
mod surrounding;

pub use capabilities::Capabilities;
pub use display::DisplayAcknowledged;
pub use event::LinuxEvent;
pub use identity::DisplayIdentity;
pub use request::LinuxRequest;
#[cfg(target_os = "linux")]
pub use socket::socket_path;
pub use surrounding::AppSurrounding;

pub const LINUX_UI_PROTOCOL: u32 = 3;
