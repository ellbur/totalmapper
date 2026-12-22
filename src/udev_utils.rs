
// vim: shiftwidth=2

use std::ffi::CString;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::prelude::MetadataExt;
use std::path::Path;
use std::process::Command;
use crate::keyboard_listing::list_keyboards;

fn convert_io_error<T>(whats_happening: &str, res: Result<T, std::io::Error>) -> Result<T, String> {
  match res {
    Ok(t) => Ok(t),
    Err(e) => Err(format!("Error {}: {}", whats_happening, e))
  }
}

const UDEV_RULE_PATH: &str = "/etc/udev/rules.d/80-totalmapper.rules";
// The rule only leaves out devices that totalmapper would skip anyway, by two
// checks that must stay in line with keyboard_listing.rs:
//  * Devices made through uinput, including totalmapper's own keyboards, live
//    in /devices/virtual/input/.
//  * A key mask whose last word is 0 has none of the keys 1 to 63, which
//    include all the letters, so it cannot pass the test for normal keys. This
//    covers most mice, power buttons and lid switches. Mice that also have
//    keyboard keys still get a service, and totalmapper decides.
const UDEV_RULE: &str = "KERNEL==\"event*\", ACTION==\"add\", DEVPATH!=\"/devices/virtual/input/*\", ATTR{device/capabilities/key}!=\"0|* 0\", TAG+=\"systemd\", ENV{SYSTEMD_WANTS}=\"totalmapper@%N.service\"\n";
const PER_KEYBOARD_SERVICE_PATH: &str = "/etc/systemd/system/totalmapper@.service";
const PER_KEYBOARD_INSTANCES: &str = "totalmapper@*.service";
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

pub fn add_systemd_service<'s, I: Iterator<Item=&'s str>>(layout_source: &str, excludes: I, mode: ServiceMode) -> Result<(), String> {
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
      write_udev_rule()?;
      write_systemd_service(PER_KEYBOARD_SERVICE_PATH, &build_service_text(excludes))?;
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
      write_systemd_service(AUTO_SERVICE_PATH, &build_auto_service_text(excludes))?;
      refresh_systemd()?;
      run_systemctl(&["enable", AUTO_SERVICE])?;
    }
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

fn write_udev_rule() -> Result<(), String> {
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
  
  match out_file.write(UDEV_RULE.as_bytes()) {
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
   
  match out_file.write(text.as_bytes()) {
    Err(err) => return Err(format!("{}", err)),
    Ok(_) => ()
  };
  
  Ok(())
}

fn build_service_text<'s, I: Iterator<Item = &'s str>>(excludes: I) -> String {
  let exclude_text = build_exclude_text(excludes);
  
  format!(
    "[Unit]\n\
     Description=Totalmapper\n\
     \n\
     [Service]\n\
     Type=simple\n\
     User=totalmapper\n\
     Group=input\n\
     ExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --only-if-keyboard {} --dev-file /%I\n",
    exclude_text
  )
}

// Restarts without limit because this one process serves every keyboard, and
// nothing else would start it again before the next boot.
fn build_auto_service_text<'s, I: Iterator<Item = &'s str>>(excludes: I) -> String {
  let exclude_text = build_exclude_text(excludes);
  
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
    exclude_text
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
    '\'' => "'".to_owned(),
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

fn build_exclude_text<'s, I: Iterator<Item = &'s str>>(excludes: I) -> String {
  let chunks: Vec<String> = excludes.map(|pattern| format!("--exclude {}", systemd_arg_escape(pattern))).collect();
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

pub fn start_systemd_service(mode: ServiceMode) -> Result<(), String> {
  match mode {
    ServiceMode::UdevRule => start_per_keyboard_services(),
    // restart, not start, so that a service already running gets the new layout
    ServiceMode::AutoAllKeyboards => run_systemctl(&["restart", AUTO_SERVICE])
  }
}

fn start_per_keyboard_services() -> Result<(), String> {
  for k in convert_io_error("listing keyboards", list_keyboards(false))? {
    if let Some(p) = k.dev_path.to_str() {
      eprintln!("Starting for {}", p);
      let escaped_p = p.replace('/', "-");
      let mut unit = "totalmapper@".to_string();
      unit.push_str(&escaped_p);
      run_systemctl(&["start", &unit])?;
    }
    else {
      eprintln!("WARNING: failed to start for {:?} because couldn't handle non-UTF8 path", k.dev_path);
    }
  }
  
  Ok(())
}

#[cfg(test)]
mod tests {
  use crate::udev_utils::{systemd_arg_escape, build_exclude_text, build_auto_service_text};

  #[test]
  fn test_escaping_1() {
    assert_eq!(systemd_arg_escape("*"), "\\x2a");
    assert_eq!(systemd_arg_escape("*Mouse*"), "\\x2aMouse\\x2a");
    assert_eq!(systemd_arg_escape("Dell Mouse"), "Dell\\sMouse");
  }
  
  #[test]
  fn test_excludes_1() {
    let excludes = vec!["*Mouse*", "*Switch*"];
    assert_eq!(build_exclude_text(excludes.into_iter()), "--exclude \\x2aMouse\\x2a --exclude \\x2aSwitch\\x2a");
  }
  
  #[test]
  fn test_auto_service_text() {
    let text = build_auto_service_text(vec!["Dell Mouse"].into_iter());
    assert!(text.contains("\nExecStart=/usr/bin/totalmapper remap --verbose --layout-file /etc/totalmapper.json --auto-all-keyboards --exclude Dell\\sMouse\n"));
    assert!(text.contains("\n[Install]\nWantedBy=multi-user.target\n"));
  }
}

