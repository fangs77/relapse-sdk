use crate::configuration::{config_directory, data_directory, profile_path, resolve, write_profile, ConfigurationOptions};
use crate::error::{Error, Result};
use serde_json::{json, Map};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

pub type ProfileOptions = ConfigurationOptions;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    pub name: String,
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePaths {
    pub data_dir: PathBuf,
    pub state: PathBuf,
    pub cookies: PathBuf,
    pub config_file: PathBuf,
}

pub fn is_valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) && name != "." && name != ".."
}

pub fn paths(name: &str, options: &ProfileOptions) -> Result<ProfilePaths> {
    let configuration = resolve(Some(name), options)?;
    let state = configuration.data_dir.join("state");
    Ok(ProfilePaths { cookies: state.join("app").join("data").join("sober").join("cookies"), state, data_dir: configuration.data_dir, config_file: profile_path(name, options)? })
}

pub fn get(name: &str, options: &ProfileOptions) -> Result<ProfileInfo> {
    let config_file = profile_path(name, options)?;
    if !fs::symlink_metadata(&config_file)?.is_file() {
        return Err(Error::other("Profile configuration must be a regular file."));
    }
    let configuration = resolve(Some(name), options)?;
    Ok(ProfileInfo { name: name.to_string(), data_dir: configuration.data_dir, config_file })
}

pub fn list(options: &ProfileOptions) -> Result<Vec<ProfileInfo>> {
    let root = config_directory(options)?.join("profiles");
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names: Vec<String> = entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| is_valid_name(name)).collect();
    names.sort();
    let mut result = Vec::new();
    for name in names {
        match get(&name, options) {
            Ok(info) => result.push(info),
            Err(error) if error.is_not_found() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(result)
}

pub fn create(name: &str, options: &ProfileOptions) -> Result<ProfileInfo> {
    let config_file = profile_path(name, options)?;
    let root = data_directory(options)?.join("profiles");
    let data_dir = root.join(name);
    match fs::symlink_metadata(&config_file) {
        Ok(_) => return Err(Error::other("Profile already exists.")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&root)?;
    if !fs::symlink_metadata(&root)?.is_dir() {
        return Err(Error::other("Profiles directory must not be a symlink."));
    }
    fs::DirBuilder::new().mode(0o700).create(&data_dir)?;
    let mut configuration = Map::new();
    configuration.insert("dataDir".into(), json!(data_dir));
    configuration.insert("override".into(), json!({}));
    write_profile(name, &configuration, options)?;
    Ok(ProfileInfo { name: name.to_string(), data_dir, config_file })
}
