use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

struct State<T> {
    subscribers: Vec<Sender<T>>,
    backlog: Vec<T>,
    started: bool,
}

pub(crate) struct Hub<T: Clone> {
    state: Mutex<State<T>>,
}

impl<T: Clone> Hub<T> {
    pub fn new() -> Hub<T> {
        Hub { state: Mutex::new(State { subscribers: Vec::new(), backlog: Vec::new(), started: false }) }
    }

    pub fn emit(&self, value: T) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.started {
            if state.backlog.len() < 4096 {
                state.backlog.push(value);
            }
            return;
        }
        state.subscribers.retain(|subscriber| subscriber.send(value.clone()).is_ok());
    }

    pub fn subscribe(&self) -> Receiver<T> {
        let (sender, receiver) = channel();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.started {
            state.started = true;
            for value in state.backlog.drain(..) {
                let _ = sender.send(value);
            }
        }
        state.subscribers.push(sender);
        receiver
    }
}
