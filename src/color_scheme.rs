use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;

use eframe::egui::Theme;

const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";
const PORTAL_DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS_INTERFACE: &str = "org.freedesktop.portal.Settings";
const BUS_DESTINATION: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const MAX_MESSAGE_PART: usize = 1 << 26;

const METHOD_CALL: u8 = 1;
const METHOD_RETURN: u8 = 2;
const ERROR: u8 = 3;
const SIGNAL: u8 = 4;
const NO_REPLY_EXPECTED: u8 = 1;

const FIELD_PATH: u8 = 1;
const FIELD_INTERFACE: u8 = 2;
const FIELD_MEMBER: u8 = 3;
const FIELD_REPLY_SERIAL: u8 = 5;
const FIELD_DESTINATION: u8 = 6;
const FIELD_SIGNATURE: u8 = 8;

pub fn watch(on_change: impl Fn(Theme) + Send + 'static) {
    std::thread::spawn(move || {
        let _ = run(&on_change);
    });
}

pub fn theme_from_color_scheme(value: u32) -> Option<Theme> {
    match value {
        0 | 2 => Some(Theme::Light),
        1 => Some(Theme::Dark),
        _ => None,
    }
}

fn run(on_change: &dyn Fn(Theme)) -> Result<(), String> {
    let mut connection = Connection::open()?;
    connection.send(
        METHOD_CALL,
        NO_REPLY_EXPECTED,
        &Call {
            destination: BUS_DESTINATION,
            path: BUS_PATH,
            interface: BUS_DESTINATION,
            member: "AddMatch",
        },
        &[&format!(
            "type='signal',interface='{SETTINGS_INTERFACE}',member='SettingChanged',\
             path='{PORTAL_PATH}',arg0='{APPEARANCE_NAMESPACE}',arg1='{COLOR_SCHEME_KEY}'"
        )],
    )?;
    let mut read_serial = connection.send_settings_read("ReadOne")?;
    let mut tried_legacy_read = false;
    loop {
        let message = connection.receive()?;
        match message.kind {
            METHOD_RETURN if message.reply_serial == Some(read_serial) => {
                if let Some(theme) = parse_read_reply(&message) {
                    on_change(theme);
                }
            }
            ERROR if message.reply_serial == Some(read_serial) && !tried_legacy_read => {
                tried_legacy_read = true;
                read_serial = connection.send_settings_read("Read")?;
            }
            SIGNAL if message.member.as_deref() == Some("SettingChanged") => {
                if let Some(theme) = parse_setting_changed(&message) {
                    on_change(theme);
                }
            }
            _ => {}
        }
    }
}

fn parse_read_reply(message: &Message) -> Option<Theme> {
    if message.signature != "v" {
        return None;
    }
    let mut reader = BodyReader::new(&message.body, message.little_endian);
    theme_from_color_scheme(reader.variant_u32()?)
}

fn parse_setting_changed(message: &Message) -> Option<Theme> {
    if message.signature != "ssv" {
        return None;
    }
    let mut reader = BodyReader::new(&message.body, message.little_endian);
    let namespace = reader.string()?;
    let key = reader.string()?;
    if namespace != APPEARANCE_NAMESPACE || key != COLOR_SCHEME_KEY {
        return None;
    }
    theme_from_color_scheme(reader.variant_u32()?)
}

struct Call<'a> {
    destination: &'a str,
    path: &'a str,
    interface: &'a str,
    member: &'a str,
}

struct Message {
    kind: u8,
    little_endian: bool,
    reply_serial: Option<u32>,
    member: Option<String>,
    signature: String,
    body: Vec<u8>,
}

struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_serial: u32,
}

impl Connection {
    fn open() -> Result<Self, String> {
        let stream = connect_session_bus()?;
        let writer = stream.try_clone().map_err(|error| error.to_string())?;
        let mut connection = Self {
            reader: BufReader::new(stream),
            writer,
            next_serial: 1,
        };
        connection.authenticate()?;
        connection.send(
            METHOD_CALL,
            0,
            &Call {
                destination: BUS_DESTINATION,
                path: BUS_PATH,
                interface: BUS_DESTINATION,
                member: "Hello",
            },
            &[],
        )?;
        Ok(connection)
    }

    fn authenticate(&mut self) -> Result<(), String> {
        let user_id = std::fs::metadata("/proc/self")
            .map_err(|error| error.to_string())?
            .uid();
        let hex_user_id: String = user_id
            .to_string()
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        self.write_all(format!("\0AUTH EXTERNAL {hex_user_id}\r\n").as_bytes())?;
        let mut line = String::new();
        self.reader
            .read_line(&mut line)
            .map_err(|error| error.to_string())?;
        if !line.starts_with("OK ") {
            return Err(format!("D-Bus authentication failed: {}", line.trim()));
        }
        self.write_all(b"BEGIN\r\n")
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(bytes)
            .map_err(|error| error.to_string())
    }

    fn send_settings_read(&mut self, member: &str) -> Result<u32, String> {
        self.send(
            METHOD_CALL,
            0,
            &Call {
                destination: PORTAL_DESTINATION,
                path: PORTAL_PATH,
                interface: SETTINGS_INTERFACE,
                member,
            },
            &[APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY],
        )
    }

    fn send(
        &mut self,
        kind: u8,
        flags: u8,
        call: &Call,
        arguments: &[&str],
    ) -> Result<u32, String> {
        let serial = self.next_serial;
        self.next_serial += 1;
        let message = encode_message(kind, flags, serial, call, arguments);
        self.write_all(&message)?;
        Ok(serial)
    }

    fn receive(&mut self) -> Result<Message, String> {
        let mut fixed = [0u8; 16];
        self.read_exact(&mut fixed)?;
        let little_endian = match fixed[0] {
            b'l' => true,
            b'B' => false,
            _ => return Err("Invalid D-Bus message".into()),
        };
        let number = |bytes: &[u8]| {
            let array = [bytes[0], bytes[1], bytes[2], bytes[3]];
            if little_endian {
                u32::from_le_bytes(array)
            } else {
                u32::from_be_bytes(array)
            }
        };
        let body_length = number(&fixed[4..8]) as usize;
        let fields_length = number(&fixed[12..16]) as usize;
        if body_length > MAX_MESSAGE_PART || fields_length > MAX_MESSAGE_PART {
            return Err("D-Bus message too large".into());
        }
        let mut fields = vec![0u8; fields_length + padding(16 + fields_length, 8)];
        self.read_exact(&mut fields)?;
        let mut body = vec![0u8; body_length];
        self.read_exact(&mut body)?;

        let mut message = Message {
            kind: fixed[1],
            little_endian,
            reply_serial: None,
            member: None,
            signature: String::new(),
            body,
        };
        let mut reader = BodyReader::new(&fields[..fields_length], little_endian);
        reader.base_offset = 16;
        while reader.remaining() > 0 {
            reader.align(8);
            let Some(code) = reader.byte() else { break };
            let Some(field_signature) = reader.signature() else {
                break;
            };
            match (code, field_signature.as_str()) {
                (FIELD_REPLY_SERIAL, "u") => message.reply_serial = reader.u32(),
                (FIELD_MEMBER, "s") => message.member = reader.string(),
                (FIELD_SIGNATURE, "g") => {
                    message.signature = reader.signature().unwrap_or_default()
                }
                (_, "s" | "o") => {
                    reader.string();
                }
                (_, "g") => {
                    reader.signature();
                }
                (_, "u") => {
                    reader.u32();
                }
                _ => break,
            }
        }
        Ok(message)
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> Result<(), String> {
        self.reader
            .read_exact(buffer)
            .map_err(|error| error.to_string())
    }
}

fn connect_session_bus() -> Result<UnixStream, String> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().or_else(|| {
        std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .map(|directory| format!("unix:path={directory}/bus"))
    });
    let address = address.ok_or("No D-Bus session bus address")?;
    for entry in address.split(';') {
        let Some(parameters) = entry.strip_prefix("unix:") else {
            continue;
        };
        for parameter in parameters.split(',') {
            let Some((key, value)) = parameter.split_once('=') else {
                continue;
            };
            let value = unescape_address_value(value);
            let connected = match key {
                "path" => UnixStream::connect(std::ffi::OsStr::from_bytes(&value)),
                "abstract" => connect_abstract(&value),
                _ => continue,
            };
            if let Ok(stream) = connected {
                return Ok(stream);
            }
        }
    }
    Err("Could not connect to the D-Bus session bus".into())
}

fn connect_abstract(name: &[u8]) -> std::io::Result<UnixStream> {
    use std::os::linux::net::SocketAddrExt;
    let address = std::os::unix::net::SocketAddr::from_abstract_name(name)?;
    UnixStream::connect_addr(&address)
}

fn unescape_address_value(value: &str) -> Vec<u8> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let decoded = std::str::from_utf8(&bytes[index + 1..index + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            if let Some(decoded) = decoded {
                output.push(decoded);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    output
}

fn padding(offset: usize, alignment: usize) -> usize {
    (alignment - offset % alignment) % alignment
}

fn encode_message(kind: u8, flags: u8, serial: u32, call: &Call, arguments: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    for argument in arguments {
        push_string(&mut body, argument);
    }
    let signature = "s".repeat(arguments.len());

    let mut message = vec![b'l', kind, flags, 1];
    message.extend_from_slice(&(body.len() as u32).to_le_bytes());
    message.extend_from_slice(&serial.to_le_bytes());
    message.extend_from_slice(&[0; 4]);
    let fields_start = message.len();
    push_field(&mut message, FIELD_PATH, "o", call.path);
    push_field(&mut message, FIELD_INTERFACE, "s", call.interface);
    push_field(&mut message, FIELD_MEMBER, "s", call.member);
    push_field(&mut message, FIELD_DESTINATION, "s", call.destination);
    if !signature.is_empty() {
        push_field(&mut message, FIELD_SIGNATURE, "g", &signature);
    }
    let fields_length = (message.len() - fields_start) as u32;
    message[12..16].copy_from_slice(&fields_length.to_le_bytes());
    message.resize(message.len() + padding(message.len(), 8), 0);
    message.extend_from_slice(&body);
    message
}

fn push_field(message: &mut Vec<u8>, code: u8, signature: &str, value: &str) {
    message.resize(message.len() + padding(message.len(), 8), 0);
    message.push(code);
    push_signature(message, signature);
    if signature == "g" {
        push_signature(message, value);
    } else {
        push_string(message, value);
    }
}

fn push_signature(output: &mut Vec<u8>, signature: &str) {
    output.push(signature.len() as u8);
    output.extend_from_slice(signature.as_bytes());
    output.push(0);
}

fn push_string(output: &mut Vec<u8>, text: &str) {
    output.resize(output.len() + padding(output.len(), 4), 0);
    output.extend_from_slice(&(text.len() as u32).to_le_bytes());
    output.extend_from_slice(text.as_bytes());
    output.push(0);
}

struct BodyReader<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: usize,
    little_endian: bool,
}

impl<'a> BodyReader<'a> {
    fn new(bytes: &'a [u8], little_endian: bool) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset: 0,
            little_endian,
        }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    fn align(&mut self, alignment: usize) {
        self.position += padding(self.base_offset + self.position, alignment);
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.align(4);
        let bytes = self.take(4)?;
        let array = [bytes[0], bytes[1], bytes[2], bytes[3]];
        Some(if self.little_endian {
            u32::from_le_bytes(array)
        } else {
            u32::from_be_bytes(array)
        })
    }

    fn string(&mut self) -> Option<String> {
        let length = self.u32()? as usize;
        let text = self.take(length)?;
        self.take(1)?;
        String::from_utf8(text.to_vec()).ok()
    }

    fn signature(&mut self) -> Option<String> {
        let length = self.byte()? as usize;
        let text = self.take(length)?;
        self.take(1)?;
        String::from_utf8(text.to_vec()).ok()
    }

    fn variant_u32(&mut self) -> Option<u32> {
        match self.signature()?.as_str() {
            "u" => self.u32(),
            "v" => self.variant_u32(),
            _ => None,
        }
    }
}
