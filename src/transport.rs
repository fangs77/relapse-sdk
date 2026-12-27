use crate::error::{Error, ErrorCode, Result};
use crate::wait::{Deadline, WaitOptions};
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_OPENING_BYTES: usize = 4096;
const MAX_QUEUED_BYTES: usize = 16 * 1024 * 1024;
const MAX_QUEUED_MESSAGES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Local,
    Peer,
    Error,
}

#[derive(Debug, Clone)]
pub struct CloseInfo {
    pub reason: CloseReason,
    pub error: Option<Error>,
}

type OnClose = Box<dyn FnOnce(CloseInfo) + Send>;

pub(crate) struct Transport {
    pub socket_path: PathBuf,
    pub name: String,
    writer: Mutex<UnixStream>,
    closed: AtomicBool,
    max: AtomicUsize,
    queued: AtomicUsize,
    queued_bytes: AtomicUsize,
    on_close: Mutex<Option<OnClose>>,
}

pub(crate) struct Reader {
    stream: UnixStream,
    max: usize,
    opened: bool,
}

fn protocol(message: &str) -> Error {
    Error::relapse(ErrorCode::ProtocolError, message)
}

impl Reader {
    fn fail(&self, error: std::io::Error) -> Error {
        match error.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Error::relapse(ErrorCode::Timeout, "Operation timed out."),
            _ => Error::relapse(if self.opened { ErrorCode::Disconnected } else { ErrorCode::ConnectionFailed }, error.to_string()),
        }
    }

    pub fn read_frame(&mut self) -> Result<Option<Value>> {
        let mut header = [0u8; 4];
        let mut got = 0;
        while got < 4 {
            match self.stream.read(&mut header[got..]) {
                Ok(0) if got == 0 => return Ok(None),
                Ok(0) => return Err(protocol("Connection ended in the middle of a frame.")),
                Ok(count) => got += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(self.fail(error)),
            }
        }
        let size = u32::from_be_bytes(header) as usize;
        if size == 0 || size > self.max {
            return Err(protocol("Invalid channel frame length."));
        }
        let mut body = vec![0u8; size];
        if let Err(error) = self.stream.read_exact(&mut body) {
            return Err(if error.kind() == ErrorKind::UnexpectedEof { protocol("Connection ended in the middle of a frame.") } else { self.fail(error) });
        }
        let text = std::str::from_utf8(&body).map_err(|_| protocol("Expected a UTF-8 JSON message."))?;
        serde_json::from_str(text).map(Some).map_err(|_| protocol("Expected a UTF-8 JSON message."))
    }

    pub fn clear_timeout(&self) {
        let _ = self.stream.set_read_timeout(None);
    }

    pub fn set_timeout(&self, timeout: Option<Duration>) {
        let _ = self.stream.set_read_timeout(timeout);
    }
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

impl Transport {
    pub fn open(socket_path: &Path, name: &str, wait: &WaitOptions) -> Result<(Arc<Transport>, Reader)> {
        let bytes = socket_path.as_os_str().as_bytes();
        if !socket_path.is_absolute() || bytes.contains(&0) || bytes.len() >= 108 {
            return Err(Error::invalid("Expected an absolute Unix socket path shorter than 108 bytes."));
        }
        if name.is_empty() || name.len() > 255 || name.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') {
            return Err(Error::invalid("Channel names must contain 1–255 UTF-8 bytes without control characters."));
        }
        let deadline = Deadline::started(wait, 5000)?;
        let stream = UnixStream::connect(socket_path).map_err(|e| Error::relapse(ErrorCode::ConnectionFailed, e.to_string()))?;
        let writer = stream.try_clone()?;
        writer.set_write_timeout(Some(Duration::from_secs(10)))?;
        let mut reader = Reader { stream, max: MAX_OPENING_BYTES, opened: false };
        reader.set_timeout(deadline.remaining());
        let body = serde_json::to_vec(&serde_json::json!({"version": 1, "channel": name}))?;
        (&writer).write_all(&frame(&body)).map_err(|e| Error::relapse(ErrorCode::ConnectionFailed, e.to_string()))?;
        let message = match reader.read_frame()? {
            Some(message) => message,
            None => return Err(Error::relapse(ErrorCode::Disconnected, "Channel closed.")),
        };
        let Some(ok) = message["ok"].as_bool() else { return Err(protocol("Expected a channel handshake response.")) };
        if !ok {
            return Err(match message["error"].as_str() {
                Some(text) => Error::relapse(ErrorCode::ChannelRejected, text),
                None => protocol("Invalid channel rejection."),
            });
        }
        let whole = |value: &Value| value.as_f64().filter(|n| n.fract() == 0.0).map(|n| n as u64);
        let limit = whole(&message["max_message_bytes"]).filter(|n| *n > 0 && *n <= 0xffff_ffff);
        if whole(&message["version"]) != Some(1) || message["version"].as_f64() != Some(1.0) || limit.is_none() {
            return Err(protocol("Unsupported channel version or invalid message limit."));
        }
        let max = (limit.unwrap_or(0) as usize).min(MAX_MESSAGE_BYTES);
        reader.max = max;
        reader.opened = true;
        reader.set_timeout(deadline.remaining());
        let transport = Arc::new(Transport {
            socket_path: socket_path.to_path_buf(),
            name: name.to_string(),
            writer: Mutex::new(writer),
            closed: AtomicBool::new(false),
            max: AtomicUsize::new(max),
            queued: AtomicUsize::new(0),
            queued_bytes: AtomicUsize::new(0),
            on_close: Mutex::new(None),
        });
        Ok((transport, reader))
    }

    pub fn connected(&self) -> bool {
        !self.closed.load(Ordering::SeqCst)
    }

    pub fn max_message_bytes(&self) -> usize {
        self.max.load(Ordering::SeqCst)
    }

    pub fn start(self: &Arc<Self>, reader: Reader, mut on_message: Box<dyn FnMut(Value) + Send>, on_close: OnClose) {
        *self.on_close.lock().unwrap_or_else(|e| e.into_inner()) = Some(on_close);
        reader.clear_timeout();
        let transport = self.clone();
        let mut reader = reader;
        thread::spawn(move || loop {
            match reader.read_frame() {
                Ok(Some(value)) => {
                    if transport.connected() {
                        on_message(value);
                    }
                }
                Ok(None) => return transport.finish(CloseInfo { reason: CloseReason::Peer, error: None }),
                Err(error) => return transport.finish(CloseInfo { reason: CloseReason::Error, error: Some(error) }),
            }
        });
    }

    pub fn send(&self, value: &Value) -> Result<()> {
        if !self.connected() {
            return Err(Error::relapse(ErrorCode::Disconnected, "Channel is closed."));
        }
        let body = serde_json::to_vec(value)?;
        if body.len() > self.max_message_bytes() {
            return Err(Error::relapse(ErrorCode::MessageTooLarge, format!("Message exceeds {} bytes.", self.max_message_bytes())));
        }
        let size = body.len() + 4;
        if self.queued.load(Ordering::SeqCst) >= MAX_QUEUED_MESSAGES || self.queued_bytes.load(Ordering::SeqCst) + size > MAX_QUEUED_BYTES {
            return Err(Error::relapse(ErrorCode::Backpressure, "Channel send queue is full."));
        }
        self.queued.fetch_add(1, Ordering::SeqCst);
        self.queued_bytes.fetch_add(size, Ordering::SeqCst);
        let outcome = {
            let writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            (&*writer).write_all(&frame(&body))
        };
        self.queued.fetch_sub(1, Ordering::SeqCst);
        self.queued_bytes.fetch_sub(size, Ordering::SeqCst);
        outcome.map_err(|error| {
            let failure = Error::relapse(ErrorCode::Disconnected, error.to_string());
            self.finish(CloseInfo { reason: CloseReason::Error, error: Some(failure.clone()) });
            failure
        })
    }

    pub fn close(&self, error: Option<Error>) {
        self.finish(match error {
            Some(error) => CloseInfo { reason: CloseReason::Error, error: Some(error) },
            None => CloseInfo { reason: CloseReason::Local, error: None },
        });
    }

    fn finish(&self, info: CloseInfo) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.writer.lock().map(|writer| writer.shutdown(Shutdown::Both));
        let callback = self.on_close.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(callback) = callback {
            callback(info);
        }
    }
}
