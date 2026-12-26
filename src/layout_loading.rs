
// vim: shiftwidth=2

use serde_json::Value;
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
  /// The JSON text the layout was loaded from, exactly as written, plus any
  /// customizations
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

/// Mappings to append to a layout.
#[derive(Debug, PartialEq, Eq)]
pub enum Customization<'a> {
  /// JSON text
  Inline(&'a str),
  /// The path of a JSON file
  File(&'a str)
}

/// Appends the customizations to the layout, with the same result as if they
/// had been written at the end of its `mappings`.
pub fn customize_layout(layout: LoadedLayout, customizations: &[Customization]) -> Result<LoadedLayout, String> {
  let mut mappings = vec![];
  for customization in customizations {
    mappings.extend(match customization {
      Customization::Inline(json) => parse_customization(json, "--customize")?,
      Customization::File(path) => {
        let text = convert_io_error(format!("reading {}", path).as_str(), std::fs::read_to_string(path))?;
        parse_customization(&text, path)?
      }
    });
  }
  
  if mappings.is_empty() {
    return Ok(layout);
  }
  load_layout_from_text(append_mappings(&layout.source, &mappings), "customized layout")
}

/// Accepts a mapping, a list of mappings, or a whole layout.
fn parse_customization(text: &str, name: &str) -> Result<Vec<Value>, String> {
  match convert_json_error(format!("parsing {}", name).as_str(), serde_json::from_str(text))? {
    Value::Array(mappings) => Ok(mappings),
    Value::Object(mut fields) => match fields.remove("mappings") {
      None => Ok(vec![Value::Object(fields)]),
      Some(Value::Array(mappings)) if fields.is_empty() => Ok(mappings),
      Some(_) => Err(format!("Error in {}: a layout must have a single field \"mappings\", which must be an array", name))
    },
    _ => Err(format!("Error in {}: must be a mapping, a list of mappings, or a layout", name))
  }
}

/// Edits the text rather than the parsed JSON so that the original layout
/// stays as it was written. `source` must be a valid layout.
fn append_mappings(source: &str, mappings: &[Value]) -> String {
  // `mappings` is the only field, so the last bracket is the one that ends it
  let (before, after) = source.split_at(source.rfind(']').unwrap());
  let before = before.trim_end();
  let separator = if before.ends_with('[') { "" } else { "," };
  let lines: Vec<String> = mappings.iter().map(|m| format!("    {}", m)).collect();
  format!("{}{}\n{}\n  {}", before, separator, lines.join(",\n"), after)
}

#[cfg(test)]
mod tests {
  use super::{append_mappings, customize_layout, load_default_layout, load_layout_from_text, parse_customization, Customization, LoadedLayout};
  use crate::events::Event::{self, Pressed as P, Released as R};
  use crate::key_codes::KeyCode::*;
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
  
  fn customize(default_layout: &str, customizations: &[&str]) -> Result<LoadedLayout, String> {
    let customizations: Vec<Customization> = customizations.iter().map(|c| Customization::Inline(c)).collect();
    customize_layout(load_default_layout(default_layout).unwrap(), &customizations)
  }
  
  fn run(layout: &LoadedLayout, input: &[Event]) -> Vec<Event> {
    let mut mapper = crate::key_transforms::Mapper::for_layout(&layout.layout);
    input.iter().flat_map(|ev| mapper.step(ev.clone()).events).collect()
  }
  
  #[test]
  fn customizations_add_to_and_override_the_layout() {
    let layout = customize("caps-for-movement", &[
      r#"{ "from": ["CAPSLOCK", "Q"], "to": "ESC" }"#,
      r#"[{ "from": ["CAPSLOCK", "J"], "to": "DOWN" }, { "from": ["CAPSLOCK", "K"], "to": "UP" }]"#,
      r#"{ "mappings": [{ "from": ["CAPSLOCK", "K"], "to": "TAB" }] }"#
    ]).unwrap();
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(Q), R(Q)]), vec![P(ESC), R(ESC)]);
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(J), R(J)]), vec![P(DOWN), R(DOWN)]);
    // The later customization wins
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(K), R(K)]), vec![P(TAB), R(TAB)]);
    // The rest of the layout is unchanged
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(L), R(L)]), vec![P(RIGHT), R(RIGHT)]);
  }
  
  #[test]
  fn customizations_can_use_and_extend_aliases() {
    let layout = customize("super-dvorak", &[
      r#"{ "from": ["@movement", "B"], "to": "ESC" }"#,
      r#"{ "from": "LEFTALT", "to": "@movement" }"#
    ]).unwrap();
    assert_eq!(run(&layout, &[P(TAB), P(B), R(B)]), vec![P(ESC), R(ESC)]);
    assert!(run(&layout, &[P(LEFTALT), P(J)]).contains(&P(LEFT)));
  }
  
  #[test]
  fn documented_consequences_of_appending() {
    // A plain key takes over that key's combinations, unless they are repeated
    let plain = r#"{ "from": "J", "to": "X" }"#;
    let layout = customize("caps-for-movement", &[plain]).unwrap();
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(J), R(J)]), vec![P(X), R(X)]);
    let layout = customize("caps-for-movement", &[plain, r#"{ "from": ["CAPSLOCK", "J"], "to": "LEFT" }"#]).unwrap();
    assert_eq!(run(&layout, &[P(CAPSLOCK), P(J), R(J)]), vec![P(LEFT), R(LEFT)]);
    
    // The layout's repeat-only mappings still apply, unless they are undone.
    // A special repeat releases the key right away.
    let layout = customize("super-dvorak", &[plain]).unwrap();
    assert_eq!(run(&layout, &[P(J)]), vec![P(X), R(X)]);
    let layout = customize("super-dvorak", &[plain, r#"{ "from": "J", "repeat": "Normal" }"#]).unwrap();
    assert_eq!(run(&layout, &[P(J)]), vec![P(X)]);
  }
  
  #[test]
  fn every_default_layout_can_be_customized() {
    for name in crate::default_fancy_layouts::DEFAULT_LAYOUTS.keys() {
      let before = load_default_layout(name).unwrap();
      let after = customize(name, &[r#"{ "from": "F1", "to": "F2" }"#]).unwrap();
      assert_eq!(after.fancy_layout.mappings.len(), before.fancy_layout.mappings.len() + 1);
      // What the systemd service loads
      let reloaded = load_layout_from_text(after.source.clone(), name).unwrap();
      assert_eq!(reloaded.layout.mappings, after.layout.mappings);
    }
  }
  
  #[test]
  fn customized_source_keeps_the_original_text() {
    let new = parse_customization(r#"{"from": "A", "to": "B"}"#, "test").unwrap();
    assert_eq!(append_mappings("{\n  \"mappings\": [\n    { \"from\": \"C\", \"to\": [] }\n  ]\n}", &new),
      "{\n  \"mappings\": [\n    { \"from\": \"C\", \"to\": [] },\n    {\"from\":\"A\",\"to\":\"B\"}\n  ]\n}");
    assert_eq!(append_mappings(r#"{"mappings":[]}"#, &new),
      "{\"mappings\":[\n    {\"from\":\"A\",\"to\":\"B\"}\n  ]}");
  }
  
  #[test]
  fn bad_customizations_are_errors() {
    let error = |json| customize("caps-for-movement", &[json]).err().unwrap();
    assert!(error("{").contains("parsing --customize"));
    assert!(error("3").contains("must be a mapping"));
    assert!(error(r#"{ "mappings": 3 }"#).contains("must be an array"));
    assert!(error(r#"{ "from": "NOPE", "to": "A" }"#).contains("NOPE"));
    assert!(error(r#"{ "from": ["@nope", "A"], "to": "A" }"#).contains("alias"));
  }
}
