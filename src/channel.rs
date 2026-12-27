use crate::error::{Error, ErrorCode, Result};
use crate::events::Hub;
use crate::transport::{CloseInfo, Transport};
use crate::wait::{Deadline, WaitOptions};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum ChannelEvent {
    Message(Value),
    Close(CloseInfo),
}

#[derive(Debug, Clone, Default)]
pub struct ChannelOptions {
    pub socket_path: PathBuf,
    pub name: String,
    pub wait: WaitOptions,
}

pub trait ChannelConnection {
    fn socket_path(&self) -> &Path;
    fn name(&self) -> &str;
    fn connected(&self) -> bool;
    fn max_message_bytes(&self) -> usize;
    fn close(&self);
}

struct Inner {
    transport: Arc<Transport>,
    hub: Hub<ChannelEvent>,
}

#[derive(Clone)]
pub struct Channel(Arc<Inner>);

impl ChannelConnection for Channel {
    fn socket_path(&self) -> &Path {
        self.socket_path()
    }

    fn name(&self) -> &str {
        self.name()
    }

    fn connected(&self) -> bool {
        self.connected()
    }

    fn max_message_bytes(&self) -> usize {
        self.max_message_bytes()
    }

    fn close(&self) {
        self.close()
    }
}

impl Channel {
    pub fn connect(options: ChannelOptions) -> Result<Channel> {
        if options.name.starts_with('@') {
            return Err(Error::invalid("Channel names starting with @ are reserved. Use MainChannel for @main."));
        }
        let (transport, reader) = Transport::open(&options.socket_path, &options.name, &options.wait)?;
        let inner = Arc::new(Inner { transport: transport.clone(), hub: Hub::new() });
        let (on_message, on_close) = (inner.clone(), inner.clone());
        transport.start(reader, Box::new(move |value| on_message.hub.emit(ChannelEvent::Message(value))), Box::new(move |info| on_close.hub.emit(ChannelEvent::Close(info))));
        Ok(Channel(inner))
    }

    pub fn socket_path(&self) -> &Path {
        &self.0.transport.socket_path
    }

    pub fn name(&self) -> &str {
        &self.0.transport.name
    }

    pub fn connected(&self) -> bool {
        self.0.transport.connected()
    }

    pub fn max_message_bytes(&self) -> usize {
        self.0.transport.max_message_bytes()
    }

    pub fn send(&self, value: &Value) -> Result<()> {
        self.0.transport.send(value)
    }

    pub fn subscribe(&self) -> Receiver<ChannelEvent> {
        self.0.hub.subscribe()
    }

    pub fn wait_for(&self, predicate: impl Fn(&ChannelEvent) -> bool, options: &WaitOptions) -> Result<ChannelEvent> {
        let deadline = Deadline::started(options, 30_000)?;
        if !self.connected() {
            return Err(Error::relapse(ErrorCode::Disconnected, "Channel is closed."));
        }
        let receiver = self.subscribe();
        loop {
            let event = deadline.recv(&receiver)?;
            if predicate(&event) {
                return Ok(event);
            }
            if let ChannelEvent::Close(info) = &event {
                return Err(info.error.clone().unwrap_or_else(|| Error::relapse(ErrorCode::Disconnected, "Channel closed before the event arrived.")));
            }
        }
    }

    pub fn close(&self) {
        self.0.transport.close(None);
    }
}
