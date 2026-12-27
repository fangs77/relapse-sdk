use crate::channel::{Channel, ChannelOptions};
use crate::error::{Error, ErrorCode, Result};
use crate::main_channel::{MainChannel, MainChannelOptions};
use crate::profiles::is_valid_name;
use crate::wait::WaitOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct ClientOptions {
    pub socket_path: PathBuf,
    pub wait: WaitOptions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub socket_path: PathBuf,
    pub profile: Option<String>,
    pub pid: u64,
    pub ready: bool,
    pub session: u64,
}

struct Inner {
    main_channel: MainChannel,
    channels: Mutex<Vec<Channel>>,
    closed: AtomicBool,
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    pub fn connect(options: ClientOptions) -> Result<Client> {
        let main_channel = MainChannel::connect(MainChannelOptions { socket_path: options.socket_path, wait: options.wait })?;
        let client = Client(Arc::new(Inner { main_channel: main_channel.clone(), channels: Mutex::new(Vec::new()), closed: AtomicBool::new(false) }));
        let watcher = client.clone();
        main_channel.on_close(move || watcher.close());
        Ok(client)
    }

    pub fn main_channel(&self) -> &MainChannel {
        &self.0.main_channel
    }

    pub fn socket_path(&self) -> &Path {
        self.0.main_channel.socket_path()
    }

    pub fn connected(&self) -> bool {
        !self.0.closed.load(Ordering::SeqCst) && self.0.main_channel.connected()
    }

    pub fn pid(&self) -> u64 {
        self.0.main_channel.hello().pid
    }

    pub fn profile(&self) -> Option<String> {
        profile_from_socket(self.socket_path())
    }

    pub fn info(&self) -> ClientInfo {
        ClientInfo { socket_path: self.socket_path().to_path_buf(), profile: self.profile(), pid: self.pid(), ready: self.0.main_channel.ready(), session: self.0.main_channel.session() }
    }

    pub fn open_channel(&self, name: &str, wait: WaitOptions) -> Result<Channel> {
        if !self.connected() {
            return Err(Error::relapse(ErrorCode::Disconnected, "Client is disconnected."));
        }
        let channel = Channel::connect(ChannelOptions { socket_path: self.socket_path().to_path_buf(), name: name.to_string(), wait })?;
        if !self.connected() {
            channel.close();
            return Err(Error::relapse(ErrorCode::Disconnected, "Client disconnected while opening the channel."));
        }
        let mut channels = self.0.channels.lock().unwrap_or_else(|e| e.into_inner());
        channels.retain(Channel::connected);
        channels.push(channel.clone());
        Ok(channel)
    }

    pub fn close(&self) {
        if self.0.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let channels: Vec<Channel> = self.0.channels.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        for channel in channels {
            channel.close();
        }
        self.0.main_channel.close();
    }
}

pub(crate) fn profile_from_socket(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let profile = name.strip_prefix("relapse-")?.strip_suffix(".sock")?;
    (!profile.is_empty() && is_valid_name(profile)).then(|| profile.to_string())
}
