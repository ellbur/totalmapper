
use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token};
use nix::errno::Errno;
// vim: shiftwidth=2

use nix::fcntl::{open, OFlag};
use nix::sys::stat::Mode;
use nix::unistd::{read, write};
use nix::Error;
use libc::input_event;
use std::mem::size_of;
use uinput_sys::{ui_set_evbit, EV_SYN, EV_KEY, EV_MSC, ui_dev_create, ui_set_keybit};
use crate::struct_ser::StructSerializer;
use std::os::fd::{BorrowedFd, IntoRawFd, RawFd};
use crate::keys::Event;
use num_traits::FromPrimitive;
use std::path::Path;
use ioctls::{eviocgkey, eviocgrab};

// How many events to fetch per read(). A key press normally arrives as three
// events (MSC_SCAN, EV_KEY, SYN_REPORT), so reading them together saves
// syscalls compared with reading one event at a time.
const READ_BATCH_EVENTS: usize = 64;

pub struct DevInputReader {
  pub fd: RawFd,
  buf: Box<[u8; READ_BATCH_EVENTS * size_of::<input_event>()]>,
  // Unconsumed events are buf[pos .. len].
  pos: usize,
  len: usize,
  // For next_after_poll(): whether a read() is still allowed before the
  // next poll wakeup.
  may_read: bool
}

pub enum Exclusion {
  NoExclusion,
  #[allow(dead_code)]
  ImmediateExclusion,
  // Waits for all keys to be released. Could block for a long time.
  WaitReleaseAndExclude
}

impl DevInputReader {
  // Returns the next key event, reading from the device as needed.
  pub fn next(self: &mut DevInputReader) -> Result<Event, Error> {
    self.next_impl(false)
  }
  
  // Tells the reader that a level-triggered poll() just reported the device
  // as readable, so next_after_poll() may make one read().
  pub fn polled(self: &mut DevInputReader) {
    self.may_read = true;
  }
  
  // Like next(), but makes at most one read() per call to polled(): once
  // that read's events are used up it returns EAGAIN instead of reading
  // again just to find the device empty. Only correct with a
  // level-triggered poll(), which wakes again at once if events are left.
  pub fn next_after_poll(self: &mut DevInputReader) -> Result<Event, Error> {
    self.next_impl(true)
  }
  
  fn next_impl(self: &mut DevInputReader, once_per_poll: bool) -> Result<Event, Error> {
    let size = size_of::<input_event>();
    loop {
      if self.pos + size > self.len {
        if once_per_poll {
          if !self.may_read {
            return Err(Errno::EAGAIN);
          }
          self.may_read = false;
        }
        self.pos = 0;
        self.len = 0;
        self.len = read(unsafe { BorrowedFd::borrow_raw(self.fd) }, &mut self.buf[..])?;
        continue;
      }
      let buf = &self.buf[self.pos .. self.pos + size];
      self.pos += size;

      let type_ = u16::from_ne_bytes([buf[16], buf[17]]);
      let code = u16::from_ne_bytes([buf[18], buf[19]]);
      let value = i32::from_ne_bytes([buf[20], buf[21], buf[22], buf[23]]);

      if type_ == 1 && (value == 0 || value == 1) {
        match FromPrimitive::from_u16(code) {
          Some(k) => match value {
            1 => return Ok(Event::Pressed(k)),
            0 => return Ok(Event::Released(k)),
            _ => ()
          },
          None => ()
        }
      }
    }
  }
  
  pub fn from_fd(fd: RawFd) -> DevInputReader {
    DevInputReader { fd, buf: Box::new([0; READ_BATCH_EVENTS * size_of::<input_event>()]), pos: 0, len: 0, may_read: false }
  }
  
  pub fn open(path: &Path, exclusion: Exclusion, nonblock: bool) -> Result<DevInputReader, Error> {
    let fd = open(path, if nonblock {OFlag::O_RDONLY | OFlag::O_NONBLOCK} else {OFlag::O_RDONLY}, Mode::empty())?.into_raw_fd();
    // Owns fd from here on, so it is closed if grabbing the device fails.
    let reader = DevInputReader::from_fd(fd);
    
    match exclusion {
      Exclusion::NoExclusion => { },
      Exclusion::ImmediateExclusion => {
        unsafe {
          if eviocgrab(fd, &*Box::new(1)) == -1 {
            return Err(Error::last());
          }
        }
      },
      Exclusion::WaitReleaseAndExclude => {
        do_exclusion_loop(fd)?;
        unsafe {
          if eviocgrab(fd, &*Box::new(1)) == -1 {
            return Err(Error::last());
          }
        }
      }
    };
    
    Ok(reader)
  }
}

// Closing also releases the grab. This matters with --auto-all-keyboards,
// where the process outlives the device: a keyboard left grabbed but not read
// would be dead.
impl Drop for DevInputReader {
  fn drop(&mut self) {
    unsafe { libc::close(self.fd); }
  }
}

fn do_exclusion_loop(fd: RawFd) -> Result<(), Error> {
  let num_bytes = ( (uinput_sys::KEY_MAX + 7) / 8 ) as usize;
  let mut bytes = vec![0u8; num_bytes];

  loop {
    unsafe {
      // Get which keys are currently pressed
      if eviocgkey(fd, bytes.as_mut_ptr(), bytes.len()) == -1 {
        return Err(Error::last());
      }
    }

    let all_zero = bytes.iter().all(|x| *x == 0);

    if all_zero {
      break;
    }
    else {
      // Don't check again until the next key event; otherwise, it is pointless to check.
      wait_for_any_activity(fd)?;
      bytes.fill(0);
    }
  }

  Ok(())
}

fn wait_for_any_activity(fd: RawFd) -> Result<(), Error> {
  let size = size_of::<input_event>();
  let mut buf: Vec<u8> = vec![0; size];
  match read(unsafe { BorrowedFd::borrow_raw(fd) }, &mut buf) {
    Err(Errno::EAGAIN) => {
      let mut poll = Poll::new().unwrap();
      poll.registry().register(&mut SourceFd(&fd), Token(0), Interest::READABLE).unwrap();
      let mut events = Events::with_capacity(24);
      match poll.poll(&mut events, None) {
        Err(e) => {
          return Err(Errno::from_raw(e.raw_os_error().unwrap_or(0)));
        },
        Ok(_) => ()
      };
    },
    Err(e) => {
      return Err(e);
    },
    Ok(_) => ()
  };

  Ok(())
}

pub const OUTPUT_DEVICE_NAME: &str = "totalmapper";

pub struct DevInputWriter {
  fd: RawFd
}

impl DevInputWriter {
  #[cfg(test)]
  pub fn from_fd(fd: RawFd) -> DevInputWriter {
    DevInputWriter { fd }
  }
  
  pub fn open() -> Result<DevInputWriter, Error> {
    let fdo = open("/dev/uinput", OFlag::O_WRONLY | OFlag::O_NONBLOCK, Mode::empty())?.into_raw_fd();

    unsafe {
      ui_set_evbit(fdo, EV_SYN);
      ui_set_evbit(fdo, EV_KEY);
      ui_set_evbit(fdo, EV_MSC);
    }
    
    // FYI for people considering adding more keys: be careful not to
    // add keys above 562, as this will cause the keyboard not to be
    // detected as a keyboard by wlroots window managers such as sway.
    for i in 1 .. 562 {
      unsafe { ui_set_keybit(fdo, i); }
    }
    
    {
      let mut user_dev_data = StructSerializer {
        sink: Vec::new()
      };
      
      user_dev_data.add_string_in_buf(OUTPUT_DEVICE_NAME, 80);
      
      user_dev_data.add_u16(3);
      user_dev_data.add_u16(1);
      user_dev_data.add_u16(1);
      user_dev_data.add_u16(1);
      
      user_dev_data.add_u32(0);
      
      user_dev_data.add_i32_array(&[0; 64]);
      user_dev_data.add_i32_array(&[0; 64]);
      user_dev_data.add_i32_array(&[0; 64]);
      user_dev_data.add_i32_array(&[0; 64]);
      
      write(unsafe { BorrowedFd::borrow_raw(fdo) }, &user_dev_data.sink).unwrap();
    }
    
    unsafe { ui_dev_create(fdo); }
  
    Ok(DevInputWriter { fd: fdo })
  }
  
  pub fn send(self: &mut DevInputWriter, evs: &Vec<Event>) -> Result<(), Error> {
    let mut input_event_data = StructSerializer {
      sink: Vec::new()
    };
    
    let mut send_type_code_value = |type_, code, value| {
      input_event_data.add_i64(0);
      input_event_data.add_i64(0);
      input_event_data.add_u16(type_);
      input_event_data.add_u16(code);
      input_event_data.add_i32(value);
    };
      
    // Events up to a sync count as simultaneous, so a key that is pressed
    // twice, as in a sequence, needs a sync in between.
    let mut codes_since_sync: Vec<u16> = Vec::new();
    
    for ev in evs {
      let k = match ev {
        Event::Pressed(k) => k,
        Event::Released(k) => k,
      };
      
      let value = match ev {
        Event::Pressed(_) => 1,
        Event::Released(_) => 0
      };
      
      let code = (*k) as u16;
      
      if value == 1 && codes_since_sync.contains(&code) {
        send_type_code_value(0, 0, 0);
        codes_since_sync.clear();
      }
      codes_since_sync.push(code);
      
      send_type_code_value(1, code, value);
    }
    send_type_code_value(0, 0, 0);
    
    write(unsafe { BorrowedFd::borrow_raw(self.fd) }, &input_event_data.sink)?;
    
    Ok(())
  }
}

// Closing also removes the virtual keyboard.
impl Drop for DevInputWriter {
  fn drop(&mut self) {
    unsafe { libc::close(self.fd); }
  }
}


#[cfg(test)]
pub mod tests {
  use super::*;
  use crate::keys::KeyCode::*;
  use std::time::Instant;

  pub fn raw_event(type_: u16, code: u16, value: i32) -> Vec<u8> {
    let mut v = vec![0u8; 16];
    v.extend(type_.to_ne_bytes());
    v.extend(code.to_ne_bytes());
    v.extend(value.to_ne_bytes());
    v
  }

  // A key event as a keyboard sends it: scan code, key, sync.
  pub fn raw_key(code: u16, value: i32) -> Vec<u8> {
    let mut v = raw_event(4, 4, 0x70004);
    v.extend(raw_event(1, code, value));
    v.extend(raw_event(0, 0, 0));
    v
  }

  // A non-blocking pipe stands in for the /dev/input device.
  pub fn pipe_reader() -> (DevInputReader, RawFd) {
    let mut fds = [0; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK) }, 0);
    (DevInputReader::from_fd(fds[0]), fds[1])
  }

  pub fn write_all(fd: RawFd, bytes: &[u8]) {
    assert_eq!(write(unsafe { BorrowedFd::borrow_raw(fd) }, bytes).unwrap(), bytes.len());
  }

  #[test]
  fn test_writer_syncs_before_pressing_a_key_again() {
    let mut fds = [0; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK) }, 0);
    let mut writer = DevInputWriter { fd: fds[1] };
    writer.send(&vec![Event::Pressed(DOT), Event::Released(DOT), Event::Pressed(DOT), Event::Released(DOT)]).unwrap();

    let tap = [raw_event(1, DOT as u16, 1), raw_event(1, DOT as u16, 0), raw_event(0, 0, 0)].concat();
    let mut bytes = vec![0u8; 1000];
    let n = unsafe { libc::read(fds[0], bytes.as_mut_ptr() as *mut libc::c_void, bytes.len()) };
    assert_eq!(bytes[.. n as usize], [&tap[..], &tap[..]].concat()[..]);
    unsafe { libc::close(fds[0]); }
  }

  #[test]
  fn test_reader_closes_fd() {
    let (r, w) = pipe_reader();
    drop(r);
    // With the read end closed, poll() on the write end reports POLLERR.
    let mut p = libc::pollfd { fd: w, events: 0, revents: 0 };
    assert_eq!(unsafe { libc::poll(&mut p, 1, 0) }, 1);
    assert!(p.revents & libc::POLLERR != 0);
    unsafe { libc::close(w); }
  }

  #[test]
  fn test_reader_batches() {
    let (mut r, w) = pipe_reader();
    assert_eq!(r.next(), Err(Errno::EAGAIN));

    let mut bytes = raw_key(A as u16, 1);
    bytes.extend(raw_key(A as u16, 2)); // autorepeat: skipped
    bytes.extend(raw_event(1, 9999, 1)); // unknown key code: skipped
    bytes.extend(raw_key(A as u16, 0));
    bytes.extend(raw_key(LEFTSHIFT as u16, 1));
    write_all(w, &bytes);

    assert_eq!(r.next(), Ok(Event::Pressed(A)));
    assert_eq!(r.next(), Ok(Event::Released(A)));
    assert_eq!(r.next(), Ok(Event::Pressed(LEFTSHIFT)));
    assert_eq!(r.next(), Err(Errno::EAGAIN));

    // More events than fit in one read.
    let mut bytes = Vec::new();
    for _ in 0 .. 50 {
      bytes.extend(raw_key(B as u16, 1));
      bytes.extend(raw_key(B as u16, 0));
    }
    write_all(w, &bytes);
    for _ in 0 .. 50 {
      assert_eq!(r.next(), Ok(Event::Pressed(B)));
      assert_eq!(r.next(), Ok(Event::Released(B)));
    }
    assert_eq!(r.next(), Err(Errno::EAGAIN));

    unsafe { libc::close(w); }
  }

  // Time to read one key press (three raw events) and then find the device
  // empty, as the remapping loop does on every key event. Ignored; run with
  //   cargo +1.89.0 test --release bench_reader -- --ignored --nocapture
  #[test]
  #[ignore]
  fn bench_reader_one_keystroke() {
    let (mut r, w) = pipe_reader();
    let press = raw_key(A as u16, 1);
    let n = 200_000;
    let start = Instant::now();
    for _ in 0 .. n {
      write_all(w, &press);
      assert_eq!(r.next(), Ok(Event::Pressed(A)));
      assert_eq!(r.next(), Err(Errno::EAGAIN));
    }
    println!("{:.0} ns per key event (including the write into the pipe)", start.elapsed().as_nanos() as f64 / n as f64);
    unsafe { libc::close(w); }
  }
}
