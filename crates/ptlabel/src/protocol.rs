//! Brother P-touch のラスタコマンド(PT-E550W / PT-P750W / PT-P710BT 共通、128 ピン・180 dpi)。
//!
//! 正本は Brother "Software Developer's Manual — Raster Command Reference
//! PT-E550W/P750W/P710BT"(cv_pte550wp750wp710bt_eng_raster_102.pdf)。この版の PDF は Brother の
//! サイトから直接は取れなかったので、テープ幅ごとのピン表は、同じ文書の p.20「2.3 Print Area」を写した
//! nbuchwitz/ptouch の `src/ptouch/printers.py`(PTP710BT の PIN_CONFIGS)から取った(取得 2026-12-17)。
//! 送る順と各コマンドの値も同じリポジトリの `printer.py` と、robby-cornelissen/pt-p710bt-label-maker
//! (Bluetooth で P710BT に印刷した実例)に合わせた。docs/label-printer.md に経緯を書いた。

use anyhow::{bail, Result};

use crate::bitmap::Bitmap;

/// ヘッドのピン数と、1 ラスタ行のバイト数。
pub const TOTAL_PINS: usize = 128;
pub const BYTES_PER_LINE: usize = TOTAL_PINS / 8;
/// 送り方向の解像度(dot/inch)。
pub const DPI: usize = 180;

/// テープ幅ごとの、印字できるピンの範囲。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tape {
    pub width_mm: u8,
    /// ヘッドの端から、印字できない分のピン数。
    pub left_pins: usize,
    /// 印字できるピン数(= ラベル画像の高さの上限)。
    pub print_pins: usize,
}

/// PT-P710BT が扱うラミネートテープ(TZe)。3.5mm は本体が 4 と報告する。
pub const TAPES: [Tape; 6] = [
    Tape {
        width_mm: 4,
        left_pins: 52,
        print_pins: 24,
    },
    Tape {
        width_mm: 6,
        left_pins: 48,
        print_pins: 32,
    },
    Tape {
        width_mm: 9,
        left_pins: 39,
        print_pins: 50,
    },
    Tape {
        width_mm: 12,
        left_pins: 29,
        print_pins: 70,
    },
    Tape {
        width_mm: 18,
        left_pins: 8,
        print_pins: 112,
    },
    Tape {
        width_mm: 24,
        left_pins: 0,
        print_pins: 128,
    },
];

impl Tape {
    pub fn from_mm(width_mm: u8) -> Result<Self> {
        let mm = if width_mm == 3 { 4 } else { width_mm };
        match TAPES.iter().find(|t| t.width_mm == mm) {
            Some(t) => Ok(*t),
            None => {
                bail!(
                    "{width_mm}mm tape is not supported by the PT-P710BT (use 3.5/6/9/12/18/24mm)"
                )
            }
        }
    }

    /// 表示用の幅(3.5mm を 3.5 と書く)。
    pub fn label(&self) -> String {
        if self.width_mm == 4 {
            "3.5mm".into()
        } else {
            format!("{}mm", self.width_mm)
        }
    }
}

/// `ESC i S` に本体が返す 32 バイトの状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub model: u8,
    /// 電池残量(バイト 6)。値の意味は `battery_name` を参照。
    pub battery: u8,
    pub error1: u8,
    pub error2: u8,
    pub media_width_mm: u8,
    pub media_type: u8,
    pub status_type: u8,
    pub phase: u8,
    pub tape_color: u8,
    pub text_color: u8,
}

/// 状態の種類(バイト 18)。0x00 は状態要求への返答。
pub const STATUS_PRINT_DONE: u8 = 0x01;
pub const STATUS_ERROR: u8 = 0x02;
pub const STATUS_TURNED_OFF: u8 = 0x04;

impl Status {
    pub fn parse(buf: &[u8]) -> Result<Self> {
        if buf.len() != 32 {
            bail!("status reply is {} bytes, expected 32", buf.len());
        }
        if buf[0..4] != [0x80, 0x20, 0x42, 0x30] {
            bail!(
                "status reply does not start with 80 20 42 30: {:02x?}. Wrong RFCOMM channel? (the PT-P710BT serial port is channel 2)",
                &buf[0..4]
            );
        }
        Ok(Self {
            model: buf[4],
            battery: buf[6],
            error1: buf[8],
            error2: buf[9],
            media_width_mm: buf[10],
            media_type: buf[11],
            status_type: buf[18],
            phase: buf[19],
            tape_color: buf[24],
            text_color: buf[25],
        })
    }

    /// 立っているエラーを、本人が読める言葉で返す。
    pub fn errors(&self) -> Vec<&'static str> {
        const E1: [(u8, &str); 5] = [
            (0x01, "no tape"),
            (0x02, "end of tape"),
            (0x04, "cutter jam"),
            (0x08, "weak battery"),
            (0x40, "high-voltage adapter"),
        ];
        const E2: [(u8, &str); 8] = [
            (0x01, "wrong tape"),
            (0x02, "expansion buffer full"),
            (0x04, "communication error"),
            (0x08, "communication buffer full"),
            (0x10, "cover open"),
            (0x20, "overheating"),
            (0x40, "black marking not detected"),
            (0x80, "system error"),
        ];
        let mut out = Vec::new();
        out.extend(
            E1.iter()
                .filter(|(b, _)| self.error1 & b != 0)
                .map(|(_, s)| *s),
        );
        out.extend(
            E2.iter()
                .filter(|(b, _)| self.error2 & b != 0)
                .map(|(_, s)| *s),
        );
        out
    }

    /// 電池残量。値の対応は 560 ピン機の文書の表(thermal-label の PT のプロトコルの頁が写したもの)で、
    /// PT-P710BT で同じかは未確認(2026-12-17 に読んだ満充電に近い本体は 0x00 を返した)。
    pub fn battery_name(&self) -> String {
        match self.battery {
            0x00 => "battery full".into(),
            0x01 => "battery half".into(),
            0x02 => "battery low".into(),
            0x03 => "battery: charge needed".into(),
            0x04 => "on AC power".into(),
            other => format!("battery 0x{other:02x}"),
        }
    }

    pub fn media_type_name(&self) -> &'static str {
        match self.media_type {
            0x00 => "no tape",
            0x01 => "laminated",
            0x03 => "non-laminated",
            0x11 | 0x17 => "heat-shrink tube",
            0xff => "incompatible tape",
            _ => "unknown tape",
        }
    }

    pub fn tape(&self) -> Result<Tape> {
        if self.media_width_mm == 0 {
            bail!("no tape loaded");
        }
        Tape::from_mm(self.media_width_mm)
    }
}

/// 状態の要求: 受信バッファの無効化(NUL を 100 個)、初期化(`ESC @`)、状態要求(`ESC i S`)。
pub fn status_request() -> Vec<u8> {
    let mut out = vec![0u8; 100];
    out.extend_from_slice(&[0x1b, 0x40, 0x1b, 0x69, 0x53]);
    out
}

/// TIFF の PackBits で圧縮する。
pub fn packbits(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        // 同じ値の連続を数える(最大 128)。
        let mut run = 1;
        while i + run < data.len() && run < 128 && data[i + run] == data[i] {
            run += 1;
        }
        if run >= 2 {
            out.push((257 - run) as u8);
            out.push(data[i]);
            i += run;
            continue;
        }
        // 2 個以上の連続が始まる手前までを、そのまま並べる(最大 128)。
        let start = i;
        while i < data.len() && i - start < 128 && !(i + 1 < data.len() && data[i] == data[i + 1]) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&data[start..i]);
    }
    out
}

/// ラベル画像の 1 列(x)を、ヘッドの 128 ピン分のラスタ行(16 バイト)にする。
///
/// 画像の上端(y = 0)がピン `left_pins` に当たり、ピン 0 はバイト 0 の最上位ビット。画像が印字ピン数より
/// 低いときは、印字範囲の中で上下中央に置く。
pub fn raster_line(bitmap: &Bitmap, x: usize, tape: &Tape) -> [u8; BYTES_PER_LINE] {
    let mut line = [0u8; BYTES_PER_LINE];
    let offset = tape.left_pins + (tape.print_pins.saturating_sub(bitmap.height())) / 2;
    for y in 0..bitmap.height().min(tape.print_pins) {
        if bitmap.get(x, y) {
            let pin = offset + y;
            line[pin / 8] |= 0x80 >> (pin % 8);
        }
    }
    line
}

/// 1 枚分の印刷ジョブ。
#[derive(Clone, Debug)]
pub struct Job {
    pub tape: Tape,
    /// 本体の状態が報告したテープの種類(`ESC i z` にそのまま渡す)。
    pub media_type: u8,
    /// 印字の前後の送り(ドット)。Brother の既定に合わせて 2mm 相当。
    pub margin_dots: u16,
    pub auto_cut: bool,
}

impl Job {
    pub fn new(tape: Tape, media_type: u8) -> Self {
        Self {
            tape,
            media_type,
            margin_dots: 14,
            auto_cut: true,
        }
    }

    /// 送るバイト列の全体。
    pub fn encode(&self, bitmap: &Bitmap) -> Result<Vec<u8>> {
        if bitmap.height() > self.tape.print_pins {
            bail!(
                "image is {}px tall; {} tape prints at most {}px",
                bitmap.height(),
                self.tape.label(),
                self.tape.print_pins
            );
        }
        if bitmap.width() == 0 {
            bail!("image has zero length");
        }
        let lines = bitmap.width() as u32;
        let mut out = vec![0u8; 100];
        // 初期化、ラスタモード、状態の自動通知を有効にする(ESC i ! 00。印刷完了・エラーを本体から
        // 送らせる。P710BT を Bluetooth で動かした robby-cornelissen/pt-p710bt-label-maker も送っている)。
        out.extend_from_slice(&[0x1b, 0x40, 0x1b, 0x69, 0x61, 0x01, 0x1b, 0x69, 0x21, 0x00]);
        // 印刷情報(ESC i z): 有効フラグ(品質優先 0x80 | 幅 0x04 | 種類 0x02)、種類、幅、長さ 0、行数、ページ 0、0。
        out.extend_from_slice(&[
            0x1b,
            0x69,
            0x7a,
            0x86,
            self.media_type,
            self.tape.width_mm,
            0x00,
        ]);
        out.extend_from_slice(&lines.to_le_bytes());
        out.extend_from_slice(&[0x00, 0x00]);
        // 各種モード(ESC i M): 自動カット。
        out.extend_from_slice(&[0x1b, 0x69, 0x4d, if self.auto_cut { 0x40 } else { 0x00 }]);
        // 1 枚ごとにカット(ESC i A 1)。
        out.extend_from_slice(&[0x1b, 0x69, 0x41, 0x01]);
        // 拡張モード(ESC i K): 連続印刷なし(最後の 1 枚を送ってカットする)。
        out.extend_from_slice(&[0x1b, 0x69, 0x4b, 0x08]);
        // 余白(ESC i d)。
        out.extend_from_slice(&[0x1b, 0x69, 0x64]);
        out.extend_from_slice(&self.margin_dots.to_le_bytes());
        // 圧縮モード: TIFF(PackBits)。PT-E550W 系は圧縮しないとカットされない(nbuchwitz/ptouch の注記)。
        out.extend_from_slice(&[0x4d, 0x02]);
        for x in 0..bitmap.width() {
            let line = raster_line(bitmap, x, &self.tape);
            if line.iter().all(|b| *b == 0) {
                out.push(0x5a);
            } else {
                let packed = packbits(&line);
                out.push(0x47);
                out.extend_from_slice(&(packed.len() as u16).to_le_bytes());
                out.extend_from_slice(&packed);
            }
        }
        // 印刷して排出(SUB)。
        out.push(0x1a);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpackbits(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let n = data[i] as i8;
            i += 1;
            if n >= 0 {
                let len = n as usize + 1;
                out.extend_from_slice(&data[i..i + len]);
                i += len;
            } else if n != -128 {
                let len = 1 - n as isize;
                out.extend(std::iter::repeat_n(data[i], len as usize));
                i += 1;
            }
        }
        out
    }

    #[test]
    fn packbits_known_vector() {
        // Apple の TN1023 の例。
        let raw = [
            0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0xaa, 0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0x22,
            0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa,
        ];
        assert_eq!(unpackbits(&packbits(&raw)), raw);
        assert_eq!(packbits(&[0u8; 16]), vec![0xf1, 0x00]);
    }

    #[test]
    fn packbits_round_trips_varied_lines() {
        let cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![1],
            vec![1, 2],
            vec![1, 1],
            (0..=255).collect(),
            vec![7; 300],
            (0..200).map(|i| (i % 3) as u8).collect(),
        ];
        for c in cases {
            assert_eq!(unpackbits(&packbits(&c)), c, "{c:?}");
        }
    }

    #[test]
    fn raster_line_maps_top_row_to_left_pin_msb_first() {
        let tape = Tape::from_mm(24).unwrap();
        let mut b = Bitmap::blank(1, 128);
        b.set(0, 0, true);
        b.set(0, 127, true);
        let line = raster_line(&b, 0, &tape);
        assert_eq!(line[0], 0x80);
        assert_eq!(line[15], 0x01);
    }

    #[test]
    fn raster_line_respects_tape_margin_and_centers_short_images() {
        let tape = Tape::from_mm(12).unwrap(); // 左 29 ピン、印字 70 ピン
        let mut full = Bitmap::blank(1, 70);
        full.set(0, 0, true);
        assert_eq!(raster_line(&full, 0, &tape)[29 / 8], 0x80 >> (29 % 8));

        let mut short = Bitmap::blank(1, 10); // (70 - 10) / 2 = 30 だけ下げる
        short.set(0, 0, true);
        let pin = 29 + 30;
        assert_eq!(raster_line(&short, 0, &tape)[pin / 8], 0x80 >> (pin % 8));
    }

    #[test]
    fn status_parses_the_reply_read_on_the_real_printer() {
        // 2026-12-17 に vega から PT-P710BT(24mm ラミネート、白地黒字)へ RFCOMM チャネル 2 で読んだ応答。
        let raw = [
            0x80, 0x20, 0x42, 0x30, 0x76, 0x30, 0x00, 0x00, 0x00, 0x00, 0x18, 0x01, 0x01, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        let s = Status::parse(&raw).unwrap();
        assert_eq!(s.model, 0x76);
        assert_eq!(s.battery_name(), "battery full");
        assert_eq!(s.media_width_mm, 24);
        assert_eq!(s.media_type_name(), "laminated");
        assert_eq!(s.status_type, 0x00);
        assert!(s.errors().is_empty());
        assert_eq!(s.tape().unwrap().print_pins, 128);
    }

    #[test]
    fn status_rejects_the_iap_channel_reply() {
        // チャネル 1(Apple の iAP)に送ると、この繰り返しが返る。
        let raw: Vec<u8> = [0xff, 0x55, 0x02, 0x00, 0xee, 0x10]
            .iter()
            .cycle()
            .take(32)
            .copied()
            .collect();
        let err = Status::parse(&raw).unwrap_err().to_string();
        assert!(err.contains("channel 2"), "{err}");
    }

    #[test]
    fn status_lists_errors() {
        let mut raw = [0u8; 32];
        raw[0..4].copy_from_slice(&[0x80, 0x20, 0x42, 0x30]);
        raw[8] = 0x01;
        raw[9] = 0x10;
        raw[18] = STATUS_ERROR;
        let s = Status::parse(&raw).unwrap();
        assert_eq!(s.errors(), vec!["no tape", "cover open"]);
    }

    #[test]
    fn job_encodes_header_lines_and_trailer() {
        let tape = Tape::from_mm(24).unwrap();
        let mut b = Bitmap::blank(3, 128);
        b.set(1, 0, true);
        let bytes = Job::new(tape, 0x01).encode(&b).unwrap();
        assert!(bytes[..100].iter().all(|b| *b == 0));
        let header = &bytes[100..];
        assert_eq!(
            &header[..10],
            &[0x1b, 0x40, 0x1b, 0x69, 0x61, 0x01, 0x1b, 0x69, 0x21, 0x00]
        );
        let header = &header[4..];
        assert_eq!(
            &header[6..19],
            &[0x1b, 0x69, 0x7a, 0x86, 0x01, 24, 0x00, 3, 0, 0, 0, 0x00, 0x00]
        );
        assert_eq!(&header[19..23], &[0x1b, 0x69, 0x4d, 0x40]);
        assert_eq!(&header[23..27], &[0x1b, 0x69, 0x41, 0x01]);
        assert_eq!(&header[27..31], &[0x1b, 0x69, 0x4b, 0x08]);
        assert_eq!(&header[31..36], &[0x1b, 0x69, 0x64, 14, 0]);
        assert_eq!(&header[36..38], &[0x4d, 0x02]);
        let body = &header[38..];
        // 1 列目は空行(Z)、2 列目は G + 長さ + PackBits、3 列目は空行、最後に SUB。
        assert_eq!(body[0], 0x5a);
        assert_eq!(body[1], 0x47);
        let len = u16::from_le_bytes([body[2], body[3]]) as usize;
        let mut expect = [0u8; 16];
        expect[0] = 0x80;
        assert_eq!(unpackbits(&body[4..4 + len]), expect);
        assert_eq!(&body[4 + len..], &[0x5a, 0x1a]);
    }

    #[test]
    fn job_rejects_images_taller_than_the_tape() {
        let tape = Tape::from_mm(12).unwrap();
        assert!(Job::new(tape, 0x01).encode(&Bitmap::blank(5, 71)).is_err());
    }

    #[test]
    fn tape_from_mm_maps_3_5mm_and_rejects_36mm() {
        assert_eq!(Tape::from_mm(4).unwrap().label(), "3.5mm");
        assert!(Tape::from_mm(36).is_err());
    }
}
