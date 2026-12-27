
// vim: shiftwidth=2

use std::ffi::CString;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::prelude::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use crate::dev_input_rw::OUTPUT_DEVICE_NAME;
use crate::keyboard_listing::{is_totalmapper_device, list_keyboards};
use crate::keyboard_selection::KeyboardSelection;
use crate::virtual_keyboard_check::report_uncovered_virtual_keyboards;

fn convert_io_error<T>(whats_happening: &str, res: Result<T, std::io::Error>) -> Result<T, String> {
  match res {
    Ok(t) => Ok(t),
    Err(e) => Err(format!("Error {}: {}", whats_happening, e))
  }
}

const UDEV_RULE_PATH: &str = "/etc/udev/rules.d/80-totalmapper.rules";
const PER_KEYBOARD_SERVICE_PATH: &str = "/etc/systemd/system/totalmapper@.service";
const PER_KEYBOARD_INSTANCES: &str = "totalmapper@*.service";
const DEV_FILE_SERVICE_PATH: &str = "/etc/systemd/system/totalmapper-dev-file@.service";
const DEV_FILE_INSTANCES: &str = "totalmapper-dev-file@*.service";
const AUTO_SERVICE_PATH: &str = "/etc/systemd/system/totalmapper-auto.service";
const AUTO_SERVICE: &str = "totalmapper-auto.service";

/// How the systemd service finds keyboards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceMode {
  /// A udev rule starts one service per keyboard.
  UdevRule,
  /// One service, started at boot, watches for keyboards itself.
  AutoAllKeyboards
}

/// A device that the user named with --dev-file, to get a service whatever
/// kind of device it is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DevFile {
  dev_path: PathBuf,
  name: String,
  /// The part of the udev rule that recognizes the device.
  udev_match: String,
  /// Whether udev recognizes it by its properties and not by the given path.
  by_properties: bool
}

impl DevFile {
  pub fn look_up(path: &str) -> Result<DevFile, String> {
    let dev_path = std::fs::canonicalize(path)
      .map_err(|e| format!("Error: could not find {}: {}. The device must be connected when you select it with --dev-file.", path, e))?;
    let event_name = dev_path.strip_prefix("/dev/input").ok()
      .and_then(|p| p.to_str())
      .filter(|p| p.starts_with("event") && !p.contains('/'))
      .ok_or_else(|| format!("Error: {} is not an input device (/dev/input/event*)", path))?;
    
    let sysfs_dir = std::fs::canonicalize(format!("/sys/class/input/{}/device", event_name))
      .map_err(|e| format!("Error: could not look up {} in /sys/class/input: {}", path, e))?;
    let read = |attr: &str| -> Result<String, String> {
      let bytes = std::fs::read(sysfs_dir.join(attr))
        .map_err(|e| format!("Error reading {} of {}: {}", attr, path, e))?;
      Ok(String::from_utf8_lossy(&bytes).trim_end().to_string())
    };
    
    let name = read("name")?;
    if is_totalmapper_device(&name, sysfs_dir.to_string_lossy().trim_start_matches("/sys")) {
      // The service would create another device just like it, which would get
      // another service, and so on.
      return Err(format!("Error: {} is totalmapper's own output device. It can't have a service.", path));
    }
    
    // udev makes the links in these directories from properties of the device
    let stable_link = ["/dev/input/by-id/", "/dev/input/by-path/"].iter()
      .any(|dir| path.starts_with(dir)).then(|| path.trim_start_matches("/dev/"));
    let udev_match = match stable_link {
      Some(link) => format!("SYMLINK==\"{}\"", udev_pattern_escape(link)),
      None => {
        let mut conditions = Vec::new();
        for attr in DEV_FILE_ATTRS {
          conditions.push(format!("ATTR{{device/{}}}==\"{}\"", attr, udev_pattern_escape(&read(attr)?)));
        }
        conditions.join(", ")
      }
    };
    
    Ok(DevFile { dev_path, name, udev_match, by_properties: stable_link.is_none() })
  }
}

// The number in /dev/input/event5 can change whenever a device is connected,
// so the rule goes by these instead. The capabilities tell apart devices that
// share a name, such as the keyboard and the mouse of one wireless receiver.
const DEV_FILE_ATTRS: &[&str] = &["name", "id/bustype", "id/vendor", "id/product", "capabilities/ev", "capabilities/key"];

/// udev has no way to escape every special character that a device name could
/// have, so this replaces them with wildcards.
fn udev_pattern_escape(text: &str) -> String {
  text.chars().map(|c| {
    if c.is_ascii_alphanumeric() || " _-.,:;/()+=@#&'".contains(c) { c }
    else if c.is_ascii() { '?' }
    // May be several bytes, and udev may count bytes
    else { '*' }
  }).collect()
}

pub fn add_systemd_service(layout_source: &str, selection: &KeyboardSelection, dev_files: &[DevFile], mode: ServiceMode) -> Result<(), String> {
  check_usr_bin_totalmapper_exists();
  write_layout_source("/etc/totalmapper.json", layout_source)?;
  create_input_group_if_necessary()?;
  create_user_if_necessary()?;
  set_permissions_if_necessary()?;
  create_perm_udev_rule()?;
  
  // Each mode removes the other's files and stops its services, so that the
  // two never compete for the same keyboard.
  match mode {
    ServiceMode::UdevRule => {
      if Path::new(AUTO_SERVICE_PATH).exists() {
        run_systemctl(&["disable", "--now", AUTO_SERVICE])?;
        remove_file_if_exists(AUTO_SERVICE_PATH)?;
      }
      if dev_files.is_empty() {
        remove_dev_file_service()?;
      }
      else {
        write_systemd_service(DEV_FILE_SERVICE_PATH, &build_dev_file_service_text())?;
      }
      write_udev_rule(&build_udev_rule(selection, dev_files))?;
      write_systemd_service(PER_KEYBOARD_SERVICE_PATH, &build_service_text(selection))?;
      refresh_udev()?;
      refresh_systemd()?;
    },
    ServiceMode::AutoAllKeyboards => {
      let had_udev_rule = Path::new(UDEV_RULE_PATH).exists() || Path::new(PER_KEYBOARD_SERVICE_PATH).exists();
      remove_file_if_exists(UDEV_RULE_PATH)?;
      refresh_udev()?;
      if had_udev_rule {
        run_systemctl(&["stop", PER_KEYBOARD_INSTANCES])?;
        remove_file_if_exists(PER_KEYBOARD_SERVICE_PATH)?;
      }
      remove_dev_file_service()?;
      write_systemd_service(AUTO_SERVICE_PATH, &build_auto_service_text(selection))?;
      refresh_systemd()?;
      run_systemctl(&["enable", AUTO_SERVICE])?;
    }
  }
  
  for d in dev_files.iter().filter(|d| d.by_properties) {
    println!("{} is \"{}\". The number in its path can change, so the udev rule will recognize it by its name, IDs and keys.",
      d.dev_path.to_string_lossy(), d.name);
  }
  let dev_file_names: Vec<String> = dev_files.iter().map(|d| d.name.clone()).collect();
  report_uncovered_virtual_keyboards(selection, &dev_file_names, mode == ServiceMode::UdevRule);
  
  Ok(())
}

fn remove_dev_file_service() -> Result<(), String> {
  if Path::new(DEV_FILE_SERVICE_PATH).exists() {
    run_systemctl(&["stop", DEV_FILE_INSTANCES])?;
    remove_file_if_exists(DEV_FILE_SERVICE_PATH)?;
  }
  Ok(())
}

fn remove_file_if_exists(path: &str) -> Result<(), String> {
  match std::fs::remove_file(path) {
    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Error removing {}: {}", path, e)),
    _ => Ok(())
  }
}

fn find_program(cmd: &str) -> Result<String, String> {
  {
    let p = format!("/bin/{}", cmd);
    if std::fs::metadata(p.clone()).is_ok() {
      return Ok(p);
    }
  }
  
  {
    let p = format!("/sbin/{}", cmd);
    if std::fs::metadata(p.clone()).is_ok() {
      return Ok(p);
    }
  }
  
  {
    let p = format!("/usr/bin/{}", cmd);
    if std::fs::metadata(p.clone()).is_ok() {
      return Ok(p);
    }
  }

  {
    let p = format!("/usr/sbin/{}", cmd);
    if std::fs::metadata(p.clone()).is_ok() {
      return Ok(p);
    }
  }

  Err(format!("Could not find {} in /bin/, /sbin/, /usr/bin/, or /usr/sbin/", cmd))
}

fn check_usr_bin_totalmapper_exists() {
  if !Path::new("/usr/bin/totalmapper").exists() {
    eprintln!("WARNING: /usr/bin/totalmapper does not exist. systemd service will be unable to run until it is installed.");
  }
}

/// Saves the layout as it was written, not as interpreted, so that the file
/// stays readable and nothing can be lost in translation.
pub fn write_layout_source(path: &str, layout_source: &str) -> Result<(), String> {
  convert_io_error(
    format!("saving layout to {}", path).as_str(),
    std::fs::write(path, format!("{}\n", layout_source.trim_end()))
  )
}

fn create_input_group_if_necessary() -> Result<(), String> {
  let input_group_exists =
    match Command::new("/usr/bin/getent").args(&["group", "input"]).output() {
      Err(e) => Err(format!("Failed to run getent: {}", e)),
      Ok(output) => {
        match output.status.code() {
          None => Err("getent terminated by signal".to_string()),
          Some(0) => Ok(true),
          Some(2) => Ok(false),
          Some(other_code) =>  Err(format!("getent returned unexpected code {}", other_code))
        }
      }
    }?;
  
  if !input_group_exists {
    match Command::new("/usr/sbin/groupadd").args(&["--system", "input"]).output() {
      Err(e) => Err(format!("Failed to run groupadd: {}", e)),
      Ok(output) => {
        match output.status.code() {
          None => Err("groupadd terminated by signal".to_string()),
          Some(0) => Ok(()),
          Some(9) => Ok(()),
          Some(other_code) => Err(format!("groupadd returned unexpected code {}", other_code))
        }
      }
    }?;
  }
  
  Ok(())
}

fn create_perm_udev_rule() -> Result<(), String> {
  if !std::fs::metadata("/etc/udev").is_ok() {
    return Err("Your system does not have /etc/udev. It is likely your system does not use udev. Cannot create needed udev rules.".to_string());
  }
  
  if !std::fs::metadata("/etc/udev/rules.d").is_ok() {
    match std::fs::create_dir("/etc/udev/rules.d") {
      Ok(_) => Ok(()),
      Err(e) => Err(format!("/etc/udev/rules.d does not exist and could not create it: {}", e))
    }?;
  }
  
  let path = "/etc/udev/rules.d/79-input.rules";
  let mut out_file = match OpenOptions::new()
    .truncate(true).read(false).create(true).write(true)
    .open(path)
  {
    Err(err) => {
      match err.kind() {
        std::io::ErrorKind::PermissionDenied => {
          return Err(format!("Permission denied writing to {}. You likely must run this sub-command as root.", path));
        },
        _ => return Err(format!("Error writing to {}: {}", path, err))
      }
    },
    Ok(out_file) => out_file
  };
  
  match out_file.write(
    "KERNEL==\"uinput\", MODE=\"0660\", GROUP=\"input\", OPTIONS+=\"static_node=uinput\"\n\
     SUBSYSTEM==\"misc\", KERNEL==\"uinput\", MODE=\"0660\", GROUP=\"input\"".as_bytes()
  ) {
    Err(err) => return Err(format!("{}", err)),
    Ok(_) => ()
  };
  
  Ok(())
}

fn set_permissions_if_necessary() -> Result<(), String> {
  let stat = match std::fs::metadata("/dev/uinput") {
    Err(e) => Err(format!("Could not stat /dev/uinput: {}", e)),
    Ok(meta) => Ok(meta)
  }?;
  
  let gid = stat.gid();
  
  let input_gid = unsafe {
    let c_str = CString::new("input").unwrap();
    (*libc::getgrnam(c_str.as_ptr())).gr_gid
  };
  
  if gid != input_gid {
    match Command::new("/usr/bin/chown").args(&["root:input", "/dev/uinput"]).output() {
      Err(e) => Err(format!("Failed to run /usr/bin/chown: {}", e)),
      Ok(_) => Ok(())
    }?;
  }
  
  let mode = stat.mode();
  let group_readable = mode & 0o040;
  let group_writable = mode & 0o020;
  
  if (group_readable == 0) || (group_writable == 0) {
    match Command::new("/usr/bin/chmod").args(&["g+rw", "/dev/uinput"]).output() {
      Err(e) => Err(format!("Failed to run /usr/bin/chmod: {}", e)),
      Ok(_) => Ok(())
    }?;
  }
  
  Ok(())
}

fn create_user_if_necessary() -> Result<(), String> {
  let user_exists =
    match Command::new("/usr/bin/id").args(&["-u", "totalmapper"]).output() {
      Err(e) => Err(format!("Failed to run /usr/bin/id: {}", e)),
      Ok(output) => {
        match output.status.code() {
          None => Err("id terminated by signal".to_string()),
          Some(0) => Ok(true),
          Some(1) => Ok(false),
          Some(other_code) => Err(format!("/usr/bin/id returned unexpected code {}", other_code))
        }
      }
    }?;

  if !user_exists {
    // On Debian systems, this is needed to correctly create a system user
    if Path::new("/usr/sbin/adduser").exists() {
      match Command::new("/usr/sbin/adduser").args(&["--system", "--no-create-home", "totalmapper"]).output() {
        Err(e) => Err(format!("Failed to run /usr/sbin/adduser: {}", e)),
        Ok(output) => {
          match output.status.code() {
            None => Err("adduser terminated by signal".to_string()),
            Some(0) => Ok(()),
            Some(9) => Ok(()),
            Some(other_code) => Err(format!("/usr/sbin/adduser returned unexpected code {}", other_code))
          }
        }
      }?;
    }
    else {
      match Command::new("/usr/sbin/useradd").args(&["--system", "--no-create-home", "totalmapper"]).output() {
        Err(e) => Err(format!("Failed to run /usr/sbin/useradd: {}", e)),
        Ok(output) => {
          match output.status.code() {
            None => Err("useradd terminated by signal".to_string()),
            Some(0) => Ok(()),
            Some(9) => Ok(()),
            Some(other_code) => Err(format!("/usr/sbin/useradd returned unexpected code {}", other_code))
          }
        }
      }?;
    }
  }
  
  match Command::new("/usr/sbin/usermod").args(&["-a", "-G", "input", "totalmapper"]).output() {
    Err(e) => Err(format!("Failed to run usermod: {}", e)),
    Ok(output) => {
      match output.status.code() {
        None => Err("usermod terminated by signal".to_string()),
        Some(0) => Ok(()),
        Some(other_code) => Err(format!("usermod returned unexpected code {}", other_code))
      }
    }
  }?;
  
  Ok(())
}

/// The devices named with --dev-file get the service that makes no checks. For
/// others, the rule only leaves out devices that totalmapper would skip anyway,
/// by checks that must stay in line with keyboard_listing.rs:
///  * Devices made through uinput, including totalmapper's own keyboards, live
///    in /devices/virtual/input/. If the user wants some of those, the rule
///    leaves out only totalmapper's own.
///  * A key mask whose last word is 0 has none of the keys 1 to 63, which
///    include all the letters, so it cannot pass the test for normal keys. This
///    covers most mice, power buttons and lid switches. Mice that also have
///    keyboard keys still get a service, and totalmapper decides.
fn build_udev_rule(selection: &KeyboardSelection, dev_files: &[DevFile]) -> String {
  let mut res = String::new();
  for d in dev_files {
    res.push_str(&format!(
      "KERNEL==\"event*\", ACTION==\"add\", {}, TAG+=\"systemd\", ENV{{SYSTEMD_WANTS}}=\"totalmapper-dev-file@%N.service\", GOTO=\"totalmapper_end\"\n",
      d.udev_match));
  }
  
  let virtual_check =
    if selection.may_include_virtual() { format!("ATTR{{device/name}}!=\"{}\"", OUTPUT_DEVICE_NAME) }
    else { "DEVPATH!=\"/devices/virtual/input/*\"".to_string() };
  res.push_str(&format!(
    "KERNEL==\"event*\", ACTION==\"add\", {}, ATTR{{device/capabilities/key}}!=\"0|* 0\", TAG+=\"systemd\", ENV{{SYSTEMD_WANTS}}=\"totalmapper@%N.service\"\n",
    virtual_check));
  
  if !dev_files.is_empty() {
    res.push_str("LABEL=\"totalmapper_end\"\n");
  }
  res
}

fn write_udev_rule(rule: &str) -> Result<(), String> {
  let path = UDEV_RULE_PATH;
  let mut out_file = match OpenOptions::new()
    .truncate(true).read(false).create(true).write(true)
    .open(path)
  {
    Err(err) => {
      match err.kind() {
        std::io::ErrorKind::PermissionDenied => {
          return Err(format!("Permission denied writing to {}. You likely must run this sub-command as root.", path));
        },
        _ => return Err(format!("{}", err))
      }
    },
    Ok(out_file) => out_file
  };
  
  match out_file.write_all(rule.as_bytes()) {
    Err(err) => return Err(format!("{}", err)),
    Ok(_) => ()
  };
  
  Ok(())
}

fn write_systemd_service(path: &str, text: &str) -> Result<(), String> {
  let mut out_file = match OpenOptions::new()
    .truncate(true).read(false).create(true).write(true)
    .open(path)
  {
    Err(err) => {
      match err.kind() {
        std::io::ErrorKind::PermissionDenied => {
          return Err(format!("Permission denied writing to {}. You likely must run this sub-command as root.", path));
        },
        _ => return Err(format!("{}", err))
      }
    },
    Ok(out_file) => out_file
  };
   
  match out_file.write_all(text.as_bytes()) {
    Err(err) => return Err(format!("{}", err)),
    Ok(_) => ()
  };
  
  Ok(())
}

fn build_service_text(selection: &KeyboardSelection) -> String {
  let selection_text = build_selection_text(selection);
  
  format!(
    "[Unit]\n\
     Description=Totalmapper\n\
     \n\
     [Service]\n\
     Type=simple\n\
     User=totalmapper\n\
     Group=input\n\
     ExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --only-if-keyboard {} --dev-file /%I\n",
    selection_text
  )
}

// No checks: the user named the device. The device may also have a service from
// before the user named it, and only one of them can use it.
fn build_dev_file_service_text() -> String {
  "[Unit]\n\
   Description=Totalmapper (device selected with --dev-file)\n\
   Conflicts=totalmapper@%i.service\n\
   After=totalmapper@%i.service\n\
   \n\
   [Service]\n\
   Type=simple\n\
   User=totalmapper\n\
   Group=input\n\
   ExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --dev-file /%I\n".to_string()
}

// Restarts without limit because this one process serves every keyboard, and
// nothing else would start it again before the next boot.
fn build_auto_service_text(selection: &KeyboardSelection) -> String {
  let selection_text = build_selection_text(selection);
  
  format!(
    "[Unit]\n\
     Description=Totalmapper (all keyboards)\n\
     StartLimitIntervalSec=0\n\
     \n\
     [Service]\n\
     Type=simple\n\
     User=totalmapper\n\
     Group=input\n\
     ExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --auto-all-keyboards {}\n\
     Restart=on-failure\n\
     RestartSec=1\n\
     \n\
     [Install]\n\
     WantedBy=multi-user.target\n",
    selection_text
  )
}

fn escape_one_char(c: char) -> String {
  match c {
    '\\' => "\\\\".to_owned(),
    ' ' => "\\s".to_owned(),
    '\x07' => "\\a".to_owned(),
    '\x08' => "\\b".to_owned(),
    '\n' => "\\n".to_owned(),
    '\r' => "\\r".to_owned(),
    '\t' => "\\t".to_owned(),
    '"' => "\\\"".to_owned(),
    '\'' => "\\'".to_owned(),
    // Otherwise systemd would expand specifiers and variables
    '%' => "%%".to_owned(),
    '$' => "$$".to_owned(),
    '*' => "\\x2a".to_owned(),
    '?' => "\\x3f".to_owned(),
    _ => {
      if c.is_control() {
        let i = c as u64;
        if i < 128 {
          format!("\\x{:0>2}", i)
        }
        else if i < 0x10000 {
          format!("\\u{:0>4}", i)
        }
        else {
          format!("\\U{:0>8}", i)
        }
      }
      else {
        format!("{}", c)
      }
    }
  }
}

fn systemd_arg_escape(text: &str) -> String {
  let mut res = Vec::new();
  for c in text.chars() {
    res.extend(escape_one_char(c).chars());
  }
  res.iter().collect()
}

fn build_selection_text(selection: &KeyboardSelection) -> String {
  let mut chunks: Vec<String> = Vec::new();
  chunks.extend(selection.excludes.iter().map(|p| format!("--exclude {}", systemd_arg_escape(p))));
  chunks.extend(selection.include_virtual_patterns.iter().map(|p| format!("--include-virtual-by-pattern {}", systemd_arg_escape(p))));
  if selection.include_all_virtual {
    chunks.push("--include-all-virtual".to_string());
  }
  chunks.join(" ")
}

fn refresh_udev() -> Result<(), String> {
  match Command::new(find_program("udevadm")?).args(&["control", "--reload"]).status() {
    Err(e) => Err(format!("Failed to run udevadm: {}", e)),
    Ok(_) => Ok(())
  }?;
  
  match Command::new(find_program("udevadm")?).args(&["trigger"]).output() {
    Err(e) => Err(format!("Failed to run udevadm: {}", e)),
    Ok(_) => Ok(())
  }?;
  
  Ok(())
}

fn refresh_systemd() -> Result<(), String> {
  match Command::new(find_program("systemctl")?).args(&["daemon-reload"]).status() {
    Err(e) => Err(format!("Failed to reload systemd: {}", e)),
    Ok(_) => Ok(())
  }?;
  
  Ok(())
}

fn run_systemctl(args: &[&str]) -> Result<(), String> {
  match Command::new(find_program("systemctl")?).args(args).status() {
    Err(e) => Err(format!("Failed to run systemctl: {}", e)),
    Ok(c) => match c.code() {
      Some(0) => Ok(()),
      Some(4) => Err("Permission denied running systemctl. Likely you need to run this as root.".to_string()),
      Some(code) => Err(format!("systemctl {} failed with code {}", args.join(" "), code)),
      None => Err("systemctl terminated by signal".to_string())
    }
  }
}

pub fn start_systemd_service(selection: &KeyboardSelection, dev_files: &[DevFile], mode: ServiceMode) -> Result<(), String> {
  match mode {
    ServiceMode::UdevRule => start_per_device_services(selection, dev_files),
    // restart, not start, so that a service already running gets the new layout
    ServiceMode::AutoAllKeyboards => run_systemctl(&["restart", AUTO_SERVICE])
  }
}

fn start_per_device_services(selection: &KeyboardSelection, dev_files: &[DevFile]) -> Result<(), String> {
  for d in dev_files {
    start_instance("totalmapper-dev-file", &d.dev_path)?;
  }
  for k in convert_io_error("listing keyboards", list_keyboards(false))? {
    let named = dev_files.iter().any(|d| d.dev_path == k.dev_path);
    if !named && selection.reason_to_skip(&k.name, k.is_virtual).is_none() {
      start_instance("totalmapper", &k.dev_path)?;
    }
  }
  
  Ok(())
}

fn start_instance(service: &str, dev_path: &Path) -> Result<(), String> {
  if let Some(p) = dev_path.to_str() {
    eprintln!("Starting for {}", p);
    run_systemctl(&["start", &format!("{}@{}", service, p.replace('/', "-"))])
  }
  else {
    eprintln!("WARNING: failed to start for {:?} because couldn't handle non-UTF8 path", dev_path);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_escaping_1() {
    assert_eq!(systemd_arg_escape("*"), "\\x2a");
    assert_eq!(systemd_arg_escape("*Mouse*"), "\\x2aMouse\\x2a");
    assert_eq!(systemd_arg_escape("Dell Mouse"), "Dell\\sMouse");
  }
  
  #[test]
  fn test_selection_text() {
    let selection = KeyboardSelection {
      excludes: vec!["*Mouse*".to_string(), "*Switch*".to_string()],
      include_virtual_patterns: vec!["100% Bob's *".to_string()],
      include_all_virtual: true
    };
    assert_eq!(build_selection_text(&selection),
      "--exclude \\x2aMouse\\x2a --exclude \\x2aSwitch\\x2a --include-virtual-by-pattern 100%%\\sBob\\'s\\s\\x2a --include-all-virtual");
    assert_eq!(build_selection_text(&KeyboardSelection::default()), "");
  }
  
  #[test]
  fn test_auto_service_text() {
    let text = build_auto_service_text(&KeyboardSelection { excludes: vec!["Dell Mouse".to_string()], ..Default::default() });
    assert!(text.contains("\nExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --auto-all-keyboards --exclude Dell\\sMouse\n"));
    assert!(text.contains("\n[Install]\nWantedBy=multi-user.target\n"));
  }
  
  #[test]
  fn test_udev_rule() {
    let default = build_udev_rule(&KeyboardSelection::default(), &[]);
    assert_eq!(default, "KERNEL==\"event*\", ACTION==\"add\", DEVPATH!=\"/devices/virtual/input/*\", ATTR{device/capabilities/key}!=\"0|* 0\", TAG+=\"systemd\", ENV{SYSTEMD_WANTS}=\"totalmapper@%N.service\"\n");
    
    let virtual_included = build_udev_rule(&KeyboardSelection { include_all_virtual: true, ..Default::default() }, &[]);
    assert!(!virtual_included.contains("/devices/virtual/input/"));
    assert!(virtual_included.contains("ATTR{device/name}!=\"totalmapper\""));
    
    // The named device's line comes first and skips the general one
    let dev_file = DevFile { dev_path: "/dev/input/event5".into(), name: "X".to_string(), udev_match: "ATTR{device/name}==\"X\"".to_string(), by_properties: true };
    let named = build_udev_rule(&KeyboardSelection::default(), &[dev_file]);
    let lines: Vec<&str> = named.lines().collect();
    assert_eq!(lines[0], "KERNEL==\"event*\", ACTION==\"add\", ATTR{device/name}==\"X\", TAG+=\"systemd\", ENV{SYSTEMD_WANTS}=\"totalmapper-dev-file@%N.service\", GOTO=\"totalmapper_end\"");
    assert_eq!(format!("{}\n", lines[1]), default);
    assert_eq!(lines[2], "LABEL=\"totalmapper_end\"");
  }
  
  #[test]
  fn test_udev_pattern_escape() {
    assert_eq!(udev_pattern_escape("Bob's \"Best\" [Key|board]* \\ é"), "Bob's ?Best? ?Key?board?? ? *");
  }
}
