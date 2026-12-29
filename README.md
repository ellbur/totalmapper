
# About

`totalmapper` is a simple utility for remapping keys using the Linux event handling system.

It is more flexible than tools like `xmodmap` and `xkb` in that it lets you use any key as a modifier, enabling more complex layouts than can be achieved with the usual combination of alts, shifts, and controls.

## Features

* Use any key as a modifier
* Use any number of modifiers
* Type several keys in a row with one key
* Write layouts in a simple JSON syntax that is easy to generate programmatically
* Run it on any Linux platform, including Chrome OS (in developer mode)
* Run it on X and Wayland and with all window managers and GUI frameworks
* Use a consistent layout across remote desktops and virtual machines
* Change repeat behavior per-key (e.g., disable repeat or repeat with a different code than the initial press)
* Prevent TYping LIke THis by making Shift only apply to one key

# Installation

## Packages

* Ubuntu amd64:
    * [`totalmapper_1.12.0-jammy_amd64.deb`](https://github.com/ellbur/totalmapper/releases/download/v1.12.0/totalmapper_1.12.0-jammy_amd64.deb)
    * [`totalmapper_1.12.0-noble_amd64.deb`](https://github.com/ellbur/totalmapper/releases/download/v1.12.0/totalmapper_1.12.0-noble_amd64.deb)
* Self-contained Linux binaries (useful for Chrome OS):
    * [`totalmapper-static-linux-amd64-1.12.0.tar.gz`](https://github.com/ellbur/totalmapper/releases/download/v1.12.0/totalmapper-static-linux-amd64-1.12.0.tar.gz)
    * [`totalmapper-static-linux-aarch64-1.12.0.tar.gz`](https://github.com/ellbur/totalmapper/releases/download/v1.12.0/totalmapper-static-linux-aarch64-1.12.0.tar.gz)

## From source

With [`cargo`](https://doc.rust-lang.org/cargo/):

    cargo build --release
    sudo cp ./target/release/totalmapper /usr/bin

## Tab completion

Tab completion for Bash and Zsh covers the subcommands, their options, and the names of the builtin layouts. The `.deb` packages include it. If you installed `totalmapper` another way, run:

```sh
sudo totalmapper install-completions
```

This installs completion for all users, under `/usr/local/share`. Without `sudo`, it installs only for you, under `~/.local/share`, and prints the lines to add to `~/.zshrc` if you use Zsh. In Bash, this needs the `bash-completion` package.

To avoid installing any files, add one of these lines to your shell's startup file instead:

```sh
eval "$(totalmapper print-completions bash)"  # in ~/.bashrc
eval "$(totalmapper print-completions zsh)"   # in ~/.zshrc, after compinit
```

# Running

## Check Permissions

To run `totalmapper` manually, make sure you have write permissions to `/dev/uinput`. Below is an example of correct permissions:

```sh
$ ls -l /dev/uinput
crw-rw----+ 1 root input 10, 223 Mar 12 22:37 /dev/uinput

$ groups
sys network power lp input
```

The `add-systemd-service` command, discussed below, will automatically create a user with the correct permissions.

## Remapping your keyboard

Try one of the builtin layouts with:

```sh
totalmapper remap --default-layout caps-for-movement --all-keyboards
```

See the list of builtin layouts with:

```sh
totalmapper list-default-layouts
```

See the JSON source for a builtin layout with:

```sh
totalmapper print-default-layout caps-for-movement
```

Draw a layout in the terminal, with one keyboard for each combination of modifiers:

```sh
totalmapper draw-layout --default-layout caps-for-movement
```

```
CAPSLOCK
+-------+----+----+----+----+----+----+----+----+----+----+----+----+------+
|       |    |    |    |    |    |    |PgUp| Up |    |    |    |    |      |
+-------++---++---++---++===++---++---++===++---++---++---++---++---+------+
|########|    |    |    |    |    |Home|Left|Down|Rght|End |    |          |
+--------+-+--+-+--+-+--+=+==+-+--+-+--+=+==+-+--+-+--+-+--+-+--+----------+
|          |    |    |    |    |    |Ctrl|    |Ctrl|    |    |             |
|          |    |    |    |    |    |Left|PgDn|Rght|    |    |             |
+----------+----+----+----+----+----+----+----+----+----+----+-------------+
```

Keys are placed as on a QWERTY keyboard and labelled with what they type on a US layout. `####` marks the held modifiers, and `====` borders the two keys with a bump (F and J on QWERTY). A blank key has no mapping for exactly that combination of modifiers. Several modifiers on one key are abbreviated to `C` (Ctrl), `S` (Shift), `A` (Alt), `M` (Meta) and `R` (right Alt). Use `--layout-file my-layout.json` to draw your own layout, and `--layer`, such as `--layer shift+symbol`, to draw a single layer.

Define your own layout (see below) and remap your keyboard with:

```sh
totalmapper remap --layout-file my-layout.json --all-keyboards
```

## Editing a layout in the terminal

Instead of writing JSON by hand, you can fill in a grid of keys. To start from a builtin layout and save to a new file:

```sh
totalmapper edit-layout my-layout.json --default-layout caps-for-movement
```

Leave out `--default-layout` to start with an empty layout, or to edit a file that already exists.

```
 my-layout.json
You are viewing the layer with the following modifiers: CAPSLOCK

  [ ] @shift  [ ] @ctrl  [ ] LEFTALT  [ ] RIGHTALT  [ ] LEFTMETA  [x] CAPSLOCK
  [ ] TAB  other...
Select and deselect modifiers above to view a different layer (arrows, Space)

Select region of keyboard to edit (arrows):
 [Letters]  F keys   Navigation   Numpad   Space row   Other

┌`───┬1───┬2───┬3───┬4───┬5───┬6───┬7───┬8───┬9───┬0───┬-───┬=───┬Backspace┐
│    │    │    │    │    │    │    │    │    │    │    │    │    │         │
│    │    │    │    │    │    │    │    │    │    │    │    │    │         │
├Tab─┴──┬Q┴──┬W┴──┬E┴──┬R┴──┬T┴──┬Y┴──┬U┴──┬I┴──┬O┴──┬P┴──┬[┴──┬]┴──┬\─────┤
│       │    │    │    │    │    │    │    │    │    │    │    │    │      │
│       │    │    │    │    │    │    │PgUp│ Up │    │    │    │    │      │
├CapsLock┬A──┴┬S──┴┬D──┴┬F──┴┬G──┴┬H──┴┬J──┴┬K──┴┬L──┴┬;──┴┬'──┴┬Enter─────┤
│        │    │    │    │    │    │    │    │    │    │    │    │          │
│########│    │    │    │    │    │Home│Left│Down│Rght│End │    │          │
├Shift───┴─┬Z─┴─┬X─┴─┬C─┴─┬V─┴─┬B─┴─┬N─┴─┬M─┴─┬,─┴─┬.─┴─┬/─┴─┬Shift────────┤
│          │    │    │    │    │    │Ctrl│    │Ctrl│    │    │             │
│          │    │    │    │    │    │Left│PgDn│Rght│    │    │             │
└──────────┴────┴────┴────┴────┴────┴────┴────┴────┴────┴────┴─────────────┘
Current mapping: pressing CAPSLOCK N types LEFTCTRL LEFT
  { "from": ["CAPSLOCK", "N"], "to": ["LEFTCTRL", "LEFT"] }

Type to edit | Del Clear | Ctrl+Z Undo | Ctrl+S Save | Ctrl+Q Quit
```

Move with the arrow keys. At the top, select the modifiers whose layer you want to see, and below that the part of the keyboard, such as the F keys or the numpad. Then move to a key and type its code:

* A character, such as `a`, `A` or `<`
* The name of a key, such as `left` or `volumeup`
* Several keys pressed together, with a space between them, such as `ctrl left`. Modifiers usually come first. <kbd>Tab</kbd> also adds another key, and before you type its name, <kbd>←</kbd> and <kbd>→</kbd> choose where it goes.
* Several keys [typed one after another](#typing-several-keys-in-a-row), with <kbd>F4</kbd> between them. A `→` shows where one ends and the next begins. To remove it, press <kbd>F4</kbd> again or <kbd>Backspace</kbd>, right after it.
* `none` to make the key do nothing
* `@` and a name, such as `@symbol`, to make the key a modifier. See [modifier aliases](#modifier-aliases).

While you type, choose from the suggestions with the arrow keys. <kbd>Enter</kbd> and <kbd>Tab</kbd> take the highlighted one.

<kbd>Delete</kbd> removes the mapping, so that the key does whatever it would do otherwise. <kbd>Ctrl</kbd> + <kbd>F</kbd> finds a key by name. <kbd>Esc</kbd> cancels what you are typing, or quits.

Mappings that you don't change stay in the file exactly as they were written. The editor can't change options such as `repeat` and `absorbing`, but it keeps them when you change a code. If you installed the systemd service, run `add-systemd-service` again after changing the file.

## Customizing a layout

To change a few keys of a builtin layout without copying the whole thing, append your own mappings to it with `--and-mappings`:

```sh
totalmapper remap --default-layout caps-for-movement --and-mappings '{"from": ["CAPSLOCK", "Q"], "to": "ESC"}' --all-keyboards
```

Or put them in a file and use `--and-layout-file`:

```sh
totalmapper remap --default-layout caps-for-movement --and-layout-file my-changes.json --all-keyboards
```

Both options take a single mapping, a list of mappings (`[{...}, {...}]`), or a whole layout (`{"mappings": [...]}`), using the syntax described [below](#defining-layouts). You can repeat and combine them. They also work with `--layout-file`, and with the `draw-layout` and `add-systemd-service` commands. `add-systemd-service` saves a copy of the result, so run it again after changing your file.

In version 1.10.0 these options were called `--customize` and `--customize-file`. Those names still work.

Customizations behave exactly as if you had added them to the end of the layout, in the order given:

* You can use the aliases that the layout defines, such as `@symbol`.
* A customization with the same `from` keys as a mapping in the layout replaces it.
* Mappings that only set `repeat`, which `super-dvorak` uses for some keys, still apply. To undo one, add for example `{"from": "J", "repeat": "Normal"}`.

# Running automatically

## systemd Service

If your system uses `systemd`, you can add a `udev` rule that will automatically run `totalmapper` whenever a new keyboard is plugged in:

```sh
sudo totalmapper add-systemd-service --default-layout caps-for-movement
```

This will install a service definition in `/etc/systemd/system/totalmapper@.service` that will run `totalmapper` under a new user (`totalmapper`) in the `input` group.

If you have a keyboard that you do not want to be remapped, you can exclude it with the `--exclude` option, which takes a glob-like pattern. First, use `totalmapper list-keyboards` to find the name of the keyboard you want to exclude:

```sh
$ totalmapper list-keyboards
AT Translated Set 2 keyboard: /dev/input/event4
```

Then, use the `--exclude` option to exclude it:

```sh
sudo totalmapper add-systemd-service --default-layout caps-for-movement --exclude 'AT Translated Set 2 keyboard'
```

### Virtual keyboards

Some programs, such as remote desktops, VR streaming and transcription software, type through a virtual keyboard. `totalmapper` does not remap virtual keyboards unless you ask it to, because that would garble the text that, for example, transcription software types. `totalmapper list-keyboards` lists them in a separate section:

```sh
$ totalmapper list-keyboards
AT Translated Set 2 keyboard: /dev/input/event4

Virtual keyboards (created by software):
  PICO Connect Virtual Keyboard: /dev/input/event31
...
```

To remap virtual keyboards too, add one of these options to `add-systemd-service`:

* `--include-virtual-by-pattern 'PICO Connect*'` includes the virtual keyboards with matching names. You can repeat it.
* `--include-all-virtual` includes all virtual keyboards, except `totalmapper`'s own.
* `--dev-file /dev/input/event31` includes that device whatever it is, even if `totalmapper` does not think it is a keyboard. The device must be connected when you run the command. Because the number in its path can change, the `udev` rule recognizes it by its name, IDs and keys, or by the link if you give a path in `/dev/input/by-id/` or `/dev/input/by-path/`.

`--exclude` wins over the two `--include` options, but not over `--dev-file`.

When you run `add-systemd-service`, it tells you about virtual keyboards that will not be remapped. That includes ones that are not connected now but appear in the kernel log of the last 30 days.

The two `--include` options also work with `totalmapper remap`, together with `--all-keyboards` or `--auto-all-keyboards`. `totalmapper remap --dev-file` remaps whatever device you name, unless you add `--only-if-keyboard` or `--exclude`.

### If the default udev rule is unreliable

On some computers the `udev` rule does not reliably start `totalmapper` for every keyboard. If that happens, use `--auto-all-keyboards`:

```sh
sudo totalmapper add-systemd-service --default-layout caps-for-movement --auto-all-keyboards --and-start
```

Instead of a `udev` rule that starts one service per keyboard, this installs a single service, `totalmapper-auto.service`, that starts at boot and watches `/dev/input` for keyboards itself. `--exclude`, `--include-virtual-by-pattern` and `--include-all-virtual` work the same way, but `--dev-file` is not available.

Running `add-systemd-service` again with or without `--auto-all-keyboards` switches between the two: the old service is stopped and its files are removed. Without `--and-start`, your keyboards may stay unmapped after switching until you reboot or plug them in again.

## Without systemd

If your system does not use `systemd` (such as Chrome OS), you can have `totalmapper` monitor for new keyboards itself:

```sh
totalmapper remap --default-layout caps-for-movement --auto-all-keyboards
```

# Defining layouts

## Examples

Examples can be found using `totalmapper list-default-layouts` and `totalmapper print-default-layout <name>`.

## Basic Structure

Layouts are defined with a simple JSON syntax:

```json
{
  "mappings": [
    { "from": [ "CAPSLOCK" ], "to": [] },
    { "from": [ "CAPSLOCK", "J" ], "to": [ "LEFT" ] },
    { "from": [ "CAPSLOCK", "I" ], "to": [ "UP" ] },
    { "from": [ "CAPSLOCK", "K" ], "to": [ "DOWN" ] },
    { "from": [ "CAPSLOCK", "L" ], "to": [ "RIGHT" ] },
    { "from": [ "CAPSLOCK", "H" ], "to": [ "HOME" ] },
    { "from": [ "CAPSLOCK", "SEMICOLON" ], "to": [ "END" ] },
    { "from": [ "CAPSLOCK", "U" ], "to": [ "PAGEUP" ] },
    { "from": [ "CAPSLOCK", "M" ], "to": [ "PAGEDOWN" ] },
    { "from": [ "CAPSLOCK", "N" ], "to": [ "LEFTCTRL", "LEFT" ] },
    { "from": [ "CAPSLOCK", "COMMA" ], "to": [ "LEFTCTRL", "RIGHT" ] }
  ]
}
```

The names of keys are taken from [the Linux header](https://github.com/torvalds/linux/blob/master/include/uapi/linux/input-event-codes.h), minus the `KEY_` prefix. Some keys you may not expect are:

* The backtick/tilde key is called `“GRAVE”`.
* The left and right “windows” keys are `“LEFTMETA”` and `“RIGHTMETA”`.
* The menu key (usually between the right “windows” and Ctrl keys) is `“COMPOSE”`, not `“MENU”`, which is a different key.
* The period is `“DOT”`.
* The single quote is `“APOSTROPHE”`.

You can use any key as a modifier. You don't have to tell totalmapper which keys are modifiers; simply creating a mapping that uses the key in combination with another makes it act like a modifier.

Be careful that if you want to use a key as a modifier that normally has another function, you will want to map the key by itself to `[]`, as in the example above.

## Key names on non-QWERTY keyboards

The key names used to define JSON mappings correspond to kernel constants for keycodes. Typically, these names correspond to a physical QWERTY layout even if the labels on your keyboard are not QWERTY and even if you have set a non-QWERTY layout in X or Wayland.

Because of this, JSON mappings usually *must* be defined using labels that correspond to a QWERTY layout regardless of which layout you have configured (e.g. Coleman, Dvorak).

For example, the following mapping would trigger when pressing the key that maps to the character `H` in a Dvorak layout ([keycode 36](https://github.com/torvalds/linux/blob/master/include/uapi/linux/input-event-codes.h#L111)) because it maps to the character `J` in a QWERTY layout:

```json
{ "from": [ "J" ], "to": [ "DOWN" ] }
```

To figure out what keycodes your keyboard uses, you may use `evtest`.

## Remapping

A basic mapping maps some combination of keys to another combination of keys:

```json
{ "from" : ["LEFTCTRL", "C"], "to": ["LEFTALT", "1"] }
```

The above mapping will be triggered when the user presses the left control key and then taps the 'C' key, and will make it as if the left alt were pressed while tapping '1'.

### When several mappings match

If more than one mapping matches the keys being held, the more specific one wins, wherever it is in the layout. A mapping is more specific than another if it has all of the other's `from` keys and at least one more:

```json
{
  "mappings": [
    { "from": ["TAB", "J"], "to": "LEFT" },
    { "from": "J", "to": "H" }
  ]
}
```

Here <kbd>Tab</kbd> + <kbd>J</kbd> gives Left, and <kbd>J</kbd> with any other key held, or on its own, gives <kbd>H</kbd>.

If neither mapping is more specific, the one later in the layout wins. That is the case when both have the same `from` keys, and when each has a key that the other doesn't, such as `["TAB", "J"]` and `["CAPSLOCK", "J"]` with both <kbd>Tab</kbd> and <kbd>Caps Lock</kbd> held.

### Typing several keys in a row

The keys in `to` are pressed together. To type keys one after another, use `sequence`. This makes <kbd>Caps Lock</kbd> + <kbd>.</kbd> type `...`:

```json
{ "from": ["CAPSLOCK", "DOT"], "to": {"sequence": ["DOT", "DOT", "DOT"]}, "repeat": "Disabled" }
```

Each step is a key or a combination of keys, written as in an ordinary `to`. This types `Hi!`:

```json
{ "from": "F9", "to": {"sequence": [["LEFTSHIFT", "H"], "I", ["LEFTSHIFT", "1"]]}, "repeat": "Disabled" }
```

* All steps are typed as soon as you press the key. The last one stays pressed until you release the key, so if you hold it, only the last step repeats. Use `"repeat": "Disabled"` to prevent that.
* Modifiers in `from` only apply to the steps that name them. Any other modifier that you hold, such as <kbd>Ctrl</kbd>, applies to every step.
* `sequence` can't be combined with `row`, or used in the `keys` of a `Special` repeat.
* The keys are sent without delays, so a program may miss some of a very long sequence.

## Shorthands

As of version 1.4, `totalmapper` supports shorthands for common remapping situations.

### Remapping an Entire Row

You can remap an entire row of keys using the shorthand `{ "from": {"row": <rowname>}, "to": {"letters": <letters>} }`. For example:

```json
{
  "mappings": [
    { "from": {"row": "A"}, "to": {"letters": "aoeu"} }
  ]
}
```

The above example is equivalent to the following individual mappings:

```json
{
  "mappings": [
    { "from": "A", "to": "A" },
    { "from": "S", "to": "O" },
    { "from": "D", "to": "E" },
    { "from": "F", "to": "U" }
  ]
}
```

This shorthand can be combined with modifiers like so:

```json
{
  "mappings": [
    { "from": ["CAPSLOCK", {"row": "A"}], "to": {"letters": "=+-"} }
  ]
}
```

This is equivalent to:

```json
{
  "mappings": [
    { "from": ["CAPSLOCK", "A"], "to": "EQUAL" },
    { "from": ["CAPSLOCK", "O"], "to": ["LEFTSHIFT", "EQUAL"] },
    { "from": ["CAPSLOCK", "U"], "to": "MINUS" }
  ]
}
```

Note that in the above example, using `“letters”` automatically includes the `“LEFTSHIFT”` necessary to make the `+` symbol on a US QWERTY keyboard.

The available rows are the following rows on a US QWERTY keyboard:

* ```“`”``` - The row starting with `“GRAVE”`. You can also use use `“1”` to refer to this row but starting with the `“1”` key.
* `“Q”` - The row starting with `“Q”`.
* `“A”` - The row starting with `“A”`.
* `“Z”` - The row starting with `“Z”`.

### Modifier Aliases

If you have layouts that use the <kbd>Shift</kbd> keys, it can be tedious to duplicate each mapping for `“LEFTSHIFT”` and `“RIGHTSHIFT”`. Instead, you can use an alias, which is any word starting with `@`:

```json
{
  "mappings": [
    { "from": "LEFTSHIFT", "to": "@shift" },
    { "from": "RIGHTSHIFT", "to": "@shift" },
    { "from": ["@shift", "SPACE"], "to": "BACKSPACE" }
  ]
}
```

See the `super-dvorak` default layout for an example that makes heavy use of aliases.

## If your physical keyboard has non-English symbols

`totalmapper` works with keycodes, not key symbols. There are many more symbols than keycodes. For example, `a` and `A` are separate symbols, but in keycodes, `A` is just <kbd>Shift</kbd> + <kbd>A</kbd>. 

Typically on Linux, the mapping between keycodes and symbols is defined through a system like [XKB](https://wiki.archlinux.org/title/X_keyboard_extension). You can use XKB and `totalmapper` together: `totalmapper` will remap keycodes, and XKB will apply the appropriate symbols to the resulting keycodes.

If your keyboard has non-English symbols on it (such as ñ, ü, ㄴㄷㄹㅁ, or д), `totalmapper` will remap those key *codes* the same as it remaps any other key *codes*—without regard for the symbols they stand for.

To figure out what keycodes correspond to your physical keys, you can inspect your keyboard device with `evtest`. Here is an example output from `evtest /dev/input/event2`:

    Event: time 1623709383.272708, type 4 (EV_MSC), code 4 (MSC_SCAN), value 40
    Event: time 1623709383.272708, type 1 (EV_KEY), code 64 (KEY_F6), value 0
    Event: time 1623709383.272708, -------------- SYN_REPORT ------------
    Event: time 1623709403.107286, type 4 (EV_MSC), code 4 (MSC_SCAN), value 1e
    Event: time 1623709403.107286, type 1 (EV_KEY), code 30 (KEY_A), value 1
    Event: time 1623709403.107286, -------------- SYN_REPORT ------------
    Event: time 1623709403.240861, type 4 (EV_MSC), code 4 (MSC_SCAN), value 1e
    Event: time 1623709403.240861, type 1 (EV_KEY), code 30 (KEY_A), value 0
    Event: time 1623709403.240861, -------------- SYN_REPORT ------------
    Event: time 1623709405.606143, type 4 (EV_MSC), code 4 (MSC_SCAN), value 1f
    Event: time 1623709405.606143, type 1 (EV_KEY), code 31 (KEY_S), value 1
    Event: time 1623709405.606143, -------------- SYN_REPORT ------------
    Event: time 1623709405.722982, type 4 (EV_MSC), code 4 (MSC_SCAN), value 1f
    Event: time 1623709405.722982, type 1 (EV_KEY), code 31 (KEY_S), value 0

The `KEY_` part tells you what keycode was typed. Remove the `KEY_` prefix and you can use it as a key in `totalmapper`.

## Typing non-US-QWERTY symbols

Because `totalmapper` only works with keycodes, it can’t directly produce non-US-QWERTY symbols. However, `totalmapper` can work alongside utilities like `xkb` that can translate key*codes* to a wide variety of symbols.

As an example, I like to have the section symbol (§) on my keyboard. `totalmapper` cannot directly produce this symbol because there is no `"§"` key on a standard US QWERTY keyboard. So, I use the following technique:

In my `xkb` layout file, I include an <kbd>AltGr</kbd> key (also known as an `ISO_Level3_Shift`) as the right <kbd>Alt</kbd> key:

```xkb
key <RALT> { type[Group1]="ONE_LEVEL", symbols[Group1] = [ ISO_Level3_Shift ] };
```

Also in my `xkb` layout file, I remap <kbd>AltGr</kbd> + <kbd>S</kbd> to `“$”`:

```xkb
key <AC02> {
  type = "FOUR_LEVEL_ALPHABETIC",
  symbols[Group1] = [ s, S, section, section ]
};
```

Then, in my `totalmapper` layout file, I remap the appropriate keys to produce the <kbd>AltGr</kbd> + <kbd>S</kbd> combination:

```json
{
  "mappings": [
    { "from": "LEFTSHIFT", "to": "@shift" },
    { "from": "RIGHTSHIFT", "to": "@shift" },
    { "from": "CAPSLOCK", "to": "@symbol" },
    { "from": "RIGHTALT", "to": "@symbol" },
    { "from": ["@symbol", "@shift", "S"], "to": ["RIGHTALT", "S"] }
  ]
}
```

## Customizing repeat behavior

### Disabling repeat

You can use `totalmapper` to make specific keys or combinations of keys not repeat:

```json
{ "from": [ "RIGHTSHIFT", "SLASH" ], "to": [ "LEFTSHIFT", "Z" ], "repeat": "Disabled" }
```

### Changing the repeat code

You can make a key repeat with a different code than the initial press:

```json
{ "from": [ "SEMICOLON" ], "to": [ "S" ], "repeat": { "Special": { "keys": ["F21"], "delay_ms": 180, "interval_ms": 30 } } }
```

This will cause the first press of the <kbd>;</kbd> key to generate the code for <kbd>S</kbd>, but, if held down, the repeat code will be <kbd>F21</kbd>. This can be used to make a key that repeats in some apps but not others by configuring how those apps treat the repeat code. I personally use it to make Vim movement letters (h, j, k, l) only repeat in Vim normal mode.  

## Preventing extra Shift

If you're like me, you have a tendancy to HOld DOwn SHift TOo LOong, resulting in WOrds LIke THis. `totalmapper` can be used to make a modifier only apply to a single key stroke:

```json
 { "from": [ "LEFTSHIFT", "L" ], "to": [ "LEFTSHIFT", "N" ], "absorbing": [ "LEFTSHIFT" ] }
```

The `absorbing` option tells `totalmapper` that after it applies this mapping, it should "absorb" the `LEFTSHIFT` modifier so that it is not used for any subsequent keypresses.

### Exceptions to absorbing

Sometimes you *do* want to keep holding Shift for a particular next key, for example to type `<>` without lifting Shift. Use the object form of `absorbing` with `except_next`:

```json
{ "from": ["@shift", "COMMA"], "to": ["@shift", "COMMA"],
  "absorbing": { "modifiers": "@shift", "except_next": ["DOT"] } }
```

With this mapping, holding Shift and typing <kbd>,</kbd> <kbd>.</kbd> gives `<>`, but <kbd>,</kbd> <kbd>A</kbd> gives `<a`. Both `modifiers` and `except_next` take a single key or a list. `except_next` names physical keys, like the last key of `from`.

Exceptions only apply to the key typed *immediately* after the mapping. What happens after that is up to the mapping the next key triggers: if it has its own `absorbing`, its own exceptions apply; if it has no `absorbing`, the modifier is no longer absorbed. Pressing the same key again is always an exception, so <kbd>Shift</kbd> + <kbd>,</kbd> <kbd>,</kbd> gives `<<`.

## Requiring a fresh modifier

Some chords are risky to trigger by accident. For example, if <kbd>Tab</kbd> + <kbd>Space</kbd> types Enter, you might hit Enter by mistake while navigating with <kbd>Tab</kbd> held down. To guard against that, use `requires_fresh`:

```json
{ "from": ["@movement", "SPACE"], "to": "ENTER", "requires_fresh": "@movement" }
```

A modifier is *fresh* if no other key has been pressed since it went down. The keys in the mapping's own `from` don't count, and neither does pressing the same final key again. If the modifier isn't fresh, the mapping is skipped. With the mapping above:

* <kbd>Tab</kbd> + <kbd>Space</kbd> gives Enter.
* <kbd>Tab</kbd> + <kbd>Space</kbd>, <kbd>Space</kbd> gives two Enters.
* <kbd>Tab</kbd> + <kbd>J</kbd>, <kbd>Space</kbd> (with <kbd>Tab</kbd> still held) gives a plain space.

Because only keys outside `from` count against freshness, a mapping like `["@shift", "@movement", "SPACE"]` works whether <kbd>Shift</kbd> is pressed before or after <kbd>Tab</kbd>. `requires_fresh` takes a single modifier or a list, and each one must appear in `from`.

# On Chrome OS

The self-contained packages will run on Intel or ARM chromebooks in developer mode. There is no need to install crouton. The binary must be copied to a filesystem that allows code execution, such as `/usr/local/bin`.

The `chronos` user is part of the `input` group but not the `uinput` group. You can fix this problem with:

```bash
sudo chown root:input /dev/uinput
```

On some devices, the remapped keyboard will not automatically disable in tablet mode, which is annoying. Use the `--tablet-mode-switch-device` option to have totalmapper read the tablet mode switch device and turn itself off:

    totalmapper remap --dev-file /dev/input/event2 --tablet-mode-switch-device /dev/input/event5 --default-layout caps-for-movement

You can inspect devices under `/dev/input` with `evtest` to find your tablet mode switch.
