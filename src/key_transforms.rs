
// vim: shiftwidth=2

use crate::keys::{Layout, Mapping, KeyCode, Pressed, Released, Event, Repeat};

use std::rc::Rc;

fn final_key(trigger: &[KeyCode]) -> KeyCode {
  return trigger[trigger.len() - 1];
}

fn is_supported(trigger: &[KeyCode], pressed_keys: &[KeyCode], absorbed_keys: &[KeyCode], new_key: &KeyCode) -> bool {
  for k in trigger {
    if !((pressed_keys.contains(&k) && !absorbed_keys.contains(&k)) || k == new_key) {
      return false;
    }
  }
  return true;
}

// A mapping's `requires_fresh` keys are fresh if every key pressed since
// they went down belongs to the mapping's own `from`.
fn is_fresh(pressed_since: &Vec<(KeyCode, Vec<KeyCode>)>, m: &Mapping) -> bool {
  m.requires_fresh.iter().all(|fresh_key| {
    match pressed_since.iter().find(|(k, _)| k == fresh_key) {
      Some((_, since)) => since.iter().all(|k| m.from.contains(k)),
      None => true
    }
  })
}

fn fails_when_released(trigger: &Vec<KeyCode>, key: &KeyCode) -> bool {
  for k in trigger {
    if k == key {
      return true;
    }
  }
  return false;
}

#[derive(Debug)]
struct State {
  input_pressed_keys: Vec<KeyCode>,
  // Shared with the layout, so activating a mapping does not copy it.
  active_mappings: Vec<Rc<Mapping>>,
  pass_through_keys: Vec<KeyCode>,
  mapped_output_keys: Vec<KeyCode>,
  mapped_absorbed_keys: Vec<KeyCode>,
  // Keys that, if pressed next, still see `mapped_absorbed_keys` as held:
  // the key that triggered the absorbing mapping (so it can be typed
  // repeatedly) plus that mapping's `absorbing_except_next`.
  absorption_exempt_keys: Vec<KeyCode>,
  // For each held input key, the keys pressed after it while it was held.
  // Used for `requires_fresh`.
  pressed_since: Vec<(KeyCode, Vec<KeyCode>)>,
  repeating_trigger: Option<KeyCode>
}

impl State {
  fn init() -> State {
    return State {
      input_pressed_keys: Vec::new(),
      active_mappings: Vec::new(),
      pass_through_keys: Vec::new(),
      mapped_output_keys: Vec::new(),
      mapped_absorbed_keys: Vec::new(),
      absorption_exempt_keys: Vec::new(),
      pressed_since: Vec::new(),
      repeating_trigger: None,
    };
  }
}

struct Candidate {
  mapping: Rc<Mapping>,
  // Indices, within the same group, of the more specific mappings: those
  // whose `from` contains all of this one's keys and at least one more.
  more_specific: Vec<usize>
}

// Mappings grouped by the final key of their `from`, indexed by key code,
// so finding the candidates for a pressed key is a single array lookup.
struct HashedLayout {
  mappings: Vec<Vec<Candidate>>
}

impl HashedLayout {
  fn get(&self, k: &KeyCode) -> Option<&Vec<Candidate>> {
    match self.mappings.get(*k as usize) {
      Some(ms) if !ms.is_empty() => Some(ms),
      _ => None
    }
  }
}

// Duplicate keys in a `from` are not allowed, so comparing lengths is enough
// to tell a strict superset from an equal set.
fn is_more_specific(a: &Mapping, b: &Mapping) -> bool {
  a.from.len() > b.from.len() && b.from.iter().all(|k| a.from.contains(k))
}

// Of the mappings that match, picks one that no other matching mapping is
// more specific than. If there are several, the last one in the layout wins.
fn find_mapping<'a>(candidates: &'a [Candidate], matches: impl Fn(&Mapping) -> bool) -> Option<&'a Rc<Mapping>> {
  candidates.iter().rev().find(|c| {
    matches(&c.mapping) && !c.more_specific.iter().any(|i| matches(&candidates[*i].mapping))
  }).map(|c| &c.mapping)
}

fn make_hashed_layout(layout: &Layout) -> HashedLayout {
  let mut mappings: Vec<Vec<Candidate>> = Vec::new();

  for mapping in &layout.mappings {
    for i in 0 .. mapping.from.len() {
      for j in i+1 .. mapping.from.len() {
        if mapping.from[i] == mapping.from[j] {
          panic!("Duplicate key in from");
        }
      }
    }
    
    for to in mapping.to_before.iter().chain(Some(&mapping.to)) {
      for i in 0 .. to.len() {
        for j in i+1 .. to.len() {
          if to[i] == to[j] {
            panic!("Duplicate key in to");
          }
        }
      }
    }
  }
  
  for mapping in &layout.mappings {
    let last = final_key(&mapping.from) as usize;
    
    if mappings.len() <= last {
      mappings.resize_with(last + 1, Vec::new);
    }
    mappings[last].push(Candidate { mapping: Rc::new(mapping.clone()), more_specific: vec![] });
  }
  
  for group in &mut mappings {
    for i in 0 .. group.len() {
      group[i].more_specific = (0 .. group.len())
        .filter(|j| is_more_specific(&group[*j].mapping, &group[i].mapping))
        .collect();
    }
  }
  
  HashedLayout { mappings }
}

pub struct Mapper {
  layout: HashedLayout,
  state: State
}

#[derive(Debug, Eq, PartialEq)]
pub enum ResultingRepeat {
  Disabled,
  NoChange,
  Repeating {
    keys: Vec<KeyCode>,
    delay_ms: i32,
    interval_ms: i32
  },
}

#[derive(Debug, Eq, PartialEq)]
pub struct StepResult {
  pub events: Vec<Event>,
  pub repeat: ResultingRepeat
}

impl StepResult {
  fn empty() -> StepResult {
    StepResult {
      events: vec![],
      repeat: ResultingRepeat::Disabled
    }
  }
  
  fn append(&mut self, mut other: StepResult) {
    self.repeat = other.repeat;
    self.events.append(&mut other.events);
  }
}

impl Mapper {
  pub fn for_layout(layout: &Layout) -> Mapper {
    Mapper {
      layout: make_hashed_layout(layout),
      state: State::init()
    }
  }
  
  pub fn step(self: &mut Mapper, input: Event) -> StepResult {
    let state = &mut self.state;

    match input {
      Pressed(k) => {
        if !state.input_pressed_keys.contains(&k) {
          newly_press(self, k)
        }
        else {
          StepResult {
            events: vec![],
            repeat: ResultingRepeat::NoChange
          }
        }
      },
      Released(k) => {
        if state.input_pressed_keys.contains(&k) {
          newly_release(self, k)
        }
        else {
          StepResult {
            events: vec![],
            repeat: ResultingRepeat::NoChange
          }
        }
      }
    }
  }
  
  pub fn release_all(self: &mut Mapper) -> Vec<Event> {
    let to_release = self.state.input_pressed_keys.clone();
    
    let mut events: Vec<Event> = Vec::new();
    
    for k in to_release {
      let mut chunk = self.step(Released(k));
      events.append(&mut chunk.events);
    }
    
    events
  }
}

fn is_action_key(k: &KeyCode) -> bool {
  use KeyCode::{LEFTSHIFT, RIGHTSHIFT, LEFTMETA, RIGHTMETA, LEFTCTRL, RIGHTCTRL, LEFTALT, RIGHTALT};
  
  match k {
    LEFTSHIFT => false,
    RIGHTSHIFT => false,
    LEFTMETA => false,
    RIGHTMETA => false,
    LEFTCTRL => false,
    RIGHTCTRL => false,
    LEFTALT => false,
    RIGHTALT => false,
    _ => true
  }
}

fn is_action_mapping(m: &Mapping) -> bool {
  if m.to.len() == 0 {
    false
  }
  else {
    let last_key = &m.to[m.to.len() - 1];
    is_action_key(last_key)
  }
}

fn is_any_modifier(keys: &Vec<KeyCode>) -> bool {
  keys.iter().any(|k| !is_action_key(k))
}

fn is_absorption_exempt(state: &State, k: &KeyCode) -> bool {
  state.absorption_exempt_keys.contains(k)
}

// Called when an action key is pressed that is exempt from absorption, and
// whose own mapping (if any) does not absorb anything. The absorbed keys
// become ordinary held keys again: each action decides what absorption
// follows it, and this one asked for none.
fn forget_absorption(state: &mut State) {
  state.mapped_absorbed_keys.clear();
  state.absorption_exempt_keys.clear();
}

fn release_action_mappings(state: &mut State) -> Vec<Event> {
  let mut events = Vec::new();
  
  let mut keys_to_release: Vec<KeyCode> = Vec::new();
  for exsting_mapping in &state.active_mappings {
    if is_action_mapping(exsting_mapping) {
      if exsting_mapping.to.len() > 1 && is_any_modifier(&exsting_mapping.to) {
        for mod_key in exsting_mapping.to.iter().rev() {
          if state.mapped_output_keys.contains(mod_key) {
            keys_to_release.push(*mod_key);
          }
        }
      }
    }
  }
  
  for k in &keys_to_release {
    events.push(Released(*k));
  }
  state.mapped_output_keys.retain(|&k| {
    !keys_to_release.contains(&k)
  });
  state.pass_through_keys.retain(|&k| {
    !keys_to_release.contains(&k)
  });
  
  events
}

// Presses and releases one combination of keys. Modifiers that are already
// held stay held; any other key that is already held is pressed anew.
fn tap(state: &mut State, combination: &[KeyCode]) -> Vec<Event> {
  let mut events = Vec::new();
  let mut to_release = Vec::new();
  
  for k in combination {
    if state.mapped_output_keys.contains(k) || state.pass_through_keys.contains(k) {
      if !is_action_key(k) {
        continue;
      }
      events.push(Released(*k));
      state.mapped_output_keys.retain(|k2| k2 != k);
      state.pass_through_keys.retain(|k2| k2 != k);
    }
    events.push(Pressed(*k));
    to_release.push(*k);
  }
  
  events.extend(to_release.iter().rev().map(|k| Released(*k)));
  events
}

fn add_new_mapping(state: &mut State, new_key: &KeyCode, m: &Rc<Mapping>) -> StepResult {
  let mut events: Vec<Event> = Vec::new();
  
  let pass_through_keys = &mut state.pass_through_keys;
  let mapped_output_keys = &mut state.mapped_output_keys;
  
  pass_through_keys.retain(|&old_key| {
    if m.from.contains(&old_key) || m.to.contains(&old_key) {
      // In a sequence, the keys of `from` must not affect the steps that
      // don't mention them, so even if they are in `to`, start without them.
      if !m.to.contains(&old_key) || (!m.to_before.is_empty() && m.from.contains(&old_key)) {
        events.push(Released(old_key));
        false
      }
      else {
        mapped_output_keys.push(old_key);
        false
      }
    }
    else {
      true
    }
  });
  
  if is_action_mapping(m) {
    events.append(&mut release_action_mappings(state));
    if !is_absorption_exempt(state, new_key) {
      events.append(&mut release_absorbed_keys(state));
    }
    else if m.absorbing.is_empty() {
      forget_absorption(state);
    }
  }
  
  for combination in &m.to_before {
    events.append(&mut tap(state, combination));
  }
  
  for new_key in &m.to {
    if is_action_key(new_key) {
      if state.mapped_output_keys.contains(new_key) {
        events.push(Released(*new_key));
        events.push(Pressed(*new_key));
      }
      else {
        if state.pass_through_keys.contains(new_key) {
          events.push(Released(*new_key));
          events.push(Pressed(*new_key));
          state.pass_through_keys.retain(|k2| k2 != new_key);
          state.mapped_output_keys.push(*new_key);
        }
        else {
          events.push(Pressed(*new_key));
          state.mapped_output_keys.push(*new_key);
        }
      }
    }
    else {
      if !state.mapped_output_keys.contains(new_key) && !state.pass_through_keys.contains(new_key) {
        events.push(Pressed(*new_key));
        state.mapped_output_keys.push(*new_key);
      }
    }
  }
  
  for absorbed_key in &m.absorbing {
    if !state.mapped_absorbed_keys.contains(absorbed_key) {
      state.mapped_absorbed_keys.push(*absorbed_key);
    }
  }
  if m.absorbing.len() > 0 {
    state.absorption_exempt_keys.clear();
    state.absorption_exempt_keys.push(*new_key);
    state.absorption_exempt_keys.extend(&m.absorbing_except_next);
  }
  
  state.active_mappings.push(Rc::clone(m));
  
  let mut res = StepResult {
    events,
    repeat: ResultingRepeat::Disabled
  };
  
  match &m.repeat {
    Repeat::Normal => {
      // OK, nothing to do
    },
    Repeat::Disabled => {
      // Release all action keys to prevent repeating
      res.events.append(&mut release_all_action_keys(state));
    },
    Repeat::Special { keys, delay_ms, interval_ms } => {
      // First release action keys
      res.events.append(&mut release_all_action_keys(state));

      // Now tell it what key to repeat
      res.repeat = ResultingRepeat::Repeating {
        keys: keys.clone(),
        delay_ms: *delay_ms,
        interval_ms: *interval_ms
      };
      
      // Save the key that triggered it so we can stop
      // the mapping when the key is released
      state.repeating_trigger = Some(*new_key);
    }
  };
        
  res
}

fn release_all_action_keys(state: &mut State) -> Vec<Event> {
  let mut to_release: Vec<KeyCode> = Vec::new();
  
  state.pass_through_keys.retain(|k| {
    if is_action_key(k) {
      to_release.push(*k);
      false
    }
    else {
      true
    }
  });
  
  state.mapped_output_keys.retain(|k| {
    if is_action_key(k) {
      to_release.push(*k);
      false
    }
    else {
      true
    }
  });
  
  to_release.iter().map(|k| Released(*k)).collect()
}

fn release_absorbed_keys(state: &mut State) -> Vec<Event> {
  let mut events: Vec<Event> = Vec::new();
  
  let mut to_remove: Vec<KeyCode> = Vec::new();
  to_remove.append(&mut state.mapped_absorbed_keys);
  state.absorption_exempt_keys.clear();
  
  for k in to_remove {
    {
      let mut i: isize = state.active_mappings.len() as isize - 1;
      while i >= 0 {
        if fails_when_released(&state.active_mappings[i as usize].from, &k) {
          events.append(&mut remove_mapping(state, i as usize, k));
        }
        i -= 1;
      }
    }
    
    for i in (0 .. state.pass_through_keys.len()).rev() {
      if state.pass_through_keys[i] == k {
        events.push(Released(k));
        state.pass_through_keys.remove(i);
        break;
      }
    }
    
    state.input_pressed_keys.retain(|k2| *k2 != k);
  }
  
  events
}

fn newly_press(mapper: &mut Mapper, k: KeyCode) -> StepResult {
  let layout = &mapper.layout;
  let mut state = &mut mapper.state;
  
  let mut res: StepResult = StepResult::empty();
  
  let mut any_hit: bool = false;
  
  state.mapped_absorbed_keys.retain(|k2| *k2 != k);
  state.repeating_trigger = None;

  {
    let input_pressed_keys = &state.input_pressed_keys;
    state.pressed_since.retain(|(h, _)| input_pressed_keys.contains(h) && *h != k);
    for (_, since) in state.pressed_since.iter_mut() {
      since.push(k);
    }
    state.pressed_since.push((k, vec![]));
  }
  
  if let Some(candidates) = layout.get(&k) {
    let absorbed_keys: Vec<KeyCode> = {
      if is_absorption_exempt(state, &k) {
        vec![]
      }
      else {
        state.mapped_absorbed_keys.clone()
      }
    };
    
    let found = find_mapping(candidates, |m| {
      is_supported(&m.from, &state.input_pressed_keys, &absorbed_keys, &k) && is_fresh(&state.pressed_since, m)
    });
    if let Some(mapping) = found {
      res.append(add_new_mapping(&mut state, &k, mapping));
      any_hit = true;
    }
  }
  
  if !any_hit {
    for m in &state.active_mappings {
      if m.from.contains(&k) {
        any_hit = true;
        break;
      }
      else if m.to.contains(&k) {
        any_hit = true;
        break;
      }
    }
  }
  
  if !any_hit {
    if !state.pass_through_keys.contains(&k) {
      if is_action_key(&k) {
        res.events.append(&mut release_action_mappings(&mut state));
        if is_absorption_exempt(state, &k) {
          forget_absorption(&mut state);
        }
        else {
          res.events.append(&mut release_absorbed_keys(&mut state));
        }
      }
      
      res.events.push(Pressed(k));
      state.pass_through_keys.push(k);
    }
  }
  
  state.input_pressed_keys.push(k);
  
  res
}

fn remove_mapping(state: &mut State, i: usize, removed_key: KeyCode) -> Vec<Event> {
  let mut res: Vec<Event> = Vec::new();
  
  let active_mappings = &mut state.active_mappings;
  let input_pressed_keys = &state.input_pressed_keys;
  let pass_through_keys = &mut state.pass_through_keys;

  for mapped_output_i in (0 .. state.mapped_output_keys.len()).rev() {
    let k = state.mapped_output_keys[mapped_output_i];
    
    let mut still_used: bool = false;
    for j in 0 .. active_mappings.len() {
      if j != i {
        if active_mappings[j].to.contains(&k) {
          still_used = true;
          break;
        }
      }
    }

    if !still_used {
      if input_pressed_keys.contains(&k) && k != removed_key {
        let mut still_shadowed = false;
        for j in 0 .. active_mappings.len() {
          if j != i {
            if active_mappings[j].from.contains(&k) {
              still_shadowed = true;
              break;
            }
          }
        }
        if !still_shadowed {
          pass_through_keys.push(k);
        }
        else {
          res.push(Released(k));
        }
      }
      else {
        res.push(Released(k));
      }
    }
    
    if !still_used {
      state.mapped_output_keys.remove(mapped_output_i);
    }
  }
    
  active_mappings.remove(i);
  
  return res;
}

fn newly_release(mapper: &mut Mapper, k: KeyCode) -> StepResult {
  let state = &mut mapper.state;
  
  let mut events: Vec<Event> = Vec::new();
  
  let mut i: isize = state.active_mappings.len() as isize - 1;
  while i >= 0 {
    if fails_when_released(&state.active_mappings[i as usize].from, &k) {
      events.append(&mut remove_mapping(state, i as usize, k));
    }
    i -= 1;
  }
  
  for i in (0 .. state.pass_through_keys.len()).rev() {
    if state.pass_through_keys[i] == k {
      events.push(Released(k));
      state.pass_through_keys.remove(i);
      break;
    }
  }
  
  state.input_pressed_keys.retain(|&old_key| {
    old_key != k
  });
  state.pressed_since.retain(|(h, _)| *h != k);
  
  let repeat = ResultingRepeat::Disabled;
  
  StepResult { events, repeat }
}

#[cfg(test)]
mod tests {
  use super::*;
  use KeyCode::*;
  use std::default::Default;
  
  #[test]
  fn test_most_basic() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![B], ..Default::default() },
      ]
    };
    let mut mapper = Mapper::for_layout(&layout);
    assert_eq!(vec![Pressed(B)], mapper.step(Pressed(A)).events);
  }
  
  #[test]
  fn test_single_key_remap() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![B], ..Default::default() },
      ]
    };
    let mut mapper = Mapper::for_layout(&layout);
    assert_eq!(vec![Pressed(B)], mapper.step(Pressed(A)).events);
    assert_eq!(vec![Released(B)], mapper.step(Released(A)).events);
    assert_eq!(vec![Pressed(C)], mapper.step(Pressed(C)).events);
    assert_eq!(vec![Released(C)], mapper.step(Released(C)).events);
    assert_eq!(vec![Pressed(LEFTSHIFT)], mapper.step(Pressed(LEFTSHIFT)).events);
    assert_eq!(vec![Pressed(B)], mapper.step(Pressed(A)).events);
  }
  
  #[test]
  fn test_multi_key_overlap() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![CAPSLOCK], to: vec![], ..Default::default() },
        Mapping { from: vec![CAPSLOCK, M], to: vec![LEFTSHIFT, EQUAL], ..Default::default() },
        Mapping { from: vec![CAPSLOCK, U], to: vec![EQUAL], ..Default::default() },
      ]
    };
    let mut mapper = Mapper::for_layout(&layout);
    let empty: Vec<Event> = Vec::new();
    
    assert_eq!(empty, mapper.step(Pressed(CAPSLOCK)).events);
    assert_eq!(vec![Pressed(LEFTSHIFT), Pressed(EQUAL)], mapper.step(Pressed(M)).events);
    assert_eq!(vec![Released(EQUAL), Released(LEFTSHIFT), Pressed(EQUAL)], mapper.step(Pressed(U)).events);
  }
  
  #[test]
  fn test_super_multi() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![CAPSLOCK], to: vec![], ..Default::default() },
        Mapping { from: vec![TAB], to: vec![], ..Default::default() },
        Mapping { from: vec![F], to: vec![U], ..Default::default() },
        Mapping { from: vec![N], to: vec![B], ..Default::default() },
        Mapping { from: vec![CAPSLOCK, M], to: vec![LEFTSHIFT, EQUAL], ..Default::default() },
        Mapping { from: vec![CAPSLOCK, F], to: vec![EQUAL], ..Default::default() },
        Mapping { from: vec![CAPSLOCK, N], to: vec![LEFTSHIFT, K1], ..Default::default() },
        Mapping { from: vec![TAB, M], to: vec![PAGEDOWN], ..Default::default() },
        Mapping { from: vec![TAB, N], to: vec![LEFTCTRL, LEFT], ..Default::default() },
      ]
    };
    let mut mapper = Mapper::for_layout(&layout);
    
    let empty: Vec<Event> = Vec::new();
    
    assert_eq!(vec![Pressed(LEFTSHIFT)], mapper.step(Pressed(LEFTSHIFT)).events);
    assert_eq!(empty, mapper.step(Pressed(TAB)).events);
    assert_eq!(vec![Pressed(LEFTCTRL), Pressed(LEFT)], mapper.step(Pressed(N)).events);
    assert_eq!(vec![Released(LEFT), Released(LEFTCTRL)], mapper.step(Released(N)).events);
    assert_eq!(empty, mapper.step(Released(TAB)).events);
    assert_eq!(vec![Pressed(M)], mapper.step(Pressed(M)).events);
    assert_eq!(vec![Released(M)], mapper.step(Released(M)).events);
    assert_eq!(vec![Released(LEFTSHIFT)], mapper.step(Released(LEFTSHIFT)).events);
    assert_eq!(empty, mapper.step(Pressed(CAPSLOCK)).events);
    assert_eq!(vec![Pressed(LEFTSHIFT), Pressed(EQUAL)], mapper.step(Pressed(M)).events);
  }
  
  #[test]
  fn no_repeat_test_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Normal, ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(StepResult { events: vec![Pressed(A), Released(A)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(A)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(A)));
    assert_eq!(StepResult { events: vec![Pressed(B)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(B)));
    assert_eq!(StepResult { events: vec![Released(B)], repeat: ResultingRepeat::Disabled }, mapper.step(Released(B)));
  }
  
  #[test]
  fn no_repeat_test_2() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Normal, ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(StepResult { events: vec![Pressed(LEFTSHIFT)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(LEFTSHIFT)));
    assert_eq!(StepResult { events: vec![Pressed(A), Released(A)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(A)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(A)));
    assert_eq!(StepResult { events: vec![Pressed(B)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(B)));
    assert_eq!(StepResult { events: vec![Released(B)], repeat: ResultingRepeat::Disabled }, mapper.step(Released(B)));
  }
  
  #[test]
  fn custom_repeat_test_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Special { keys: vec![C], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(StepResult { events: vec![Pressed(LEFTSHIFT)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(LEFTSHIFT)));
    assert_eq!(StepResult { events: vec![Pressed(A), Released(A)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(A)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(A)));
    assert_eq!(StepResult { events: vec![Pressed(B), Released(B)], repeat: ResultingRepeat::Repeating { keys: vec![C], delay_ms: 130, interval_ms: 30 } }, mapper.step(Pressed(B)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(B)));
  }

  #[test]
  fn custom_repeat_test_2() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Special { keys: vec![LEFTCTRL, C], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(StepResult { events: vec![Pressed(LEFTSHIFT)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(LEFTSHIFT)));
    assert_eq!(StepResult { events: vec![Pressed(A), Released(A)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(A)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(A)));
    assert_eq!(StepResult { events: vec![Pressed(B), Released(B)], repeat: ResultingRepeat::Repeating { keys: vec![LEFTCTRL, C], delay_ms: 130, interval_ms: 30 } }, mapper.step(Pressed(B)));
    assert_eq!(StepResult { events: vec![], repeat: ResultingRepeat::Disabled }, mapper.step(Released(B)));
  }

  #[test]
  fn overlapping_repeat_test_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![C], repeat: Repeat::Normal, ..Default::default() },
        Mapping { from: vec![B], to: vec![D], repeat: Repeat::Special { keys: vec![E], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(
      StepResult { events: vec![Pressed(C)], repeat: ResultingRepeat::Disabled },
      mapper.step(Pressed(A))
    );
    assert_eq!(
      StepResult {
        events: vec![Pressed(D), Released(C), Released(D)],
        repeat: ResultingRepeat::Repeating { keys: vec![E], delay_ms: 130, interval_ms: 30 }
      },
      mapper.step(Pressed(B))
    );
    assert_eq!(
      StepResult { events: vec![], repeat: ResultingRepeat::Disabled },
      mapper.step(Released(A))
    );
  }

  #[test]
  fn absorbing_test_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![LEFTSHIFT, A], to: vec![LEFTSHIFT, A], absorbing: vec![LEFTSHIFT], ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(StepResult { events: vec![Pressed(LEFTSHIFT)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(LEFTSHIFT)));
    assert_eq!(StepResult { events: vec![Pressed(A)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(A)));
    assert_eq!(StepResult { events: vec![Released(A), Released(LEFTSHIFT), Pressed(B)], repeat: ResultingRepeat::Disabled }, mapper.step(Pressed(B)));
  }
  
  #[test]
  fn absorbing_double_press_test_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![LEFTSHIFT, A], to: vec![LEFTSHIFT, A], absorbing: vec![LEFTSHIFT], ..Default::default() },
        Mapping { from: vec![LEFTSHIFT, B], to: vec![LEFTSHIFT, B], absorbing: vec![LEFTSHIFT], ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(vec![Pressed(LEFTSHIFT)], mapper.step(Pressed(LEFTSHIFT)).events);
    assert_eq!(vec![Pressed(A)], mapper.step(Pressed(A)).events);
    assert_eq!(vec![Released(A)], mapper.step(Released(A)).events);
    assert_eq!(vec![Released(LEFTSHIFT), Pressed(B)], mapper.step(Pressed(B)).events);
  }
  
  #[test]
  fn absorbing_double_press_test_2() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![Z], to: vec![APOSTROPHE], ..Default::default() },
        Mapping { from: vec![RIGHTSHIFT, Z], to: vec![LEFTSHIFT, APOSTROPHE], absorbing: vec![RIGHTSHIFT], ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(vec![Pressed(RIGHTSHIFT)], mapper.step(Pressed(RIGHTSHIFT)).events);
    assert_eq!(vec![Released(RIGHTSHIFT), Pressed(LEFTSHIFT), Pressed(APOSTROPHE)], mapper.step(Pressed(Z)).events);
    assert_eq!(vec![Released(APOSTROPHE), Released(LEFTSHIFT)], mapper.step(Released(Z)).events);
    assert_eq!(vec![Pressed(LEFTSHIFT), Pressed(APOSTROPHE)], mapper.step(Pressed(Z)).events);
  }
  
  fn shift_bracket_layout(dot_absorbs: bool) -> Layout {
    Layout {
      mappings: vec![
        Mapping { from: vec![LEFTSHIFT, COMMA], to: vec![LEFTSHIFT, COMMA], absorbing: vec![LEFTSHIFT], absorbing_except_next: vec![DOT], ..Default::default() },
        Mapping { from: vec![LEFTSHIFT, DOT], to: vec![LEFTSHIFT, DOT], absorbing: if dot_absorbs { vec![LEFTSHIFT] } else { vec![] }, ..Default::default() },
        Mapping { from: vec![LEFTSHIFT, A], to: vec![LEFTSHIFT, A], absorbing: vec![LEFTSHIFT], ..Default::default() },
      ]
    }
  }

  #[test]
  fn absorbing_except_next_non_exempt_key_is_absorbed() {
    let mut mapper = Mapper::for_layout(&shift_bracket_layout(true));

    assert_eq!(vec![Pressed(LEFTSHIFT)], mapper.step(Pressed(LEFTSHIFT)).events);
    assert_eq!(vec![Pressed(COMMA)], mapper.step(Pressed(COMMA)).events);
    assert_eq!(vec![Released(COMMA)], mapper.step(Released(COMMA)).events);
    // `<` then `a`
    assert_eq!(vec![Released(LEFTSHIFT), Pressed(A)], mapper.step(Pressed(A)).events);
  }

  #[test]
  fn absorbing_except_next_exempt_key_keeps_modifier() {
    let mut mapper = Mapper::for_layout(&shift_bracket_layout(true));

    assert_eq!(vec![Pressed(LEFTSHIFT)], mapper.step(Pressed(LEFTSHIFT)).events);
    assert_eq!(vec![Pressed(COMMA)], mapper.step(Pressed(COMMA)).events);
    assert_eq!(vec![Released(COMMA)], mapper.step(Released(COMMA)).events);
    // `<` then `>`
    assert_eq!(vec![Pressed(DOT)], mapper.step(Pressed(DOT)).events);
    assert_eq!(vec![Released(DOT)], mapper.step(Released(DOT)).events);
    // Shift+DOT has no exceptions of its own, so `a` is absorbed
    assert_eq!(vec![Released(LEFTSHIFT), Pressed(A)], mapper.step(Pressed(A)).events);
  }

  #[test]
  fn absorbing_except_next_does_not_carry_over() {
    // The exception belongs to the Shift+COMMA mapping only; after Shift+DOT
    // (which absorbs with no exceptions), COMMA is absorbed.
    let mut mapper = Mapper::for_layout(&shift_bracket_layout(true));

    mapper.step(Pressed(LEFTSHIFT));
    mapper.step(Pressed(COMMA));
    mapper.step(Released(COMMA));
    mapper.step(Pressed(DOT));
    mapper.step(Released(DOT));
    assert_eq!(vec![Released(LEFTSHIFT), Pressed(COMMA)], mapper.step(Pressed(COMMA)).events);
  }

  #[test]
  fn absorbing_except_next_into_non_absorbing_mapping() {
    // Shift+DOT does not absorb, so after `<>` Shift is live again.
    let mut mapper = Mapper::for_layout(&shift_bracket_layout(false));

    mapper.step(Pressed(LEFTSHIFT));
    mapper.step(Pressed(COMMA));
    mapper.step(Released(COMMA));
    assert_eq!(vec![Pressed(DOT)], mapper.step(Pressed(DOT)).events);
    assert_eq!(vec![Released(DOT)], mapper.step(Released(DOT)).events);
    assert_eq!(vec![Pressed(A)], mapper.step(Pressed(A)).events);
  }

  #[test]
  fn absorbing_except_next_pass_through_key() {
    // DOT has no mapping at all; it passes through, still shifted.
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![LEFTSHIFT, COMMA], to: vec![LEFTSHIFT, COMMA], absorbing: vec![LEFTSHIFT], absorbing_except_next: vec![DOT], ..Default::default() },
      ]
    };
    let mut mapper = Mapper::for_layout(&layout);

    mapper.step(Pressed(LEFTSHIFT));
    mapper.step(Pressed(COMMA));
    mapper.step(Released(COMMA));
    assert_eq!(vec![Pressed(DOT)], mapper.step(Pressed(DOT)).events);
  }

  #[test]
  fn allowed_overlapping_test_1() {
    // This tests, where possible, overlapping keys are allowed.
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![B], ..Default::default() },
        Mapping { from: vec![C], to: vec![D], ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(vec![Pressed(B)], mapper.step(Pressed(A)).events);
    assert_eq!(vec![Pressed(D)], mapper.step(Pressed(C)).events);
  }
  
  #[test]
  fn disallowed_overlapping_test_1() {
    // This tests that certain problematic overlaps are rejected
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![LEFTSHIFT, B], ..Default::default() },
        Mapping { from: vec![C], to: vec![D], ..Default::default() },
      ]
    };
    
    let mut mapper = Mapper::for_layout(&layout);
    
    assert_eq!(vec![Pressed(LEFTSHIFT), Pressed(B)], mapper.step(Pressed(A)).events);
    assert_eq!(vec![Released(B), Released(LEFTSHIFT), Pressed(D)], mapper.step(Pressed(C)).events);
  }

  fn fresh_layout() -> Layout {
    Layout {
      mappings: vec![
        Mapping { from: vec![TAB], to: vec![], ..Default::default() },
        Mapping { from: vec![TAB, J], to: vec![LEFT], ..Default::default() },
        Mapping { from: vec![TAB, SPACE], to: vec![ENTER], requires_fresh: vec![TAB], ..Default::default() },
        Mapping { from: vec![LEFTSHIFT, TAB, SPACE], to: vec![LEFTSHIFT, ENTER], requires_fresh: vec![TAB], ..Default::default() },
      ]
    }
  }

  fn run_layout(layout: &Layout, input: &[Event]) -> Vec<Event> {
    let mut mapper = Mapper::for_layout(layout);
    let mut output = vec![];
    for ev in input {
      output.extend(mapper.step(ev.clone()).events);
    }
    output
  }

  #[test]
  fn requires_fresh_applies_when_fresh() {
    assert_eq!(run_layout(&fresh_layout(), &[Pressed(TAB), Pressed(SPACE), Released(SPACE), Released(TAB)]),
      vec![Pressed(ENTER), Released(ENTER)]);
  }

  #[test]
  fn requires_fresh_skipped_after_other_key() {
    assert_eq!(run_layout(&fresh_layout(), &[Pressed(TAB), Pressed(J), Released(J), Pressed(SPACE), Released(SPACE), Released(TAB)]),
      vec![Pressed(LEFT), Released(LEFT), Pressed(SPACE), Released(SPACE)]);
  }

  #[test]
  fn requires_fresh_same_key_again_stays_fresh() {
    assert_eq!(run_layout(&fresh_layout(), &[Pressed(TAB), Pressed(SPACE), Released(SPACE), Pressed(SPACE), Released(SPACE), Released(TAB)]),
      vec![Pressed(ENTER), Released(ENTER), Pressed(ENTER), Released(ENTER)]);
  }

  #[test]
  fn requires_fresh_allows_own_from_keys() {
    // Shift pressed after Tab is part of the mapping's `from`, so Tab is still fresh
    assert_eq!(run_layout(&fresh_layout(), &[Pressed(TAB), Pressed(LEFTSHIFT), Pressed(SPACE), Released(SPACE), Released(LEFTSHIFT), Released(TAB)]),
      vec![Pressed(LEFTSHIFT), Pressed(ENTER), Released(ENTER), Released(LEFTSHIFT)]);
  }

  #[test]
  fn requires_fresh_resets_on_repress() {
    assert_eq!(run_layout(&fresh_layout(), &[Pressed(TAB), Pressed(J), Released(J), Released(TAB), Pressed(TAB), Pressed(SPACE), Released(SPACE), Released(TAB)]),
      vec![Pressed(LEFT), Released(LEFT), Pressed(ENTER), Released(ENTER)]);
  }

  fn m(from: &[KeyCode], to: KeyCode) -> Mapping {
    Mapping { from: from.to_vec(), to: vec![to], ..Default::default() }
  }

  // What the last key of `input` produces when the others are already held.
  fn result_of(mappings: &[Mapping], input: &[KeyCode]) -> Vec<Event> {
    let mut mapper = Mapper::for_layout(&Layout { mappings: mappings.to_vec() });
    input.iter().map(|k| mapper.step(Pressed(*k)).events).last().unwrap()
  }

  #[test]
  fn more_specific_mapping_wins_in_any_order() {
    let plain = m(&[J], A);
    let one = m(&[TAB, J], B);
    let two = m(&[CAPSLOCK, TAB, J], C);
    for mappings in [
      [&plain, &one, &two], [&plain, &two, &one], [&one, &plain, &two],
      [&one, &two, &plain], [&two, &plain, &one], [&two, &one, &plain]
    ] {
      let mappings = mappings.map(|m| m.clone());
      assert_eq!(result_of(&mappings, &[J]), vec![Pressed(A)]);
      assert_eq!(result_of(&mappings, &[CAPSLOCK, J]).last(), Some(&Pressed(A)));
      assert_eq!(result_of(&mappings, &[TAB, J]).last(), Some(&Pressed(B)));
      assert_eq!(result_of(&mappings, &[TAB, CAPSLOCK, J]).last(), Some(&Pressed(C)));
    }
  }

  #[test]
  fn last_mapping_wins_when_neither_is_more_specific() {
    // The same keys, with the modifiers in either order
    let held = [TAB, CAPSLOCK, J];
    assert_eq!(result_of(&[m(&[TAB, CAPSLOCK, J], A), m(&[CAPSLOCK, TAB, J], B)], &held).last(), Some(&Pressed(B)));
    // Different keys
    assert_eq!(result_of(&[m(&[TAB, J], A), m(&[CAPSLOCK, J], B)], &held).last(), Some(&Pressed(B)));
    assert_eq!(result_of(&[m(&[CAPSLOCK, J], B), m(&[TAB, J], A)], &held).last(), Some(&Pressed(A)));
    // Merely having more keys does not make a mapping more specific
    let held = [TAB, CAPSLOCK, GRAVE, J];
    assert_eq!(result_of(&[m(&[TAB, CAPSLOCK, J], A), m(&[GRAVE, J], B)], &held).last(), Some(&Pressed(B)));
  }

  #[test]
  fn last_mapping_wins_among_the_most_specific() {
    // The last mapping loses to the first, but the second still beats the first
    let mappings = [m(&[TAB, CAPSLOCK, J], A), m(&[GRAVE, J], B), m(&[TAB, J], C)];
    assert_eq!(result_of(&mappings, &[TAB, CAPSLOCK, GRAVE, J]).last(), Some(&Pressed(B)));
  }

  #[test]
  fn more_specific_mapping_that_is_not_fresh_does_not_win() {
    let layout = Layout {
      mappings: vec![
        Mapping { requires_fresh: vec![TAB], ..m(&[TAB, SPACE], ENTER) },
        m(&[SPACE], MINUS),
      ]
    };
    assert_eq!(run_layout(&layout, &[Pressed(TAB), Pressed(SPACE)]).last(), Some(&Pressed(ENTER)));
    assert_eq!(run_layout(&layout, &[Pressed(TAB), Pressed(X), Released(X), Pressed(SPACE)]).last(), Some(&Pressed(MINUS)));
  }

  #[test]
  fn absorbed_modifier_does_not_make_a_mapping_win() {
    let layout = Layout {
      mappings: vec![
        Mapping { absorbing: vec![LEFTSHIFT], ..m(&[LEFTSHIFT, A], X) },
        m(&[LEFTSHIFT, B], Y),
        m(&[B], Z),
      ]
    };
    assert_eq!(run_layout(&layout, &[Pressed(LEFTSHIFT), Pressed(B)]).last(), Some(&Pressed(Y)));
    assert_eq!(run_layout(&layout, &[Pressed(LEFTSHIFT), Pressed(A), Released(A), Pressed(B)]).last(), Some(&Pressed(Z)));
  }

  fn run(mappings: Vec<Mapping>, input: &[Event]) -> Vec<Event> {
    let mut mapper = Mapper::for_layout(&Layout { mappings });
    input.iter().flat_map(|ev| mapper.step(ev.clone()).events).collect()
  }

  use crate::events::Event::{Pressed as P, Released as R};

  #[test]
  fn test_sequence_holds_only_the_last_step() {
    let ab_c = Mapping { from: vec![Q], to_before: vec![vec![A], vec![LEFTSHIFT, B]], to: vec![LEFTCTRL, C], ..Default::default() };
    let taps = [P(A), R(A), P(LEFTSHIFT), P(B), R(B), R(LEFTSHIFT), P(LEFTCTRL), P(C)];
    assert_eq!(run(vec![ab_c.clone()], &[P(Q)]), taps);
    assert_eq!(run(vec![ab_c.clone()], &[P(Q), R(Q)]), [&taps[..], &[R(C), R(LEFTCTRL)]].concat());
  }

  #[test]
  fn test_sequence_without_repeat() {
    let dots = Mapping { from: vec![Q], to_before: vec![vec![DOT], vec![DOT]], to: vec![DOT], repeat: Repeat::Disabled, ..Default::default() };
    let typed = [P(DOT), R(DOT), P(DOT), R(DOT), P(DOT), R(DOT)];
    assert_eq!(run(vec![dots.clone()], &[P(Q)]), typed);
    assert_eq!(run(vec![dots.clone()], &[P(Q), R(Q), P(Q), R(Q)]), [&typed[..], &typed[..]].concat());
    // Physically holding the same key does not swallow a dot
    assert_eq!(run(vec![dots], &[P(DOT), P(Q), R(Q), R(DOT)]), [&[P(DOT), R(DOT)], &typed[..]].concat());
  }

  #[test]
  fn test_sequence_with_special_repeat() {
    let mapping = Mapping {
      from: vec![Q], to_before: vec![vec![A]], to: vec![B],
      repeat: Repeat::Special { keys: vec![C], delay_ms: 180, interval_ms: 30 }, ..Default::default()
    };
    let res = Mapper::for_layout(&Layout { mappings: vec![mapping] }).step(P(Q));
    assert_eq!(res.events, vec![P(A), R(A), P(B), R(B)]);
    assert_eq!(res.repeat, ResultingRepeat::Repeating { keys: vec![C], delay_ms: 180, interval_ms: 30 });
  }

  #[test]
  fn test_sequence_and_held_modifiers() {
    // The Shift in `from` only applies to the steps that have it
    let mapping = |to: &[KeyCode]| Mapping { from: vec![LEFTSHIFT, Q], to_before: vec![vec![A]], to: to.to_vec(), ..Default::default() };
    assert_eq!(run(vec![mapping(&[LEFTSHIFT, B])], &[P(LEFTSHIFT), P(Q), R(Q), P(C), R(C), R(LEFTSHIFT)]),
      [P(LEFTSHIFT), R(LEFTSHIFT), P(A), R(A), P(LEFTSHIFT), P(B), R(B), P(C), R(C), R(LEFTSHIFT)]);
    assert_eq!(run(vec![mapping(&[B])], &[P(LEFTSHIFT), P(Q), R(Q), R(LEFTSHIFT)]),
      [P(LEFTSHIFT), R(LEFTSHIFT), P(A), R(A), P(B), R(B)]);
    // Other held modifiers apply to all of them, and are not released
    let ctrl = Mapping { from: vec![Q], to_before: vec![vec![LEFTCTRL, A]], to: vec![B], ..Default::default() };
    assert_eq!(run(vec![ctrl], &[P(LEFTCTRL), P(Q), R(Q), R(LEFTCTRL)]),
      [P(LEFTCTRL), P(A), R(A), P(B), R(B), R(LEFTCTRL)]);
  }
}
