
// vim: shiftwidth=2

use crate::keys::Layout;

fn convert_io_error<T>(whats_happening: &str, res: Result<T, std::io::Error>) -> Result<T, String> {
  match res {
    Ok(t) => Ok(t),
    Err(e) => Err(format!("Error {}: {}", whats_happening, e))
  }
}

fn convert_json_error<T>(whats_happening: &str, res: Result<T, serde_json::Error>) -> Result<T, String> {
  match res {
    Ok(t) => Ok(t),
    Err(e) => Err(format!("Error {}: {}", whats_happening, e))
  }
}

pub struct LoadedLayout {
  /// The JSON text the layout was loaded from, exactly as written
  pub source: String,
  /// The layout before conversion, with aliases and rows as written
  pub fancy_layout: crate::fancy_keys::Layout,
  pub layout: Layout
}

pub fn load_layout_from_file(path: &str) -> Result<LoadedLayout, String> {
  let source = convert_io_error(format!("reading {}", path).as_str(), std::fs::read_to_string(path))?;
  load_layout_from_text(source, path)
}

pub fn load_default_layout(name: &str) -> Result<LoadedLayout, String> {
  match crate::default_fancy_layouts::DEFAULT_LAYOUTS.get(name) {
    None => Err(format!("Error: no builtin layout named {}", name)),
    Some(source) => load_layout_from_text(source.to_string(), name)
  }
}

fn load_layout_from_text(source: String, name: &str) -> Result<LoadedLayout, String> {
  let json = convert_json_error(format!("parsing {}", name).as_str(), serde_json::from_str(&source))?;
  let fancy_layout = crate::layout_parsing_formatting::parse_layout_from_json(&json)?;
  let layout = crate::fancy_layout_interpreting::convert(&fancy_layout)?;
  Ok(LoadedLayout { source, fancy_layout, layout })
}

#[cfg(test)]
mod tests {
  use crate::keys::Layout;
  
  #[test]
  fn load_test_1() {
    let _layout: Layout = serde_json::from_str(r#"
      {
        "mappings": [
          { "from": [ "CAPSLOCK" ], "to": [] },
          { "from": [ "CAPSLOCK", "Q" ], "to": [ "ESC" ] }
        ],
        "no_repeat_keys": []
      }
    "#).unwrap();
  }
  
  #[test]
  fn load_test_2() {
    let _layout: Layout = serde_json::from_str(r#"
      {
        "mappings": [
          { "from": [ "CAPSLOCK" ], "to": [] },
          { "from": [ "CAPSLOCK", "Q" ], "to": [ "ESC" ] }
        ]
      }
    "#).unwrap();
  }
  
  #[test]
  fn load_test_3() {
    let _layout: Layout = serde_json::from_str(r#"
      {
        "mappings": [
          { "from": [ "CAPSLOCK" ], "to": [] },
          { "from": [ "CAPSLOCK", "Q" ], "to": [ "ESC" ] }
        ]
      }
    "#).unwrap();
  }
  
  #[test]
  fn load_test_4() {
    let _layout: Layout = serde_json::from_str(r#"
      {
        "mappings": [
          { "from": [ "SEMICOLON" ], "to": [ "S" ], "repeat": { "Special": { "keys": ["F21"], "delay_ms": 180, "interval_ms": 30 } } }
        ]
      }
    "#).unwrap();
  }
}

