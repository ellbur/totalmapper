// vim: shiftwidth=2

use wildmatch::WildMatch;

/// Which of the keyboards that totalmapper finds by itself it should remap.
/// Does not apply to devices the user names with --dev-file.
#[derive(Clone, Debug, Default)]
pub struct KeyboardSelection {
  pub excludes: Vec<String>,
  pub include_all_virtual: bool,
  pub include_virtual_patterns: Vec<String>
}

impl KeyboardSelection {
  pub fn is_excluded(&self, name: &str) -> bool {
    matches_any(&self.excludes, name)
  }
  
  pub fn includes_virtual(&self, name: &str) -> bool {
    self.include_all_virtual || matches_any(&self.include_virtual_patterns, name)
  }
  
  /// Whether any virtual keyboard could be selected.
  pub fn may_include_virtual(&self) -> bool {
    self.include_all_virtual || !self.include_virtual_patterns.is_empty()
  }
  
  /// Why not to remap this keyboard, or None if it should be remapped.
  pub fn reason_to_skip(&self, name: &str, is_virtual: bool) -> Option<&'static str> {
    if self.is_excluded(name) { Some("excluded by a pattern") }
    else if is_virtual && !self.includes_virtual(name) { Some("virtual keyboard, not included") }
    else { None }
  }
}

fn matches_any(patterns: &[String], name: &str) -> bool {
  patterns.iter().any(|p| WildMatch::new(p).matches(name))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn virtual_keyboards_are_opt_in() {
    let selected = |s: &KeyboardSelection, name, is_virtual| s.reason_to_skip(name, is_virtual).is_none();
    
    let default = KeyboardSelection::default();
    assert!(selected(&default, "Real Keyboard", false));
    assert!(!selected(&default, "PICO Connect Virtual Keyboard", true));
    
    let by_pattern = KeyboardSelection { include_virtual_patterns: vec!["PICO*".to_string()], ..Default::default() };
    assert!(selected(&by_pattern, "Real Keyboard", false));
    assert!(selected(&by_pattern, "PICO Connect Virtual Keyboard", true));
    assert!(!selected(&by_pattern, "dotool keyboard", true));
    
    let all_but_one = KeyboardSelection {
      include_all_virtual: true, excludes: vec!["dotool*".to_string()], ..Default::default()
    };
    assert!(selected(&all_but_one, "PICO Connect Virtual Keyboard", true));
    assert!(!selected(&all_but_one, "dotool keyboard", true));
  }
}
