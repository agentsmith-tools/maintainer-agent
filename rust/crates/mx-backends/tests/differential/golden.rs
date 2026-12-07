//! The frozen answers of the bash backends.
//!
//! `tests/golden/<backend>.txt` holds, for every scenario this test runs, what
//! `lib/backends/<backend>.sh` answered: the printed fields and every file the run
//! left in the scenario's tree. The test compares the Rust port with these files
//! and reads no bash file. A scenario is named by its label and a hash of its
//! whole description, so an edited scenario has no entry and the test stops with
//! the way to record it again.
//!
//! The file format is line based. Each entry starts with `@@ <key>`. A line
//! `F <name> =<value>` is a printed field and `T <path> =<value>` a file of the
//! tree. Values and paths escape a backslash, a space, a newline and every byte
//! outside printable ASCII, so one record is one line.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

/// What one side of a scenario did.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Obs {
    pub fields: BTreeMap<String, String>,
    pub tree: BTreeMap<String, Vec<u8>>,
}

/// Stands for the scenario's scratch root in every frozen text, so a golden file
/// holds no path of the machine that recorded it.
pub const ROOT: &str = "@ROOT@";

/// Stands for the tree whose `lib/backends` was recorded.
pub const TREE: &str = "@TREE@";

pub fn file_of(backend: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("{backend}.txt"))
}

/// A stable 64-bit hash (FNV-1a) of a scenario's description.
pub fn fingerprint(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            0x21..=0x7e => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\x{byte:02x}");
            }
        }
    }
    out
}

fn unescape(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            Some(b'\\') => {
                out.push(b'\\');
                i += 2;
            }
            Some(b'n') => {
                out.push(b'\n');
                i += 2;
            }
            Some(b'x') => {
                let hex = text.get(i + 2..i + 4).expect("two hex digits after \\x");
                out.push(u8::from_str_radix(hex, 16).expect("a hex byte"));
                i += 4;
            }
            other => panic!("a bad escape {other:?} in a golden file"),
        }
    }
    out
}

pub fn serialize(key: &str, obs: &Obs) -> String {
    let mut out = format!("@@ {key}\n");
    for (name, value) in &obs.fields {
        let _ = writeln!(out, "F {} ={}", escape(name.as_bytes()), escape(value.as_bytes()));
    }
    for (path, value) in &obs.tree {
        let _ = writeln!(out, "T {} ={}", escape(path.as_bytes()), escape(value));
    }
    out
}

/// Every entry of one golden file, by key. A missing file is an empty map.
pub fn load(backend: &str) -> BTreeMap<String, Obs> {
    let path = file_of(backend);
    let Ok(text) = fs::read_to_string(&path) else { return BTreeMap::new() };
    let mut entries: BTreeMap<String, Obs> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(key) = line.strip_prefix("@@ ") {
            entries.insert(key.to_string(), Obs::default());
            current = Some(key.to_string());
            continue;
        }
        let key = current
            .as_ref()
            .unwrap_or_else(|| panic!("{}: a record before any entry", path.display()));
        let mut parts = line.splitn(3, ' ');
        let (kind, name, value) = (parts.next(), parts.next(), parts.next());
        let (Some(kind), Some(name), Some(value)) = (kind, name, value) else {
            panic!("{}: a malformed line {line:?}", path.display());
        };
        let value = value
            .strip_prefix('=')
            .unwrap_or_else(|| panic!("{}: a value without `=`", path.display()));
        let name = String::from_utf8(unescape(name)).expect("a UTF-8 name");
        let entry = entries.get_mut(key).expect("the entry exists");
        match kind {
            "F" => {
                let text = String::from_utf8(unescape(value)).expect("a UTF-8 field");
                entry.fields.insert(name, text);
            }
            "T" => {
                entry.tree.insert(name, unescape(value));
            }
            other => panic!("{}: an unknown record kind {other:?}", path.display()),
        }
    }
    entries
}

/// Recording state: the entries of each backend, written back after every insert.
static RECORDED: Mutex<BTreeMap<String, BTreeMap<String, Obs>>> = Mutex::new(BTreeMap::new());

/// True when `MX_RECORD_GOLDEN=1`: the test then runs the bash backends of
/// `MX_TREE` (default this checkout) and rewrites the golden files.
pub fn recording() -> bool {
    std::env::var("MX_RECORD_GOLDEN").is_ok_and(|v| v == "1")
}

pub fn record(backend: &str, key: &str, obs: &Obs) {
    let mut all = RECORDED.lock().expect("the recording lock");
    let entries = all.entry(backend.to_string()).or_default();
    entries.insert(key.to_string(), obs.clone());
    let mut text = String::new();
    for (key, obs) in entries.iter() {
        text.push_str(&serialize(key, obs));
    }
    fs::create_dir_all(file_of(backend).parent().expect("a parent")).expect("the golden directory");
    fs::write(file_of(backend), text).expect("the golden file");
}
