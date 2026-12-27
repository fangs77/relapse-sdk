use relapse_sdk::{list_clients, Client, ClientOptions, DiscoveryOptions, ExecuteOptions, WaitOptions};

fn main() -> relapse_sdk::Result<()> {
    let path = std::env::args().nth(1).expect("usage: execute <script file>");
    let info = list_clients(&DiscoveryOptions::default())?.into_iter().find(|client| client.ready).expect("no ready Relapse client found");
    let client = Client::connect(ClientOptions { socket_path: info.socket_path, wait: WaitOptions::default() })?;
    client.main_channel().execute_file(&path, &ExecuteOptions::default())?;
    println!("submitted {path} to {}", client.profile().unwrap_or_else(|| "the default client".into()));
    client.close();
    Ok(())
}
