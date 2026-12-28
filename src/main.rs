
// vim: shiftwidth=2

mod key_codes;
mod events;
mod keys;
mod fancy_keys;
mod fancy_layout_interpreting;
mod key_transforms;
mod dev_input_rw;
mod struct_ser;
mod default_fancy_layouts;
mod remapping_loop;
mod keyboard_listing;
mod keyboard_selection;
mod virtual_keyboard_check;
mod udev_utils;
mod layout_drawing;
mod layout_editing;
mod layout_editor;
mod layout_loading;
mod monitor;
mod monitor_raw;
mod struct_de;
mod tablet_mode_switch_reader;
mod monitor_tablet_mode;
mod example_hardware;
mod layout_parsing_formatting;
mod char_production_map;
mod physical_keyboard_layouts;
mod complete_tests;
#[cfg(test)]
mod layout_round_trip_tests;
mod mapper_bench;
mod mapping_priority_tests;
mod completions;

use clap::{value_parser, Arg, ArgAction, ArgMatches, Command, ValueHint};
use keyboard_selection::KeyboardSelection;
use layout_loading::{Customization, LoadedLayout};
use udev_utils::{DevFile, ServiceMode};

fn main() {
  let mut app =
    Command::new("totalmapper")
      .version(env!("CARGO_PKG_VERSION"))
      .author("Owen Healy <owen@owenehealy.com>")
      .about("Remaps keycodes in the Linux input event system based on a simple, JSON-defined list of mappings.\n\
        \n\
        To try mapping your keyboard, run:\n\
        \n\
            totalmapper remap --default-layout caps-for-movement --all-keyboards\n\
        \n\
        (making sure you have write access to /dev/uinput).\n\
        \n\
        To see an example of how to define mappings, run:\n\
        \n\
            totalmapper print-default-layout caps-for-movement\n\
        \n\
        More documentation is available at https://github.com/ellbur/totalmapper")
      .subcommand(Command::new("remap")
        .about("Remap a keyboard")
        .arg(Arg::new("dev_file")
          .long("dev-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .action(ArgAction::Append)
          .help_heading("DEVICE SELECTION")
          .help("A path under /dev/input representing a keyboard device. To find your keyboards, run `totalmapper list-keyboards`. Repeat this option multiple times to map multiple keyboards, e.g., `totalmapper remap --dev-file /dev/input/event0 --dev-file /dev/input/event1`. Use --all-keyboards to map all keyboards currently plugged in. The device is remapped even if it is virtual or does not look like a keyboard, unless you add --only-if-keyboard or --exclude.")
        )
        .arg(Arg::new("all_keyboards")
          .long("all-keyboards")
          .action(ArgAction::SetTrue)
          .help_heading("DEVICE SELECTION")
          .help("Remap all keyboards currently plugged in. Note that this will not affect keyboards you plug in after invoking this command. To automatically remap new keyboards, see --auto-all-keyboards or the command `totalmapper add-systemd-service`.")
        )
        .arg(Arg::new("auto_all_keyboards")
          .long("auto-all-keyboards")
          .action(ArgAction::SetTrue)
          .help_heading("DEVICE SELECTION")
          .help("Automatically remap keyboards as they are plugged in. Useful on systems that don't use systemd. To run this way as a systemd service, use `totalmapper add-systemd-service --auto-all-keyboards`.")
        )
        .arg(Arg::new("default_layout")
          .long("default-layout")
          .value_name("NAME")
          .help_heading("LAYOUT SELECTION")
          .help("Use the builtin layout named NAME. To list the builtin layouts, use `totalmapper list-default-layouts`. To get the JSON for a default layout, use `totalmapper print-default-layout <name>`.")
        )
        .arg(Arg::new("layout_file")
          .long("layout-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help_heading("LAYOUT SELECTION")
          .help("Load a layout from json file FILE. To see an example of the form, print an example using `totalmapper print-default-layout caps-for-movement`.")
        )
        .args(customization_args())
        .arg(Arg::new("only_if_keyboard")
          .long("only-if-keyboard")
          .action(ArgAction::SetTrue)
          .help_heading("PROCESS")
          .help("If the device selected with --dev-file is not a keyboard, or is a virtual keyboard not included with --include-virtual-by-pattern or --include-all-virtual, exit successfully. Useful when running from udev, since there is no easy way to test in a udev rule whether an input device is a keyboard.")
        )
        .arg(Arg::new("exclude")
          .long("exclude")
          .value_name("PATTERN")
          .action(ArgAction::Append)
          .help_heading("DEVICE SELECTION")
          .help("Don't apply to keyboards with names matching glob-style pattern. To see the names of currently connected keyboards, run `totalmapper list-keyboards`; the part before the ':' is the name. Repeat this option to exclude multiple patterns. Useful when running from udev.")
        )
        .args(virtual_keyboard_args())
        .arg(Arg::new("tablet_mode_switch_device")
          .long("tablet-mode-switch-device")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help_heading("TABLET MODE")
          .help("Do not emit key events when the selected device indicates the computer is in tablet mode.")
        )
        .arg(Arg::new("verbose")
          .long("verbose")
          .action(ArgAction::SetTrue)
          .help_heading("DEBUGGING")
          .help("Print verbose info.")
        )
      )
      .subcommand(Command::new("list-keyboards")
        .alias("list_keyboards")
        .about("List keyboard devices under /dev/input")
        .arg(Arg::new("verbose")
          .long("verbose")
          .action(ArgAction::SetTrue)
        )
      )
      .subcommand(Command::new("list-default-layouts")
        .alias("list_default_layouts")
        .about("List the names of the default layouts")
      )
      .subcommand(Command::new("print-default-layout")
        .alias("print_default_layout")
        .about("Print the JSON for one of the builtin layouts")
        .arg(Arg::new("NAME")
          .required(true)
          .index(1)
          .help("The name of the builtin layout to print. Use `totalmapper list-default-layouts` to see the list of builtin layouts.")
        )
        .arg(Arg::new("plain")
          .long("plain")
          .action(ArgAction::SetTrue)
          .help("Convert the layout to the plain format before printing. The plain format expands aliases and row mappings into individual key mappings.")
        )
      )
      .subcommand(Command::new("draw-layout")
        .about("Draw a layout as ASCII art, with one keyboard for each combination of modifiers")
        .arg(Arg::new("default_layout")
          .long("default-layout")
          .value_name("NAME")
          .help_heading("LAYOUT SELECTION")
          .help("Draw the builtin layout named NAME.")
        )
        .arg(Arg::new("layout_file")
          .long("layout-file")
          .value_name("FILE")
          .help_heading("LAYOUT SELECTION")
          .value_hint(ValueHint::FilePath)
          .help("Draw the layout in json file FILE.")
        )
        .args(customization_args())
        .arg(Arg::new("layer")
          .long("layer")
          .value_name("MODIFIERS")
          .help("Draw only the layer for these modifiers, e.g. `capslock` or `shift+symbol`. Use `base` for the layer without modifiers.")
        )
      )
      .subcommand(Command::new("edit-layout")
        .about("Edit a layout in the terminal, by choosing modifiers and filling in a grid of keys")
        .arg(Arg::new("FILE")
          .index(1)
          .value_hint(ValueHint::FilePath)
          .help("The json file to edit. If it doesn't exist, it is created when you save. If you leave it out, you are asked for a name when you save.")
        )
        .arg(Arg::new("default_layout")
          .long("default-layout")
          .value_name("NAME")
          .help("Start a new layout from the builtin layout named NAME. To list the builtin layouts, use `totalmapper list-default-layouts`.")
        )
      )
      .subcommand(Command::new("monitor")
        .about("Print events from a keyboard device (without consuming them)")
        .arg(Arg::new("dev_file")
          .long("dev-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help("A path under /dev/input representing a keyboard device. To find your keyboards, run `totalmapper list-keyboards`.")
        )
      )
      .subcommand(Command::new("monitor-raw")
        .alias("monitor_raw")
        .about("Print all events from any input device (without consuming them).")
        .arg(Arg::new("dev_file")
          .long("dev-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help("A path under /dev/input")
        )
      )
      .subcommand(Command::new("monitor-tablet-mode")
        .alias("monitor_tablet_mode")
        .about("Monitor a table mode switch device.")
        .arg(Arg::new("dev_file")
          .long("dev-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help("A path under /dev/input representing your tablet mode switch")
        )
      )
      .subcommand(Command::new("add-systemd-service")
        .alias("add_systemd_service")
        .about("Add (or update, if one exists) a rule in /etc/udev/rules.d/ and service in /etc/systemd/system/ to start totalmapper when a new keyboard is plugged in. Add --and-start option to also start it for keyboards already plugged in. If the default udev rule is unreliable on your computer, use --auto-all-keyboards. Must be run as root.")
        .arg(Arg::new("default_layout")
          .long("default-layout")
          .value_name("NAME")
          .help_heading("LAYOUT SELECTION")
          .help("Use the builtin layout named NAME. To list the builtin layouts, use `totalmapper list-default-layouts`. To get the JSON for a default layout, use `totalmapper print-default-layout <name>`.")
        )
        .arg(Arg::new("layout_file")
          .long("layout-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .help_heading("LAYOUT SELECTION")
          .help("Load a layout from json file FILE. To see an example of the form, print an example using `totalmapper print-default-layout caps-for-movement`.")
        )
        .args(customization_args())
        .arg(Arg::new("and_start")
          .long("and-start")
          .action(ArgAction::SetTrue)
          .help_heading("RUNNING")
          .help("Also start the service for all existing keyboards")
        )
        .arg(Arg::new("auto_all_keyboards")
          .long("auto-all-keyboards")
          .action(ArgAction::SetTrue)
          .help_heading("DEVICE SELECTION")
          .help("Instead of using a udev rule to start a service for each keyboard, install a single service (totalmapper-auto.service) that starts at boot and watches /dev/input for keyboards itself. Replaces the udev rule if there is one; run again without this option to switch back.")
        )
        .arg(Arg::new("exclude")
          .long("exclude")
          .value_name("PATTERN")
          .action(ArgAction::Append)
          .help_heading("DEVICE SELECTION")
          .help("Don't apply to keyboards with names matching glob-style pattern. To see the names of currently connected keyboards, run `totalmapper list-keyboards`; the part before the ':' is the name. Repeat this option to exclude multiple patterns.")
        )
        .arg(Arg::new("dev_file")
          .long("dev-file")
          .value_name("FILE")
          .value_hint(ValueHint::FilePath)
          .action(ArgAction::Append)
          .help_heading("DEVICE SELECTION")
          .help("Also remap this device, even if it is virtual, does not look like a keyboard, or matches --exclude. FILE is a path under /dev/input, and the device must be connected now. The udev rule recognizes it by its name, IDs and keys, because the number in a path like /dev/input/event5 can change, or by the link if FILE is in /dev/input/by-id/ or /dev/input/by-path/. Repeat this option for multiple devices. Cannot be used with --auto-all-keyboards.")
        )
        .args(virtual_keyboard_args())
      )
      .subcommand(Command::new("install-completions")
        .about("Install tab completion for Bash and Zsh. When run as root, installs for all users under /usr/local/share; otherwise installs for the current user. Not needed if you installed totalmapper from a .deb package.")
        .arg(Arg::new("shell")
          .value_name("SHELL")
          .value_parser(value_parser!(completions::CompletionShell))
          .help("Install for only this shell. By default, installs for each supported shell found on the system.")
        )
      )
      .subcommand(Command::new("print-completions")
        .about("Print the tab completion script for a shell")
        .arg(Arg::new("shell")
          .value_name("SHELL")
          .required(true)
          .value_parser(value_parser!(completions::CompletionShell))
        )
      );

  let m = app.clone().get_matches();

  if let Some(m) = m.subcommand_matches("remap") {
    let layout = load_layout(m);
    match layout {
      Err(msg) => {
        println!("{}", msg);
        std::process::exit(1);
      },
      Ok(LoadedLayout { layout, .. }) => {
        let dev_files: Option<Vec<&str>> = m.get_many::<String>("dev_file")
          .map(|vals| vals.map(|s| s.as_str()).collect());
        let all_keyboards = m.get_flag("all_keyboards");
        let auto_all_keyboards = m.get_flag("auto_all_keyboards");
        let verbose = m.get_flag("verbose");
        let only_if_keyboard = m.get_flag("only_if_keyboard");
        let selection = find_keyboard_selection(m);
        let tablet_mode_switch_device = m.get_one::<String>("tablet_mode_switch_device").map(|s| s.as_str());

        match (all_keyboards, dev_files.as_ref(), auto_all_keyboards) {
          (false, None, false) => {
            println!("Error: Must specify a least one --dev-file or --all-keyboards");
          },
          (true, Some(_), _) => {
            println!("Error: Must specify either --dev-file, --all-keyboards, or --auto-all-keyboards, not both");
          },
          (true, _, true) => {
            println!("Error: Must specify either --dev-file, --all-keyboards, or --auto-all-keyboards, not both");
          },
          (_, Some(_), true) => {
            println!("Error: Must specify either --dev-file, --all-keyboards, or --auto-all-keyboards, not both");
          },
          (true, _, _) => {
            match remapping_loop::do_remapping_loop_all_devices(&layout, &selection, verbose) {
              Ok(_) => (),
              Err(err) => {
                println!("Error: {}", err);
                std::process::exit(1);
              }
            }
          },
          (_, Some(devs), _) => {
            match remapping_loop::do_remapping_loop_multiple_devices(
                devs,
                only_if_keyboard,
                &selection,
                &layout,
                &tablet_mode_switch_device,
                verbose)
            {
              Ok(_) => (),
              Err(err) => {
                println!("Error: {}", err);
                std::process::exit(1);
              }
            }
          },
          (_, _, true) => {
            match remapping_loop::do_remapping_loop_auto_all_devices(&layout, &selection, verbose) {
              Ok(_) => (),
              Err(err) => {
                println!("Error: {}", err);
                std::process::exit(1);
              }
            }
          }
        }
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("list-keyboards") {
    keyboard_listing::list_keyboards_to_stdout(m.get_flag("verbose")).unwrap();
  }
  else if let Some(_) = m.subcommand_matches("list-default-layouts") {
    for name in (*default_fancy_layouts::DEFAULT_LAYOUTS).keys() {
      println!("{}", name);
    }
  }
  else if let Some(m) = m.subcommand_matches("print-default-layout") {
    let name = m.get_one::<String>("NAME").unwrap();
    match (*default_fancy_layouts::DEFAULT_LAYOUTS).get(name) {
      None => {
        println!("Error: no builtin layout named {}", name);
        std::process::exit(1);
      },
      Some(layout) => {
        if m.get_flag("plain") {
          let json_value: serde_json::Value = serde_json::from_str(layout).unwrap();
          let fancy_layout = layout_parsing_formatting::parse_layout_from_json(&json_value).unwrap();
          let plain_layout = fancy_layout_interpreting::convert(&fancy_layout).unwrap();
          let plain_json = serde_json::to_string_pretty(&plain_layout).unwrap();
          println!("{}", plain_json);
        } else {
          println!("{}", layout)
        }
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("draw-layout") {
    let layer = m.get_one::<String>("layer").map(|s| s.as_str());
    let drawing = load_layout(m).and_then(|LoadedLayout { fancy_layout, layout, .. }| {
      layout_drawing::draw_layout(&fancy_layout, &layout, layer).map_err(|err| format!("Error: {}", err))
    });
    match drawing {
      Err(msg) => {
        println!("{}", msg);
        std::process::exit(1);
      },
      Ok(drawing) => {
        // Not `print!`, which panics if the output is piped to e.g. `head`
        use std::io::Write;
        let _ = std::io::stdout().write_all(drawing.as_bytes());
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("edit-layout") {
    let file = m.get_one::<String>("FILE").map(|s| s.as_str());
    let default_layout = m.get_one::<String>("default_layout").map(|s| s.as_str());
    if let Err(msg) = layout_editor::edit_layout(file, default_layout) {
      println!("{}", msg);
      std::process::exit(1);
    }
  }
  else if let Some(m) = m.subcommand_matches("monitor") {
    match m.get_one::<String>("dev_file") {
      None => {
        println!("Must specify --dev-file");
      },
      Some(dev_file) => {
        monitor::run_monitor(dev_file);
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("monitor-raw") {
    match m.get_one::<String>("dev_file") {
      None => {
        println!("Must specify --dev-file");
      },
      Some(dev_file) => {
        monitor_raw::run_monitor_raw(dev_file);
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("monitor-tablet-mode") {
    match m.get_one::<String>("dev_file") {
      None => {
        println!("Must specify --dev-file");
      },
      Some(dev_file) => {
        monitor_tablet_mode::run_monitor(dev_file);
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("add-systemd-service") {
    match load_layout(m) {
      Err(s) => {
        println!("{}", s);
        std::process::exit(1);
      },
      Ok(layout) => {
        let selection = find_keyboard_selection(m);

        let mode = if m.get_flag("auto_all_keyboards") {
          ServiceMode::AutoAllKeyboards
        }
        else {
          ServiceMode::UdevRule
        };

        let dev_files = match find_service_dev_files(m, mode) {
          Err(msg) => {
            println!("{}", msg);
            std::process::exit(1);
          },
          Ok(dev_files) => dev_files
        };

        match udev_utils::add_systemd_service(&layout.source, &selection, &dev_files, mode) {
          Err(msg) => {
            println!("{}", msg);
            std::process::exit(1);
          },
          Ok(_) => {
            if m.get_flag("and_start") {
              match udev_utils::start_systemd_service(&selection, &dev_files, mode) {
                Err(msg) => {
                  println!("{}", msg);
                  std::process::exit(1);
                },
                Ok(_) => ()
              };
            }
            else if mode == ServiceMode::AutoAllKeyboards {
              println!("The service will start at the next boot. To start it now, run `systemctl restart totalmapper-auto.service` or add --and-start.");
            }
          }
        }
      }
    }
  }
  else if let Some(m) = m.subcommand_matches("install-completions") {
    let shell = m.get_one::<completions::CompletionShell>("shell").copied();
    match completions::install_completions(shell) {
      Err(msg) => {
        println!("{}", msg);
        std::process::exit(1);
      },
      Ok(_) => ()
    }
  }
  else if let Some(m) = m.subcommand_matches("print-completions") {
    let shell = *m.get_one::<completions::CompletionShell>("shell").unwrap();
    completions::print_completions(app, shell);
  }
  else {
    app.print_long_help().unwrap();
  }
}

fn virtual_keyboard_args() -> [Arg; 2] {
  [
    Arg::new("include_virtual_by_pattern")
      .long("include-virtual-by-pattern")
      .value_name("PATTERN")
      .action(ArgAction::Append)
      .help_heading("DEVICE SELECTION")
      .help("Also remap virtual keyboards (those created by software, such as remote desktop) with names matching glob-style pattern. By default they are not remapped, because that would garble the output of, for example, transcription software. To see their names, run `totalmapper list-keyboards`. Repeat this option to include multiple patterns. --exclude wins over this option."),
    Arg::new("include_all_virtual")
      .long("include-all-virtual")
      .action(ArgAction::SetTrue)
      .help_heading("DEVICE SELECTION")
      .help("Also remap all virtual keyboards, except totalmapper's own and those matching --exclude.")
  ]
}

fn find_keyboard_selection(m: &ArgMatches) -> KeyboardSelection {
  let strings = |id: &str| m.get_many::<String>(id).map(|vals| vals.cloned().collect()).unwrap_or_default();
  KeyboardSelection {
    excludes: strings("exclude"),
    include_all_virtual: m.get_flag("include_all_virtual"),
    include_virtual_patterns: strings("include_virtual_by_pattern")
  }
}

fn find_service_dev_files(m: &ArgMatches, mode: ServiceMode) -> Result<Vec<DevFile>, String> {
  let paths: Vec<&String> = m.get_many::<String>("dev_file").map(|vals| vals.collect()).unwrap_or_default();
  if mode == ServiceMode::AutoAllKeyboards && !paths.is_empty() {
    return Err("Error: --dev-file cannot be used with --auto-all-keyboards. To include a virtual keyboard, use --include-virtual-by-pattern.".to_string());
  }
  paths.into_iter().map(|p| DevFile::look_up(p)).collect()
}

fn customization_args() -> [Arg; 2] {
  [
    Arg::new("and_mappings")
      .long("and-mappings")
      .alias("customize") // The name in 1.10.0
      .value_name("JSON")
      .action(ArgAction::Append)
      .help_heading("LAYOUT SELECTION")
      .help("Append mappings to the end of the selected layout, e.g. `--and-mappings '{\"from\": \"CAPSLOCK\", \"to\": \"ESC\"}'`. JSON is a mapping, a list of mappings, or a whole layout. The new mappings replace any in the layout that have the same `from` keys. Repeat this option, or combine it with --and-layout-file, to append more; they are applied in the order given."),
    Arg::new("and_layout_file")
      .long("and-layout-file")
      .alias("customize-file") // The name in 1.10.0
      .value_name("FILE")
      .value_hint(ValueHint::FilePath)
      .action(ArgAction::Append)
      .help_heading("LAYOUT SELECTION")
      .help("Like --and-mappings, but read the mappings from json file FILE.")
  ]
}

/// The customizations in the order they appear on the command line.
fn find_customizations(m: &ArgMatches) -> Vec<Customization<'_>> {
  let with_indices = |id: &str| -> Vec<(usize, &str)> {
    match (m.indices_of(id), m.get_many::<String>(id)) {
      (Some(indices), Some(values)) => indices.zip(values.map(|s| s.as_str())).collect(),
      _ => vec![]
    }
  };
  
  let mut res: Vec<(usize, Customization)> =
    with_indices("and_mappings").into_iter().map(|(i, json)| (i, Customization::Inline(json)))
      .chain(with_indices("and_layout_file").into_iter().map(|(i, path)| (i, Customization::File(path))))
      .collect();
  res.sort_by_key(|(i, _)| *i);
  res.into_iter().map(|(_, c)| c).collect()
}

fn load_layout(m: &ArgMatches) -> Result<LoadedLayout, String> {
  let default_layout = m.get_one::<String>("default_layout");
  let layout_file = m.get_one::<String>("layout_file");
  let layout = match (default_layout, layout_file) {
    (None, None) => {
      Err("Error: no layout specified. Use --default-layout or --layout-file.".to_string())
    },
    (Some(_), Some(_)) => {
      Err("Error: use either --default-layout or --layout-file, not both.".to_string())
    },
    (Some(name), None) => layout_loading::load_default_layout(name),
    (None, Some(path)) => layout_loading::load_layout_from_file(path)
  }?;
  layout_loading::customize_layout(layout, &find_customizations(m))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn customizations_keep_command_line_order() {
    let m = Command::new("test").args(customization_args()).get_matches_from([
      "test", "--and-mappings", "a", "--and-layout-file", "b", "--and-mappings", "c", "--and-layout-file=d"
    ]);
    assert_eq!(find_customizations(&m), vec![
      Customization::Inline("a"), Customization::File("b"), Customization::Inline("c"), Customization::File("d")
    ]);
  }

  #[test]
  fn customization_names_from_1_10_0_still_work() {
    let m = Command::new("test").args(customization_args()).get_matches_from([
      "test", "--customize-file", "a", "--and-mappings", "b", "--customize", "c"
    ]);
    assert_eq!(find_customizations(&m), vec![
      Customization::File("a"), Customization::Inline("b"), Customization::Inline("c")
    ]);
  }
}
