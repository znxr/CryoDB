use std::{ops::Range, rc::Rc, sync::Arc};

use domain::{ConnectionId, DriverKind, Value};
use gpui::{
    DismissEvent, EventEmitter, FocusHandle, Focusable, Image, ImageFormat, KeyDownEvent,
    ObjectFit, StyledImage, Task, UniformListScrollHandle, img, point, uniform_list,
};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    sql_text::{qualified_ident, quote_ident},
    value_literal,
};
use syntax::{HighlightedLine, highlight_line, styled_line};
use ui::{SegmentedControl, Spinner, prelude::*};

use crate::{ResultsView, clipboard::copy_to_clipboard, editing::Editing};

const WRAP_COLUMNS: usize = 82;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LOAD_BYTES: u64 = 16 * 1024 * 1024;
const HEX_ROW_BYTES: usize = 16;
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
const VIEWER_WIDTH: f32 = 720.;
const VIEWER_HEIGHT: f32 = 380.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Text,
    Json,
    Hex,
    Image,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Text => t("Text"),
            Self::Json => "JSON",
            Self::Hex => t("Hex"),
            Self::Image => t("Image"),
        }
    }
}

pub(crate) fn parse_preview(text: &str) -> Option<(Vec<u8>, u64)> {
    if text == "<0 bytes>" {
        return Some((Vec::new(), 0));
    }
    let rest = text.strip_prefix("0x")?;
    let (digits, size) = rest.split_once(" (")?;
    let total = size.strip_suffix(" bytes)")?.parse().ok()?;
    let bytes = decode_hex(digits.trim_end_matches('…'))?;
    Some((bytes, total))
}

pub(crate) fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim().as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |digit: u8| char::from(digit).to_digit(16).map(|value| value as u8);
    digits
        .chunks(2)
        .map(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?))
        .collect()
}

pub(crate) fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if starts(b"\xff\xd8\xff") {
        Some(ImageFormat::Jpeg)
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(ImageFormat::Webp)
    } else if starts(b"BM") && bytes.len() > 26 {
        Some(ImageFormat::Bmp)
    } else {
        None
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u16::from_be_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le16(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le24(bytes: &[u8], at: usize) -> Option<u64> {
    let part = bytes.get(at..at + 3)?;
    Some(u64::from(part[0]) | u64::from(part[1]) << 8 | u64::from(part[2]) << 16)
}

fn be32(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u32::from_be_bytes(
        bytes.get(at..at + 4)?.try_into().ok()?,
    )))
}

fn le32(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u32::from_le_bytes(
        bytes.get(at..at + 4)?.try_into().ok()?,
    )))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u64, u64)> {
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if marker == 0xff {
            at += 1;
            continue;
        }
        if matches!(marker, 0xd0..=0xd9 | 0x01) {
            at += 2;
            continue;
        }
        let length = be16(bytes, at + 2)? as usize;
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return Some((be16(bytes, at + 7)?, be16(bytes, at + 5)?));
        }
        if length < 2 {
            return None;
        }
        at += 2 + length;
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u64, u64)> {
    match bytes.get(12..16)? {
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        b"VP8L" => {
            let bits = le32(bytes, 21)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " => Some((le16(bytes, 26)? & 0x3fff, le16(bytes, 28)? & 0x3fff)),
        _ => None,
    }
}

pub(crate) fn image_size(bytes: &[u8]) -> Option<(u64, u64)> {
    match image_format(bytes)? {
        ImageFormat::Png => Some((be32(bytes, 16)?, be32(bytes, 20)?)),
        ImageFormat::Gif => Some((le16(bytes, 6)?, le16(bytes, 8)?)),
        ImageFormat::Bmp => Some((
            le32(bytes, 18)?,
            u64::from((le32(bytes, 22)? as u32 as i32).unsigned_abs()),
        )),
        ImageFormat::Jpeg => jpeg_size(bytes),
        ImageFormat::Webp => webp_size(bytes),
        _ => None,
    }
}

fn previewable(bytes: &[u8]) -> bool {
    image_size(bytes).is_some_and(|(width, height)| {
        width > 0 && height > 0 && width.saturating_mul(height) <= MAX_IMAGE_PIXELS
    })
}

fn file_extension(bytes: &[u8]) -> &'static str {
    match image_format(bytes) {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::Gif) => "gif",
        Some(ImageFormat::Webp) => "webp",
        Some(ImageFormat::Bmp) => "bmp",
        _ if bytes.starts_with(b"%PDF-") => "pdf",
        _ if bytes.starts_with(b"PK\x03\x04") => "zip",
        _ => "bin",
    }
}

pub(crate) fn pretty_json(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if !trimmed.starts_with(['{', '[']) {
        return None;
    }
    serde_json::from_str::<serde::de::IgnoredAny>(trimmed).ok()?;
    let mut out = String::with_capacity(trimmed.len() * 2);
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = trimmed.chars().peekable();
    let indent = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            '{' | '[' => {
                out.push(ch);
                while chars.peek().is_some_and(|next| next.is_whitespace()) {
                    chars.next();
                }
                match chars.peek() {
                    Some('}' | ']') => out.extend(chars.next()),
                    _ => {
                        depth += 1;
                        indent(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                indent(&mut out, depth);
                out.push(ch);
            }
            ',' => {
                out.push(ch);
                indent(&mut out, depth);
            }
            ':' => out.push_str(": "),
            ch if ch.is_whitespace() => {}
            ch => out.push(ch),
        }
    }
    Some(out)
}

fn wrap_line(line: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= WRAP_COLUMNS {
        out.push(line.to_string());
        return;
    }
    let mut start = 0;
    while chars.len() - start > WRAP_COLUMNS {
        let limit = start + WRAP_COLUMNS;
        let end = (start + WRAP_COLUMNS / 2..limit)
            .rev()
            .find(|index| chars[*index].is_whitespace())
            .map_or(limit, |index| index + 1);
        out.push(chars[start..end].iter().collect());
        start = end;
    }
    out.push(chars[start..].iter().collect());
}

pub(crate) fn wrapped(text: &str) -> (Vec<String>, bool) {
    let mut end = text.len().min(MAX_TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut lines = Vec::new();
    for line in text[..end].split('\n') {
        wrap_line(line.trim_end_matches('\r'), &mut lines);
    }
    (lines, end < text.len())
}

fn plain_lines(text: &str) -> (Rc<[HighlightedLine]>, bool) {
    let (lines, cut) = wrapped(text);
    let lines = lines
        .into_iter()
        .map(|line| HighlightedLine {
            text: SharedString::from(line),
            tokens: Vec::new(),
        })
        .collect();
    (lines, cut)
}

fn code_lines(text: &str) -> Rc<[HighlightedLine]> {
    let (lines, _) = wrapped(text);
    lines.iter().map(|line| highlight_line(line)).collect()
}

pub(crate) fn hex_row(bytes: &[u8], row: usize) -> String {
    let start = row * HEX_ROW_BYTES;
    let chunk = &bytes[start.min(bytes.len())..(start + HEX_ROW_BYTES).min(bytes.len())];
    let mut line = format!("{start:08x}  ");
    for index in 0..HEX_ROW_BYTES {
        match chunk.get(index) {
            Some(byte) => line.push_str(&format!("{byte:02x} ")),
            None => line.push_str("   "),
        }
        if index == HEX_ROW_BYTES / 2 - 1 {
            line.push(' ');
        }
    }
    line.push_str(" |");
    line.extend(chunk.iter().map(|byte| {
        if byte.is_ascii_graphic() || *byte == b' ' {
            char::from(*byte)
        } else {
            '.'
        }
    }));
    line.push('|');
    line
}

fn hex_expression(driver: DriverKind, column: &str) -> Option<String> {
    Some(match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => format!("encode({column}, 'hex')"),
        DriverKind::MySql | DriverKind::MariaDb => format!("HEX({column})"),
        DriverKind::Sqlite | DriverKind::DuckDb | DriverKind::ClickHouse => {
            format!("hex({column})")
        }
        DriverKind::SqlServer => format!("CONVERT(VARCHAR(MAX), {column}, 2)"),
        _ => return None,
    })
}

impl ResultsView {
    fn binary_query(
        &self,
        data_row: usize,
        column: usize,
        cx: &App,
    ) -> Option<(ConnectionId, String)> {
        let (connection, driver) = self.driver(cx)?;
        let Editing::Ready(source) = &self.editing else {
            return None;
        };
        if source.key.is_empty() {
            return None;
        }
        let result = self.result.as_ref()?;
        let name = quote_ident(driver, &result.columns().get(column)?.name);
        let expression = hex_expression(driver, &name)?;
        let condition = source
            .key
            .iter()
            .map(|key| {
                let key_name = quote_ident(driver, &result.columns()[*key].name);
                format!(
                    "{key_name} = {}",
                    value_literal(driver, &result.value(data_row, *key))
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let table = qualified_ident(
            driver,
            source.table.schema.as_deref().unwrap_or(""),
            &source.table.table,
        );
        Some((
            connection,
            format!("SELECT {expression} FROM {table} WHERE {condition}"),
        ))
    }

    pub(crate) fn view_active_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.selection.as_ref().map(|selection| selection.active) else {
            return;
        };
        let Some(column) = self
            .layout
            .as_ref()
            .and_then(|layout| layout.data_column(active.col))
        else {
            return;
        };
        let row = self.rows().data_row(active.row);
        let view = cx.entity();
        window.defer(cx, move |window, cx| {
            view_cell(&view, row, column, false, window, cx);
        });
    }
}

fn load_bytes(
    connection: ConnectionId,
    sql: String,
    cx: &mut App,
) -> Task<Result<Vec<u8>, SharedString>> {
    let run = Session::global(cx).update(cx, |session, cx| {
        session.execute_untracked(
            connection,
            sql,
            ExecuteOptions::read_only().with_row_limit(Some(1)),
            CancelToken::new(),
            cx,
        )
    });
    cx.background_spawn(async move {
        let outcomes = run.await.map_err(|error| error.to_string())?;
        if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
            return Err(error.to_string().into());
        }
        let rows = outcomes
            .iter()
            .find_map(StatementOutcome::rows)
            .filter(|rows| domain::ResultSet::row_count(rows.as_ref()) > 0)
            .ok_or_else(|| SharedString::from(t("The row is no longer there")))?;
        match domain::ResultSet::value(rows.as_ref(), 0, 0) {
            Value::Text(text) => decode_hex(&text)
                .ok_or_else(|| SharedString::from(t("The server sent a value Cryo can't read"))),
            _ => Ok(Vec::new()),
        }
    })
}

pub(crate) fn view_cell(
    view: &Entity<ResultsView>,
    data_row: usize,
    column: usize,
    at_pointer: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (name, value, query) = {
        let this = view.read(cx);
        let Some(result) = this.result.as_ref() else {
            return;
        };
        let Some(name) = result
            .columns()
            .get(column)
            .map(|column| column.name.clone())
        else {
            return;
        };
        if data_row >= result.row_count() {
            return;
        }
        (
            name,
            result.value(data_row, column),
            this.binary_query(data_row, column, cx),
        )
    };
    let raw: Option<Arc<str>> = match value {
        Value::Null => None,
        Value::Bool(value) => Some(Arc::from(value.to_string())),
        Value::Int(value) => Some(Arc::from(value.to_string())),
        Value::Float(value) => Some(Arc::from(value.to_string())),
        Value::Text(text) => Some(Arc::from(text.as_ref())),
    };
    let position = if at_pointer {
        window.mouse_position() + point(px(-12.), px(14.))
    } else {
        let viewport = window.viewport_size();
        point(
            ((viewport.width - px(VIEWER_WIDTH)) / 2.).max(px(8.)),
            ((viewport.height - px(VIEWER_HEIGHT + 130.)) / 2.).max(px(8.)),
        )
    };
    let viewer = cx.new(|cx| {
        let mut viewer = CellViewer::new(SharedString::from(name.to_string()), raw, cx);
        viewer.load(query, cx);
        viewer
    });
    ui::show_overlay(viewer.clone(), position, gpui::Corner::TopLeft, window, cx);
    window.focus(&viewer.focus_handle(cx));
}

pub(crate) struct CellViewer {
    name: SharedString,
    raw: Option<Arc<str>>,
    text: Rc<[HighlightedLine]>,
    text_cut: bool,
    json: Option<(Arc<str>, Rc<[HighlightedLine]>)>,
    bytes: Option<Arc<[u8]>>,
    total_bytes: u64,
    image: Option<Arc<Image>>,
    loading: bool,
    note: Option<SharedString>,
    mode: Mode,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _load: Option<Task<()>>,
}

impl EventEmitter<DismissEvent> for CellViewer {}

impl Focusable for CellViewer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CellViewer {
    fn new(name: SharedString, raw: Option<Arc<str>>, cx: &mut Context<Self>) -> Self {
        let text = raw.as_deref().unwrap_or_default();
        let (lines, text_cut) = plain_lines(text);
        let json = pretty_json(text).map(|pretty| {
            let lines = code_lines(&pretty);
            (Arc::<str>::from(pretty), lines)
        });
        let preview = parse_preview(text);
        let mode = if json.is_some() {
            Mode::Json
        } else if preview.is_some() {
            Mode::Hex
        } else {
            Mode::Text
        };
        let mut this = Self {
            name,
            raw,
            text: lines,
            text_cut,
            json,
            bytes: None,
            total_bytes: 0,
            image: None,
            loading: false,
            note: None,
            mode,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _load: None,
        };
        if let Some((bytes, total)) = preview {
            this.total_bytes = total;
            this.set_bytes(bytes);
        }
        this
    }

    fn set_bytes(&mut self, bytes: Vec<u8>) {
        let complete = bytes.len() as u64 >= self.total_bytes;
        self.image = image_format(&bytes)
            .filter(|_| complete && previewable(&bytes))
            .map(|format| Arc::new(Image::from_bytes(format, bytes.clone())));
        if self.image.is_some() {
            self.mode = Mode::Image;
        }
        self.bytes = Some(Arc::from(bytes));
    }

    fn partial(&self) -> bool {
        self.bytes
            .as_ref()
            .is_some_and(|bytes| (bytes.len() as u64) < self.total_bytes)
    }

    fn load(&mut self, query: Option<(ConnectionId, String)>, cx: &mut Context<Self>) {
        if !self.partial() {
            return;
        }
        if self.total_bytes > MAX_LOAD_BYTES {
            self.note = Some(
                t("This value is too large to load here. Only its first bytes are shown.").into(),
            );
            return;
        }
        let Some((connection, sql)) = query else {
            self.note = Some(
                t("Only the first bytes are shown. Open the table itself, with its primary key, to load the whole value.")
                    .into(),
            );
            return;
        };
        self.loading = true;
        let load = load_bytes(connection, sql, cx);
        self._load = Some(cx.spawn(async move |this, cx| {
            let loaded = load.await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match loaded {
                    Ok(bytes) => {
                        this.total_bytes = bytes.len() as u64;
                        this.set_bytes(bytes);
                    }
                    Err(error) => this.note = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn modes(&self) -> Vec<Mode> {
        let mut modes = Vec::new();
        if self.image.is_some() {
            modes.push(Mode::Image);
        }
        if self.json.is_some() {
            modes.push(Mode::Json);
        }
        if self.bytes.is_some() {
            modes.push(Mode::Hex);
        }
        modes.push(Mode::Text);
        modes
    }

    fn copy_text(&self) -> Option<String> {
        match self.mode {
            Mode::Json => self.json.as_ref().map(|(pretty, _)| pretty.to_string()),
            Mode::Hex | Mode::Image => self.bytes.as_ref().map(|bytes| {
                let mut hex = String::with_capacity(bytes.len() * 2);
                for byte in bytes.iter() {
                    hex.push_str(&format!("{byte:02x}"));
                }
                hex
            }),
            Mode::Text => self.raw.as_ref().map(|raw| raw.to_string()),
        }
    }

    fn save(&self, cx: &mut App) {
        if let Some(bytes) = self.bytes.clone().filter(|_| !self.partial()) {
            let name = format!("{}.{}", self.name, file_extension(&bytes));
            crate::export::save_bytes_as(name, bytes.to_vec(), cx);
        } else if let Some((pretty, _)) = self.json.as_ref() {
            crate::save_text_as(format!("{}.json", self.name), pretty.to_string(), cx);
        } else if let Some(raw) = self.raw.as_ref() {
            crate::save_text_as(format!("{}.txt", self.name), raw.to_string(), cx);
        }
    }

    fn summary(&self) -> String {
        if self.raw.is_none() {
            return String::from("NULL");
        }
        if self.bytes.is_some() {
            return ui::tf(
                "{} bytes",
                &[&crate::format::thousands(self.total_bytes as usize)],
            );
        }
        let raw = self.raw.as_deref().unwrap_or_default();
        ui::tf(
            "{} characters · {} lines",
            &[
                &crate::format::thousands(raw.chars().count()),
                &crate::format::thousands(raw.lines().count().max(1)),
            ],
        )
    }

    fn render_lines(&self, lines: Rc<[HighlightedLine]>, cx: &mut Context<Self>) -> AnyElement {
        let syntax = cx.theme().syntax;
        let line_height = cx.theme().fonts.mono_line_height();
        uniform_list(
            "cell-viewer-lines",
            lines.len(),
            move |range: Range<usize>, _, _| {
                range
                    .map(|index| {
                        div()
                            .h(line_height)
                            .px_2()
                            .whitespace_nowrap()
                            .child(styled_line(&lines[index], &syntax))
                    })
                    .collect()
            },
        )
        .track_scroll(self.scroll.clone())
        .size_full()
        .into_any_element()
    }

    fn render_hex(&self, bytes: Arc<[u8]>, cx: &mut Context<Self>) -> AnyElement {
        let line_height = cx.theme().fonts.mono_line_height();
        let rows = bytes.len().div_ceil(HEX_ROW_BYTES).max(1);
        uniform_list("cell-viewer-hex", rows, move |range: Range<usize>, _, _| {
            range
                .map(|row| {
                    div()
                        .h(line_height)
                        .px_2()
                        .whitespace_nowrap()
                        .child(hex_row(&bytes, row))
                })
                .collect()
        })
        .track_scroll(self.scroll.clone())
        .size_full()
        .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.raw.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(Label::new("NULL").mono().color(Color::Muted))
                .into_any_element();
        }
        match self.mode {
            Mode::Image => match self.image.clone() {
                Some(image) => div()
                    .size_full()
                    .p_2()
                    .child(img(image).size_full().object_fit(ObjectFit::ScaleDown))
                    .into_any_element(),
                None => self.render_lines(self.text.clone(), cx),
            },
            Mode::Json => match self.json.as_ref() {
                Some((_, lines)) => self.render_lines(lines.clone(), cx),
                None => self.render_lines(self.text.clone(), cx),
            },
            Mode::Hex => match self.bytes.clone() {
                Some(bytes) => self.render_hex(bytes, cx),
                None => self.render_lines(self.text.clone(), cx),
            },
            Mode::Text => self.render_lines(self.text.clone(), cx),
        }
    }
}

impl Render for CellViewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let modes = self.modes();
        let weak = cx.entity().downgrade();
        let selected = modes
            .iter()
            .position(|mode| *mode == self.mode)
            .unwrap_or(0);
        let choices = modes.clone();
        let tabs = (modes.len() > 1).then(|| {
            modes
                .iter()
                .fold(
                    SegmentedControl::new("cell-viewer-modes")
                        .size(ButtonSize::Compact)
                        .selected(selected),
                    |control, mode| control.option(mode.label(), None),
                )
                .on_select(move |index, _, cx| {
                    let Some(mode) = choices.get(index).copied() else {
                        return;
                    };
                    weak.update(cx, |this, cx| {
                        this.mode = mode;
                        this.scroll = UniformListScrollHandle::new();
                        cx.notify();
                    })
                    .ok();
                })
        });
        let note = self.note.clone().or_else(|| {
            (self.text_cut && self.mode == Mode::Text).then(|| {
                SharedString::from(t(
                    "Only the beginning is shown. Copy and Save use the whole value.",
                ))
            })
        });
        let can_copy = self.raw.is_some();
        let body = self.render_body(cx);
        div()
            .id("cell-viewer")
            .occlude()
            .track_focus(&self.focus_handle)
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(self.name.clone())
                    .width(px(VIEWER_WIDTH))
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .children(tabs)
                                    .when(self.loading, |this| {
                                        this.child(
                                            Spinner::new()
                                                .id("cell-viewer-spinner")
                                                .size(IconSize::Small),
                                        )
                                    })
                                    .child(div().flex_1())
                                    .child(
                                        Label::new(self.summary())
                                            .size(LabelSize::XSmall)
                                            .color(Color::Muted),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(VIEWER_HEIGHT))
                                    .w_full()
                                    .rounded_md()
                                    .bg(colors.editor)
                                    .border_1()
                                    .border_color(colors.border_variant)
                                    .overflow_hidden()
                                    .font_mono(cx)
                                    .text_size(cx.theme().fonts.mono_size)
                                    .text_color(colors.text)
                                    .child(body),
                            )
                            .children(note.map(|note| {
                                Label::new(note).size(LabelSize::XSmall).color(Color::Muted)
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .justify_end()
                                    .child(
                                        Button::new("cell-viewer-save", t("Save to file…"))
                                            .icon(IconName::Download)
                                            .size(ButtonSize::Compact)
                                            .style(ButtonStyle::Ghost)
                                            .disabled(!can_copy)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save(cx);
                                                cx.emit(DismissEvent);
                                            })),
                                    )
                                    .child(
                                        Button::new("cell-viewer-copy", t("Copy"))
                                            .icon(IconName::Copy)
                                            .size(ButtonSize::Compact)
                                            .style(ButtonStyle::Filled)
                                            .disabled(!can_copy)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(text) = this.copy_text() {
                                                    copy_to_clipboard(cx, text);
                                                }
                                                cx.emit(DismissEvent);
                                            })),
                                    ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_previews_give_back_their_bytes() {
        assert_eq!(
            parse_preview("0x89504e47 (4 bytes)"),
            Some((vec![0x89, 0x50, 0x4e, 0x47], 4))
        );
        assert_eq!(
            parse_preview("0xff00… (2048 bytes)"),
            Some((vec![0xff, 0], 2048))
        );
        assert_eq!(parse_preview("<0 bytes>"), Some((Vec::new(), 0)));
        assert_eq!(parse_preview("0x12"), None);
        assert_eq!(parse_preview("hello"), None);
        assert_eq!(parse_preview("0xzz (1 bytes)"), None);
        assert_eq!(decode_hex("DEADbeef"), Some(vec![0xde, 0xad, 0xbe, 0xef]));
        assert_eq!(decode_hex("abc"), None);
    }

    #[test]
    fn json_is_indented_without_reordering() {
        assert_eq!(
            pretty_json(r#"{"b":1,"a":[true,null,{"x":"a,b: {c}"}],"e":{},"n":[]}"#).as_deref(),
            Some(
                "{\n  \"b\": 1,\n  \"a\": [\n    true,\n    null,\n    {\n      \"x\": \"a,b: {c}\"\n    }\n  ],\n  \"e\": {},\n  \"n\": []\n}"
            )
        );
        assert_eq!(pretty_json("42"), None);
        assert_eq!(pretty_json("{not json}"), None);
        assert_eq!(
            pretty_json(r#"["a\"]"]"#).as_deref(),
            Some("[\n  \"a\\\"]\"\n]")
        );
    }

    #[test]
    fn long_lines_wrap_and_images_are_recognised() {
        let (lines, cut) = wrapped(&"word ".repeat(40));
        assert!(!cut);
        assert!(lines.len() > 1);
        assert!(
            lines
                .iter()
                .all(|line| line.chars().count() <= WRAP_COLUMNS)
        );
        assert_eq!(wrapped("a\r\nb").0, vec!["a", "b"]);
        assert_eq!(
            image_format(b"\x89PNG\r\n\x1a\nrest"),
            Some(ImageFormat::Png)
        );
        assert_eq!(image_format(b"\xff\xd8\xff\xe0"), Some(ImageFormat::Jpeg));
        assert_eq!(image_format(b"<svg"), None);
        assert_eq!(file_extension(b"%PDF-1.7"), "pdf");
    }

    #[test]
    fn image_sizes_are_read_before_decoding() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&320u32.to_be_bytes());
        png.extend_from_slice(&180u32.to_be_bytes());
        assert_eq!(image_size(&png), Some((320, 180)));
        assert!(previewable(&png));
        let mut bomb = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bomb.extend_from_slice(&60_000u32.to_be_bytes());
        bomb.extend_from_slice(&60_000u32.to_be_bytes());
        assert!(!previewable(&bomb));
        assert!(!previewable(b"\x89PNG\r\n\x1a\n"));
        let gif = b"GIF89a\x40\x01\xb4\x00rest";
        assert_eq!(image_size(gif), Some((320, 180)));
        let jpeg = [
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00,
            0xb4, 0x01, 0x40, 0x03,
        ];
        assert_eq!(image_size(&jpeg), Some((320, 180)));
        assert_eq!(image_size(&[0xff, 0xd8, 0xff, 0xe0, 0x00]), None);
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        webp.extend_from_slice(&[0x3f, 0x01, 0x00, 0xb3, 0x00, 0x00]);
        assert_eq!(image_size(&webp), Some((320, 180)));
    }

    #[test]
    fn hex_rows_show_offsets_and_text() {
        let bytes: Vec<u8> = (0..20).map(|value| value + 0x41).collect();
        assert_eq!(
            hex_row(&bytes, 0),
            "00000000  41 42 43 44 45 46 47 48  49 4a 4b 4c 4d 4e 4f 50  |ABCDEFGHIJKLMNOP|"
        );
        assert!(hex_row(&bytes, 1).starts_with("00000010  51 52 53 54 "));
        assert!(hex_row(&bytes, 1).ends_with("|QRST|"));
    }
}
