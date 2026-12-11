// SPDX-License-Identifier: GPL-2.0-only
use std::fs::{File, OpenOptions, read_dir, read_to_string};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use evdev::raw_stream::RawDevice;
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Axis, AttributeSet, EventType, InputEvent, KeyCode as Key,
    UinputAbsSetup,
};

use crate::gesture::{Frame, Layout, Point, Slot, key_zones, keys_for};

const HID_PREFIX: &str = "0018:093A:300C.";
const PAD_NAME: &str = "ASUP1415:00 093A:300C Touchpad";
const UINPUT: &str = "/dev/uinput";

pub struct Nodes {
    pub event: PathBuf,
    pub hid: PathBuf,
}

impl Nodes {
    pub fn find() -> io::Result<Self> {
        let model = read_to_string("/sys/class/dmi/id/product_name")?;
        if model.trim() != "ASUS Zenbook 14 UX3405CA_UX3405CA" {
            return Err(io::Error::other(format!(
                "unsupported laptop: {}",
                model.trim()
            )));
        }
        for entry in read_dir("/sys/bus/hid/devices")? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with(HID_PREFIX) {
                continue;
            }
            for input in children(&entry.path().join("input"), "input")? {
                if read_to_string(input.join("name"))?.trim() == PAD_NAME
                    && let Some(event) = children(&input, "event")?.into_iter().next()
                    && let Some(hid) = children(&entry.path().join("hidraw"), "hidraw")?
                        .into_iter()
                        .next()
                {
                    return Ok(Self {
                        event: Path::new("/dev/input").join(event.file_name().unwrap()),
                        hid: Path::new("/dev").join(hid.file_name().unwrap()),
                    });
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("touchpad {PAD_NAME} not found"),
        ))
    }

    pub fn source(&self) -> io::Result<RawDevice> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.event)
            .map_err(|error| path_error(&self.event, error))?;
        RawDevice::from_fd(file.into())
    }

    pub fn check(&self) -> io::Result<()> {
        let source = self.source()?;
        let (_, layout, frame, _) = pad_state(&source)?;
        Backlight::open(&self.hid)?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(UINPUT)
            .map_err(|error| path_error(Path::new(UINPUT), error))?;
        println!(
            "{} × {}, {} multitouch slots; access OK",
            layout.width,
            layout.height,
            frame.slots.len()
        );
        Ok(())
    }
}

fn children(path: &Path, prefix: &str) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(suffix) = name.to_string_lossy().strip_prefix(prefix)
            && !suffix.is_empty()
            && suffix.bytes().all(|byte| byte.is_ascii_digit())
        {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

fn path_error(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

pub struct Backlight {
    hid: File,
    lit: bool,
}

impl Backlight {
    pub fn open(path: &Path) -> io::Result<Self> {
        let hid = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| path_error(path, error))?;
        Ok(Self { hid, lit: false })
    }

    pub fn lock(&self) -> io::Result<()> {
        // This kernel lock is released when the process closes the HID descriptor.
        if unsafe { libc::flock(self.hid.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn set(&mut self, level: u8) -> io::Result<()> {
        if level == 0 {
            self.report(0)?;
            self.lit = false;
        } else {
            self.lit = true;
            self.report(0x01)?;
            self.report(0x40 + level)?;
        }
        Ok(())
    }

    fn report(&self, value: u8) -> io::Result<()> {
        // UX3405CA vendor feature report 0x0d. Use HIDIOCSFEATURE(5) through
        // the bound kernel driver. The i2c-hid driver owns the bus transaction.
        let mut bytes = [0x0d_u8, 0x14, 0x03, value, 0xad];
        let result = unsafe { libc::ioctl(self.hid.as_raw_fd(), 0xc0054806, bytes.as_mut_ptr()) };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        if result as usize != bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "short HID feature report",
            ));
        }
        Ok(())
    }
}

impl Drop for Backlight {
    fn drop(&mut self) {
        if self.lit {
            let _ = self.set(0);
        }
    }
}

type Axes = Vec<(Axis, AbsInfo)>;

pub fn pad_state(source: &RawDevice) -> io::Result<(Axes, Layout, Frame, usize)> {
    let axes: Axes = source.get_absinfo()?.collect();
    let axis = |code| {
        axes.iter()
            .find(|(axis, _)| *axis == code)
            .map(|(_, info)| *info)
            .ok_or_else(|| io::Error::other(format!("missing axis {code:?}")))
    };
    let x = axis(Axis::ABS_MT_POSITION_X)?;
    let y = axis(Axis::ABS_MT_POSITION_Y)?;
    let slots = axis(Axis::ABS_MT_SLOT)?;
    let layout = Layout {
        min_x: x.minimum(),
        min_y: y.minimum(),
        width: x.maximum() - x.minimum(),
        height: y.maximum() - y.minimum(),
    };
    if !(3500..=4500).contains(&layout.width)
        || !(1950..=2600).contains(&layout.height)
        || slots.minimum() != 0
        || !(1..=15).contains(&slots.maximum())
        || !(0..=slots.maximum()).contains(&slots.value())
    {
        return Err(io::Error::other("unexpected touchpad geometry"));
    }
    let count = slots.maximum() as usize + 1;
    let ids = slot_values(source, Axis::ABS_MT_TRACKING_ID, count)?;
    let xs = slot_values(source, Axis::ABS_MT_POSITION_X, count)?;
    let ys = slot_values(source, Axis::ABS_MT_POSITION_Y, count)?;
    let tools = slot_values(source, Axis::ABS_MT_TOOL_TYPE, count)?;
    let frame = Frame {
        slots: (0..count)
            .map(|i| Slot {
                id: ids[i],
                point: Point { x: xs[i], y: ys[i] },
                tool: tools[i],
            })
            .collect(),
        clicked: source.get_key_state()?.contains(Key::BTN_LEFT),
    };
    Ok((axes, layout, frame, slots.value() as usize))
}

fn slot_values(source: &RawDevice, axis: Axis, count: usize) -> io::Result<Vec<i32>> {
    let mut data = vec![0_i32; count + 1];
    data[0] = i32::from(axis.0);
    // EVIOCGMTSLOTS: code followed by one i32 for every supported slot.
    let request = 0x8000450a | ((std::mem::size_of_val(data.as_slice()) as libc::c_ulong) << 16);
    if unsafe { libc::ioctl(source.as_raw_fd(), request, data.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(data.split_off(1))
}

pub fn poll_source(source: &RawDevice, timeout: Option<Duration>) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: source.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = timeout.map_or(1000, |time| (time.as_millis() + 1).min(1000) as i32);
    // Poll exactly one descriptor owned by `source`. Signals interrupt the wait.
    if unsafe { libc::poll(&mut fd, 1, millis) } < 0 {
        return Err(io::Error::last_os_error());
    }
    if fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Err(io::Error::other("touchpad disconnected"));
    }
    Ok(fd.revents & libc::POLLIN != 0)
}

pub fn keyboard() -> io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<Key>::new();
    // udev recognizes a keyboard from its standard key capabilities. Only the
    // keys in the NumberPad grid are emitted.
    for code in 1..=31 {
        keys.insert(Key::new(code));
    }
    for zone in key_zones() {
        for key in keys_for(&zone) {
            keys.insert(*key);
        }
    }
    VirtualDevice::builder()?
        .name("ASUS UX3405CA NumberPad")
        .with_keys(&keys)?
        .build()
}

const TOOL_KEYS: [Key; 5] = [
    Key::BTN_TOOL_FINGER,
    Key::BTN_TOOL_DOUBLETAP,
    Key::BTN_TOOL_TRIPLETAP,
    Key::BTN_TOOL_QUADTAP,
    Key::BTN_TOOL_QUINTTAP,
];

pub struct Pointer {
    device: VirtualDevice,
    previous: Frame,
}

impl Pointer {
    pub fn new(source: &RawDevice, path: &Path, axes: Axes, frame: &Frame) -> io::Result<Self> {
        let keys = source
            .supported_keys()
            .ok_or_else(|| io::Error::other("touchpad lacks button capabilities"))?;
        let mut builder = VirtualDevice::builder()?
            .name("ASUS UX3405CA NumberPad pointer")
            .input_id(source.input_id())
            .with_keys(keys)?
            .with_properties(source.properties())?;
        let properties = Command::new("udevadm")
            .args(["info", "--query=property", "--name"])
            .arg(path)
            .output()
            .ok()
            .filter(|output| output.status.success());
        let properties = properties
            .as_ref()
            .map(|output| String::from_utf8_lossy(&output.stdout));
        for (axis, info) in axes {
            let fuzz = properties
                .as_deref()
                .and_then(|props| matching_fuzz(axis, props))
                .unwrap_or(info.fuzz());
            let value = if axis == Axis::ABS_MT_TRACKING_ID {
                -1
            } else {
                info.value()
            };
            let info = AbsInfo::new(
                value,
                info.minimum(),
                info.maximum(),
                fuzz,
                info.flat(),
                info.resolution(),
            );
            builder = builder.with_absolute_axis(&UinputAbsSetup::new(axis, info))?;
        }
        let mut previous = frame.clone();
        previous.clicked = false;
        for slot in &mut previous.slots {
            slot.id = -1;
        }
        Ok(Self {
            device: builder.build()?,
            previous,
        })
    }

    pub fn send(&mut self, frame: &Frame) -> io::Result<()> {
        let events = pointer_events(&self.previous, frame);
        self.device.emit(&events)?;
        self.previous.clone_from(frame);
        Ok(())
    }
}

fn matching_fuzz(axis: Axis, properties: &str) -> Option<i32> {
    let stored = format!("LIBINPUT_FUZZ_{:02X}=", axis.0);
    let hwdb = format!("EVDEV_ABS_{:02X}=", axis.0);
    properties
        .lines()
        .find_map(|line| line.strip_prefix(&stored)?.parse().ok())
        .or_else(|| {
            properties
                .lines()
                .find_map(|line| line.strip_prefix(&hwdb)?.split(':').nth(3)?.parse().ok())
        })
}

fn pointer_events(previous: &Frame, frame: &Frame) -> Vec<InputEvent> {
    let mut events = Vec::with_capacity(8 + 5 * frame.slots.len());
    let count = frame.slots.iter().filter(|slot| slot.id >= 0).count();
    events.push(key_event(Key::BTN_TOUCH, count > 0));
    for (index, (current, old)) in frame.slots.iter().zip(&previous.slots).enumerate() {
        if current.id < 0 && old.id < 0 {
            continue;
        }
        events.push(abs_event(Axis::ABS_MT_SLOT, index as i32));
        events.push(abs_event(Axis::ABS_MT_TRACKING_ID, current.id));
        if current.id >= 0 {
            events.push(abs_event(Axis::ABS_MT_POSITION_X, current.point.x));
            events.push(abs_event(Axis::ABS_MT_POSITION_Y, current.point.y));
            events.push(abs_event(Axis::ABS_MT_TOOL_TYPE, current.tool));
        }
    }
    if let Some(primary) = frame.slots.iter().find(|slot| slot.id >= 0) {
        events.push(abs_event(Axis::ABS_X, primary.point.x));
        events.push(abs_event(Axis::ABS_Y, primary.point.y));
    }
    for (index, key) in TOOL_KEYS.into_iter().enumerate() {
        events.push(key_event(key, index + 1 == count));
    }
    events.push(key_event(Key::BTN_LEFT, frame.clicked));
    events
}

fn abs_event(axis: Axis, value: i32) -> InputEvent {
    InputEvent::new(EventType::ABSOLUTE.0, axis.0, value)
}

pub fn key_event(key: Key, down: bool) -> InputEvent {
    InputEvent::new(EventType::KEY.0, key.0, i32::from(down))
}
