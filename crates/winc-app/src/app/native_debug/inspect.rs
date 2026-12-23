//! Inspection requests use the current stop generation. Addresses may be opaque
//! adapter references, so only the returned address is used for rendering.
use super::layout::{DebugDock, DebugView, Placement};
use super::{App, DebugState, Json, Phase, Query, array, id, number, string, text};
use std::collections::BTreeMap;
use winc_i18n::t;

const PAGE: i64 = 512;
const MODULE_BATCH: usize = 128;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Address,
    Filter,
    Byte(usize),
    ViewMemory(String),
    Width,
    Group,
    RefreshMemory,
    RefreshModules,
    ScrollMemory(i32),
    ScrollModules(i32),
}

pub(super) enum Request {
    Resolve(u64),
    Read(u64, i64),
    Write(u64),
    Modules(usize),
}

#[derive(Default)]
pub(crate) struct Inspect {
    pub(crate) address: String,
    expression: bool,
    reference: String,
    pub(crate) offset: i64,
    pub(crate) page: Option<Page>,
    pub(crate) error: String,
    pub(crate) filter: String,
    pub(crate) modules: Vec<Module>,
    pub(crate) module_offset: usize,
    pub(crate) module_error: String,
    pub(crate) columns: usize,
    pub(crate) rows: usize,
    pub(crate) module_rows: usize,
    width: usize,
    group: usize,
    serial: usize,
    loaded: bool,
    events: Vec<Json>,
    snapshot: Option<Vec<Module>>,
    previous: BTreeMap<u64, u8>,
    samples: BTreeMap<u64, u8>,
    sampled_stop: Option<u64>,
}

pub(crate) struct Module {
    id: Json,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) range: String,
    pub(crate) symbols: String,
    search: String,
}
impl Module {
    fn from_json(j: &Json) -> Option<Self> {
        let key = j.get("id")?.clone();
        let name = string(j, "name").to_owned();
        let path = string(j, "path").to_owned();
        let search = format!("{name}\n{path}").to_lowercase();
        Some(Self {
            id: key,
            name,
            path,
            range: string(j, "addressRange").to_owned(),
            symbols: string(j, "symbolStatus").to_owned(),
            search,
        })
    }
    pub(crate) fn matches(&self, filter: &str) -> bool {
        self.search.contains(filter)
    }
}

fn apply_event(items: &mut Vec<Module>, event: &Json) {
    let Some(module) = event.get("module").and_then(Module::from_json) else {
        return;
    };
    let at = items.iter().position(|m| m.id == module.id);
    match (string(event, "reason"), at) {
        ("removed", Some(i)) => {
            items.remove(i);
        }
        ("new" | "changed", Some(i)) => items[i] = module,
        ("new" | "changed", None) => items.push(module),
        _ => {}
    }
}

pub(crate) struct Page {
    pub(crate) start: i64,
    pub(crate) address: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) changed: Vec<bool>,
    generation: u64,
}
impl Inspect {
    pub(crate) fn width(&self) -> usize {
        [16, 32, 8][self.width]
    }
    pub(crate) fn group(&self) -> usize {
        1 << self.group
    }
    pub(crate) fn token(&self, index: usize) -> usize {
        self.serial.wrapping_mul(PAGE as usize).wrapping_add(index)
    }
    fn byte(&self, token: usize) -> Option<(i64, u8)> {
        let index = token % PAGE as usize;
        if self.token(index) != token {
            return None;
        }
        let page = self.page.as_ref()?;
        Some((page.start + index as i64, *page.bytes.get(index)?))
    }
    pub(crate) fn input(&self, action: &Action) -> Option<String> {
        match action {
            Action::Address => Some(self.address.clone()),
            Action::Filter => Some(self.filter.clone()),
            Action::Byte(token) => Some(format!("{:02X}", self.byte(*token)?.1)),
            _ => None,
        }
    }
    fn sample(&mut self, generation: u64, start: i64, address: u64, bytes: Vec<u8>) {
        if self.sampled_stop != Some(generation) {
            self.previous = std::mem::take(&mut self.samples);
            self.sampled_stop = Some(generation);
        }
        // Keep a bounded history of recently inspected addresses. Re-reading
        // the same page after an edit should also highlight that edit.
        if self.samples.len() > 32 * PAGE as usize {
            self.samples.clear();
        }
        let mut changed = Vec::with_capacity(bytes.len());
        for (index, &b) in bytes.iter().enumerate() {
            let key = address + index as u64;
            let old = self.samples.insert(key, b);
            changed.push(
                self.previous.get(&key).is_some_and(|v| *v != b) || old.is_some_and(|v| v != b),
            );
        }
        self.serial = self.serial.wrapping_add(1);
        self.page = Some(Page {
            start,
            address,
            bytes,
            changed,
            generation,
        });
        self.error.clear();
    }
}

fn address(value: &str) -> Option<u64> {
    match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

fn encode_byte(b: u8) -> String {
    format!(
        "{}{}==",
        BASE64[(b >> 2) as usize] as char,
        BASE64[((b & 3) << 4) as usize] as char
    )
}

// readMemory returns at most one requested page. Reject malformed or oversized
// data so that a bad packet never results in editable cells at wrong offsets.
fn decode(data: &str) -> Option<Vec<u8>> {
    if data.len() > 4 * (PAGE as usize).div_ceil(3) {
        return None;
    }
    let raw = data.trim_end_matches('=');
    let pad = data.len() - raw.len();
    if raw.len() % 4 == 1 || pad > 2 || (pad != 0 && !data.len().is_multiple_of(4)) {
        return None;
    }
    let mut bytes = Vec::with_capacity(raw.len() * 3 / 4);
    let mut bits = 0u16;
    let mut count = 0;
    for digit in raw.bytes() {
        let code = match digit {
            b'A'..=b'Z' => digit - b'A',
            b'a'..=b'z' => digit - b'a' + 26,
            b'0'..=b'9' => digit - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u16::from(code);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0 && bytes.len() <= PAGE as usize).then_some(bytes)
}

impl App {
    pub(crate) fn inspect_submit(&mut self, action: Action, value: String) {
        let d = &mut self.native_debug;
        match action {
            Action::Address => d.set_address(value.trim().to_owned(), false),
            Action::Filter => {
                d.inspect.filter = value;
                d.inspect.module_offset = 0;
            }
            Action::Byte(token) if d.can_edit_memory() => {
                let Some((offset, _)) = d.inspect.byte(token) else {
                    return;
                };
                let value = value.trim();
                if value.len() != 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                    d.log(t!("debug-memory-byte"));
                    return;
                }
                let Ok(b) = u8::from_str_radix(value, 16) else {
                    return;
                };
                d.request(
                    "writeMemory",
                    Json::object([
                        ("memoryReference", text(&d.inspect.reference)),
                        ("offset", number(offset)),
                        ("data", text(&encode_byte(b))),
                        ("allowPartial", Json::Bool(false)),
                    ]),
                    Query::Inspect(Request::Write(d.generation)),
                );
            }
            _ => {}
        }
        self.request_redraw();
    }
    pub(crate) fn inspect_action(&mut self, action: Action) {
        let d = &mut self.native_debug;
        match action {
            Action::ViewMemory(reference) => {
                let dock = d.layout.select(DebugView::Memory).unwrap_or_else(|| {
                    d.layout
                        .place(DebugView::Memory, Placement::Split(DebugDock::BottomPanel));
                    DebugDock::BottomPanel
                });
                d.set_address(reference, true);
                match dock {
                    DebugDock::BottomPanel => self.show_debug_panel(),
                    DebugDock::LeftSidebar => self.show_debug_sidebar(false),
                    DebugDock::RightSidebar => self.show_debug_sidebar(true),
                }
                self.remember_debug();
            }
            Action::Width => d.inspect.width = (d.inspect.width + 1) % 3,
            Action::Group => d.inspect.group = (d.inspect.group + 1) % 4,
            Action::ScrollMemory(lines)
                if d.phase == Phase::Paused && !d.inspect.reference.is_empty() =>
            {
                let step = d.inspect.columns.max(1) as i64;
                let off = (d.inspect.offset + i64::from(lines) * step)
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX) - PAGE);
                d.inspect.offset = off;
                let in_page = d.inspect.page.as_ref().is_some_and(|page| {
                    page.generation == d.generation
                        && off >= page.start
                        && off + step * d.inspect.rows.max(1) as i64
                            <= page.start + page.bytes.len() as i64
                });
                if !in_page {
                    d.read_page();
                }
            }
            Action::ScrollModules(lines) => {
                let count = d.inspect.filtered_modules().count();
                let max = count.saturating_sub(d.inspect.module_rows.max(1));
                d.inspect.module_offset = d
                    .inspect
                    .module_offset
                    .saturating_add_signed(lines as isize)
                    .min(max);
            }
            Action::RefreshMemory => d.resolve_memory(),
            Action::RefreshModules => d.load_modules(),
            _ => {}
        }
        self.request_redraw();
    }
}
impl Inspect {
    pub(crate) fn filtered_modules(&self) -> impl Iterator<Item = &Module> {
        let filter = self.filter.trim().to_lowercase();
        self.modules.iter().filter(move |m| m.matches(&filter))
    }
}

impl DebugState {
    pub(crate) fn supports_memory_read(&self) -> bool {
        self.supports("supportsReadMemoryRequest")
    }
    pub(crate) fn can_edit_memory(&self) -> bool {
        self.phase == Phase::Paused
            && self.supports("supportsWriteMemoryRequest")
            && self
                .inspect
                .page
                .as_ref()
                .is_some_and(|p| p.generation == self.generation)
    }
    pub(crate) fn inspect_module(&mut self, event: &Json) {
        apply_event(&mut self.inspect.modules, event);
        if self.inspect.snapshot.is_some() {
            self.inspect.events.push(event.clone());
        }
    }
    pub(crate) fn refresh_inspect(&mut self) {
        let active = |v| {
            self.layout
                .locate(v)
                .is_some_and(|(dock, i, j)| self.layout.groups(dock)[i].active == j)
        };
        let modules = active(DebugView::Modules);
        let memory = active(DebugView::Memory);
        if modules && !self.inspect.loaded && self.inspect.snapshot.is_none() {
            self.load_modules();
        }
        if memory && self.phase == Phase::Paused && !self.inspect.address.is_empty() {
            self.resolve_memory();
        }
    }
    fn load_modules(&mut self) {
        if !matches!(self.phase, Phase::Paused | Phase::Running)
            || !self.supports("supportsModulesRequest")
            || self.inspect.snapshot.is_some()
        {
            return;
        }
        self.inspect.snapshot = Some(vec![]);
        self.inspect.module_error.clear();
        self.module_batch(0);
    }
    fn module_batch(&mut self, start: usize) {
        self.request(
            "modules",
            Json::object([
                ("startModule", number(start as i64)),
                ("moduleCount", number(MODULE_BATCH as i64)),
            ]),
            Query::Inspect(Request::Modules(start)),
        );
    }
    fn set_address(&mut self, value: String, opaque: bool) {
        self.inspect.expression = !opaque && address(&value).is_none();
        self.inspect.address = value;
        self.inspect.reference.clear();
        self.inspect.page = None;
        self.inspect.error.clear();
        self.inspect.offset = 0;
        self.resolve_memory();
    }
    fn resolve_memory(&mut self) {
        self.pending
            .retain(|_, v| !matches!(v, Query::Inspect(Request::Read(..) | Request::Resolve(_))));
        if self.phase != Phase::Paused || self.inspect.address.is_empty() {
            return;
        }
        if !self.supports_memory_read() {
            self.inspect.error = t!("debug-memory-unavailable").to_owned();
            return;
        }
        self.inspect.error.clear();
        if self.inspect.expression {
            self.inspect.reference.clear();
            let mut args = vec![
                ("expression", text(&self.inspect.address)),
                ("context", text("watch")),
            ];
            if let Some(frame) = self.frame {
                args.push(("frameId", number(frame)));
            }
            self.request(
                "evaluate",
                Json::object(args),
                Query::Inspect(Request::Resolve(self.generation)),
            );
        } else {
            self.inspect.reference = self.inspect.address.clone();
            self.read_page();
        }
    }
    pub(super) fn memory_changed(&mut self, event: &Json) {
        if self.inspect.reference == string(event, "memoryReference") {
            self.read_page();
        }
    }
    fn read_page(&mut self) {
        if self.phase != Phase::Paused || self.inspect.reference.is_empty() {
            return;
        }
        self.pending
            .retain(|_, v| !matches!(v, Query::Inspect(Request::Read(..))));
        let start = self.inspect.offset;
        self.inspect.error.clear();
        self.request(
            "readMemory",
            Json::object([
                ("memoryReference", text(&self.inspect.reference)),
                ("offset", number(start)),
                ("count", number(PAGE)),
            ]),
            Query::Inspect(Request::Read(self.generation, start)),
        );
    }
    pub(super) fn inspect_error(&mut self, req: Request, error: &str) {
        match req {
            Request::Modules(_) => {
                self.inspect.snapshot = None;
                self.inspect.events.clear();
                self.inspect.module_error = error.to_owned();
            }
            Request::Read(g, _) | Request::Resolve(g) if g == self.generation => {
                self.inspect.page = None;
                self.inspect.error = error.to_owned();
            }
            _ => {}
        }
    }
    pub(super) fn inspect_response(&mut self, req: Request, body: Json) {
        match req {
            Request::Resolve(g) if g == self.generation => {
                let mut reference = string(&body, "memoryReference");
                if reference.is_empty() {
                    reference = string(&body, "result")
                        .split_whitespace()
                        .next()
                        .filter(|s| address(s).is_some())
                        .unwrap_or_default();
                }
                if reference.is_empty() {
                    self.inspect_error(req, t!("debug-memory-unavailable"));
                    return;
                }
                self.inspect.reference = reference.to_owned();
                self.read_page();
            }
            Request::Read(g, start) if g == self.generation => {
                let Some(base) = address(string(&body, "address")) else {
                    self.inspect_error(req, t!("debug-memory-unavailable"));
                    return;
                };
                let Some(bytes) = decode(string(&body, "data"))
                    .filter(|b| !b.is_empty() && base.checked_add((b.len() - 1) as u64).is_some())
                else {
                    self.inspect_error(req, t!("debug-memory-unavailable"));
                    return;
                };
                self.inspect.sample(g, start, base, bytes);
            }
            Request::Write(g) if g == self.generation => {
                if id(&body, "bytesWritten") == Some(0) {
                    self.log(t!("debug-memory-unavailable"));
                }
                self.read_page();
            }
            Request::Modules(start) => {
                let batch = array(&body, "modules");
                let Some(items) = self.inspect.snapshot.as_mut() else {
                    return;
                };
                let mut added = 0;
                for module in batch.iter().filter_map(Module::from_json) {
                    if !items.iter().any(|m| m.id == module.id) {
                        items.push(module);
                        added += 1;
                    }
                }
                let next = start + batch.len();
                if added > 0
                    && id(&body, "totalModules")
                        .map_or(batch.len() == MODULE_BATCH, |n| (next as i64) < n)
                {
                    self.module_batch(next);
                } else {
                    self.inspect.modules = self.inspect.snapshot.take().unwrap_or_default();
                    for event in self.inspect.events.drain(..) {
                        apply_event(&mut self.inspect.modules, &event);
                    }
                    self.inspect.loaded = true;
                    self.inspect.module_offset = 0;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_decodes_exact_bytes_and_rejects_bad_pages() {
        for byte in u8::MIN..=u8::MAX {
            assert_eq!(decode(&encode_byte(byte)), Some(vec![byte]));
        }
        assert_eq!(decode("Qf8AAQ=="), Some(vec![65, 255, 0, 1]));
        assert_eq!(decode("Zm9v"), Some(b"foo".to_vec()));
        for invalid in ["A", "AB==", "AAAA=AA", "AA===", "!AA="] {
            assert_eq!(decode(invalid), None);
        }
        assert_eq!(decode(&"A".repeat(684)), None);
    }
    #[test]
    fn address_comparison_survives_scroll_and_uses_64_bit_values() {
        let mut d = DebugState {
            phase: Phase::Paused,
            ..Default::default()
        };
        let addr = "0xFFFFFFFFFFFFFFF0";
        let page = |data: &str| Json::object([("address", text(addr)), ("data", text(data))]);
        d.inspect_response(Request::Read(0, 0), page("AAEC"));
        let token = d.inspect.token(0);
        assert_eq!(d.inspect.byte(token), Some((0, 0)));
        d.inspect.sample(0, 3, u64::MAX - 12, vec![3]);
        assert_eq!(d.inspect.byte(token), None);
        d.invalidate();
        d.inspect_response(Request::Read(0, 0), page("BAUG"));
        assert_eq!(d.inspect.page.as_ref().unwrap().bytes, [3]);
        d.inspect_response(Request::Read(1, 0), page("AAED"));
        let p = d.inspect.page.as_ref().unwrap();
        assert_eq!(p.address, u64::MAX - 15);
        assert_eq!(p.changed, [false, false, true]);
        d.inspect_response(Request::Read(1, 0), page("AQED"));
        assert!(d.inspect.page.as_ref().unwrap().changed[0]);
    }
    #[test]
    fn events_override_in_flight_module_pages_and_filter_across_paths() {
        let mut d = DebugState::default();
        let module = |n: i64, name: &str| {
            Json::object([
                ("id", number(n)),
                ("name", text(name)),
                ("path", text("/Usr/Bin/App")),
            ])
        };
        let first = module(1, "first");
        let second = module(2, "second");
        d.inspect.snapshot = Some(vec![]);
        d.inspect_module(&Json::object([
            ("reason", text("removed")),
            ("module", first.clone()),
        ]));
        d.inspect_response(
            Request::Modules(0),
            Json::object([("modules", Json::Array(vec![first, second]))]),
        );
        d.inspect_module(&Json::object([
            ("reason", text("changed")),
            ("module", module(2, "changed")),
        ]));
        assert_eq!(d.inspect.modules.len(), 1);
        for (filter, count) in [("usr/bIN", 1), ("ChAnGeD", 1), ("first", 0)] {
            d.inspect.filter = filter.into();
            assert_eq!(d.inspect.filtered_modules().count(), count);
        }
    }
}
