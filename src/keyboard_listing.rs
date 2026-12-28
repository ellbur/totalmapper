
// vim: shiftwidth=2

use std::fs::{File, read_to_string};
use std::io::{self, BufRead};
use std::num::ParseIntError;
use std::path::{Path, PathBuf};
use std::collections::HashSet;
use crate::dev_input_rw::OUTPUT_DEVICE_NAME;
use crate::key_codes::KeyCode;

pub fn list_keyboards_to_stdout(verbose: bool) -> io::Result<()> {
  print!("{}", describe_survey(&survey_input_devices(verbose)?));
  Ok(())
}

fn describe_survey(survey: &InputDeviceSurvey) -> String {
  let (virtual_keyboards, keyboards): (Vec<_>, Vec<_>) = survey.keyboards.iter().partition(|k| k.is_virtual);
  let mut sections = Vec::new();

  if !keyboards.is_empty() {
    sections.push(keyboards.iter()
      .map(|k| format!("{}: {}\n", k.name, k.dev_path.to_string_lossy()))
      .collect::<String>());
  }

  if !virtual_keyboards.is_empty() {
    let mut section = "Virtual keyboards (created by software):\n".to_string();
    for k in virtual_keyboards {
      section.push_str(&format!("  {}: {}\n", k.name, k.dev_path.to_string_lossy()));
    }
    section.push_str(
      "Virtual keyboards are not remapped, and are not included in the udev rule, unless you add them with \
       --dev-file, --include-virtual-by-pattern or --include-all-virtual.\n");
    sections.push(section);
  }

  if !survey.excluded.is_empty() {
    let mut section = "Excluded keyboard-like devices:\n".to_string();
    for d in &survey.excluded {
      section.push_str(&format!("  {}: {} ({})\n", d.name, d.dev_path.to_string_lossy(), d.reason));
    }
    section.push_str("To remap one of these anyway, use --dev-file.\n");
    sections.push(section);
  }

  sections.join("\n")
}

const VIRTUAL_SYSFS_PREFIX: &str = "/devices/virtual/input/";

struct ExtractedProcBusInputDevice {
  sysfs_path: String,
  name: String,
  is_keyboard: bool,
  is_own_device: bool,
  /// Why it is not a keyboard, if it is similar enough to one to be worth
  /// telling the user about.
  exclusion_reason: Option<&'static str>,
}

pub struct ExtractedKeyboard {
  pub dev_path: PathBuf,
  pub name: String,
  pub is_virtual: bool,
}

pub struct ExcludedKeyboardLikeDevice {
  pub dev_path: PathBuf,
  pub name: String,
  pub is_virtual: bool,
  pub reason: String,
}

pub struct ExtractedInputDevice {
  pub dev_path: PathBuf,
  pub name: String,
  pub is_keyboard: bool,
  pub is_virtual: bool,
  pub is_own_device: bool,
}

/// The input devices connected now. Leaves out totalmapper's own.
pub struct InputDeviceSurvey {
  pub keyboards: Vec<ExtractedKeyboard>,
  pub excluded: Vec<ExcludedKeyboardLikeDevice>,
  pub connected_names: HashSet<String>,
}

/// Whether the device was made by a program, through uinput.
fn is_virtual_device(sysfs_path: &str) -> bool {
  sysfs_path.starts_with(VIRTUAL_SYSFS_PREFIX)
}

pub fn is_totalmapper_device(name: &str, sysfs_path: &str) -> bool {
  is_virtual_device(sysfs_path) && name == OUTPUT_DEVICE_NAME
}

fn parse_mask_hex(hex: &str) -> Result<HashSet<i32>, ParseIntError> {
  let tokens = hex.rsplit(' ');
  
  let mut res = HashSet::new();
  
  let mut token_index = 0;
  for token in tokens {
    let num = u64::from_str_radix(token, 16)?;
    for i in 0u8 .. 63u8 {
      let mask = 1u64 << i;
      if (num & mask) != 0 {
        res.insert((i as i32) + token_index * 64);
      }
    }
    token_index += 1;
  }
  
  Ok(res)
}

fn is_security_key(name: &str) -> bool {
  // Hardware security keys (YubiKey, OnlyKey, Nitrokey, etc.) present
  // themselves as USB HID keyboards so they can type OTPs/passwords.
  // They are indistinguishable from real keyboards by capability, so we
  // exclude them by well-known product-name substrings.
  let lower = name.to_lowercase();

  // If the name says "keyboard", treat it as a keyboard regardless. This
  // protects an obscure keyboard branded with e.g. FIDO support from being
  // falsely excluded.
  if lower.contains("keyboard") {
    return false;
  }

  // Also require "key" (as in "security key") in the name; otherwise the
  // generic patterns below (fido, u2f, ...) are too easy to false-positive
  // against unrelated devices.
  if !lower.contains("key") {
    return false;
  }

  [
    "yubikey", "onlykey", "nitrokey", "solokey",
    "fido", "u2f", "webauthn",
    "titan security", "hyperfido", "feitian epass",
  ].iter().any(|p| lower.contains(p))
}

fn describe_ev_bits(ev_set: &HashSet<i32>) -> String {
  // /usr/include/linux/input-event-codes.h
  let names: &[(i32, &str)] = &[
    (0x00, "EV_SYN"), (0x01, "EV_KEY"), (0x02, "EV_REL"), (0x03, "EV_ABS"),
    (0x04, "EV_MSC"), (0x05, "EV_SW"),  (0x11, "EV_LED"), (0x12, "EV_SND"),
    (0x14, "EV_REP"), (0x15, "EV_FF"),  (0x16, "EV_PWR"), (0x17, "EV_FF_STATUS"),
  ];
  let present: Vec<&str> = names.iter().filter(|(b, _)| ev_set.contains(b)).map(|(_, n)| *n).collect();
  if present.is_empty() { "none".to_string() } else { present.join(" ") }
}

fn describe_signature_keys(key_set: &HashSet<i32>) -> String {
  let signature: &[(KeyCode, &str)] = &[
    (KeyCode::CAPSLOCK, "CAPSLOCK"),
    (KeyCode::NUMLOCK, "NUMLOCK"),
    (KeyCode::SCROLLLOCK, "SCROLLLOCK"),
    (KeyCode::F1, "F1"),
    (KeyCode::F12, "F12"),
    (KeyCode::LEFTCTRL, "LEFTCTRL"),
    (KeyCode::LEFTALT, "LEFTALT"),
    (KeyCode::LEFTMETA, "LEFTMETA"),
    (KeyCode::TAB, "TAB"),
  ];
  let present: Vec<&str> = signature.iter().filter(|(k, _)| key_set.contains(&(*k as i32))).map(|(_, n)| *n).collect();
  if present.is_empty() { "none".to_string() } else { present.join(" ") }
}

fn extract_proc_bus_input_devices(
  proc_bus_input_devices: &str,
  verbose: bool,
) -> Vec<ExtractedProcBusInputDevice> {
  let mut res = Vec::new();
  let lines = proc_bus_input_devices.split('\n');

  let mut working_sysfs_path: Option<String> = None;
  let mut working_name: Option<String> = None;
  let mut working_ev_mask: Option<String> = None;
  let mut working_id_line: Option<String> = None;

  for line in lines {
    if line.starts_with("I:") {
      working_sysfs_path = None;
      working_name = None;
      working_ev_mask = None;
      working_id_line = Some(line[2..].trim().to_string());
    }
    else if line.starts_with("S: Sysfs=") {
      working_sysfs_path = Some(line[9..].to_string());
    }
    else if line.starts_with("N: Name=\"") {
      let mut name = line[9..].trim_end().to_string();
      if name.ends_with('"') {
        name.pop();
      }
      working_name = Some(name);
    }
    else if line.starts_with("B: EV=") {
      working_ev_mask = Some(line[6..].to_string());
    }
    else if line.starts_with("B: KEY=") {
      let name = working_name.clone().unwrap_or_default();
      let Some(sysfs_path) = working_sysfs_path.clone() else {
        continue;
      };

      // Always exclude totalmapper's own uinput output devices so allowing
      // virtual keyboards can never cause a feedback loop.
      if is_totalmapper_device(&name, &sysfs_path) {
        if verbose {
          println!("Skipping {}'s own virtual output device ({})\n", OUTPUT_DEVICE_NAME, sysfs_path);
        }
        res.push(ExtractedProcBusInputDevice {
          sysfs_path,
          name,
          is_keyboard: false,
          is_own_device: true,
          exclusion_reason: None,
        });
        continue;
      }

      let mut num_keys = 0;
      for c in line[7..].chars() {
        num_keys += match c {
          '0' => 0, '1' => 1, '2' => 1, '3' => 2,
          '4' => 1, '5' => 2, '6' => 2, '7' => 3,
          '8' => 1, '9' => 2, 'a' => 2, 'b' => 3,
          'c' => 2, 'd' => 3, 'e' => 3, 'f' => 4,
          _ => 0
        }
      }

      let key_set = parse_mask_hex(&line[7..]).unwrap_or_default();
      let ev_set = working_ev_mask
        .as_deref()
        .and_then(|mask_hex| parse_mask_hex(mask_hex).ok())
        .unwrap_or_default();

      let num_normal_keys =
          (key_set.contains(&(KeyCode::A as i32)) as i32)
        + (key_set.contains(&(KeyCode::B as i32)) as i32)
        + (key_set.contains(&(KeyCode::C as i32)) as i32)
        + (key_set.contains(&(KeyCode::SPACE as i32)) as i32)
        + (key_set.contains(&(KeyCode::LEFTSHIFT as i32)) as i32)
        + (key_set.contains(&(KeyCode::RIGHTSHIFT as i32)) as i32)
        + (key_set.contains(&(KeyCode::BACKSPACE as i32)) as i32)
        + (key_set.contains(&(KeyCode::ENTER as i32)) as i32)
        + (key_set.contains(&(KeyCode::ESC as i32)) as i32)
        + (key_set.contains(&(KeyCode::PAUSE as i32)) as i32)
        ;

      let has_scroll_down = key_set.contains(&(KeyCode::SCROLLDOWN as i32));
      let lacks_leds = !ev_set.contains(&0x11);
      let has_mouse_in_name = name.contains("Mouse");
      let is_cros_ec = name == "cros_ec";

      let mousey = (has_scroll_down as i32) + (lacks_leds as i32) + (has_mouse_in_name as i32) >= 2;

      let has_keyboard_in_name = name.to_lowercase().contains("keyboard");
      let is_sec_key = is_security_key(&name);

      if verbose {
        println!("Testing if {} is keyboard-like", name);
        if let Some(id) = &working_id_line {
          println!("  I: {}", id);
        }
        println!("  EV mask: {} ({})", working_ev_mask.clone().unwrap_or_default(), describe_ev_bits(&ev_set));
        println!("  KEY mask total keys: {}, normal keys: {}", num_keys, num_normal_keys);
        println!("  Signature keys present: {}", describe_signature_keys(&key_set));
        println!("  has_keyboard_in_name={}, is_cros_ec={}, is_security_key={}", has_keyboard_in_name, is_cros_ec, is_sec_key);
        println!("  mousey={} (has_scroll_down={}, lacks_leds={}, has_mouse_in_name={})",
          mousey, has_scroll_down, lacks_leds, has_mouse_in_name);
      }

      // Heuristic for what is a keyboard
      let is_keyboard = num_keys >= 20 && num_normal_keys >= 3 && (has_keyboard_in_name || !mousey) && !is_cros_ec && !is_sec_key;

      let mut exclusion_reason = None;
      if !is_keyboard {
        // Reasons listed most-specific first so the message a user sees is the
        // most informative one if several checks would fail.
        let reason: Option<&'static str> =
          if is_sec_key { Some("name matches a known hardware security key") }
          else if is_cros_ec { Some("ChromeOS embedded controller") }
          else if mousey && !has_keyboard_in_name { Some("device profile looks more like a mouse than a keyboard") }
          else if num_normal_keys < 3 { Some("too few common typing keys") }
          else if num_keys < 20 { Some("too few total keys") }
          else { None };

        // "Keyboard-like" enough to be worth telling the user about. Pure
        // mice, touchpads, lid switches, etc. don't appear in the excluded
        // list; only things that could plausibly be confused for a keyboard.
        let is_keyboard_like = has_keyboard_in_name || is_sec_key || num_normal_keys >= 1;
        if is_keyboard_like {
          exclusion_reason = reason;
        }

        if verbose {
          if !(num_keys >= 20) { println!("It is not because it has too few keys") }
          if !(num_normal_keys >= 3) { println!("It is not because it has too few normal keys") }
          if !(!mousey) { println!("It is not because it looks like a mouse") }
          if !(!is_cros_ec) { println!("It is not because it's the ChromeOS embedded controller") }
          if !(!is_sec_key) { println!("It is not because the name looks like a hardware security key") }
        }
      }
      if verbose {
        println!("");
      }

      res.push(ExtractedProcBusInputDevice {
        sysfs_path,
        name,
        is_keyboard,
        is_own_device: false,
        exclusion_reason,
      });
    }
  }

  res
}

pub fn list_keyboards(verbose: bool) -> io::Result<Vec<ExtractedKeyboard>> {
  Ok(survey_input_devices(verbose)?.keyboards)
}

pub fn survey_input_devices(verbose: bool) -> io::Result<InputDeviceSurvey> {
  let mut res = InputDeviceSurvey { keyboards: Vec::new(), excluded: Vec::new(), connected_names: HashSet::new() };

  let proc_bus_input_devices = read_to_string("/proc/bus/input/devices")?;

  for dev in extract_proc_bus_input_devices(&proc_bus_input_devices, verbose) {
    if dev.is_own_device {
      continue;
    }
    res.connected_names.insert(dev.name.clone());

    if !dev.is_keyboard && dev.exclusion_reason.is_none() {
      continue;
    }
    let Some(dev_path) = dev_path_for_sysfs_name(&dev.sysfs_path)? else {
      continue;
    };
    let is_virtual = is_virtual_device(&dev.sysfs_path);
    if verbose {
      println!("{} is {} (is_keyboard={}, is_virtual={})", dev.name, dev_path.to_string_lossy(), dev.is_keyboard, is_virtual);
    }

    match dev.exclusion_reason {
      None => res.keyboards.push(ExtractedKeyboard { dev_path, name: dev.name, is_virtual }),
      Some(reason) => res.excluded.push(ExcludedKeyboardLikeDevice { dev_path, name: dev.name, is_virtual, reason: reason.to_string() })
    }
  }

  if verbose {
    println!();
  }

  Ok(res)
}

pub fn list_input_devices() -> io::Result<Vec<ExtractedInputDevice>> {
  let mut res = Vec::new();

  let proc_bus_input_devices = read_to_string("/proc/bus/input/devices")?;

  for dev in extract_proc_bus_input_devices(&proc_bus_input_devices, false) {
    if let Some(dev_path) = dev_path_for_sysfs_name(&dev.sysfs_path)? {
      res.push(ExtractedInputDevice {
        dev_path,
        is_virtual: is_virtual_device(&dev.sysfs_path),
        name: dev.name,
        is_keyboard: dev.is_keyboard,
        is_own_device: dev.is_own_device,
      });
    }
  }

  Ok(res)
}

fn dev_path_for_sysfs_name(sysfs_name: &str) -> io::Result<Option<PathBuf>> {
  let mut sysfs_path = "/sys".to_string();
  sysfs_path.push_str(sysfs_name);

  let entries = match Path::new(&sysfs_path).read_dir() {
    Ok(entries) => entries,
    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
    Err(e) => return Err(e),
  };

  for _entry in entries {
    let entry = _entry?;
    let path = entry.path();
    match path.file_name() {
      None => (),
      Some(_name) => {
        let name = _name.to_string_lossy();
        if name.starts_with("event") {
          let mut uevent_path = path.clone();
          uevent_path.push("uevent");
          let file = match File::open(uevent_path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
          };
          for _line in io::BufReader::new(file).lines() {
            let line = _line?;
            if line.starts_with("DEVNAME=") {
              let dev_name = line[8..].to_string();
              let mut dev_path = PathBuf::new();
              dev_path.push("/dev");
              dev_path.push(dev_name);
              return Ok(Some(dev_path));
            }
          }
        }
      }
    }
  }

  Ok(None)
}

#[cfg(test)]
mod tests {
  use crate::example_hardware;
  use super::*;

  /// The keyboards, and the keyboard-like devices that aren't.
  fn extract_keyboards(text: &str) -> (Vec<ExtractedProcBusInputDevice>, Vec<ExtractedProcBusInputDevice>) {
    let (keyboards, others): (Vec<_>, Vec<_>) = extract_proc_bus_input_devices(text, false).into_iter().partition(|d| d.is_keyboard);
    (keyboards, others.into_iter().filter(|d| d.exclusion_reason.is_some()).collect())
  }

  #[test]
  fn test_parse_mask() {
    let res = parse_mask_hex("120013").unwrap();
    
    for item in &res {
      println!(" * {:x}", item)
    }
    
    assert_eq!(res.len(), 5);
    assert!(res.contains(&0x00));
    assert!(res.contains(&0x01));
    assert!(res.contains(&0x04));
    assert!(res.contains(&0x11));
    assert!(res.contains(&0x14));
  }
  
  #[test]
  fn test_parse_mask_2() {
    let res = parse_mask_hex("1 1").unwrap();
    
    for item in &res {
      println!(" * {:x}", item)
    }
    
    assert_eq!(res.len(), 2);
    assert!(res.contains(&0));
    assert!(res.contains(&64));
  }
  
  // The udev rule in udev_utils.rs starts no service for a device whose key
  // mask ends in a zero word, so such a device must never count as a keyboard,
  // even with every other key present and a name in its favor.
  #[test]
  fn test_zero_last_key_word_is_never_a_keyboard() {
    let device = |last_word: &str| format!(
      "I: Bus=0003 Vendor=0001 Product=0001 Version=0001\n\
       N: Name=\"Some Keyboard\"\n\
       S: Sysfs=/devices/pci0000:00/input/input1\n\
       B: EV=120013\n\
       B: KEY={}{}\n", "ffffffffffffffff ".repeat(11), last_word);
    
    let is_keyboard = |text: &str| extract_proc_bus_input_devices(text, false)[0].is_keyboard;
    
    assert!(is_keyboard(&device("fffffffffffffffe")));
    assert!(!is_keyboard(&device("0")));
  }
  
  #[test]
  fn test_is_security_key_name_check() {
    // Real security keys
    assert!(is_security_key("Yubico YubiKey OTP+FIDO+CCID"));
    assert!(is_security_key("CRYPTOTRUST ONLYKEY"));
    assert!(is_security_key("Nitrokey Pro"));
    assert!(is_security_key("Titan Security Key"));
    // Hypothetical obscure keyboard branded with a security feature — must
    // NOT be flagged, because "keyboard" in the name overrides.
    assert!(!is_security_key("FIDO USB Keyboard"));
    assert!(!is_security_key("U2F Backed Keyboard"));
    // Even when "key" is also explicitly present, "keyboard" still wins.
    assert!(!is_security_key("FIDO Security Key Keyboard"));
    // Real keyboards
    assert!(!is_security_key("AT Translated Set 2 keyboard"));
    assert!(!is_security_key("Logitech K810"));
  }

  #[test]
  fn test_security_key_exclusion() {
    let text = example_hardware::SECURITY_KEYS_ONLY;
    let (keyboards, excluded) = extract_keyboards(text);
    assert!(keyboards.is_empty(),
      "Expected no keyboards, but found: {:?}",
      keyboards.iter().map(|k| &k.name).collect::<Vec<_>>());

    let excluded_names: Vec<&str> = excluded.iter().map(|d| d.name.as_str()).collect();
    assert!(excluded_names.contains(&"CRYPTOTRUST ONLYKEY"),
      "Expected ONLYKEY in excluded list, got: {:?}", excluded_names);
    assert!(excluded_names.contains(&"Yubico YubiKey OTP+FIDO+CCID"),
      "Expected YubiKey in excluded list, got: {:?}", excluded_names);
    for d in &excluded {
      assert!(d.exclusion_reason.unwrap().contains("security key"),
        "Expected security-key reason, got: {:?}", d.exclusion_reason);
    }
  }

  #[test]
  fn test_gaming_mouse_exclusion() {
    let text = example_hardware::GAMING_MOUSE_SETUP_1;

    let (keyoards, _excluded) = extract_keyboards(text);
    
    println!("Found:");
    for keyboard in &keyoards {
      println!(" * {}", keyboard.name);
    }
    println!("");
    
    let mut desired_name_set: HashSet<String> = HashSet::new();
    desired_name_set.insert("AT Translated Set 2 keyboard".to_string());
    
    let mut actual_name_set: HashSet<String> = HashSet::new();
    for keyboard in &keyoards {
      actual_name_set.insert(keyboard.name.clone());
    }
    
    for actual_name in &actual_name_set {
      if !desired_name_set.contains(actual_name) {
        panic!("Found spurious {}", actual_name);
      }
    }
    
    for desired_name in &desired_name_set {
      if !actual_name_set.contains(desired_name) {
        panic!("Failed to detect {}", desired_name);
      }
    }
  }

  #[test]
  fn test_virtual_keyboard_allowed_and_totalmapper_excluded() {
    let text = r#"I: Bus=0003 Vendor=0001 Product=0001 Version=0001
N: Name="totalmapper"
P: Phys=
S: Sysfs=/devices/virtual/input/input33
U: Uniq=
H: Handlers=sysrq kbd event27 rfkill
B: PROP=0
B: EV=13
B: KEY=3ffffffffffff ffffffffffffffff ffffffffffffffff ffffffffffffffff ffffffffffffffff ffffffffffffffff ffffffffffffffff ffffffffffffffff fffffffffffffffe
B: MSC=0

I: Bus=0006 Vendor=2d40 Product=0001 Version=0001
N: Name="PICO Connect Virtual Keyboard"
P: Phys=
S: Sysfs=/devices/virtual/input/input640
U: Uniq=
H: Handlers=sysrq kbd event31 rfkill
B: PROP=0
B: EV=3
B: KEY=1ffffffffffffff ffffffffffffffff ffffffffffffffff fffffffffffffffe

I: Bus=0006 Vendor=2d40 Product=0003 Version=0001
N: Name="PICO Connect Virtual Pointer"
P: Phys=
S: Sysfs=/devices/virtual/input/input641
U: Uniq=
H: Handlers=event256 js0 mouse3
B: PROP=0
B: EV=f
B: KEY=70000 0 0 0 0
B: REL=1943
B: ABS=3
"#;

    let devices = extract_proc_bus_input_devices(text, false);
    assert_eq!(devices.len(), 3);

    let own = devices.iter().find(|d| d.name == "totalmapper").unwrap();
    assert!(own.is_own_device);
    assert!(!own.is_keyboard);

    let vkbd = devices.iter().find(|d| d.name == "PICO Connect Virtual Keyboard").unwrap();
    assert!(!vkbd.is_own_device);
    assert!(vkbd.is_keyboard);

    let vptr = devices.iter().find(|d| d.name == "PICO Connect Virtual Pointer").unwrap();
    assert!(!vptr.is_own_device);
    assert!(!vptr.is_keyboard);

    let (keyboards, excluded) = extract_keyboards(text);
    let keyboard_names: Vec<&str> = keyboards.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(keyboard_names, vec!["PICO Connect Virtual Keyboard"]);
    assert!(excluded.is_empty(), "Expected no spurious excluded devices, got: {:?}",
      excluded.iter().map(|d| (&d.name, &d.exclusion_reason)).collect::<Vec<_>>());
  }

  #[test]
  fn test_is_totalmapper_device_requires_virtual_sysfs() {
    assert!(is_totalmapper_device("totalmapper", "/devices/virtual/input/input42"));
    assert!(!is_totalmapper_device("totalmapper", "/devices/pci0000:00/input/input42"));
    assert!(!is_totalmapper_device("PICO Connect Virtual Keyboard", "/devices/virtual/input/input42"));
  }

  #[test]
  fn test_virtual_keyboards_listed_separately() {
    let keyboard = |name: &str, path: &str, is_virtual| ExtractedKeyboard { name: name.to_string(), dev_path: path.into(), is_virtual };
    let survey = InputDeviceSurvey {
      keyboards: vec![keyboard("Virtual One", "/dev/input/event1", true), keyboard("Real One", "/dev/input/event2", false)],
      excluded: vec![],
      connected_names: HashSet::new()
    };
    let text = describe_survey(&survey);
    assert!(text.starts_with("Real One: /dev/input/event2\n\nVirtual keyboards (created by software):\n  Virtual One: /dev/input/event1\n"), "{}", text);
  }
}
