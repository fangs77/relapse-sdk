use relapse_sdk::{Client, ClientOptions, MainEvent, MainMessage, WaitOptions};

fn main() -> relapse_sdk::Result<()> {
    let socket = std::env::args().nth(1).expect("usage: logs <socket path>");
    let client = Client::connect(ClientOptions { socket_path: socket.into(), wait: WaitOptions::default() })?;
    for event in client.main_channel().subscribe() {
        match event {
            MainEvent::Message(MainMessage::Log(entry)) => println!("[{}] {}", entry.level, entry.text),
            MainEvent::Close(_) => break,
            _ => {}
        }
    }
    Ok(())
}
