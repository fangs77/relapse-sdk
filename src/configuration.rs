use crate::error::{Error, Result};
use crate::profiles::is_valid_name;
use serde_json::{Map, Value};
use std::ffi::CStr;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::{env, fs};

pub type ConfigurationObject = Map<String, Value>;
pub type GlobalConfiguration = ConfigurationObject;
pub type ConfigurationOverrides = ConfigurationObject;
pub type ProfileConfiguration = ConfigurationObject;

#[derive(Debug, Clone, Default)]
pub struct ConfigurationOptions {
    pub home_directory: Option<PathBuf>,
    pub config_home: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfiguration {
    pub profile: String,
    pub data_dir: PathBuf,
    pub workspace: PathBuf,
    pub autoexec: PathBuf,
    pub autolaunch: Option<Vec<String>>,
    pub environment: Vec<(String, String)>,
}

impl ResolvedConfiguration {
    pub fn environment_map(&self) -> std::collections::HashMap<String, String> {
        self.environment.iter().cloned().collect()
    }
}

fn home(options: &ConfigurationOptions) -> Result<PathBuf> {
    let home = options.home_directory.clone().or_else(|| env::var_os("HOME").map(PathBuf::from)).or_else(passwd_home).unwrap_or_else(|| PathBuf::from("/"));
    if !home.is_absolute() {
        return Err(Error::invalid("homeDirectory must be an absolute path."));
    }
    Ok(home)
}

fn passwd_home() -> Option<PathBuf> {
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_dir.is_null() {
            return None;
        }
        Some(PathBuf::from(CStr::from_ptr((*entry).pw_dir).to_string_lossy().into_owned()))
    }
}

fn base(configured: &Option<PathBuf>, variable: &str, fallback: &[&str], options: &ConfigurationOptions, label: &str) -> Result<PathBuf> {
    let home = home(options)?;
    let chosen = configured.clone().or_else(|| env::var_os(variable).map(PathBuf::from)).filter(|p| !p.as_os_str().is_empty());
    let root = chosen.unwrap_or_else(|| fallback.iter().fold(home, |path, part| path.join(part)));
    if !root.is_absolute() {
        return Err(Error::invalid(format!("{label} must be an absolute path.")));
    }
    Ok(root.join("relapse"))
}

pub fn config_directory(options: &ConfigurationOptions) -> Result<PathBuf> {
    base(&options.config_home, "XDG_CONFIG_HOME", &[".config"], options, "configHome")
}

pub fn data_directory(options: &ConfigurationOptions) -> Result<PathBuf> {
    base(&options.data_home, "XDG_DATA_HOME", &[".local", "share"], options, "dataHome")
}

pub fn global_path(options: &ConfigurationOptions) -> Result<PathBuf> {
    Ok(config_directory(options)?.join("config.json"))
}

pub fn profile_path(name: &str, options: &ConfigurationOptions) -> Result<PathBuf> {
    if !is_valid_name(name) {
        return Err(Error::invalid("Invalid profile name."));
    }
    Ok(config_directory(options)?.join("profiles").join(name).join("config.json"))
}

fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut quoted, mut escaped, mut line, mut block) = (String::new(), false, false, false, false);
    let mut index = 0;
    while index < chars.len() {
        let (c, next) = (chars[index], chars.get(index + 1).copied());
        if line {
            line = c != '\n';
            out.push(if c == '\n' { c } else { ' ' });
        } else if block {
            if c == '*' && next == Some('/') {
                out.push_str("  ");
                index += 1;
                block = false;
            } else {
                out.push(if c == '\n' { c } else { ' ' });
            }
        } else if quoted {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            out.push(c);
            quoted = true;
        } else if c == '/' && next == Some('/') {
            out.push_str("  ");
            index += 1;
            line = true;
        } else if c == '/' && next == Some('*') {
            out.push_str("  ");
            index += 1;
            block = true;
        } else {
            out.push(c);
        }
        index += 1;
    }
    out
}

fn read_object(path: &Path) -> Result<ConfigurationObject> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(error.into()),
    };
    if text.len() > 1024 * 1024 || text.contains('\0') {
        return Err(Error::other("Configuration must be UTF-8 JSON smaller than 1 MiB."));
    }
    match serde_json::from_str(&strip_comments(&text))? {
        Value::Object(map) => Ok(map),
        _ => Err(Error::invalid("Relapse configuration must be a JSON object.")),
    }
}

fn write_object(path: &Path, value: &ConfigurationObject) -> Result<()> {
    let parent = path.parent().ok_or_else(|| Error::other("Configuration path has no parent."))?;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let temporary = PathBuf::from(format!("{}.tmp.{}.{stamp}", path.display(), std::process::id()));
    let outcome = (|| -> Result<()> {
        let text = serde_json::to_string_pretty(value)? + "\n";
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(text.as_bytes())?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if let Err(error) = fs::remove_file(&temporary) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
    }
    outcome
}

fn absolute(value: Option<&Value>, key: &str) -> Result<()> {
    match value {
        None => Ok(()),
        Some(Value::String(path)) if !path.is_empty() && Path::new(path).is_absolute() => Ok(()),
        _ => Err(Error::invalid(format!("{key} must be an absolute path."))),
    }
}

fn autolaunch(value: Option<&Value>) -> Result<Option<Vec<String>>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) if !items.is_empty() && items.iter().all(Value::is_string) && items[0].as_str().is_some_and(|s| !s.is_empty()) => Ok(Some(items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())),
        _ => Err(Error::invalid("autolaunch must be null or a nonempty string array.")),
    }
}

fn validate_global(configuration: &GlobalConfiguration) -> Result<()> {
    if let Some(profile) = configuration.get("defaultProfile") {
        if !profile.as_str().is_some_and(is_valid_name) {
            return Err(Error::invalid("defaultProfile must be a valid profile name."));
        }
    }
    absolute(configuration.get("workspace"), "workspace")?;
    absolute(configuration.get("autoexec"), "autoexec")?;
    autolaunch(configuration.get("autolaunch")).map(|_| ())
}

fn validate_profile(configuration: &ProfileConfiguration) -> Result<()> {
    absolute(configuration.get("dataDir"), "dataDir")?;
    match configuration.get("override") {
        None => Ok(()),
        Some(Value::Object(overrides)) => {
            absolute(overrides.get("workspace"), "override.workspace")?;
            absolute(overrides.get("autoexec"), "override.autoexec")?;
            autolaunch(overrides.get("autolaunch")).map(|_| ())
        }
        Some(_) => Err(Error::invalid("Profile override must be an object.")),
    }
}

pub fn read_global(options: &ConfigurationOptions) -> Result<GlobalConfiguration> {
    read_object(&global_path(options)?)
}

pub fn read_profile(name: &str, options: &ConfigurationOptions) -> Result<ProfileConfiguration> {
    read_object(&profile_path(name, options)?)
}

pub fn write_global(configuration: &GlobalConfiguration, options: &ConfigurationOptions) -> Result<()> {
    validate_global(configuration)?;
    write_object(&global_path(options)?, configuration)
}

pub fn write_profile(name: &str, configuration: &ProfileConfiguration, options: &ConfigurationOptions) -> Result<()> {
    if !is_valid_name(name) {
        return Err(Error::invalid("Invalid profile name."));
    }
    validate_profile(configuration)?;
    write_object(&profile_path(name, options)?, configuration)
}

fn merge(target: &mut ConfigurationObject, overrides: &ConfigurationObject) {
    for (key, value) in overrides {
        match (target.get_mut(key), value) {
            (Some(Value::Object(current)), Value::Object(over)) => merge(current, over),
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

fn environment_name(path: &str) -> Result<String> {
    let mut name = String::from("RELAPSE_");
    for c in path.chars() {
        match c {
            '.' | '-' => name.push('_'),
            c if c.is_ascii_alphanumeric() || c == '_' => name.push(c.to_ascii_uppercase()),
            _ => return Err(Error::invalid(format!("Executor configuration key has unsupported characters: {path}"))),
        }
    }
    Ok(name)
}

fn number_text(number: &serde_json::Number) -> String {
    js_number(number.as_f64().unwrap_or(0.0))
}

fn js_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let text = format!("{:e}", value.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let n = exponent.parse::<i32>().unwrap_or(0) + 1;
    let k = digits.len() as i32;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if k == 1 { format!("{digits}e{sign}{}", e.abs()) } else { format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs()) }
    };
    if value < 0.0 { format!("-{body}") } else { body }
}

fn flatten(object: &ConfigurationObject, prefix: &str, environment: &mut Vec<(String, String)>) -> Result<()> {
    for (key, value) in object {
        let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
        let encoded = match value {
            Value::Object(inner) => {
                flatten(inner, &path, environment)?;
                continue;
            }
            Value::Bool(flag) => if *flag { "1" } else { "0" }.to_string(),
            Value::String(text) => text.clone(),
            Value::Number(number) => number_text(number),
            _ => return Err(Error::invalid(format!("Executor configuration values must be scalar: {path}"))),
        };
        let name = environment_name(&path)?;
        match environment.iter_mut().find(|(existing, _)| *existing == name) {
            Some(slot) => slot.1 = encoded,
            None => environment.push((name, encoded)),
        }
    }
    Ok(())
}

pub fn resolve(requested: Option<&str>, options: &ConfigurationOptions) -> Result<ResolvedConfiguration> {
    let requested = requested.filter(|name| !name.is_empty());
    let global = read_global(options)?;
    let requested_configuration = requested.map(|name| read_profile(name, options)).transpose()?;
    let profile = match (requested, global.get("defaultProfile")) {
        (Some(name), _) => name.to_string(),
        (None, None) => "Default".to_string(),
        (None, Some(Value::String(name))) => name.clone(),
        _ => return Err(Error::invalid("defaultProfile must be a string.")),
    };
    if !is_valid_name(&profile) {
        return Err(Error::invalid("Invalid profile name."));
    }
    let selected = match requested_configuration {
        Some(configuration) => configuration,
        None => read_profile(&profile, options)?,
    };
    let overrides = match selected.get("override") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        _ => return Err(Error::invalid("Profile override must be an object.")),
    };
    absolute(selected.get("dataDir"), "dataDir")?;
    let data_dir = selected.get("dataDir").and_then(Value::as_str).map_or_else(|| data_directory(options).map(|dir| dir.join("profiles").join(&profile)), |dir| Ok(PathBuf::from(dir)))?;
    let mut merged = global;
    merge(&mut merged, &overrides);
    merged.shift_remove("defaultProfile");
    absolute(merged.get("workspace"), "workspace")?;
    absolute(merged.get("autoexec"), "autoexec")?;
    let workspace = merged.get("workspace").and_then(Value::as_str).map_or_else(|| data_directory(options).map(|dir| dir.join("workspace")), |dir| Ok(PathBuf::from(dir)))?;
    let autoexec_dir = merged.get("autoexec").and_then(Value::as_str).map_or_else(|| config_directory(options).map(|dir| dir.join("autoexec")), |dir| Ok(PathBuf::from(dir)))?;
    let command = autolaunch(merged.get("autolaunch"))?;
    for key in ["workspace", "autoexec", "dataDir", "autolaunch"] {
        merged.shift_remove(key);
    }
    let mut environment = Vec::new();
    flatten(&merged, "", &mut environment)?;
    Ok(ResolvedConfiguration { profile, data_dir, workspace, autoexec: autoexec_dir, autolaunch: command, environment })
}
