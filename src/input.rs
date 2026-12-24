//! Mouse and keyboard of a viewer, as virtual devices of the compositor.
//!
//! Keys are physical keys, numbered as in linux/input-event-codes.h. The host's own keymap gives them their meaning.
use anyhow::{Context, Result, ensure};
use rustix::fs::{MemfdFlags, memfd_create};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::process::Command;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

/// Positions on the screen go from 0 to this.
pub const EXTENT: u32 = 65535;
/// From KEY_ESC to KEY_MICMUTE. The numbers after that are no keys of a keyboard.
const KEYS: std::ops::RangeInclusive<u32> = 1..=248;
/// From BTN_LEFT to BTN_TASK.
const BUTTONS: std::ops::RangeInclusive<u32> = 0x110..=0x117;
/// How far one notch of a mouse wheel scrolls.
const NOTCH: f64 = 15.0;

/// Modifier keys and their bits, which are the same in every keymap that xkeyboard-config makes.
const MODIFIERS: [(u32, u32); 8] = [
    (42, 1),    // left shift
    (54, 1),    // right shift
    (29, 4),    // left control
    (97, 4),    // right control
    (56, 8),    // left alt
    (100, 128), // right alt, which is the third level where a layout has one
    (125, 64),  // left super
    (126, 64),  // right super
];

#[derive(Default)]
struct State {
    outputs: Vec<(wl_output::WlOutput, String)>,
    keymap: Option<(OwnedFd, u32)>,
}

pub struct Input {
    queue: EventQueue<State>,
    state: State,
    pointer: ZwlrVirtualPointerV1,
    keyboard: ZwpVirtualKeyboardV1,
    keys: BTreeSet<u32>,
    buttons: BTreeSet<u32>,
}

/// Milliseconds with no particular start, as Wayland wants for input.
fn time() -> u32 {
    (crate::capture::now() / 1_000_000) as u32
}

/// The keymap from Hyprland's settings, for a computer without a keyboard. Only a keyboard would bring its own.
fn configured_keymap() -> Result<(OwnedFd, u32)> {
    let mut compile = Command::new("xkbcli");
    compile.arg("compile-keymap");
    for part in ["rules", "model", "layout", "variant", "options"] {
        let answer = Command::new("hyprctl").args(["getoption", &format!("input:kb_{part}")]).output()?;
        let answer = String::from_utf8_lossy(&answer.stdout).into_owned();
        if let Some(value) = setting(&answer) {
            compile.args([format!("--{part}"), value.to_owned()]);
        }
    }
    let output = compile.output().context("cannot start xkbcli")?;
    ensure!(output.status.success(), "xkbcli: {}", String::from_utf8_lossy(&output.stderr).trim());
    let mut keymap = output.stdout;
    keymap.push(0);
    let file = memfd_create("skylight-keymap", MemfdFlags::CLOEXEC)?;
    File::from(file.try_clone()?).write_all(&keymap)?;
    Ok((file, keymap.len() as u32))
}

/// The text in an answer of `hyprctl getoption`, if there is one.
fn setting(answer: &str) -> Option<&str> {
    let value = answer.lines().find_map(|l| l.trim_start().strip_prefix("str: "))?.trim();
    (!value.is_empty() && value != "[[EMPTY]]").then_some(value)
}

impl Input {
    /// Positions will be relative to this output.
    // ponytail: takes the keymap once; a layout that is switched later counts from the next viewer on
    pub fn new(output: &str) -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
        let pointers: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 2..=2, ()).context("the compositor has no virtual pointer")?;
        let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ()).context("the compositor has no virtual keyboard")?;
        for global in globals.contents().clone_list() {
            if global.interface == wl_output::WlOutput::interface().name {
                globals.registry().bind::<wl_output::WlOutput, _, _>(global.name, 4, &qh, ());
            }
        }
        let real = seat.get_keyboard(&qh, ());
        let mut state = State::default();
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        real.release();
        let (output, _) = state
            .outputs
            .iter()
            .find(|(_, n)| n == output)
            .with_context(|| format!("no output {output}"))?;
        let pointer = pointers.create_virtual_pointer_with_output(Some(&seat), Some(output), &qh, ());
        let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
        if state.keymap.is_none() {
            state.keymap = Some(configured_keymap().context("no keyboard is connected, and its layout is not known")?);
        }
        let (keymap, size) = state.keymap.as_ref().unwrap();
        keyboard.keymap(wl_keyboard::KeymapFormat::XkbV1 as u32, keymap.as_fd(), *size);
        queue.roundtrip(&mut state)?;
        Ok(Self {
            queue,
            state,
            pointer,
            keyboard,
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
        })
    }

    pub fn move_to(&mut self, x: u32, y: u32) -> Result<()> {
        self.pointer.motion_absolute(time(), x.min(EXTENT), y.min(EXTENT), EXTENT, EXTENT);
        self.pointer.frame();
        self.flush()
    }

    pub fn button(&mut self, button: u32, down: bool) -> Result<()> {
        ensure!(BUTTONS.contains(&button), "sent an unknown button");
        let changed = if down {
            self.buttons.insert(button)
        } else {
            self.buttons.remove(&button)
        };
        if changed {
            let state = if down {
                wl_pointer::ButtonState::Pressed
            } else {
                wl_pointer::ButtonState::Released
            };
            self.pointer.button(time(), button, state);
            self.pointer.frame();
        }
        self.flush()
    }

    /// Scroll right and down by this many notches of a mouse wheel.
    pub fn scroll(&mut self, right: f64, down: f64) -> Result<()> {
        for (axis, notches) in [(wl_pointer::Axis::HorizontalScroll, right), (wl_pointer::Axis::VerticalScroll, down)] {
            ensure!(notches.abs() <= 100.0, "sent a wrong distance"); // also refuses NaN
            if notches == 0.0 {
                continue;
            }
            if notches.fract() == 0.0 {
                self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
                self.pointer.axis_discrete(time(), axis, notches * NOTCH, notches as i32);
            } else {
                self.pointer.axis_source(wl_pointer::AxisSource::Continuous);
                self.pointer.axis(time(), axis, notches * NOTCH);
            }
            self.pointer.frame();
        }
        self.flush()
    }

    pub fn key(&mut self, key: u32, down: bool) -> Result<()> {
        ensure!(KEYS.contains(&key), "sent an unknown key");
        let changed = if down { self.keys.insert(key) } else { self.keys.remove(&key) };
        if changed {
            self.keyboard.key(time(), key, down as u32);
            if MODIFIERS.iter().any(|m| m.0 == key) {
                let held = MODIFIERS.iter().filter(|m| self.keys.contains(&m.0)).fold(0, |all, m| all | m.1);
                self.keyboard.modifiers(held, 0, 0, 0);
            }
        }
        self.flush()
    }

    /// Let go of everything, for when the viewer can no longer do it.
    pub fn release_all(&mut self) -> Result<()> {
        for key in self.keys.clone() {
            self.key(key, false)?;
        }
        for button in self.buttons.clone() {
            self.button(button, false)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        // Nothing that the compositor says matters here, but it must not pile up.
        if let Some(guard) = self.queue.prepare_read() {
            let _ = guard.read();
        }
        self.queue.dispatch_pending(&mut self.state)?;
        match self.queue.flush() {
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()), // goes out with the next one
            result => result.context("the compositor is gone"),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.release_all();
        self.pointer.destroy();
        self.keyboard.destroy();
        let _ = self.queue.flush();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(state: &mut Self, output: &wl_output::WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            state.outputs.push((output.clone(), name));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Keymap { format, fd, size } = event
            && format == WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)
        {
            state.keymap = Some((fd, size));
        }
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_setting() {
        assert_eq!(super::setting("str: us,de\nset: true\n"), Some("us,de"));
        assert_eq!(super::setting("str: \nset: false\n"), None);
        assert_eq!(super::setting("str: [[EMPTY]]\nset: false\n"), None);
        assert_eq!(super::setting("no such option"), None);
    }
}
