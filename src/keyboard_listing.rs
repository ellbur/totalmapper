
// vim: shiftwidth=2

use std::fs::{File, read_to_string};
use std::io::{self, BufRead};
use std::num::ParseIntError;
use std::path::{Path, PathBuf};
use std::collections::HashSet;
use crate::key_codes::KeyCode;

pub fn list_keyboards_to_stdout(verbose: bool) -> io::Result<()> {
  let (keyboards, excluded) = list_keyboards_and_excluded(verbose)?;

  let printed_any_keyboard = !keyboards.is_empty();
  for p in keyboards {
    println!("{}: {}", p.name, p.dev_path.to_string_lossy());
  }

  if !excluded.is_empty() {
    if printed_any_keyboard {
      println!();
    }
    println!("Excluded keyboard-like devices:");
    for d in excluded {
      println!("  {}: {}", d.name, d.reason);
    }
  }

  Ok(())
}

struct ExtractedProcBusKeyboard {
  sysfs_path: String,
  name: String
}

pub struct ExcludedKeyboardLikeDevice {
  pub name: String,
  pub reason: String,
}

struct ExtractedProcBusInputDevice {
  sysfs_path: String,
  name: String,
  is_keyboard: bool
}

pub struct ExtractedKeyboard {
  pub dev_path: PathBuf,
  pub name: String
}

pub struct ExtractedInputDevice {
  pub dev_path: PathBuf,
  pub name: String,
  pub is_keyboard: bool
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

fn extract_keyboards_from_proc_bus_input_devices(proc_bus_input_devices: &str, verbose: bool) -> (Vec<ExtractedProcBusKeyboard>, Vec<ExcludedKeyboardLikeDevice>) {
  let mut res = Vec::new();
  let mut excluded = Vec::new();
  let lines = proc_bus_input_devices.split('\n');

  let mut working_sysfs_path = Box::new(None);
  let mut working_name = Box::new(None);
  let mut working_ev_mask = Box::new(None);
  let mut working_id_line: Box<Option<String>> = Box::new(None);

  for line in lines {
    if line.starts_with("I:") {
      *working_sysfs_path = None;
      *working_name = None;
      *working_ev_mask = None;
      *working_id_line = Some(line[2..].trim().to_string());
    }
    else if line.starts_with("S: Sysfs=") {
      let new_sysfs_path = line[9..].to_string();
      *working_sysfs_path = Some(new_sysfs_path);
    }
    else if line.starts_with("N: Name=\"") {
      let mut name = line[9..].to_string();
      name = name.trim_end().to_string();
      if name.ends_with('"') {
        name = name[..name.len()-1].to_string();
      }
      *working_name = Some(name);
    }
    else if line.starts_with("B: EV=") {
      *working_ev_mask = Some(line[6..].to_string());
    }
    else if line.starts_with("B: KEY=") {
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
      
      let key_set = parse_mask_hex(&line[7..]).unwrap_or(HashSet::new());
      
      let ev_set = match &*working_ev_mask {
        None => HashSet::new(),
        Some(mask_hex) => {
          parse_mask_hex(mask_hex.as_str()).unwrap_or(HashSet::new())
        }
      };
      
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
      
      let name = match &*working_name {
        None => "".to_string(),
        Some(name) => name.clone()
      };
      
      let has_scroll_down = key_set.contains(&(KeyCode::SCROLLDOWN as i32));
      let lacks_leds = !ev_set.contains(&0x11);
      let has_mouse_in_name = name.contains("Mouse");
      let is_cros_ec = name == "cros_ec";
      
      let mousey = (has_scroll_down as i32) + (lacks_leds as i32) + (has_mouse_in_name as i32) >= 2;
      
      let has_keyboard_in_name = name.to_lowercase().contains("keyboard");
      let is_sec_key = is_security_key(&name);

      if verbose {
        println!("Testing if {} is keyboard-like", name);
        if let Some(id) = &*working_id_line {
          println!("  I: {}", id);
        }
        println!("  EV mask: {} ({})", working_ev_mask.as_ref().clone().unwrap_or_default(), describe_ev_bits(&ev_set));
        println!("  KEY mask total keys: {}, normal keys: {}", num_keys, num_normal_keys);
        println!("  Signature keys present: {}", describe_signature_keys(&key_set));
        println!("  has_keyboard_in_name={}, is_cros_ec={}, is_security_key={}", has_keyboard_in_name, is_cros_ec, is_sec_key);
        println!("  mousey={} (has_scroll_down={}, lacks_leds={}, has_mouse_in_name={})",
          mousey, has_scroll_down, lacks_leds, has_mouse_in_name);
      }

      // Heuristic for what is a keyboard
      let is_keyboard = num_keys >= 20 && num_normal_keys >= 3 && (has_keyboard_in_name || !mousey) && !is_cros_ec && !is_sec_key;

      if is_keyboard {
        if let Some(p) = &*working_sysfs_path {
          res.push(ExtractedProcBusKeyboard {
            sysfs_path: p.to_string(),
            name: name.clone(),
          });
        }
      }
      else {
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
          if let Some(reason) = reason {
            excluded.push(ExcludedKeyboardLikeDevice {
              name: name.clone(),
              reason: reason.to_string(),
            });
          }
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
    }
  }

  (res, excluded)
}

fn extract_input_devices_from_proc_bus_input_devices(proc_bus_input_devices: &str) -> Vec<ExtractedProcBusInputDevice> {
  let mut res = Vec::new();
  let lines = proc_bus_input_devices.split('\n');
  
  let mut working_sysfs_path = Box::new(None);
  let mut working_name = Box::new(None);
  let mut working_ev_mask = Box::new(None);
  
  for line in lines {
    if line.starts_with("I:") {
      *working_sysfs_path = None;
      *working_name = None;
      *working_ev_mask = None;
    }
    else if line.starts_with("S: Sysfs=") {
      let new_sysfs_path = line[9..].to_string();
      *working_sysfs_path = Some(new_sysfs_path);
    }
    else if line.starts_with("N: Name=\"") {
      let mut name = line[9..].to_string();
      name = name.trim_end().to_string();
      if name.ends_with('"') {
        name = name[..name.len()-1].to_string();
      }
      *working_name = Some(name);
    }
    else if line.starts_with("B: EV=") {
      *working_ev_mask = Some(line[6..].to_string());
    }
    else if line.starts_with("B: KEY=") {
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
      
      let key_set = parse_mask_hex(&line[7..]).unwrap_or(HashSet::new());
      
      let ev_set = match &*working_ev_mask {
        None => HashSet::new(),
        Some(mask_hex) => {
          parse_mask_hex(mask_hex.as_str()).unwrap_or(HashSet::new())
        }
      };
      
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
      
      let name = match &*working_name {
        None => "".to_string(),
        Some(name) => name.clone()
      };
      
      let has_scroll_down = key_set.contains(&(KeyCode::SCROLLDOWN as i32));
      let lacks_leds = !ev_set.contains(&0x11);
      let has_mouse_in_name = name.contains("Mouse");
      let is_cros_ec = name == "cros_ec";
      
      let mousey = (has_scroll_down as i32) + (lacks_leds as i32) + (has_mouse_in_name as i32) >= 2;
      
      let has_keyboard_in_name = name.to_lowercase().contains("keyboard");
      
      let is_keyboard = num_keys >= 20 && num_normal_keys >= 3 && (has_keyboard_in_name || !mousey) && !is_cros_ec && !is_security_key(&name);
      
      match &*working_sysfs_path {
        None => (),
        Some(p) => {
          res.push(ExtractedProcBusInputDevice {
            sysfs_path: p.to_string(),
            name,
            is_keyboard
          });
        }
      }
    }
  }
  
  res
}

pub fn list_keyboards(verbose: bool) -> io::Result<Vec<ExtractedKeyboard>> {
  Ok(list_keyboards_and_excluded(verbose)?.0)
}

pub fn list_keyboards_and_excluded(verbose: bool) -> io::Result<(Vec<ExtractedKeyboard>, Vec<ExcludedKeyboardLikeDevice>)> {
  let mut res = Vec::new();

  let proc_bus_input_devices = read_to_string("/proc/bus/input/devices")?;
  let (extracted, excluded) = extract_keyboards_from_proc_bus_input_devices(&proc_bus_input_devices, verbose);

  if verbose {
    println!("Found from /proc/bus/input/devices:");
    for dev in &extracted {
      println!(" * {} {}", dev.name, dev.sysfs_path);
    }
    println!("");
  }

  for dev in extracted {
    if verbose {
      println!("Inspecting {}", dev.name);
    }
    
    let p = dev.sysfs_path;
    if !p.starts_with("/devices/virtual/input/") {
      match dev_path_for_sysfs_name(&p)? {
        None => (),
        Some(dev_path) => {
          res.push(ExtractedKeyboard {
            dev_path,
            name: dev.name
          });
        }
      }
    }
    else {
      if verbose {
        println!("It's a virtual keyboard ({}), skipping.", p);
      }
    }
    
    if verbose {
      println!("");
    }
  }

  Ok((res, excluded))
}

pub fn list_input_devices() -> io::Result<Vec<ExtractedInputDevice>> {
  let mut res = Vec::new();
  
  let proc_bus_input_devices = read_to_string("/proc/bus/input/devices")?;
  let extracted = extract_input_devices_from_proc_bus_input_devices(&proc_bus_input_devices);
  
  for dev in extracted {
    let p = dev.sysfs_path;
    if !p.starts_with("/devices/virtual/input/") {
      match dev_path_for_sysfs_name(&p)? {
        None => (),
        Some(dev_path) => {
          res.push(ExtractedInputDevice {
            dev_path,
            name: dev.name,
            is_keyboard: dev.is_keyboard
          });
        }
      }
    }
  }
  
  Ok(res)
}

fn dev_path_for_sysfs_name(sysfs_name: &String) -> io::Result<Option<PathBuf>> {
  let mut sysfs_path = "/sys".to_string();
  sysfs_path.push_str(sysfs_name);

  for _entry in Path::new(&sysfs_path).read_dir()? {
    let entry = _entry?;
    let path = entry.path();
    match path.file_name() {
      None => (),
      Some(_name) => {
        let name = _name.to_string_lossy();
        if name.starts_with("event") {
          let mut uevent_path = path.clone();
          uevent_path.push("uevent");
          for _line in io::BufReader::new(File::open(uevent_path)?).lines() {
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
    
    let is_keyboard = |text: &str| {
      let listed = !extract_keyboards_from_proc_bus_input_devices(text, false).0.is_empty();
      assert_eq!(extract_input_devices_from_proc_bus_input_devices(text)[0].is_keyboard, listed);
      listed
    };
    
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
    let (keyboards, excluded) = extract_keyboards_from_proc_bus_input_devices(text, false);
    assert!(keyboards.is_empty(),
      "Expected no keyboards, but found: {:?}",
      keyboards.iter().map(|k| &k.name).collect::<Vec<_>>());

    let excluded_names: Vec<&str> = excluded.iter().map(|d| d.name.as_str()).collect();
    assert!(excluded_names.contains(&"CRYPTOTRUST ONLYKEY"),
      "Expected ONLYKEY in excluded list, got: {:?}", excluded_names);
    assert!(excluded_names.contains(&"Yubico YubiKey OTP+FIDO+CCID"),
      "Expected YubiKey in excluded list, got: {:?}", excluded_names);
    for d in &excluded {
      assert!(d.reason.contains("security key"),
        "Expected security-key reason, got: {:?}", d.reason);
    }
  }

  #[test]
  fn test_gaming_mouse_exclusion() {
    let text = example_hardware::GAMING_MOUSE_SETUP_1;

    let (keyoards, _excluded) = extract_keyboards_from_proc_bus_input_devices(text, false);
    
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
}

