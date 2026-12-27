use relapse_sdk::{launch, LaunchOptions};

fn main() -> relapse_sdk::Result<()> {
    let mut args = std::env::args().skip(1);
    let profile = args.next().expect("usage: launch <profile> [place id] [job id]");
    let child = launch(&LaunchOptions { profile, place_id: args.next(), job_id: args.next(), detached: true, ..Default::default() })?;
    println!("started launcher, pid {}", child.id());
    Ok(())
}
