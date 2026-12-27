use crate::error::{Error, ErrorCode, Result};
use crate::events::Hub;
use crate::transport::{CloseInfo, Transport};
use crate::wait::{Deadline, WaitOptions};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Default)]
pub struct MainChannelOptions {
    pub socket_path: PathBuf,
    pub wait: WaitOptions,
}

#[derive(Debug, Clone, Default)]
pub struct ExecuteOptions {
    pub name: Option<String>,
    pub wait: WaitOptions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MainRequest {
    pub script_id: u64,
    pub session: u64,
    pub source: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainHello {
    pub pid: u64,
    pub profile: String,
    pub ready: bool,
    pub session: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainStatus {
    pub ready: bool,
    pub session: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionPhase {
    Submitted,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionResult {
    pub script_id: u64,
    pub phase: ExecutionPhase,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainError {
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MainMessage {
    Hello(MainHello),
    Status(MainStatus),
    ExecResult(ExecutionResult),
    Log(LogEntry),
    Error(MainError),
}

#[derive(Debug, Clone)]
pub enum MainEvent {
    Message(MainMessage),
    Close(CloseInfo),
}

struct State {
    hello: MainHello,
    ready: bool,
    session: u64,
    next_id: u64,
    requests: HashMap<u64, Sender<Result<()>>>,
    pending: HashSet<u64>,
}

struct Inner {
    transport: Arc<Transport>,
    hub: Hub<MainEvent>,
    state: Mutex<State>,
    hooks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

#[derive(Clone)]
pub struct MainChannel(Arc<Inner>);

impl crate::channel::ChannelConnection for MainChannel {
    fn socket_path(&self) -> &Path {
        self.socket_path()
    }

    fn name(&self) -> &str {
        "@main"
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

fn integer(value: &Value, minimum: u64) -> Option<u64> {
    let number = value.as_u64().or_else(|| value.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= SAFE_INTEGER as f64).map(|n| n as u64));
    number.filter(|n| *n >= minimum && *n <= SAFE_INTEGER)
}

fn parse_message(value: &Value) -> Option<MainMessage> {
    let text = |key: &str| value[key].as_str().map(str::to_string);
    match value["type"].as_str()? {
        kind @ ("hello" | "status") => {
            let ready = value["ready"].as_bool()?;
            let session = integer(&value["session"], u64::from(ready))?;
            if kind == "status" {
                return Some(MainMessage::Status(MainStatus { ready, session }));
            }
            Some(MainMessage::Hello(MainHello { ready, session, pid: integer(&value["pid"], 1)?, profile: text("profile")? }))
        }
        "exec_result" => {
            let phase = match value["phase"].as_str()? {
                "submitted" => ExecutionPhase::Submitted,
                "error" => ExecutionPhase::Error,
                _ => return None,
            };
            let detail = match value.get("detail") {
                None => None,
                Some(Value::String(text)) => Some(text.clone()),
                _ => return None,
            };
            Some(MainMessage::ExecResult(ExecutionResult { script_id: integer(&value["script_id"], 1)?, phase, detail }))
        }
        "log" => Some(MainMessage::Log(LogEntry { level: text("level")?, text: text("text")? })),
        "error" => Some(MainMessage::Error(MainError { detail: text("detail")? })),
        _ => None,
    }
}

impl MainChannel {
    pub fn connect(options: MainChannelOptions) -> Result<MainChannel> {
        let deadline = Deadline::new(&options.wait, 5000)?;
        let (transport, mut reader) = Transport::open(&options.socket_path, "@main", &options.wait)?;
        reader.set_timeout(deadline.remaining());
        let first = match reader.read_frame() {
            Ok(Some(value)) => value,
            Ok(None) => return Err(Error::relapse(ErrorCode::Disconnected, "Main channel closed.")),
            Err(error) => {
                transport.close(None);
                return Err(error);
            }
        };
        let hello = match parse_message(&first) {
            Some(MainMessage::Hello(hello)) => hello,
            _ => {
                transport.close(None);
                return Err(Error::relapse(ErrorCode::ProtocolError, "Invalid @main message."));
            }
        };
        let inner = Arc::new(Inner {
            transport: transport.clone(),
            hub: Hub::new(),
            state: Mutex::new(State { ready: hello.ready, session: hello.session, hello, next_id: 1, requests: HashMap::new(), pending: HashSet::new() }),
            hooks: Mutex::new(Vec::new()),
        });
        let (on_message, on_close) = (inner.clone(), inner.clone());
        transport.start(reader, Box::new(move |value| Inner::receive(&on_message, value)), Box::new(move |info| Inner::closed(&on_close, info)));
        Ok(MainChannel(inner))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn socket_path(&self) -> &Path {
        &self.0.transport.socket_path
    }

    pub fn name(&self) -> &'static str {
        "@main"
    }

    pub fn connected(&self) -> bool {
        self.0.transport.connected()
    }

    pub fn max_message_bytes(&self) -> usize {
        self.0.transport.max_message_bytes()
    }

    pub fn hello(&self) -> MainHello {
        self.state().hello.clone()
    }

    pub fn ready(&self) -> bool {
        self.connected() && self.state().ready
    }

    pub fn session(&self) -> u64 {
        self.state().session
    }

    pub fn subscribe(&self) -> Receiver<MainEvent> {
        self.0.hub.subscribe()
    }

    pub fn send(&self, request: &MainRequest) -> Result<()> {
        if request.script_id < 1 || request.script_id > SAFE_INTEGER || request.session > SAFE_INTEGER || request.name.as_ref().is_some_and(|name| name.len() > 255) {
            return Err(Error::invalid("Expected execute, a positive script_id, a session, source text, and an optional name of at most 255 bytes."));
        }
        if !self.connected() {
            return Err(Error::relapse(ErrorCode::Disconnected, "Main channel is closed."));
        }
        {
            let mut state = self.state();
            if !state.ready {
                return Err(Error::relapse(ErrorCode::NotReady, "Executor is not ready."));
            }
            if request.session != state.session {
                return Err(Error::relapse(ErrorCode::SessionChanged, "Request targets a different executor session."));
            }
            if state.pending.contains(&request.script_id) {
                return Err(Error::invalid("This execution request ID is already pending."));
            }
            if state.pending.len() >= 16 {
                return Err(Error::relapse(ErrorCode::Backpressure, "Too many pending executions."));
            }
            state.pending.insert(request.script_id);
            state.next_id = state.next_id.max(request.script_id + 1);
        }
        let mut body = json!({"op": "execute", "script_id": request.script_id, "session": request.session, "source": request.source});
        if let Some(name) = &request.name {
            body["name"] = json!(name);
        }
        let result = self.0.transport.send(&body);
        if result.is_err() {
            self.state().pending.remove(&request.script_id);
        }
        result
    }

    pub fn wait_for(&self, predicate: impl Fn(&MainEvent) -> bool, options: &WaitOptions) -> Result<MainEvent> {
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
            if let MainEvent::Close(info) = &event {
                return Err(info.error.clone().unwrap_or_else(|| Error::relapse(ErrorCode::Disconnected, "Channel closed before the event arrived.")));
            }
        }
    }

    pub fn execute(&self, source: &str, options: &ExecuteOptions) -> Result<()> {
        if self.state().next_id > SAFE_INTEGER {
            return Err(Error::invalid("Execution request IDs exhausted."));
        }
        let deadline = Deadline::new(&options.wait, 10_000)?;
        let (id, receiver) = {
            let mut state = self.state();
            let id = state.next_id;
            state.next_id += 1;
            let (sender, receiver) = channel();
            state.requests.insert(id, sender);
            (id, receiver)
        };
        let request = MainRequest { script_id: id, session: self.session(), source: source.to_string(), name: Some(options.name.clone().unwrap_or_else(|| "relapse".to_string())) };
        let outcome = match deadline.check().and_then(|_| self.send(&request)) {
            Ok(()) => deadline.recv(&receiver).and_then(|result| result),
            Err(error) => Err(error),
        };
        self.state().requests.remove(&id);
        outcome
    }

    pub fn execute_file(&self, path: impl AsRef<Path>, options: &ExecuteOptions) -> Result<()> {
        let path = path.as_ref();
        let source = std::fs::read_to_string(path)?;
        let mut options = options.clone();
        if options.name.is_none() {
            options.name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        }
        self.execute(&source, &options)
    }

    pub fn close(&self) {
        self.0.transport.close(None);
    }

    pub(crate) fn on_close(&self, hook: impl FnOnce() + Send + 'static) {
        if self.connected() {
            self.0.hooks.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(hook));
        } else {
            hook();
        }
    }
}

impl Inner {
    fn receive(me: &Arc<Inner>, value: Value) {
        let message = match parse_message(&value) {
            Some(MainMessage::Hello(_)) | None => {
                me.transport.close(Some(Error::relapse(ErrorCode::ProtocolError, "Invalid @main message.")));
                return;
            }
            Some(message) => message,
        };
        match &message {
            MainMessage::Status(status) => {
                let mut state = me.state.lock().unwrap_or_else(|e| e.into_inner());
                if !status.ready || status.session != state.session {
                    for (_, request) in state.requests.drain() {
                        let _ = request.send(Err(Error::relapse(ErrorCode::SessionChanged, "Executor session changed before acknowledgement.")));
                    }
                    state.pending.clear();
                }
                state.ready = status.ready;
                state.session = status.session;
            }
            MainMessage::ExecResult(result) => {
                let mut state = me.state.lock().unwrap_or_else(|e| e.into_inner());
                state.pending.remove(&result.script_id);
                if let Some(request) = state.requests.remove(&result.script_id) {
                    let _ = request.send(match result.phase {
                        ExecutionPhase::Submitted => Ok(()),
                        ExecutionPhase::Error => Err(Error::relapse(ErrorCode::ExecutionFailed, result.detail.clone().unwrap_or_else(|| "Execution rejected.".into()))),
                    });
                }
            }
            _ => {}
        }
        me.hub.emit(MainEvent::Message(message.clone()));
        if let MainMessage::Error(error) = message {
            me.transport.close(Some(Error::relapse(ErrorCode::ProtocolError, error.detail)));
        }
    }

    fn closed(me: &Arc<Inner>, info: CloseInfo) {
        let error = info.error.clone().unwrap_or_else(|| Error::relapse(ErrorCode::Disconnected, "Main channel closed."));
        {
            let mut state = me.state.lock().unwrap_or_else(|e| e.into_inner());
            for (_, request) in state.requests.drain() {
                let _ = request.send(Err(error.clone()));
            }
            state.pending.clear();
            state.ready = false;
        }
        me.hub.emit(MainEvent::Close(info));
        let hooks: Vec<_> = me.hooks.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        for hook in hooks {
            hook();
        }
    }
}
