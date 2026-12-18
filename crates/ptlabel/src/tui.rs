//! 引数なしで起動したときの TUI: 入力欄でラベルを組み、プレビューを見ながら印刷する。
//!
//! 操作は一般的なフォームの TUI に合わせる(本人の指示、2026-12-17): Tab/Shift+Tab・↑↓ で欄を移り、
//! 文字の欄は ←→・Home/End でカーソルを動かしてその位置に入力し、選択の欄は ←→・Space・Enter で
//! 切り替える。Ctrl+P で印刷、Ctrl+S で保存、Ctrl+R で繋ぎ直し、Ctrl+C・Ctrl+Q・Esc で終了する。
//!
//! キー入力の解釈(`Form::update`)は端末に触れない純粋な処理にして、試験できる形にしている。
//! プリンタとのやり取り(接続に最大 10 秒かかる)は裏のスレッド(`worker`)が受け持ち、画面は
//! 待たずに操作を受け付ける。TUI を開いている間は、本体の無操作での自動電源オフを避けるため、
//! 一定の間隔で状態を問い合わせる(これで電源オフを防げるかは未実測)。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::{DefaultTerminal, Frame};

use crate::bitmap::Bitmap;
use crate::protocol::{Status, Tape, TAPES};
use crate::render::{Align, Design};

/// フォントの候補(fontconfig の名前)。
pub const FONTS: [&str; 5] = [
    "Noto Sans CJK JP:bold",
    "Noto Sans CJK JP",
    "Noto Serif CJK JP:bold",
    "UDEV Gothic",
    "DejaVu Sans:bold",
];
const ALIGNS: [Align; 3] = [Align::Left, Align::Center, Align::Right];
/// 入力が止まってからプレビューを描き直すまでの間。
const DEBOUNCE: Duration = Duration::from_millis(300);
/// 繋がっている間に状態を問い合わせる間隔(自動電源オフを避ける)。
const KEEP_ALIVE: Duration = Duration::from_secs(120);
/// 欄名の表示幅(桁)。
const LABEL_W: usize = 8;

/// 入力欄。並びは左の列の上から下、続いて右の列の上から下(Tab の順)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    Line(usize),
    Qr,
    Image,
    Font,
    Size,
    Align,
    Pad,
    Copies,
    Tape,
}

const FIELDS: [FieldId; 12] = [
    FieldId::Line(0),
    FieldId::Line(1),
    FieldId::Line(2),
    FieldId::Line(3),
    FieldId::Qr,
    FieldId::Image,
    FieldId::Font,
    FieldId::Size,
    FieldId::Align,
    FieldId::Pad,
    FieldId::Copies,
    FieldId::Tape,
];
/// 1 列に並べる欄の数。
const ROWS: usize = 6;

impl FieldId {
    fn label(self) -> String {
        match self {
            Self::Line(i) => format!("Line {}", i + 1),
            Self::Qr => "QR".into(),
            Self::Image => "Image".into(),
            Self::Font => "Font".into(),
            Self::Size => "Size".into(),
            Self::Align => "Align".into(),
            Self::Pad => "Padding".into(),
            Self::Copies => "Copies".into(),
            Self::Tape => "Tape".into(),
        }
    }

    fn is_choice(self) -> bool {
        matches!(self, Self::Font | Self::Align | Self::Tape)
    }

    fn is_number(self) -> bool {
        matches!(self, Self::Size | Self::Pad | Self::Copies)
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Qr => "URL or text",
            Self::Image => "path to a black-and-white PNG",
            Self::Size => "auto",
            Self::Pad => "0",
            _ => "",
        }
    }
}

/// 端末に依らないキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    ClearLine,
    Enter,
    NextField,
    PrevField,
    Print,
    Save,
    Reconnect,
    Quit,
}

/// キーを受けた結果、外側がすること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// デザインが変わった(プレビューを描き直す)。
    Changed,
    Print,
    Save,
    Reconnect,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub lines: [String; 4],
    pub qr: String,
    pub image: String,
    pub font: usize,
    pub size: String,
    pub align: usize,
    pub pad: String,
    pub copies: String,
    pub tape: usize,
    /// プリンタが報告したテープ幅で決まっているとき、テープ欄は動かさない。
    pub tape_locked: bool,
    pub focus: usize,
    /// 文字の欄のカーソル(文字数で数えた位置)。
    pub cursor: usize,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            lines: Default::default(),
            qr: String::new(),
            image: String::new(),
            font: 0,
            size: String::new(),
            align: 1,
            pad: String::new(),
            copies: "1".into(),
            tape: TAPES.len() - 1,
            tape_locked: false,
            focus: 0,
            cursor: 0,
        }
    }
}

fn cycle(i: usize, len: usize, forward: bool) -> usize {
    if forward {
        (i + 1) % len
    } else {
        (i + len - 1) % len
    }
}

/// 文字数で数えた位置を、バイトの位置にする。
fn byte_at(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

impl Form {
    pub fn focused(&self) -> FieldId {
        FIELDS[self.focus]
    }

    fn text(&self, id: FieldId) -> Option<&String> {
        match id {
            FieldId::Line(i) => Some(&self.lines[i]),
            FieldId::Qr => Some(&self.qr),
            FieldId::Image => Some(&self.image),
            FieldId::Size => Some(&self.size),
            FieldId::Pad => Some(&self.pad),
            FieldId::Copies => Some(&self.copies),
            _ => None,
        }
    }

    fn text_mut(&mut self, id: FieldId) -> Option<&mut String> {
        match id {
            FieldId::Line(i) => Some(&mut self.lines[i]),
            FieldId::Qr => Some(&mut self.qr),
            FieldId::Image => Some(&mut self.image),
            FieldId::Size => Some(&mut self.size),
            FieldId::Pad => Some(&mut self.pad),
            FieldId::Copies => Some(&mut self.copies),
            _ => None,
        }
    }

    fn move_focus(&mut self, forward: bool) {
        self.focus = cycle(self.focus, FIELDS.len(), forward);
        self.cursor = self.text(self.focused()).map_or(0, |s| s.chars().count());
    }

    /// 選択の欄を 1 つ進める・戻す。動いたら真。
    fn cycle_choice(&mut self, forward: bool) -> bool {
        match self.focused() {
            FieldId::Font => self.font = cycle(self.font, FONTS.len(), forward),
            FieldId::Align => self.align = cycle(self.align, ALIGNS.len(), forward),
            FieldId::Tape if !self.tape_locked => {
                self.tape = cycle(self.tape, TAPES.len(), forward)
            }
            _ => return false,
        }
        true
    }

    /// 欄に表示する値。空の文字の欄は `None`(呼び出し側が placeholder を薄く出す)。
    pub fn value(&self, id: FieldId) -> Option<String> {
        match id {
            FieldId::Font => Some(format!("‹ {} ›", FONTS[self.font])),
            FieldId::Align => Some(format!(
                "‹ {} ›",
                match ALIGNS[self.align] {
                    Align::Left => "left",
                    Align::Center => "center",
                    Align::Right => "right",
                }
            )),
            FieldId::Tape => {
                let label = TAPES[self.tape].label();
                Some(if self.tape_locked {
                    format!("{label} (loaded)")
                } else {
                    format!("‹ {label} ›")
                })
            }
            _ => self.text(id).filter(|s| !s.is_empty()).cloned(),
        }
    }

    pub fn update(&mut self, key: Key) -> Action {
        let id = self.focused();
        match key {
            Key::Quit => return Action::Quit,
            Key::Print => return Action::Print,
            Key::Save => return Action::Save,
            Key::Reconnect => return Action::Reconnect,
            Key::NextField => self.move_focus(true),
            Key::PrevField => self.move_focus(false),
            _ if id.is_choice() => {
                let moved = match key {
                    Key::Left => self.cycle_choice(false),
                    Key::Right | Key::Enter | Key::Char(' ') => self.cycle_choice(true),
                    _ => false,
                };
                return if moved { Action::Changed } else { Action::None };
            }
            Key::Enter => self.move_focus(true),
            _ => return self.edit(id, key),
        }
        Action::None
    }

    fn edit(&mut self, id: FieldId, key: Key) -> Action {
        let cursor = self.cursor;
        let Some(text) = self.text_mut(id) else {
            return Action::None;
        };
        let len = text.chars().count();
        let cursor = cursor.min(len);
        let (new_cursor, changed) = match key {
            Key::Char(c) if id.is_number() && !c.is_ascii_digit() => (cursor, false),
            Key::Char(c) => {
                text.insert(byte_at(text, cursor), c);
                (cursor + 1, true)
            }
            Key::Backspace if cursor > 0 => {
                text.remove(byte_at(text, cursor - 1));
                (cursor - 1, true)
            }
            Key::Delete if cursor < len => {
                text.remove(byte_at(text, cursor));
                (cursor, true)
            }
            Key::ClearLine if !text.is_empty() => {
                text.clear();
                (0, true)
            }
            Key::Left => (cursor.saturating_sub(1), false),
            Key::Right => ((cursor + 1).min(len), false),
            Key::Home => (0, false),
            Key::End => (len, false),
            _ => (cursor, false),
        };
        self.cursor = new_cursor;
        if changed {
            Action::Changed
        } else {
            Action::None
        }
    }

    pub fn tape(&self) -> Tape {
        TAPES[self.tape]
    }

    pub fn set_printer_tape(&mut self, tape: Tape) {
        if let Some(i) = TAPES.iter().position(|t| *t == tape) {
            self.tape = i;
            self.tape_locked = true;
        }
    }

    pub fn design(&self) -> Result<Design> {
        let number = |s: &str, what: &str| -> Result<Option<u32>> {
            if s.is_empty() {
                Ok(None)
            } else {
                s.parse()
                    .map(Some)
                    .with_context(|| format!("{what} must be a number"))
            }
        };
        let text = |s: &str| (!s.trim().is_empty()).then(|| s.to_string());
        Ok(Design {
            lines: self.lines.to_vec(),
            font: Some(FONTS[self.font].to_string()),
            font_size: number(&self.size, "Size")?,
            align: ALIGNS[self.align],
            qr: text(&self.qr),
            images: text(&self.image)
                .map(|p| vec![expand_home(p.trim())])
                .unwrap_or_default(),
            pad: number(&self.pad, "Padding")?.unwrap_or(0) as usize,
        })
    }

    pub fn copies(&self) -> Result<u32> {
        match self.copies.parse::<u32>() {
            Ok(n) if n >= 1 => Ok(n),
            _ => bail!("Copies must be 1 or more"),
        }
    }
}

fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}

/// crossterm のキーを `Key` にする。
fn map_key(code: KeyCode, mods: KeyModifiers) -> Option<Key> {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    Some(match code {
        KeyCode::Char('p') if ctrl => Key::Print,
        KeyCode::Char('s') if ctrl => Key::Save,
        KeyCode::Char('r') if ctrl => Key::Reconnect,
        KeyCode::Char('c' | 'q') if ctrl => Key::Quit,
        KeyCode::Char('u') if ctrl => Key::ClearLine,
        KeyCode::Char('a') if ctrl => Key::Home,
        KeyCode::Char('e') if ctrl => Key::End,
        KeyCode::Char(_) if ctrl => return None,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Esc => Key::Quit,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab | KeyCode::Down => Key::NextField,
        KeyCode::BackTab | KeyCode::Up => Key::PrevField,
        _ => return None,
    })
}

/// 裏のスレッドへの依頼。
enum Request {
    Status,
    Print {
        bitmap: Bitmap,
        tape: Tape,
        copies: u32,
    },
}

/// 裏のスレッドからの返事。
enum Reply {
    Status(std::result::Result<Status, String>),
    /// 刷った枚数と、そのうち本体の完了の報告がなかった枚数。
    Printed(std::result::Result<(u32, u32), String>),
}

/// 接続の状態(画面の上部に出す)。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Link {
    Connecting,
    Ready { name: String, detail: String },
    Offline(String),
}

/// プリンタとのやり取りを受け持つスレッド。依頼ごとに接続し直す(本体は無操作で電源が切れ、
/// 繋ぎっぱなしの接続はそのとき切れるため)。
fn worker(o: crate::Options, requests: Receiver<Request>, replies: Sender<Reply>) {
    for request in requests {
        let reply = match request {
            Request::Status => Reply::Status(
                crate::connect_quiet(&o)
                    .and_then(|mut link| crate::query_status(&mut link))
                    .map_err(|e| format!("{e:#}")),
            ),
            Request::Print {
                bitmap,
                tape,
                copies,
            } => Reply::Printed(print(&o, &bitmap, tape, copies).map_err(|e| format!("{e:#}"))),
        };
        if replies.send(reply).is_err() {
            return;
        }
    }
}

/// 接続し、入っているテープが組んだときのテープと同じかを確かめてから印刷する。
fn print(o: &crate::Options, bitmap: &Bitmap, tape: Tape, copies: u32) -> Result<(u32, u32)> {
    let mut link = crate::connect_quiet(o)?;
    let status = crate::query_status(&mut link)?;
    let errors = status.errors();
    if !errors.is_empty() {
        bail!("printer is in an error state: {}", errors.join(", "));
    }
    let loaded = status.tape()?;
    if loaded != tape {
        bail!(
            "the loaded tape is {}, but the label was composed for {}",
            loaded.label(),
            tape.label()
        );
    }
    let job = crate::protocol::Job::new(loaded, status.media_type);
    let mut unconfirmed = 0;
    for _ in 0..copies {
        if crate::print_one(&mut link, &job, bitmap)? == crate::Printed::Unconfirmed {
            unconfirmed += 1;
        }
    }
    Ok((copies, unconfirmed))
}

struct App {
    form: Form,
    preview: Option<std::result::Result<Bitmap, String>>,
    dirty_since: Option<Instant>,
    message: (String, bool),
    link: Link,
    printer_name: String,
    busy: Option<&'static str>,
    last_contact: Instant,
}

impl App {
    fn new(printer_name: String) -> Self {
        Self {
            form: Form::default(),
            preview: None,
            dirty_since: None,
            message: (String::new(), false),
            link: Link::Connecting,
            printer_name,
            busy: Some("Connecting"),
            last_contact: Instant::now(),
        }
    }

    fn info(&mut self, s: impl Into<String>) {
        self.message = (s.into(), false);
    }

    fn error(&mut self, s: impl Into<String>) {
        self.message = (s.into(), true);
    }

    fn rerender(&mut self) {
        self.preview = if self.form.design().map(|d| d.is_empty()).unwrap_or(false) {
            None
        } else {
            Some(
                self.form
                    .design()
                    .and_then(|d| d.render(&self.form.tape()))
                    .map_err(|e| format!("{e:#}")),
            )
        };
        self.dirty_since = None;
    }

    fn ready_bitmap(&mut self) -> Result<Bitmap> {
        if self.dirty_since.is_some() || self.preview.is_none() {
            self.rerender();
        }
        match &self.preview {
            Some(Ok(b)) => Ok(b.clone()),
            Some(Err(e)) => bail!("{e}"),
            None => bail!("nothing to print yet"),
        }
    }

    fn on_reply(&mut self, reply: Reply) {
        self.busy = None;
        self.last_contact = Instant::now();
        match reply {
            Reply::Status(Ok(status)) => match status.tape() {
                Ok(tape) => {
                    let changed = self.form.tape() != tape;
                    self.form.set_printer_tape(tape);
                    if changed {
                        self.dirty_since = Some(Instant::now() - DEBOUNCE);
                    }
                    let errors = status.errors();
                    let mut detail = format!(
                        "{} {} · {}",
                        tape.label(),
                        status.media_type_name(),
                        status.battery_name()
                    );
                    if !errors.is_empty() {
                        detail.push_str(&format!(" · {}", errors.join(", ")));
                    }
                    self.link = Link::Ready {
                        name: self.printer_name.clone(),
                        detail,
                    };
                }
                Err(e) => {
                    self.form.tape_locked = false;
                    self.link = Link::Ready {
                        name: self.printer_name.clone(),
                        detail: format!("{e:#}"),
                    };
                }
            },
            Reply::Status(Err(e)) => {
                self.form.tape_locked = false;
                self.link = Link::Offline(e);
                self.error("Printer not reachable. It powers off when idle: turn it on, then press Ctrl+R.");
            }
            Reply::Printed(Ok((n, unconfirmed))) => {
                let plural = if n == 1 { "" } else { "s" };
                if unconfirmed == 0 {
                    self.info(format!("Printed {n} label{plural}."))
                } else {
                    self.info(format!(
                        "Sent {n} label{plural}; the printer did not confirm {unconfirmed} of them."
                    ))
                }
            }
            Reply::Printed(Err(e)) => {
                if e.contains("cannot connect") {
                    self.form.tape_locked = false;
                    self.link = Link::Offline(e.clone());
                }
                self.error(format!("Print failed: {e}"));
            }
        }
    }
}

fn pad_to_width(s: &str, width: usize) -> String {
    let w = Span::raw(s).width();
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
}

fn draw_field(frame: &mut Frame, area: Rect, app: &App, index: usize) {
    let id = FIELDS[index];
    let focused = index == app.form.focus;
    let label_style = if focused {
        Style::new().fg(Color::Black).bg(Color::Cyan)
    } else {
        Style::new().fg(Color::Gray)
    };
    let mut spans = vec![
        Span::styled(pad_to_width(&id.label(), LABEL_W), label_style),
        Span::raw(" "),
    ];
    match app.form.value(id) {
        Some(v) => spans.push(Span::raw(v)),
        None => spans.push(Span::styled(
            id.placeholder(),
            Style::new().fg(Color::DarkGray),
        )),
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    if focused && !id.is_choice() {
        let typed: String = app
            .form
            .text(id)
            .map(|s| s.chars().take(app.form.cursor).collect())
            .unwrap_or_default();
        let x = area.x + (LABEL_W + 1 + Span::raw(typed).width()) as u16;
        frame.set_cursor_position(Position::new(x.min(area.right().saturating_sub(1)), area.y));
    }
}

fn draw(frame: &mut Frame, app: &App) {
    let [form_area, preview_area, status_area, help_area] = Layout::vertical([
        Constraint::Length(ROWS as u16 + 2),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let (title, title_style) = match &app.link {
        Link::Connecting => (
            format!(" ptlabel · connecting to {}… ", app.printer_name),
            Style::new().fg(Color::Yellow),
        ),
        Link::Ready { name, detail } => (
            format!(" ptlabel · {name} · {detail} "),
            Style::new().fg(Color::Green),
        ),
        Link::Offline(_) => (
            " ptlabel · printer offline (design and save still work) ".to_string(),
            Style::new().fg(Color::Red),
        ),
    };
    let block = Block::bordered().title(Line::styled(title, title_style));
    let inner = block.inner(form_area);
    frame.render_widget(block, form_area);
    let [left, _, right] = Layout::horizontal([
        Constraint::Percentage(55),
        Constraint::Length(2),
        Constraint::Fill(1),
    ])
    .areas(inner);
    for i in 0..FIELDS.len() {
        let col = if i < ROWS { left } else { right };
        let row = (i % ROWS) as u16;
        if row < col.height {
            draw_field(frame, Rect::new(col.x, col.y + row, col.width, 1), app, i);
        }
    }

    let tape = app.form.tape();
    let (title, body): (String, Vec<Line>) = match &app.preview {
        None => (
            " Preview ".into(),
            vec![Line::styled(
                "Type some text, a QR payload or an image path to see the label here.",
                Style::new().fg(Color::DarkGray),
            )],
        ),
        Some(Err(e)) => (
            " Preview ".into(),
            vec![Line::styled(e.clone(), Style::new().fg(Color::Red))],
        ),
        Some(Ok(b)) => {
            let cols = preview_area.width.saturating_sub(2) as usize;
            let rows = preview_area.height.saturating_sub(2) as usize;
            let lines = b
                .to_halfblocks(cols, rows)
                .into_iter()
                .map(|s| Line::styled(s, Style::new().fg(Color::Black).bg(Color::White)))
                .collect();
            (
                format!(
                    " Preview · {} tape · {:.1} mm ",
                    tape.label(),
                    b.width() as f64 * 25.4 / crate::protocol::DPI as f64
                ),
                lines,
            )
        }
    };
    frame.render_widget(
        Paragraph::new(body).block(Block::bordered().title(title)),
        preview_area,
    );

    let (text, style) = match app.busy {
        Some(what) => (format!("{what}…"), Style::new().fg(Color::Yellow)),
        None if app.message.1 => (app.message.0.clone(), Style::new().fg(Color::Red)),
        None => (app.message.0.clone(), Style::new().fg(Color::Green)),
    };
    frame.render_widget(
        Paragraph::new(text).style(style.add_modifier(Modifier::BOLD)),
        status_area,
    );

    let key = |k: &'static str| Span::styled(k, Style::new().add_modifier(Modifier::REVERSED));
    let help = Line::from(vec![
        key(" ^P "),
        Span::raw(" Print  "),
        key(" ^S "),
        Span::raw(" Save PNG  "),
        key(" ^R "),
        Span::raw(" Reconnect  "),
        key(" Tab "),
        Span::raw(" Next field  "),
        key(" ←→ "),
        Span::raw(" Move / change  "),
        key(" Esc "),
        Span::raw(" Quit"),
    ]);
    frame.render_widget(Paragraph::new(help), help_area);
}

fn save(bitmap: &Bitmap) -> Result<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = PathBuf::from(format!("ptlabel-{secs}.png"));
    bitmap.write_png_file(&path)?;
    Ok(path)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    requests: &Sender<Request>,
    replies: &Receiver<Reply>,
) -> Result<()> {
    loop {
        while let Ok(reply) = replies.try_recv() {
            app.on_reply(reply);
        }
        if app.busy.is_none()
            && matches!(app.link, Link::Ready { .. })
            && app.last_contact.elapsed() >= KEEP_ALIVE
        {
            app.last_contact = Instant::now();
            let _ = requests.send(Request::Status);
        }
        if app.dirty_since.is_some_and(|t| t.elapsed() >= DEBOUNCE) {
            app.rerender();
        }
        terminal.draw(|f| draw(f, app))?;
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let Event::Key(k) = event::read()? else {
            continue;
        };
        if k.kind != KeyEventKind::Press {
            continue;
        }
        let Some(key) = map_key(k.code, k.modifiers) else {
            continue;
        };
        match app.form.update(key) {
            Action::None => {}
            Action::Changed => app.dirty_since = Some(Instant::now()),
            Action::Quit => return Ok(()),
            Action::Save => match app.ready_bitmap().and_then(|b| save(&b)) {
                Ok(p) => app.info(format!("Saved {}", p.display())),
                Err(e) => app.error(format!("Save failed: {e:#}")),
            },
            Action::Reconnect if app.busy.is_none() => {
                app.link = Link::Connecting;
                app.busy = Some("Connecting");
                let _ = requests.send(Request::Status);
            }
            Action::Print if app.busy.is_none() => {
                match app.ready_bitmap().and_then(|b| Ok((b, app.form.copies()?))) {
                    Ok((bitmap, copies)) => {
                        app.busy = Some("Printing");
                        let _ = requests.send(Request::Print {
                            bitmap,
                            tape: app.form.tape(),
                            copies,
                        });
                    }
                    Err(e) => app.error(format!("Cannot print: {e:#}")),
                }
            }
            Action::Reconnect | Action::Print => {}
        }
    }
}

pub fn run(o: &crate::Options) -> Result<()> {
    let printer_name = match &o.address {
        Some(a) => a.clone(),
        None => crate::transport::find_printer()
            .map(|(_, name)| name)
            .unwrap_or_else(|_| crate::transport::NAME_PREFIX.to_string()),
    };
    let (req_tx, req_rx) = mpsc::channel();
    let (rep_tx, rep_rx) = mpsc::channel();
    let worker_options = o.clone();
    std::thread::spawn(move || worker(worker_options, req_rx, rep_tx));
    let _ = req_tx.send(Request::Status);

    let mut app = App::new(printer_name);
    let mut terminal = ratatui::try_init().context("cannot open the terminal")?;
    let result = event_loop(&mut terminal, &mut app, &req_tx, &rep_rx);
    ratatui::try_restore().context("cannot restore the terminal")?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(form: &mut Form, s: &str) {
        for c in s.chars() {
            form.update(Key::Char(c));
        }
    }

    fn focus(form: &mut Form, id: FieldId) {
        while form.focused() != id {
            form.update(Key::NextField);
        }
    }

    #[test]
    fn typing_inserts_at_the_cursor() {
        let mut f = Form::default();
        assert_eq!(f.update(Key::Char('工')), Action::Changed);
        typed(&mut f, "箱");
        f.update(Key::Left);
        typed(&mut f, "具");
        assert_eq!(f.lines[0], "工具箱");
        f.update(Key::Home);
        f.update(Key::Delete);
        assert_eq!(f.lines[0], "具箱");
        f.update(Key::End);
        assert_eq!(f.update(Key::Backspace), Action::Changed);
        assert_eq!(f.lines[0], "具");
        assert_eq!(f.update(Key::ClearLine), Action::Changed);
        assert_eq!(f.lines[0], "");
        assert_eq!(f.update(Key::Backspace), Action::None);
    }

    #[test]
    fn enter_and_tab_move_to_the_next_field_with_the_cursor_at_the_end() {
        let mut f = Form::default();
        f.lines[1] = "abc".into();
        f.update(Key::Enter);
        assert_eq!(f.focused(), FieldId::Line(1));
        assert_eq!(f.cursor, 3);
        f.update(Key::PrevField);
        f.update(Key::PrevField);
        assert_eq!(f.focused(), FieldId::Tape);
    }

    #[test]
    fn number_fields_take_digits_only() {
        let mut f = Form::default();
        focus(&mut f, FieldId::Size);
        assert_eq!(f.update(Key::Char('a')), Action::None);
        typed(&mut f, "40");
        assert_eq!(f.design().unwrap().font_size, Some(40));
    }

    #[test]
    fn choices_cycle_with_arrows_space_and_enter() {
        let mut f = Form::default();
        focus(&mut f, FieldId::Font);
        assert_eq!(f.update(Key::Char('x')), Action::None);
        assert_eq!(f.update(Key::Left), Action::Changed);
        assert_eq!(f.font, FONTS.len() - 1);
        assert_eq!(f.update(Key::Right), Action::Changed);
        assert_eq!(f.update(Key::Char(' ')), Action::Changed);
        assert_eq!(f.update(Key::Enter), Action::Changed);
        assert_eq!(f.font, 2);
        assert_eq!(f.focused(), FieldId::Font);
    }

    #[test]
    fn printer_tape_locks_the_tape_choice() {
        let mut f = Form::default();
        f.set_printer_tape(Tape::from_mm(12).unwrap());
        focus(&mut f, FieldId::Tape);
        assert_eq!(f.update(Key::Right), Action::None);
        assert_eq!(f.tape().width_mm, 12);
        assert_eq!(f.value(FieldId::Tape).unwrap(), "12mm (loaded)");
    }

    #[test]
    fn design_collects_the_form() {
        let mut f = Form::default();
        typed(&mut f, "A");
        f.qr = "https://example.com".into();
        f.image = "  ".into();
        f.pad = "8".into();
        let d = f.design().unwrap();
        assert_eq!(d.lines[0], "A");
        assert_eq!(d.qr.as_deref(), Some("https://example.com"));
        assert!(d.images.is_empty());
        assert_eq!(d.pad, 8);
        assert_eq!(d.align, Align::Center);
        assert_eq!(d.font.as_deref(), Some(FONTS[0]));
    }

    #[test]
    fn copies_must_be_positive() {
        let mut f = Form::default();
        assert_eq!(f.copies().unwrap(), 1);
        f.copies = "0".into();
        assert!(f.copies().is_err());
    }

    #[test]
    fn offline_reply_unlocks_the_tape_and_tells_how_to_recover() {
        let mut app = App::new("PT-P710BT1234".into());
        app.form.set_printer_tape(Tape::from_mm(24).unwrap());
        app.on_reply(Reply::Status(Err("cannot connect".into())));
        assert!(!app.form.tape_locked);
        assert!(matches!(app.link, Link::Offline(_)));
        assert!(app.message.1);
        assert!(app.message.0.contains("Ctrl+R"));
        assert!(app.busy.is_none());
    }

    #[test]
    fn status_reply_locks_the_tape_and_shows_battery() {
        let mut raw = [0u8; 32];
        raw[0..4].copy_from_slice(&[0x80, 0x20, 0x42, 0x30]);
        raw[10] = 12;
        raw[11] = 0x01;
        let mut app = App::new("PT-P710BT1234".into());
        app.on_reply(Reply::Status(Ok(Status::parse(&raw).unwrap())));
        assert!(app.form.tape_locked);
        assert_eq!(app.form.tape().width_mm, 12);
        match &app.link {
            Link::Ready { detail, .. } => {
                assert_eq!(detail, "12mm laminated · battery full")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn draw_shows_form_preview_and_help() {
        let mut app = App::new("PT-P710BT1234".into());
        typed(&mut app.form, "工具箱");
        app.form.set_printer_tape(Tape::from_mm(24).unwrap());
        app.link = Link::Ready {
            name: "PT-P710BT1234".into(),
            detail: "24mm laminated · battery full".into(),
        };
        app.busy = None;
        let mut bitmap = Bitmap::blank(40, 128);
        // 文字の線や QR のモジュールに近い太さ(8px)の帯。
        for y in 0..8 {
            for x in 0..40 {
                bitmap.set(x, y, true);
            }
        }
        app.preview = Some(Ok(bitmap));
        app.info("Printed 3 labels.");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let screen: String = buf
            .content()
            .chunks(100)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>() + "\n")
            .collect();
        if std::env::var_os("PTLABEL_SHOW_SCREEN").is_some() {
            eprintln!("{screen}");
        }
        // 全角の文字は 2 桁を使い、2 桁目は空白のセルになるので、空白を除いて比べる。
        let packed = screen.replace(' ', "");
        assert!(packed.contains("PT-P710BT1234·24mmlaminated·batteryfull"));
        assert!(packed.contains("工具箱"));
        assert!(packed.contains("Preview·24mmtape·5.6mm"));
        assert!(screen.contains('█') || screen.contains('▀'));
        assert!(packed.contains("Printed3labels."));
        assert!(packed.contains("^PPrint"));
        // 欄の値は、どの行も欄名の 8 桁 + 1 桁の後ろから始まる。
        let value_col = 1 + LABEL_W as u16 + 1;
        assert_eq!(buf[(value_col, 1)].symbol(), "工"); // Line 1
        assert_eq!(buf[(value_col, 5)].symbol(), "U"); // QR の placeholder
    }

    #[test]
    fn keys_map_from_crossterm() {
        let ctrl = KeyModifiers::CONTROL;
        let none = KeyModifiers::NONE;
        assert_eq!(map_key(KeyCode::Char('p'), ctrl), Some(Key::Print));
        assert_eq!(map_key(KeyCode::Char('r'), ctrl), Some(Key::Reconnect));
        assert_eq!(map_key(KeyCode::Char('c'), ctrl), Some(Key::Quit));
        assert_eq!(map_key(KeyCode::Char('u'), ctrl), Some(Key::ClearLine));
        assert_eq!(map_key(KeyCode::Char('x'), ctrl), None);
        assert_eq!(map_key(KeyCode::Char('p'), none), Some(Key::Char('p')));
        assert_eq!(map_key(KeyCode::Esc, none), Some(Key::Quit));
        assert_eq!(map_key(KeyCode::Left, none), Some(Key::Left));
        assert_eq!(
            map_key(KeyCode::BackTab, KeyModifiers::SHIFT),
            Some(Key::PrevField)
        );
        assert_eq!(map_key(KeyCode::F(1), none), None);
    }
}
