use crate::client::{Client, ClientInfo, ClientOptions};
use crate::error::{Error, ErrorCode, Result};
use crate::profiles::is_valid_name;
use crate::wait::{resolve_timeout, AbortSignal, WaitOptions};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{fs, thread};

#[derive(Debug, Clone, Default)]
pub struct DiscoveryOptions {
    pub directory: Option<PathBuf>,
    pub timeout_ms: Option<u64>,
    pub signal: Option<AbortSignal>,
}

#[derive(Debug, Clone, Default)]
pub struct WatchOptions {
    pub discovery: DiscoveryOptions,
    pub interval_ms: Option<u64>,
}

fn aborted(options: &DiscoveryOptions) -> bool {
    options.signal.as_ref().is_some_and(AbortSignal::aborted)
}

pub fn list_clients(options: &DiscoveryOptions) -> Result<Vec<ClientInfo>> {
    if aborted(options) {
        return Err(Error::relapse(ErrorCode::Aborted, "Discovery aborted."));
    }
    let directory = options.directory.clone().unwrap_or_else(|| PathBuf::from("/tmp"));
    if !directory.is_absolute() {
        return Err(Error::invalid("Discovery directory must be an absolute path."));
    }
    let timeout = resolve_timeout(options.timeout_ms, 1000)?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut paths: Vec<PathBuf> = entries.flatten().filter(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let profile = name.strip_prefix("relapse-").and_then(|rest| rest.strip_suffix(".sock"));
        entry.file_type().is_ok_and(|kind| kind.is_socket()) && (name == "relapse.sock" || profile.is_some_and(|p| !p.is_empty() && is_valid_name(p)))
    }).map(|entry| entry.path()).collect();
    paths.sort();
    let uid = unsafe { libc::getuid() };
    let mut result = Vec::new();
    for batch in paths.chunks(4) {
        let found: Vec<Option<ClientInfo>> = thread::scope(|scope| {
            let handles: Vec<_> = batch.iter().map(|path| scope.spawn(move || {
                let metadata = fs::symlink_metadata(path).ok()?;
                if !metadata.file_type().is_socket() || metadata.uid() != uid {
                    return None;
                }
                let client = Client::connect(ClientOptions { socket_path: path.clone(), wait: WaitOptions { timeout_ms: Some(timeout), signal: options.signal.clone() } }).ok()?;
                let info = client.info();
                client.close();
                Some(info)
            })).collect();
            handles.into_iter().map(|handle| handle.join().ok().flatten()).collect()
        });
        if aborted(options) {
            return Err(Error::relapse(ErrorCode::Aborted, "Discovery aborted."));
        }
        result.extend(found.into_iter().flatten());
    }
    Ok(result)
}

pub struct ClientWatcher {
    options: WatchOptions,
    interval: Duration,
    previous: Option<Vec<ClientInfo>>,
    sleep_first: bool,
    finished: bool,
}

pub fn watch_clients(options: WatchOptions) -> Result<ClientWatcher> {
    let interval = options.interval_ms.unwrap_or(1000);
    if !(1..=2_147_483_647).contains(&interval) {
        return Err(Error::invalid("intervalMs must be an integer between 1 and 2147483647."));
    }
    Ok(ClientWatcher { options, interval: Duration::from_millis(interval), previous: None, sleep_first: false, finished: false })
}

impl ClientWatcher {
    fn pause(&self) -> bool {
        let end = Instant::now() + self.interval;
        while Instant::now() < end {
            if aborted(&self.options.discovery) {
                return false;
            }
            thread::sleep(Duration::from_millis(20).min(self.interval));
        }
        !aborted(&self.options.discovery)
    }
}

impl Iterator for ClientWatcher {
    type Item = Result<Vec<ClientInfo>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        if self.sleep_first {
            self.sleep_first = false;
            if !self.pause() {
                self.finished = true;
                return None;
            }
        }
        loop {
            if aborted(&self.options.discovery) {
                self.finished = true;
                return None;
            }
            match list_clients(&self.options.discovery) {
                Ok(clients) if self.previous.as_ref() != Some(&clients) => {
                    self.previous = Some(clients.clone());
                    self.sleep_first = true;
                    return Some(Ok(clients));
                }
                Ok(_) => {
                    if !self.pause() {
                        self.finished = true;
                        return None;
                    }
                }
                Err(error) => {
                    self.finished = true;
                    return if aborted(&self.options.discovery) { None } else { Some(Err(error)) };
                }
            }
        }
    }
}
