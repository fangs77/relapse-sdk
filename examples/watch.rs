use relapse_sdk::{watch_clients, WatchOptions};

fn main() -> relapse_sdk::Result<()> {
    for clients in watch_clients(WatchOptions::default())? {
        println!("{} client(s)", clients?.len());
    }
    Ok(())
}
