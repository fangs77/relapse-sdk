use crate::error::{Error, Result};
use crate::profiles::is_valid_name;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LaunchStdio {
    #[default]
    Ignore,
    Inherit,
    Pipe,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub profile: String,
    pub launcher_path: Option<PathBuf>,
    pub place_id: Option<String>,
    pub job_id: Option<String>,
    pub env: Option<Vec<(String, String)>>,
    pub stdio: LaunchStdio,
    pub detached: bool,
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36 && text.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

pub fn launch(options: &LaunchOptions) -> Result<Child> {
    if !is_valid_name(&options.profile) {
        return Err(Error::invalid("Invalid profile name."));
    }
    let mut env: Vec<(String, String)> = options.env.clone().unwrap_or_else(|| std::env::vars().collect());
    let home = env.iter().find(|(key, _)| key == "HOME").map(|(_, value)| PathBuf::from(value)).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("/"));
    let launcher = options.launcher_path.clone().unwrap_or_else(|| home.join(".local").join("bin").join("relapse-launcher"));
    if launcher.as_os_str().is_empty() || launcher.as_os_str().as_bytes().contains(&0) {
        return Err(Error::invalid("Invalid launcher executable."));
    }
    let mut args = vec!["--profile".to_string(), options.profile.clone(), "--no-launch-ui".to_string()];
    let place = options.place_id.as_deref().unwrap_or("").trim();
    let job = options.job_id.as_deref().unwrap_or("").trim();
    if place.is_empty() && !job.is_empty() {
        return Err(Error::invalid("A Job ID requires a Place ID."));
    }
    if !place.is_empty() {
        let digits = place.trim_start_matches('0');
        let valid = !place.is_empty() && place.chars().all(|c| c.is_ascii_digit()) && !digits.is_empty() && digits.len() <= 19 && digits.parse::<u64>().is_ok_and(|n| n <= i64::MAX as u64);
        if !valid {
            return Err(Error::invalid("Place ID must be a positive 64-bit integer string."));
        }
        if !job.is_empty() && !is_uuid(job) {
            return Err(Error::invalid("Job ID must be a UUID."));
        }
        let extra = if job.is_empty() { String::new() } else { format!("&gameInstanceId={job}") };
        args.extend(["--".to_string(), format!("roblox://placeId={digits}{extra}")]);
    }
    env.retain(|(key, _)| !["LD_PRELOAD", "LD_AUDIT", "LD_LIBRARY_PATH"].contains(&key.as_str()));
    let mut command = Command::new(&launcher);
    command.args(&args).env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    let stdio = || match options.stdio {
        LaunchStdio::Ignore => Stdio::null(),
        LaunchStdio::Inherit => Stdio::inherit(),
        LaunchStdio::Pipe => Stdio::piped(),
    };
    command.stdin(stdio()).stdout(stdio()).stderr(stdio());
    if options.detached {
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    Ok(command.spawn()?)
}
