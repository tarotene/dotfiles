//! 引数なしで起動したときの TUI: 入力欄でラベルを組み、プレビューを見ながら印刷する。
//!
//! キー入力の解釈(`Form::update`)は端末に触れない純粋な処理にして、試験できる形にしている。
//! 描画と印刷(端末・Bluetooth に触れる部分)は `run` にまとめた。

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Position};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::{DefaultTerminal, Frame};

use crate::bitmap::Bitmap;
use crate::protocol::{Tape, TAPES};
use crate::render::{Align, Design};

/// フォントの候補(fontconfig の名前)。左右キーで選ぶ。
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

/// 入力欄。並びは画面の上から下。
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

impl FieldId {
    fn label(self) -> String {
        match self {
            Self::Line(i) => format!("文字 {}", i + 1),
            Self::Qr => "QR".into(),
            Self::Image => "画像 PNG".into(),
            Self::Font => "フォント".into(),
            Self::Size => "大きさ".into(),
            Self::Align => "揃え".into(),
            Self::Pad => "前後の空白".into(),
            Self::Copies => "枚数".into(),
            Self::Tape => "テープ".into(),
        }
    }

    fn is_choice(self) -> bool {
        matches!(self, Self::Font | Self::Align | Self::Tape)
    }

    fn is_number(self) -> bool {
        matches!(self, Self::Size | Self::Pad | Self::Copies)
    }
}

/// 端末に依らないキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Next,
    Prev,
    Left,
    Right,
    Print,
    Save,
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

impl Form {
    pub fn focused(&self) -> FieldId {
        FIELDS[self.focus]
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

    /// 欄に表示する値。
    pub fn value(&self, id: FieldId) -> String {
        match id {
            FieldId::Line(i) => self.lines[i].clone(),
            FieldId::Qr => self.qr.clone(),
            FieldId::Image => self.image.clone(),
            FieldId::Font => format!("◀ {} ▶", FONTS[self.font]),
            FieldId::Size => {
                if self.size.is_empty() {
                    "(自動)".into()
                } else {
                    format!("{} pt", self.size)
                }
            }
            FieldId::Align => {
                let name = match ALIGNS[self.align] {
                    Align::Left => "左",
                    Align::Center => "中央",
                    Align::Right => "右",
                };
                format!("◀ {name} ▶")
            }
            FieldId::Pad => {
                if self.pad.is_empty() {
                    "0 px".into()
                } else {
                    format!("{} px", self.pad)
                }
            }
            FieldId::Copies => self.copies.clone(),
            FieldId::Tape => {
                let label = TAPES[self.tape].label();
                if self.tape_locked {
                    format!("{label}(プリンタから)")
                } else {
                    format!("◀ {label} ▶")
                }
            }
        }
    }

    pub fn update(&mut self, key: Key) -> Action {
        let id = self.focused();
        match key {
            Key::Quit => Action::Quit,
            Key::Print => Action::Print,
            Key::Save => Action::Save,
            Key::Next => {
                self.focus = cycle(self.focus, FIELDS.len(), true);
                Action::None
            }
            Key::Prev => {
                self.focus = cycle(self.focus, FIELDS.len(), false);
                Action::None
            }
            Key::Left | Key::Right => {
                let fwd = key == Key::Right;
                match id {
                    FieldId::Font => self.font = cycle(self.font, FONTS.len(), fwd),
                    FieldId::Align => self.align = cycle(self.align, ALIGNS.len(), fwd),
                    FieldId::Tape if !self.tape_locked => {
                        self.tape = cycle(self.tape, TAPES.len(), fwd)
                    }
                    _ => return Action::None,
                }
                Action::Changed
            }
            Key::Char(c) => {
                if id.is_choice() || (id.is_number() && !c.is_ascii_digit()) {
                    return Action::None;
                }
                match self.text_mut(id) {
                    Some(s) => {
                        s.push(c);
                        Action::Changed
                    }
                    None => Action::None,
                }
            }
            Key::Backspace => match self.text_mut(id).and_then(String::pop) {
                Some(_) => Action::Changed,
                None => Action::None,
            },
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
                    .with_context(|| format!("{what} は整数"))
            }
        };
        let text = |s: &str| (!s.trim().is_empty()).then(|| s.to_string());
        Ok(Design {
            lines: self.lines.to_vec(),
            font: Some(FONTS[self.font].to_string()),
            font_size: number(&self.size, "大きさ")?,
            align: ALIGNS[self.align],
            qr: text(&self.qr),
            images: text(&self.image)
                .map(|p| vec![expand_home(&p)])
                .unwrap_or_default(),
            pad: number(&self.pad, "前後の空白")?.unwrap_or(0) as usize,
        })
    }

    pub fn copies(&self) -> Result<u32> {
        match self.copies.parse::<u32>() {
            Ok(n) if n >= 1 => Ok(n),
            _ => bail!("枚数は 1 以上の整数"),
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
        KeyCode::Char('c' | 'q') if ctrl => Key::Quit,
        KeyCode::Esc => Key::Quit,
        KeyCode::Char(c) if !ctrl => Key::Char(c),
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Tab | KeyCode::Down | KeyCode::Enter => Key::Next,
        KeyCode::BackTab | KeyCode::Up => Key::Prev,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        _ => return None,
    })
}

struct App {
    form: Form,
    preview: Option<Result<Bitmap, String>>,
    dirty_since: Option<Instant>,
    message: String,
    printer: Option<String>,
}

impl App {
    fn rerender(&mut self) {
        self.preview = Some(
            self.form
                .design()
                .and_then(|d| d.render(&self.form.tape()))
                .map_err(|e| format!("{e:#}")),
        );
        self.dirty_since = None;
    }

    fn ready_bitmap(&mut self) -> Result<Bitmap> {
        if self.dirty_since.is_some() || self.preview.is_none() {
            self.rerender();
        }
        match &self.preview {
            Some(Ok(b)) => Ok(b.clone()),
            Some(Err(e)) => bail!("{e}"),
            None => bail!("まだ何も組んでいない"),
        }
    }
}

fn draw(frame: &mut Frame, app: &App) {
    let [form_area, preview_area, status_area, help_area] = Layout::vertical([
        Constraint::Length(FIELDS.len() as u16 + 2),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let label_w = 12usize;
    let lines: Vec<Line> = FIELDS
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let focused = i == app.form.focus;
            let label = pad_to_width(&id.label(), label_w);
            let style = if focused {
                Style::new().fg(Color::Black).bg(Color::Cyan)
            } else {
                Style::new().fg(Color::Gray)
            };
            Line::from(vec![
                Span::styled(label, style),
                Span::raw(app.form.value(*id)),
            ])
        })
        .collect();
    let title = match &app.printer {
        Some(p) => format!(" ptlabel — {p} "),
        None => " ptlabel — プリンタ未接続(デザインと保存だけ) ".to_string(),
    };
    let form_block = Block::bordered().title(title);
    let inner = form_block.inner(form_area);
    frame.render_widget(Paragraph::new(lines).block(form_block), form_area);

    // 文字の欄にいるときは、値の末尾にカーソルを置く。
    let id = app.form.focused();
    if !id.is_choice() {
        let typed = match id {
            FieldId::Line(i) => app.form.lines[i].clone(),
            FieldId::Qr => app.form.qr.clone(),
            FieldId::Image => app.form.image.clone(),
            FieldId::Size => app.form.size.clone(),
            FieldId::Pad => app.form.pad.clone(),
            FieldId::Copies => app.form.copies.clone(),
            _ => String::new(),
        };
        let x = inner.x + (label_w + Span::raw(typed).width()) as u16;
        frame.set_cursor_position(Position::new(x, inner.y + app.form.focus as u16));
    }

    let tape = app.form.tape();
    let (title, body): (String, Vec<Line>) = match &app.preview {
        None => (
            " プレビュー ".into(),
            vec![Line::raw("文字・QR・画像のどれかを入れると、ここに出る")],
        ),
        Some(Err(e)) => (
            " プレビュー ".into(),
            vec![Line::styled(e.clone(), Style::new().fg(Color::Red))],
        ),
        Some(Ok(b)) => {
            let cols = preview_area.width.saturating_sub(2) as usize;
            let lines = preview_area.height.saturating_sub(2) as usize;
            let rows = b
                .to_halfblocks(cols, lines)
                .into_iter()
                .map(|s| Line::styled(s, Style::new().fg(Color::Black).bg(Color::White)))
                .collect();
            (
                format!(
                    " プレビュー — {} テープ、長さ {:.1}mm ",
                    tape.label(),
                    b.width() as f64 * 25.4 / crate::protocol::DPI as f64
                ),
                rows,
            )
        }
    };
    frame.render_widget(
        Paragraph::new(body).block(Block::bordered().title(title)),
        preview_area,
    );
    frame.render_widget(
        Paragraph::new(app.message.as_str()).style(Style::new().add_modifier(Modifier::BOLD)),
        status_area,
    );
    frame.render_widget(
        Paragraph::new(
            "Tab/↑↓: 欄の移動  ←→: 選択の切替  Ctrl+P: 印刷  Ctrl+S: PNG に保存  Esc: 終了",
        )
        .style(Style::new().fg(Color::DarkGray)),
        help_area,
    );
}

/// 端末の表示幅で `width` 桁になるよう、右を空白で埋める(全角は 2 桁)。
fn pad_to_width(s: &str, width: usize) -> String {
    let w = Span::raw(s).width();
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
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

/// 接続し、入っているテープが組んだときのテープと同じかを確かめてから印刷する。
fn print(o: &crate::Options, form: &Form, bitmap: &Bitmap) -> Result<String> {
    let copies = form.copies()?;
    let mut link = crate::connect_quiet(o)?;
    let status = crate::query_status(&mut link)?;
    let errors = status.errors();
    if !errors.is_empty() {
        bail!("プリンタがエラーの状態: {}", errors.join("、"));
    }
    let tape = status.tape()?;
    if tape != form.tape() {
        bail!(
            "入っているテープは {} で、組んだのは {}。テープ欄を合わせて組み直す",
            tape.label(),
            form.tape().label()
        );
    }
    let job = crate::protocol::Job::new(tape, status.media_type);
    for _ in 0..copies {
        crate::print_one(&mut link, &job, bitmap)?;
    }
    Ok(format!("{copies} 枚印刷しました"))
}

fn event_loop(terminal: &mut DefaultTerminal, o: &crate::Options, app: &mut App) -> Result<()> {
    loop {
        terminal.draw(|f| draw(f, app))?;
        if let Some(t) = app.dirty_since {
            if t.elapsed() >= DEBOUNCE {
                app.rerender();
                continue;
            }
        }
        if !event::poll(Duration::from_millis(50))? {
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
            Action::Save => {
                app.message = match app.ready_bitmap().and_then(|b| save(&b)) {
                    Ok(p) => format!("{} に保存しました", p.display()),
                    Err(e) => format!("保存できなかった: {e:#}"),
                };
            }
            Action::Print => {
                app.message = "印刷しています…".into();
                terminal.draw(|f| draw(f, app))?;
                app.message = match app.ready_bitmap().and_then(|b| print(o, &app.form, &b)) {
                    Ok(m) => m,
                    Err(e) => format!("印刷できなかった: {e:#}"),
                };
            }
        }
    }
}

pub fn run(o: &crate::Options) -> Result<()> {
    let mut app = App {
        form: Form::default(),
        preview: None,
        dirty_since: None,
        message: String::new(),
        printer: None,
    };
    eprintln!("プリンタの状態を読んでいます…");
    match crate::connect_quiet(o).and_then(|mut l| crate::query_status(&mut l)) {
        Ok(status) => match status.tape() {
            Ok(tape) => {
                app.form.set_printer_tape(tape);
                app.printer = Some(format!("{} {}", tape.label(), status.media_type_name()));
            }
            Err(e) => app.message = format!("テープを確かめられない: {e:#}"),
        },
        Err(e) => app.message = format!("プリンタに繋がらない: {e:#}"),
    }
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, o, &mut app);
    ratatui::restore();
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

    #[test]
    fn typing_fills_the_focused_line_and_marks_a_change() {
        let mut f = Form::default();
        assert_eq!(f.update(Key::Char('工')), Action::Changed);
        typed(&mut f, "具箱");
        f.update(Key::Next);
        typed(&mut f, "Tools");
        assert_eq!(f.lines[0], "工具箱");
        assert_eq!(f.lines[1], "Tools");
        assert_eq!(f.update(Key::Backspace), Action::Changed);
        assert_eq!(f.lines[1], "Tool");
    }

    #[test]
    fn focus_wraps_both_ways() {
        let mut f = Form::default();
        f.update(Key::Prev);
        assert_eq!(f.focused(), FieldId::Tape);
        f.update(Key::Next);
        assert_eq!(f.focused(), FieldId::Line(0));
    }

    #[test]
    fn number_fields_take_digits_only() {
        let mut f = Form::default();
        while f.focused() != FieldId::Size {
            f.update(Key::Next);
        }
        assert_eq!(f.update(Key::Char('a')), Action::None);
        typed(&mut f, "40");
        assert_eq!(f.design().unwrap().font_size, Some(40));
    }

    #[test]
    fn choices_cycle_with_left_right_and_ignore_typing() {
        let mut f = Form::default();
        while f.focused() != FieldId::Font {
            f.update(Key::Next);
        }
        assert_eq!(f.update(Key::Char('x')), Action::None);
        assert_eq!(f.update(Key::Left), Action::Changed);
        assert_eq!(f.font, FONTS.len() - 1);
        assert_eq!(f.update(Key::Right), Action::Changed);
        assert_eq!(f.font, 0);
    }

    #[test]
    fn printer_tape_locks_the_tape_choice() {
        let mut f = Form::default();
        f.set_printer_tape(Tape::from_mm(12).unwrap());
        while f.focused() != FieldId::Tape {
            f.update(Key::Next);
        }
        assert_eq!(f.update(Key::Right), Action::None);
        assert_eq!(f.tape().width_mm, 12);
        assert!(f.value(FieldId::Tape).contains("プリンタから"));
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
    fn draw_shows_form_preview_and_help() {
        let mut form = Form::default();
        typed(&mut form, "工具箱");
        form.set_printer_tape(Tape::from_mm(24).unwrap());
        let mut bitmap = Bitmap::blank(40, 128);
        for x in 0..40 {
            bitmap.set(x, 0, true);
        }
        let app = App {
            form,
            preview: Some(Ok(bitmap)),
            dirty_since: None,
            message: "3 枚印刷しました".into(),
            printer: Some("24mm ラミネートテープ".into()),
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 40)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .chunks(80)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>() + "\n")
            .collect();
        if std::env::var_os("PTLABEL_SHOW_SCREEN").is_some() {
            eprintln!("{screen}");
        }
        // 全角の文字は 2 桁を使い、2 桁目は空白のセルになるので、空白を除いて比べる。
        let packed = screen.replace(' ', "");
        assert!(packed.contains("24mmラミネートテープ"));
        assert!(packed.contains("工具箱"));
        assert!(packed.contains("プレビュー—24mmテープ、長さ5.6mm"));
        assert!(screen.contains('▀'));
        assert!(packed.contains("3枚印刷しました"));
        assert!(packed.contains("Ctrl+P:印刷"));
        // 欄名は表示幅 12 桁に揃い、値はどの行も枠の内側から 12 桁目で始まる。
        let buf = terminal.backend().buffer();
        let value_col = 1 + 12;
        assert_eq!(buf[(value_col, 1)].symbol(), "工"); // 文字 1
        assert_eq!(buf[(value_col, 7)].symbol(), "◀"); // フォント(全角の欄名)
        assert_eq!(buf[(value_col, 8)].symbol(), "("); // 大きさ
        assert_eq!(buf[(value_col, 11)].symbol(), "1"); // 枚数
    }

    #[test]
    fn keys_map_from_crossterm() {
        assert_eq!(
            map_key(KeyCode::Char('p'), KeyModifiers::CONTROL),
            Some(Key::Print)
        );
        assert_eq!(
            map_key(KeyCode::Char('p'), KeyModifiers::NONE),
            Some(Key::Char('p'))
        );
        assert_eq!(map_key(KeyCode::Esc, KeyModifiers::NONE), Some(Key::Quit));
        assert_eq!(
            map_key(KeyCode::BackTab, KeyModifiers::SHIFT),
            Some(Key::Prev)
        );
        assert_eq!(map_key(KeyCode::F(1), KeyModifiers::NONE), None);
    }
}
