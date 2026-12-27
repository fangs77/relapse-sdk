use relapse_sdk::{list_clients, DiscoveryOptions};

fn main() -> relapse_sdk::Result<()> {
    for client in list_clients(&DiscoveryOptions::default())? {
        println!("{:<20} pid {:<8} session {:<4} {}", client.profile.as_deref().unwrap_or("(default)"), client.pid, client.session, if client.ready { "ready" } else { "not ready" });
    }
    Ok(())
}
