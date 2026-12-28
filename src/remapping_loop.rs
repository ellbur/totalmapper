
// vim: shiftwidth=2

use crate::keys::Layout;
use nix::errno::Errno::ENODEV;
use crate::key_transforms;
use crate::keyboard_listing::{list_keyboards, ExtractedKeyboard, list_input_devices, ExtractedInputDevice};
use crate::keyboard_selection::KeyboardSelection;
use crate::dev_input_rw::{DevInputReader, DevInputWriter, Exclusion};
use std::collections::HashMap;
use std::thread::{spawn, JoinHandle};
use std::sync::Mutex;
use std::sync::Arc;
use std::path::{Path, PathBuf};
use nix::errno::Errno::EAGAIN;
use crate::tablet_mode_switch_reader::TabletModeSwitchReader;
use crate::tablet_mode_switch_reader::TableModeEvent::{On, Off};
use std::thread;
use std::time;
use crate::keys::KeyCode;
use time::{Duration, Instant};
use crate::keys::Event;
use crate::keys::Event::{Pressed, Released};
use crate::key_transforms::ResultingRepeat;
use crate::tablet_mode_switch_reader::TableModeEvent;
use inotify::{
  Inotify,
  WatchMask
};

pub fn do_remapping_loop_all_devices(layout: &Layout, selection: &KeyboardSelection, verbose: bool) -> Result<(), String> {
  match list_keyboards(false) {
    Err(e) => Err(format!("Failed to get the list of keyboards: {}", e)),
    Ok(devs) => {
      let devs = select_keyboards(devs, selection, verbose);
      
      do_remapping_loop_these_devices(&devs.iter().map(|d| d.dev_path.clone()).collect(), layout, &None, verbose)
    }
  }
}

struct WorkingChild {
  dev_path: PathBuf,
  thread: JoinHandle<Result<(), String>>,
  done: Arc<Mutex<bool>>
}

pub fn do_remapping_loop_auto_all_devices(layout: &Layout, selection: &KeyboardSelection, verbose: bool) -> Result<(), String> {
  let mut inotify = Inotify::init().expect("Error initializing");
  inotify.watches().add("/dev/input", WatchMask::CREATE | WatchMask::ATTRIB)
    .expect("Failed to add watch");

  let mut children: Vec<WorkingChild> = Vec::new();
  
  loop {
    if verbose {
      eprintln!("Reaping finished devices");
    }
    for i in (0..children.len()).rev() {
      let done = *children[i].done.lock().unwrap();
      if verbose {
        eprintln!(" * {:?}: done={}", children[i].dev_path, done);
      }
      if done {
        match children.remove(i).thread.join().expect("Failed to join child") {
          Ok(_) => {
            if verbose {
              eprintln!("    Joined.");
            }
          },
          Err(msg) => {
            eprintln!("Error from child: {}", msg);
          }
        };
      }
    }
    
    if verbose {
      eprintln!("Getting the current list of keyboards");
    }
    
    match list_keyboards(false) {
      Err(e) => break Err(format!("Failed to get the list of keyboards: {}", e)),
      Ok(devs) => {
        let devs = select_keyboards(devs, selection, verbose);
        
        if verbose {
          eprintln!("Checking which devices are already running:")
        }
        for dev in devs {
          let already_have_it = children.iter().any(|c| c.dev_path == dev.dev_path);
          if verbose { eprintln!(" * {:?}: {}", dev.dev_path, already_have_it); }
          if !already_have_it {
            match open_device(dev.dev_path.as_path(), &None) {
              Err(msg) => {
                eprintln!("Failed to open keyboard device: {}", msg)
              },
              Ok(mut driver) => {
                let done = Arc::new(Mutex::new(false));

                children.push(WorkingChild {
                  dev_path: dev.dev_path,
                  thread: {
                    let done = Arc::clone(&done);
                    let layout = layout.clone();
                    spawn(move || {
                      let res = do_remapping_loop_one_device(&mut driver, layout, verbose);
                      // Let go of the device before anyone tries to open it again.
                      drop(driver);
                      *done.lock().unwrap() = true;
                      res
                    })
                  },
                  done
                })
              }
            }
          }
        }
      }
    }
    
    let mut buffer = [0; 1024];
    inotify.read_events_blocking(&mut buffer).expect("Error reading events");
  }
}

pub fn do_remapping_loop_multiple_devices(devices: &Vec<&str>, skip_non_keyboard: bool, selection: &KeyboardSelection, layout: &Layout, tablet_mode_switch_device: &Option<&str>, verbose: bool) -> Result<(), String> {
  let devices = filter_devices_verbose(devices, skip_non_keyboard, selection, verbose)?;

  do_remapping_loop_these_devices(
    &devices.into_iter().map(|p| Path::new(p).to_path_buf()).collect(),
    layout,
    &tablet_mode_switch_device.map(|p| Path::new(p).to_path_buf()),
    verbose
  )
}

// Naming a device is an explicit request, so nothing but the options that ask
// for a check (--only-if-keyboard and --exclude) can turn it down. The virtual
// keyboard check belongs to --only-if-keyboard, because the systemd service
// uses that when it is the udev rule, and not the user, that names the device.
fn reason_to_skip_named_device(dev: Option<&ExtractedInputDevice>, skip_non_keyboard: bool, selection: &KeyboardSelection) -> Option<&'static str> {
  match (dev, skip_non_keyboard) {
    (None, true) => Some("not found in /proc/bus/input/devices"),
    (None, false) => None,
    (Some(dev), true) => {
      if dev.is_own_device { Some("totalmapper's own output device") }
      else if !dev.is_keyboard { Some("does not appear to be a keyboard") }
      else { selection.reason_to_skip(&dev.name, dev.is_virtual) }
    },
    (Some(dev), false) => selection.reason_to_skip(&dev.name, false)
  }
}

fn filter_devices_verbose<'s>(devices: &Vec<&'s str>, skip_non_keyboard: bool, selection: &KeyboardSelection, verbose: bool) -> Result<Vec<&'s str>, String> {
  use std::fs::canonicalize;
  let mut res = Vec::new();
  
  let all_input_devices = list_input_devices()
    .map_err(|e| format!("Failed to get the list of keyboards: {}", e))?;
  
  if verbose {
    println!("Found input devices:");
    for dev in &all_input_devices {
      println!(" * {} {:?} (is_keyboard={})", dev.name, dev.dev_path, dev.is_keyboard);
    }
    println!("");
  }
    
  let mut canonical_set: HashMap<String, ExtractedInputDevice> = HashMap::new();
  for p in all_input_devices {
    if let Ok(q) = canonicalize(&p.dev_path) {
      if let Some(s) = q.to_str() {
        canonical_set.insert(s.to_string(), p);
      }
    }
    else {
      if verbose {
        eprint!("Skipping {:?} because could not canonicalize path", p.dev_path);
      }
    }
  }
  
  if verbose {
    println!("Canonical set:");
    for p in canonical_set.keys() {
      println!("* {}", p);
    }
    println!("");
  }
  
  for s in devices {
    match canonicalize(Path::new(s)) {
      Err(_) => {
        eprintln!("Skipping {} because could not canonicalize path", s);
      },
      Ok(c) => {
        match c.to_str() {
          None => {
            eprintln!("Skipping {} because could not c-strify path", s);
          },
          Some(l) => {
            // For some reason canonicalize on some platforms doesn't do this
            let l = l.replace("//", "/");

            let dev = canonical_set.get(&l);
            match reason_to_skip_named_device(dev, skip_non_keyboard, selection) {
              None => res.push(*s),
              Some(reason) => {
                if verbose {
                  let name = dev.map(|d| d.name.as_str()).unwrap_or("unknown device");
                  eprintln!("Skipping {} ({}) ({}): {}", s, l, name, reason);
                }
              }
            }
          }
        }
      }
    }
  }
  
  Ok(res)
}

fn select_keyboards(devices: Vec<ExtractedKeyboard>, selection: &KeyboardSelection, verbose: bool) -> Vec<ExtractedKeyboard> {
  if verbose {
    eprintln!("Got the list of keyboards:");
  }
  devices.into_iter().filter(|dev| {
    let reason = selection.reason_to_skip(&dev.name, dev.is_virtual);
    if verbose {
      let reason_text = reason.map(|r| format!(" (skipping: {})", r)).unwrap_or_default();
      eprintln!(" * {} {:?}{}", dev.name, dev.dev_path, reason_text);
    }
    reason.is_none()
  }).collect()
}

fn open_device(path: &Path, tablet_mode_switch_device: &Option<PathBuf>) -> Result<RealDriver, String> {
  let r = match DevInputReader::open(path, Exclusion::WaitReleaseAndExclude, true) {
    Err(e) => Err(format!("Failed to open {:?} for reading: {}", path, e)),
    Ok(r) => Ok(r)
  }?;
  
  let w = match DevInputWriter::open() {
    Err(e) => Err(format!("Failed to open /dev/uinput for writing: {}", e)),
    Ok(w) => Ok(w)
  }?;
  
  let t = match tablet_mode_switch_device {
    None => Ok(None),
    Some(path) => match TabletModeSwitchReader::open(path, true) {
      Err(e) => Err(format!("Failed to open tablet mode device {:?} for reading: {}", path, e)),
      Ok(t) => Ok(Some(t))
    }
  }?;
  
  let rw = RW { r, w, t };
  
  Ok(RealDriver { rw })
}

pub fn do_remapping_loop_these_devices(devices: &Vec<PathBuf>, layout: &Layout, tablet_mode_switch_device: &Option<PathBuf>, verbose: bool) -> Result<(), String> {
  if verbose { eprintln!("Remapping {} devices.", devices.len()); }
  
  let mut drivers: Vec<RealDriver> = Vec::new();
  
  for p in devices {
    if verbose { eprintln!(" * {}", p.to_string_lossy()); }
    drivers.push(open_device(p.as_path(), tablet_mode_switch_device)?);
  }
  
  let mut threads: Vec<JoinHandle<Result<(), String>>> = Vec::new();
  for mut driver in drivers.drain(..) {
    let local_layout = layout.clone();
    threads.push(spawn(move || {
      do_remapping_loop_one_device(&mut driver, local_layout, verbose)
    }));
  }
  
  for th in threads {
    match th.join() {
      Err(_) => Err(format!("Joining the thread failed.")),
      Ok(r) => match r {
        Err(e) => Err(format!("Mapping failed: {}", e)),
        Ok(u) => Ok(u)
      }
    }?;
  }
  
  Ok(())
}

struct RW {
  r: DevInputReader,
  w: DevInputWriter,
  t: Option<TabletModeSwitchReader>
}
  
#[derive(Debug)]
enum WorkingRepeat {
  Idle,
  Repeating {
    keys: Vec<KeyCode>,
    next_wakeup: Instant,
    interval_ms: i32
  },
}

#[derive(Debug)]
enum Device {
  Keyboard,
  Tablet
}

#[derive(Debug)]
enum PollResult {
  DeviceEvent(Vec<Device>),
  TimedOut,
  Interrupted
}

trait Driver {
  type PollRegistry;
  fn register_poll(&mut self) -> Result<Self::PollRegistry, String>;
  fn poll(&mut self, registry: &mut Self::PollRegistry, timeout: Option<Duration>) -> Result<PollResult, String>;
  fn next_keyboard(&mut self) -> Result<Next<Event>, String>;
  fn next_tablet(&mut self) -> Result<Next<TableModeEvent>, String>;
  fn send(&mut self, evs: &Vec<Event>) -> Result<(), String>;
}

struct RealDriver {
  rw: RW
}

// The fds to wait on with poll(2): the keyboard first, then the tablet mode
// switch if there is one. poll() is level-triggered, so the keyboard needs
// only one read() per wakeup (see DevInputReader::next_after_poll).
struct RealPollRegistry {
  fds: Vec<libc::pollfd>
}

#[derive(Debug)]
enum Next<T> {
  End,
  Busy,
  One(T)
}
  
impl Driver for RealDriver {
  type PollRegistry = RealPollRegistry;
  
  fn register_poll(&mut self) -> Result<RealPollRegistry, String> {
    let mut fds = vec![libc::pollfd { fd: self.rw.r.fd, events: libc::POLLIN, revents: 0 }];
    
    match &self.rw.t {
      None => (),
      Some(t) => {
        fds.push(libc::pollfd { fd: t.fd, events: libc::POLLIN, revents: 0 });
      }
    }
    
    Ok(RealPollRegistry { fds })
  }
  
  fn poll(&mut self, registry: &mut RealPollRegistry, timeout: Option<Duration>) -> Result<PollResult, String>  {
    // Round up to whole milliseconds, so a wakeup is never early.
    let timeout_ms: libc::c_int = match timeout {
      None => -1,
      Some(d) => d.checked_add(Duration::from_nanos(999_999)).unwrap_or(d).as_millis().min(libc::c_int::MAX as u128) as libc::c_int
    };
    
    let n = unsafe { libc::poll(registry.fds.as_mut_ptr(), registry.fds.len() as libc::nfds_t, timeout_ms) };
    
    if n < 0 {
      let e = std::io::Error::last_os_error();
      return match e.kind() {
        std::io::ErrorKind::Interrupted => Ok(PollResult::Interrupted),
        _ => Err(format!("poll failed: {}", e))
      };
    }
    
    let mut res: Vec<Device> = Vec::new();
    
    // POLLERR/POLLHUP (device unplugged) also count, so the read reports it.
    if registry.fds[0].revents != 0 {
      self.rw.r.polled();
      res.push(Device::Keyboard);
    }
    if registry.fds.len() > 1 && registry.fds[1].revents != 0 {
      res.push(Device::Tablet);
    }
    
    if res.is_empty() {
      Ok(PollResult::TimedOut)
    }
    else {
      Ok(PollResult::DeviceEvent(res))
    }
  }
  
  fn next_keyboard(&mut self) -> Result<Next<Event>, String> {
    match self.rw.r.next_after_poll() {
      Err(EAGAIN) => Ok(Next::Busy),
      Err(ENODEV) => Ok(Next::End),
      Err(e) => Err(format!("read() from keyboard failed with {}", e)),
      Ok(ev) => Ok(Next::One(ev))
    }
  }
  
  fn next_tablet(&mut self) -> Result<Next<TableModeEvent>, String> {
    match &mut self.rw.t {
      Some(t) => {
        match t.next() {
          Err(EAGAIN) => Ok(Next::Busy),
          Err(ENODEV) => Ok(Next::End),
          Err(e) => Err(format!("read() from tablet mode switch failed with {}", e)),
          Ok(ev) => Ok(Next::One(ev))
        }
      },
      None => Ok(Next::End)
    }
  }
  
  fn send(&mut self, evs: &Vec<Event>) -> Result<(), String> {
    match self.rw.w.send(evs) {
      Err(e) => {
        Err(format!("write() to synthetic keyboard failed with {}", e))
      },
      Ok(_) => Ok(())
    }
  }
}

fn do_remapping_loop_one_device(driver: &mut impl Driver, layout: Layout, verbose: bool) -> Result<(), String> {
  let mut mapper = key_transforms::Mapper::for_layout(&layout);
  let mut working_repeat: WorkingRepeat = WorkingRepeat::Idle;
  
  let mut poll = driver.register_poll()?;
  
  let mut in_tablet_mode: bool = false;
  let mut restart_count: i32 = 0;
  
  if verbose { eprintln!("Starting remapping loop."); }
  
  loop {
    loop {
      let timeout = match working_repeat {
        WorkingRepeat::Idle => None,
        WorkingRepeat::Repeating { keys: _, next_wakeup, interval_ms: _ } => {
          let now = Instant::now();
          if now >= next_wakeup {
            Some(Duration::from_millis(1))
          }
          else {
            Some(next_wakeup - now)
          }
        }
      };
      
      match driver.poll(&mut poll, timeout)? {
        PollResult::TimedOut => {
          match working_repeat {
            WorkingRepeat::Idle => {
              // Well that's weird. I guess just keep going?
            },
            WorkingRepeat::Repeating { keys, next_wakeup, interval_ms } => {
              if !in_tablet_mode {
                let mut repeat_send = Vec::new();
                for key in &keys {
                  repeat_send.push(Pressed(*key));
                }
                for key in (&keys).iter().rev() {
                  repeat_send.push(Released(*key));
                }
                driver.send(&repeat_send)?;
                working_repeat = WorkingRepeat::Repeating {
                  keys,
                  next_wakeup: next_wakeup + Duration::from_millis(interval_ms as u64),
                  interval_ms
                };
              }
              else {
                working_repeat = WorkingRepeat::Idle;
              }
            }
          };
        },
        PollResult::Interrupted => {
          if verbose { eprintln!("poll() interrupted"); }
          restart_count += 1;
          if restart_count > 1 {
            // Avoid burning the CPU if we keep getting interrupted for some reason
            thread::sleep(Duration::from_millis(1000 * (1 << restart_count)));
          }
        },
        PollResult::DeviceEvent(dev_evs) => {
          restart_count = 0;
          for dev_ev in dev_evs {
            match dev_ev {
              Device::Keyboard => {
                loop {
                  match driver.next_keyboard()? {
                    Next::Busy => {
                      break;
                    }
                    Next::End => {
                      if verbose { eprintln!("Ending remapping loop because no more keyboard events."); }
                      return Ok(());
                    }
                    Next::One(ev_in) => {
                      if !in_tablet_mode {
                        let step_out = mapper.step(ev_in);
                        let evs_out = step_out.events;
                        
                        if !evs_out.is_empty() {
                          driver.send(&evs_out)?;
                        }
                        
                        working_repeat = match step_out.repeat {
                          ResultingRepeat::Repeating { keys, delay_ms, interval_ms } => WorkingRepeat::Repeating {
                            keys,
                            next_wakeup: Instant::now() + Duration::from_millis(delay_ms as u64),
                            interval_ms
                          },
                          ResultingRepeat::Disabled => WorkingRepeat::Idle,
                          ResultingRepeat::NoChange => working_repeat
                        };
                      }
                    }
                  }
                }
              },
              Device::Tablet => {
                loop {
                  match driver.next_tablet()? {
                    Next::Busy => {
                      break;
                    },
                    Next::End => {
                      return Ok(());
                    },
                    Next::One(ev_in) => {
                      match ev_in {
                        On => {
                          in_tablet_mode = true;
                          working_repeat = WorkingRepeat::Idle;
                          let release_events = mapper.release_all();
                          if !release_events.is_empty() {
                            driver.send(&release_events)?;
                          }
                        },
                        Off => {
                          in_tablet_mode = false;
                          working_repeat = WorkingRepeat::Idle;
                          let release_events = mapper.release_all();
                          if !release_events.is_empty() {
                            driver.send(&release_events)?;
                          }
                        }
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::VecDeque;
  use KeyCode::*;
  use std::default::Default;
  use crate::keys::{Layout, Mapping, KeyCode, Pressed, Released, Event, Repeat};
  
  #[derive(Debug)]
  enum TestOp {
    RegisterPoll,
    Poll {
      timeout: Option<Duration>,
      result: PollResult
    },
    NextKeyboard {
      result: Next<Event>
    },
    NextTablet {
      result: Next<TableModeEvent>
    },
    Send {
      evs: Vec<Event>
    }
  }
  
  struct TestPollRegistry {
  }
  
  struct TestDriver {
    ops: VecDeque<TestOp>
  }
  
  impl TestDriver {
    fn finish(&self) {
      assert!(self.ops.is_empty());
    }
  }
  
  impl Driver for TestDriver {
    type PollRegistry = TestPollRegistry;
    
    fn register_poll(&mut self) -> Result<TestPollRegistry, String> {
      match self.ops.pop_front() {
        None => {
          panic!("register_poll() on empty op list")
        },
        Some(TestOp::RegisterPoll) => {
          Ok(TestPollRegistry { })
        },
        Some(other) => {
          panic!("register_poll() called but should have called {:?}", other)
        }
      }
    }
    
    fn poll(&mut self, _registry: &mut Self::PollRegistry, timeout: Option<Duration>) -> Result<PollResult, String> {
      match self.ops.pop_front() {
        None => {
          panic!("poll() on empty op list")
        },
        Some(TestOp::Poll { timeout: timeout_should, result }) => {
          match (timeout, timeout_should) {
            (None, None) => (),
            (None, Some(_)) => {
            },
            (Some(_), None) => {
            },
            (Some(d1), Some(d2)) => {
              let error = (d1.as_millis() as i32) - (d2.as_millis() as i32);
              if error > 10 || error < -10 {
                panic!("Timeout was {:?}, should be {:?}", timeout, timeout_should);
              }
            }
          }
          Ok(result)
        },
        Some(other) =>  {
          panic!("poll() called but should have called {:?}", other)
        }
      }
    }
    
    fn next_keyboard(&mut self) -> Result<Next<Event>, String> {
      match self.ops.pop_front() {
        None => {
          panic!("next_keyboard() on empty op list")
        },
        Some(TestOp::NextKeyboard { result }) => {
          Ok(result)
        },
        Some(other) => {
          panic!("next_keyboard() called but should have called {:?}", other)
        }
      }
    }
    
    fn next_tablet(&mut self) -> Result<Next<TableModeEvent>, String> {
      match self.ops.pop_front() {
        None => {
          panic!("next_tablet() on empty op list")
        },
        Some(TestOp::NextTablet { result }) => {
          Ok(result)
        },
        Some(other) => {
          panic!("next_tablet() called but should have called {:?}", other)
        }
      }
    }
    
    fn send(&mut self, evs: &Vec<Event>) -> Result<(), String> {
      match self.ops.pop_front() {
        None => {
          panic!("send() on empty op list")
        },
        Some(TestOp::Send { evs: evs_should }) => {
          assert_eq!(*evs, evs_should);
          Ok(())
        },
        Some(other) => {
          panic!("send({:?}) called but should have called {:?}", evs, other)
        }
      }
    }
  }
  
  // RealDriver over pipes standing in for the keyboard and the uinput device.
  fn pipe_driver() -> (RealDriver, std::os::fd::RawFd, std::os::fd::RawFd) {
    use crate::dev_input_rw::tests::pipe_reader;
    let (r, kb_w) = pipe_reader();
    let mut out = [0; 2];
    assert_eq!(unsafe { libc::pipe2(out.as_mut_ptr(), libc::O_NONBLOCK) }, 0);
    let w = DevInputWriter::from_fd(out[1]);
    (RealDriver { rw: RW { r, w, t: None } }, kb_w, out[0])
  }

  #[test]
  fn test_real_driver_poll_and_read() {
    use crate::dev_input_rw::tests::{raw_key, write_all};
    let (mut driver, kb_w, _out_r) = pipe_driver();
    let mut reg = driver.register_poll().unwrap();

    assert!(matches!(driver.poll(&mut reg, Some(Duration::from_millis(0))).unwrap(), PollResult::TimedOut));

    // 100 key events: more than one read() takes, so after the first batch
    // runs out next_keyboard() says Busy, and poll() must wake right away
    // for the rest.
    let mut bytes = Vec::new();
    for _ in 0 .. 50 {
      bytes.extend(raw_key(A as u16, 1));
      bytes.extend(raw_key(A as u16, 0));
    }
    crate::dev_input_rw::tests::write_all(kb_w, &bytes);

    let mut got = 0;
    let mut wakeups = 0;
    while got < 100 {
      match driver.poll(&mut reg, Some(Duration::from_millis(0))).unwrap() {
        PollResult::DeviceEvent(devs) => {
          assert!(matches!(devs[..], [Device::Keyboard]));
          wakeups += 1;
        },
        other => panic!("events left but poll() returned {:?}", other)
      }
      loop {
        match driver.next_keyboard().unwrap() {
          Next::One(ev) => {
            assert_eq!(ev, if got % 2 == 0 { Pressed(A) } else { Released(A) });
            got += 1;
          },
          Next::Busy => break,
          Next::End => panic!("unexpected end")
        }
      }
    }
    assert!(wakeups > 1);
    assert!(matches!(driver.poll(&mut reg, Some(Duration::from_millis(0))).unwrap(), PollResult::TimedOut));

    write_all(kb_w, &raw_key(B as u16, 1));
    assert!(matches!(driver.poll(&mut reg, None).unwrap(), PollResult::DeviceEvent(_)));
    assert!(matches!(driver.next_keyboard().unwrap(), Next::One(Pressed(B))));
    assert!(matches!(driver.next_keyboard().unwrap(), Next::Busy));
  }

  // Time for one key press through the real driver: poll, read, map, write.
  // Ignored; run with
  //   cargo +1.89.0 test --release bench_real_driver -- --ignored --nocapture
  #[test]
  #[ignore]
  fn bench_real_driver_keystroke() {
    use crate::dev_input_rw::tests::{raw_key, write_all};
    let (mut driver, kb_w, out_r) = pipe_driver();
    let mut reg = driver.register_poll().unwrap();
    let layout = Layout { mappings: vec![Mapping { from: vec![A], to: vec![B], ..Default::default() }] };
    let mut mapper = key_transforms::Mapper::for_layout(&layout);
    let press = raw_key(A as u16, 1);
    let release = raw_key(A as u16, 0);
    let mut sink = [0u8; 4096];
    let n = 100_000;
    let start = Instant::now();
    for i in 0 .. n {
      write_all(kb_w, if i % 2 == 0 { &press } else { &release });
      match driver.poll(&mut reg, None).unwrap() {
        PollResult::DeviceEvent(_) => (),
        other => panic!("{:?}", other)
      }
      while let Next::One(ev) = driver.next_keyboard().unwrap() {
        let out = mapper.step(ev);
        driver.send(&out.events).unwrap();
      }
      nix::unistd::read(unsafe { std::os::fd::BorrowedFd::borrow_raw(out_r) }, &mut sink).unwrap();
    }
    println!("{:.0} ns per key event (including the pipe writes and reads standing in for the kernel)", start.elapsed().as_nanos() as f64 / n as f64);
  }
  
  #[test]
  fn test_remapping_loop_basic() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![B], ..Default::default() },
      ]
    };
    
    let mut ops: VecDeque<TestOp> = VecDeque::new();
    ops.push_back(TestOp::RegisterPoll);
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(A)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(B)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(A)) });
    ops.push_back(TestOp::Send { evs: vec![Released(B)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::End });
    
    let mut driver = TestDriver { ops };
    do_remapping_loop_one_device(&mut driver, layout, true).unwrap();
    driver.finish();
  }
  
  #[test]
  fn test_remapping_loop_tablet() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![B], ..Default::default() },
      ]
    };
    
    let mut ops: VecDeque<TestOp> = VecDeque::new();
    ops.push_back(TestOp::RegisterPoll);
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Tablet]) });
    ops.push_back(TestOp::NextTablet { result: Next::One(TableModeEvent::On) });
    ops.push_back(TestOp::NextTablet { result: Next::Busy });
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(A)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(A)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::End });
    
    let mut driver = TestDriver { ops };
    do_remapping_loop_one_device(&mut driver, layout, true).unwrap();
    driver.finish();
  }
  
  #[test]
  fn test_remapping_loop_repeat_1() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Special { keys: vec![C], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut ops: VecDeque<TestOp> = VecDeque::new();
    ops.push_back(TestOp::RegisterPoll);
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(LEFTSHIFT)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(LEFTSHIFT)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(A)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(A), Released(A)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(A)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(B)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(B), Released(B)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(130)), result: PollResult::TimedOut });
    ops.push_back(TestOp::Send { evs: vec![Pressed(C), Released(C)] });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(160)), result: PollResult::TimedOut });
    ops.push_back(TestOp::Send { evs: vec![Pressed(C), Released(C)] });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(190)), result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(B)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(LEFTSHIFT)) });
    ops.push_back(TestOp::Send { evs: vec![Released(LEFTSHIFT)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::End });
    
    let mut driver = TestDriver { ops };
    do_remapping_loop_one_device(&mut driver, layout, true).unwrap();
    driver.finish();
  }
  
  #[test]
  fn test_remapping_loop_repeat_2() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Special { keys: vec![C], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut ops: VecDeque<TestOp> = VecDeque::new();
    ops.push_back(TestOp::RegisterPoll);
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(LEFTSHIFT)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(LEFTSHIFT)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(A)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(A), Released(A)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(A)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(B)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(B), Released(B)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(130)), result: PollResult::TimedOut });
    ops.push_back(TestOp::Send { evs: vec![Pressed(C), Released(C)] });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(160)), result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(D)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(D)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::End });
    
    let mut driver = TestDriver { ops };
    do_remapping_loop_one_device(&mut driver, layout, true).unwrap();
    driver.finish();
  }
  
  #[test]
  fn test_remapping_loop_repeat_3() {
    let layout = Layout {
      mappings: vec![
        Mapping { from: vec![A], to: vec![A], repeat: Repeat::Disabled, ..Default::default() },
        Mapping { from: vec![B], to: vec![B], repeat: Repeat::Special { keys: vec![LEFTCTRL, C], delay_ms: 130, interval_ms: 30 }, ..Default::default() },
      ]
    };
    
    let mut ops: VecDeque<TestOp> = VecDeque::new();
    ops.push_back(TestOp::RegisterPoll);
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(LEFTSHIFT)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(LEFTSHIFT)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(A)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(A), Released(A)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Released(A)) });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(B)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(B), Released(B)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(130)), result: PollResult::TimedOut });
    ops.push_back(TestOp::Send { evs: vec![Pressed(LEFTCTRL), Pressed(C), Released(C), Released(LEFTCTRL)] });
    
    ops.push_back(TestOp::Poll { timeout: Some(Duration::from_millis(160)), result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::One(Pressed(D)) });
    ops.push_back(TestOp::Send { evs: vec![Pressed(D)] });
    ops.push_back(TestOp::NextKeyboard { result: Next::Busy });
    
    ops.push_back(TestOp::Poll { timeout: None, result: PollResult::DeviceEvent(vec![Device::Keyboard]) });
    ops.push_back(TestOp::NextKeyboard { result: Next::End });
    
    let mut driver = TestDriver { ops };
    do_remapping_loop_one_device(&mut driver, layout, true).unwrap();
    driver.finish();
  }

  #[test]
  fn naming_a_device_overrides_checks() {
    let device = |is_keyboard, is_own_device| ExtractedInputDevice {
      dev_path: "/dev/input/event1".into(), name: "Some Device".to_string(), is_keyboard, is_virtual: true, is_own_device
    };
    let skipped = |dev: Option<&ExtractedInputDevice>, only_if_keyboard, selection: &KeyboardSelection|
      reason_to_skip_named_device(dev, only_if_keyboard, selection).is_some();
    
    let default = KeyboardSelection::default();
    for dev in [None, Some(&device(true, false)), Some(&device(false, false)), Some(&device(false, true))] {
      assert!(!skipped(dev, false, &default));
      assert!(skipped(dev, true, &default));
    }
    
    let include_all = KeyboardSelection { include_all_virtual: true, ..Default::default() };
    assert!(!skipped(Some(&device(true, false)), true, &include_all));
    assert!(skipped(Some(&device(false, false)), true, &include_all));
    assert!(skipped(Some(&device(false, true)), true, &include_all));
    
    let exclude = KeyboardSelection { excludes: vec!["Some*".to_string()], ..Default::default() };
    assert!(skipped(Some(&device(true, false)), false, &exclude));
  }
}
