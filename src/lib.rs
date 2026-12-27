pub mod channel;
pub mod client;
pub mod configuration;
pub mod discovery;
pub mod error;
mod events;
pub mod launcher;
pub mod main_channel;
pub mod profiles;
mod transport;
pub mod wait;

pub use channel::{Channel, ChannelConnection, ChannelEvent, ChannelOptions};
pub use client::{Client, ClientInfo, ClientOptions};
pub use discovery::{list_clients, watch_clients, ClientWatcher, DiscoveryOptions, WatchOptions};
pub use error::{Error, ErrorCode, Result};
pub use launcher::{launch, LaunchOptions, LaunchStdio};
pub use main_channel::{ExecuteOptions, ExecutionPhase, ExecutionResult, LogEntry, MainChannel, MainChannelOptions, MainError, MainEvent, MainHello, MainMessage, MainRequest, MainStatus};
pub use transport::{CloseInfo, CloseReason};
pub use wait::{AbortSignal, WaitOptions};

pub type JsonValue = serde_json::Value;
