use relapse_sdk::configuration::{self, ConfigurationOptions};
use relapse_sdk::profiles;

fn main() -> relapse_sdk::Result<()> {
    let options = ConfigurationOptions::default();
    if let Some(name) = std::env::args().nth(1) {
        profiles::create(&name, &options)?;
    }
    for profile in profiles::list(&options)? {
        let resolved = configuration::resolve(Some(&profile.name), &options)?;
        println!("{:<20} {}  autoexec {}", profile.name, profile.data_dir.display(), resolved.autoexec.display());
    }
    Ok(())
}
