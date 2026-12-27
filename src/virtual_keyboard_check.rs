// vim: shiftwidth=2

// Tells the user, after installing the service, about virtual keyboards that
// it will not remap: those connected now, and those that the kernel log shows
// were connected before.

use std::collections::HashSet;
use std::process::Command;
use crate::dev_input_rw::OUTPUT_DEVICE_NAME;
use crate::keyboard_listing::{self, InputDeviceSurvey};
use crate::keyboard_selection::KeyboardSelection;

const LOG_DAYS: u32 = 30;
const MAX_LOGGED_SHOWN: usize = 10;

#[derive(Debug, PartialEq, Eq, Clone)]
struct LoggedDevice {
  name: String,
  /// The date it last appeared, if the log has dates.
  last_seen: Option<String>
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Uncovered {
  /// (name, dev path)
  connected: Vec<(String, String)>,
  /// Virtual devices that fail the test for keyboards: (name, dev path, reason)
  not_keyboards: Vec<(String, String, String)>,
  disconnected: Vec<LoggedDevice>
}

/// `dev_file_names` are the names of the devices selected with --dev-file.
pub fn report_uncovered_virtual_keyboards(selection: &KeyboardSelection, dev_file_names: &[String], dev_file_allowed: bool) {
  let survey = match keyboard_listing::survey_input_devices(false) {
    Err(e) => {
      eprintln!("WARNING: could not check for virtual keyboards: {}", e);
      return;
    },
    Ok(survey) => survey
  };
  let logged = parse_kernel_log(&read_kernel_log());
  print!("{}", describe(&find_uncovered(&survey, &logged, selection, dev_file_names), dev_file_allowed));
}

fn read_kernel_log() -> String {
  // Not `journalctl -k`, which only covers the current boot
  let since = format!("--since=-{}d", LOG_DAYS);
  let journal = run_for_output("journalctl", &["--quiet", "--no-pager", "--output=short-iso", &since, "_TRANSPORT=kernel"]);
  if journal.trim().is_empty() {
    // The journal may be set not to keep kernel messages
    run_for_output("dmesg", &[])
  }
  else {
    journal
  }
}

fn run_for_output(cmd: &str, args: &[&str]) -> String {
  match Command::new(cmd).args(args).output() {
    Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
    Err(_) => String::new()
  }
}

/// Finds the virtual devices in the kernel log, most recent first, each name
/// once. The kernel logs every new input device like this:
///   input: Some Keyboard as /devices/virtual/input/input42
fn parse_kernel_log(log: &str) -> Vec<LoggedDevice> {
  let mut seen = HashSet::new();
  log.lines().rev().filter_map(|line| {
    let (prefix, message) = line.split_once("input: ")?;
    let (name, _) = message.rsplit_once(" as /devices/virtual/input/")?;
    let name = name.trim().to_string();
    if !seen.insert(name.clone()) {
      return None;
    }
    let date: String = prefix.chars().take(10).collect();
    let is_date = date.len() == 10 && date.char_indices().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
    Some(LoggedDevice { name, last_seen: is_date.then_some(date) })
  }).collect()
}

/// The log has only names, so this leaves out those that clearly belong to
/// something other than a keyboard.
fn could_be_keyboard(name: &str) -> bool {
  let lower = name.to_lowercase();
  lower.contains("keyboard") || ![
    "mouse", "pointer", "touch", "trackpad", "trackball", "tablet", "pen", "stylus",
    "pad", "joystick", "controller", "x-box", "xbox", "motion", "avrcp"
  ].iter().any(|word| lower.contains(word))
}

fn find_uncovered(survey: &InputDeviceSurvey, logged: &[LoggedDevice], selection: &KeyboardSelection, dev_file_names: &[String]) -> Uncovered {
  // Someone who excluded a keyboard doesn't need to hear that it's excluded.
  let settled = |name: &str| selection.is_excluded(name) || dev_file_names.iter().any(|n| n == name);
  
  Uncovered {
    connected: survey.keyboards.iter()
      .filter(|k| k.is_virtual && !settled(&k.name) && !selection.includes_virtual(&k.name))
      .map(|k| (k.name.clone(), k.dev_path.to_string_lossy().into_owned()))
      .collect(),
    not_keyboards: survey.excluded.iter()
      .filter(|d| d.is_virtual && !settled(&d.name))
      .map(|d| (d.name.clone(), d.dev_path.to_string_lossy().into_owned(), d.reason.clone()))
      .collect(),
    disconnected: logged.iter()
      .filter(|d| d.name != OUTPUT_DEVICE_NAME && could_be_keyboard(&d.name))
      .filter(|d| !settled(&d.name) && !selection.includes_virtual(&d.name))
      .filter(|d| !survey.connected_names.contains(&d.name))
      .cloned()
      .collect()
  }
}

fn describe(uncovered: &Uncovered, dev_file_allowed: bool) -> String {
  let Uncovered { connected, not_keyboards, disconnected } = uncovered;
  let mut res = String::new();
  
  if !connected.is_empty() {
    res.push_str("\nThese virtual keyboards are connected but will not be remapped:\n");
    for (name, dev_path) in connected {
      res.push_str(&format!("  {}: {}\n", name, dev_path));
    }
  }
  
  if !disconnected.is_empty() {
    res.push_str(&format!(
      "\nThese virtual devices are not connected now, but the kernel log shows they were before. If they are keyboards, they will not be remapped:\n"));
    for d in disconnected.iter().take(MAX_LOGGED_SHOWN) {
      match &d.last_seen {
        Some(date) => res.push_str(&format!("  {} (last connected {})\n", d.name, date)),
        None => res.push_str(&format!("  {}\n", d.name))
      }
    }
    if disconnected.len() > MAX_LOGGED_SHOWN {
      res.push_str(&format!("  and {} more\n", disconnected.len() - MAX_LOGGED_SHOWN));
    }
  }
  
  let example = connected.first().map(|(name, _)| name).or(disconnected.first().map(|d| &d.name));
  if let Some(example) = example {
    res.push_str(&format!(
      "\nVirtual keyboards are created by software. They are left alone by default because remapping the output of, for example, transcription software would garble its text.\n\
       To remap them, run this command again with one of these added:\n  \
         --include-virtual-by-pattern {}\n  \
         --include-all-virtual\n", shell_quote(example)));
    if let (true, Some((_, dev_path))) = (dev_file_allowed, connected.first()) {
      res.push_str(&format!("  --dev-file {}\n", dev_path));
    }
  }
  
  if !not_keyboards.is_empty() {
    res.push_str("\nThese virtual devices have some keyboard keys but will not be remapped, because they don't pass the test for keyboards:\n");
    for (name, dev_path, reason) in not_keyboards {
      res.push_str(&format!("  {}: {} ({})\n", name, dev_path, reason));
    }
    res.push_str(if dev_file_allowed {
      "To remap one anyway, run this command again and add --dev-file with its path.\n"
    }
    else {
      "To remap one anyway, run this command again without --auto-all-keyboards and add --dev-file with its path.\n"
    });
  }
  
  res
}

fn shell_quote(text: &str) -> String {
  format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keyboard_listing::{ExcludedKeyboardLikeDevice, ExtractedKeyboard};

  const LOG: &str = "\
2026-12-01T10:00:00+0000 host kernel: input: Old Keyboard as /devices/virtual/input/input9
2026-12-02T10:00:00+0000 host kernel: input: AT Translated Set 2 keyboard as /devices/platform/i8042/serio0/input/input0
2026-12-02T10:00:01+0000 host kernel: usb 1-1: Product: input
2026-12-03T10:00:00+0000 host kernel: input: totalmapper as /devices/virtual/input/input10
2026-12-03T10:00:00+0000 host kernel: input: PICO Connect Virtual Pointer as /devices/virtual/input/input12
2026-12-03T10:00:00+0000 host kernel: input: Seen as Here as /devices/virtual/input/input13
2026-12-04T10:00:00+0000 host kernel: input: Old Keyboard as /devices/virtual/input/input14
2026-12-04T10:00:00+0000 host kernel: input: Bob's Keyboard as /devices/virtual/input/input15
";

  fn logged(name: &str, last_seen: Option<&str>) -> LoggedDevice {
    LoggedDevice { name: name.to_string(), last_seen: last_seen.map(|s| s.to_string()) }
  }
  
  fn survey() -> InputDeviceSurvey {
    let keyboard = |name: &str, path: &str, is_virtual| ExtractedKeyboard { name: name.to_string(), dev_path: path.into(), is_virtual };
    InputDeviceSurvey {
      keyboards: vec![
        keyboard("AT Translated Set 2 keyboard", "/dev/input/event0", false),
        keyboard("Bob's Keyboard", "/dev/input/event5", true)
      ],
      excluded: vec![ExcludedKeyboardLikeDevice {
        name: "ydotoold virtual device".to_string(), dev_path: "/dev/input/event6".into(), is_virtual: true, reason: "mousey".to_string()
      }],
      connected_names: ["AT Translated Set 2 keyboard", "Bob's Keyboard", "ydotoold virtual device"].iter().map(|s| s.to_string()).collect()
    }
  }

  #[test]
  fn parses_kernel_log() {
    assert_eq!(parse_kernel_log(LOG), vec![
      logged("Bob's Keyboard", Some("2026-12-04")),
      logged("Old Keyboard", Some("2026-12-04")),
      logged("Seen as Here", Some("2026-12-03")),
      logged("PICO Connect Virtual Pointer", Some("2026-12-03")),
      logged("totalmapper", Some("2026-12-03"))
    ]);
    assert_eq!(parse_kernel_log("[   12.345678] input: Old Keyboard as /devices/virtual/input/input9\n"),
      vec![logged("Old Keyboard", None)]);
  }
  
  #[test]
  fn finds_connected_and_disconnected() {
    let found = find_uncovered(&survey(), &parse_kernel_log(LOG), &KeyboardSelection::default(), &[]);
    assert_eq!(found, Uncovered {
      connected: vec![("Bob's Keyboard".to_string(), "/dev/input/event5".to_string())],
      not_keyboards: vec![("ydotoold virtual device".to_string(), "/dev/input/event6".to_string(), "mousey".to_string())],
      disconnected: vec![logged("Old Keyboard", Some("2026-12-04")), logged("Seen as Here", Some("2026-12-03"))]
    });
    
    let text = describe(&found, true);
    assert!(text.contains("  Old Keyboard (last connected 2026-12-04)\n"));
    assert!(text.contains("--include-virtual-by-pattern 'Bob'\\''s Keyboard'\n"));
    assert!(text.contains("  --dev-file /dev/input/event5\n"));
    assert!(!describe(&found, false).contains("  --dev-file"));
  }
  
  #[test]
  fn quiet_when_everything_is_settled() {
    // --include-all-virtual doesn't help a device that isn't seen as a keyboard
    let all = KeyboardSelection { include_all_virtual: true, ..Default::default() };
    let found = find_uncovered(&survey(), &parse_kernel_log(LOG), &all, &[]);
    assert!(found.connected.is_empty() && found.disconnected.is_empty());
    assert_eq!(found.not_keyboards.len(), 1);
    
    let found = find_uncovered(&survey(), &parse_kernel_log(LOG), &all, &["ydotoold virtual device".to_string()]);
    assert_eq!(describe(&found, true), "");
    
    let excluded = KeyboardSelection { excludes: vec!["*".to_string()], ..Default::default() };
    assert_eq!(describe(&find_uncovered(&survey(), &parse_kernel_log(LOG), &excluded, &[]), true), "");
  }
}
