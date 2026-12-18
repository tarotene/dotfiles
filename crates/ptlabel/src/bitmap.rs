//! ラベルの画像: 白黒 1 ビットの画素の並び。
//!
//! 座標は `ptouch-print --writepng` の PNG と同じ向きに取る。x はラベルの長さ方向(送り方向)、
//! y はテープの幅方向で、`height` がテープの印字ピン数になる。

use std::io::{BufReader, Cursor, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};

/// 白黒の画像。`dark[y * width + x]` が真なら、その画素を印字する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    width: usize,
    height: usize,
    dark: Vec<bool>,
}

impl Bitmap {
    /// 全部白の画像を作る。
    pub fn blank(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            dark: vec![false; width * height],
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// 範囲外は白として読む。
    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.dark[y * self.width + x]
    }

    pub fn set(&mut self, x: usize, y: usize, dark: bool) {
        if x < self.width && y < self.height {
            self.dark[y * self.width + x] = dark;
        }
    }

    /// PNG のバイト列を読む。透明でなく、輝度が半分より暗い画素を黒にする。
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self> {
        let mut decoder = png::Decoder::new(BufReader::new(Cursor::new(bytes)));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().context("cannot read the PNG header")?;
        let size = reader.output_buffer_size().context("PNG is too large")?;
        let mut buf = vec![0u8; size];
        let info = reader
            .next_frame(&mut buf)
            .context("cannot decode the PNG")?;
        let (width, height) = (info.width as usize, info.height as usize);
        let channels = match info.color_type {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => bail!("cannot expand the paletted PNG"),
        };
        let mut bitmap = Self::blank(width, height);
        for y in 0..height {
            let row = &buf[y * info.line_size..];
            for x in 0..width {
                let px = &row[x * channels..(x + 1) * channels];
                let (luma, alpha) = match channels {
                    1 => (u32::from(px[0]), 255),
                    2 => (u32::from(px[0]), px[1]),
                    _ => {
                        let luma = (299 * u32::from(px[0])
                            + 587 * u32::from(px[1])
                            + 114 * u32::from(px[2]))
                            / 1000;
                        (luma, if channels == 4 { px[3] } else { 255 })
                    }
                };
                bitmap.set(x, y, alpha >= 128 && luma < 128);
            }
        }
        Ok(bitmap)
    }

    pub fn from_png_file(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::from_png_bytes(&bytes)
            .with_context(|| format!("{} is not a readable PNG", path.display()))
    }

    /// 2 色パレット(0 = 白、1 = 黒)の 1 ビット PNG に書く。`ptouch-print --image` が受け付ける形。
    pub fn to_png_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::One);
            encoder.set_palette(vec![255u8, 255, 255, 0, 0, 0]);
            let mut writer = encoder
                .write_header()
                .context("cannot write the PNG header")?;
            let stride = self.width.div_ceil(8);
            let mut data = vec![0u8; stride * self.height];
            for y in 0..self.height {
                for x in 0..self.width {
                    if self.get(x, y) {
                        data[y * stride + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            writer
                .write_image_data(&data)
                .context("cannot write the PNG data")?;
        }
        Ok(out)
    }

    pub fn write_png_file(&self, path: &Path) -> Result<()> {
        let bytes = self.to_png_bytes()?;
        let mut file = std::fs::File::create(path)
            .with_context(|| format!("cannot create {}", path.display()))?;
        file.write_all(&bytes)
            .with_context(|| format!("cannot write {}", path.display()))?;
        Ok(())
    }

    /// QR コードを、高さ `max_height` に収まる最大の整数倍で描く。周りの余白(quiet zone)は 2 モジュール。
    ///
    /// 画像の高さは `max_height` ちょうどにし、QR の上端を倍率の倍数の位置に置く。モジュールの境目が
    /// 倍率の倍数に揃うので、プレビューを 2 の累乗の倍率で縮めても、モジュールが縮小の境目をまたがない。
    pub fn qr(data: &str, max_height: usize) -> Result<Self> {
        const QUIET: usize = 2;
        let code = qrcode::QrCode::new(data.as_bytes())
            .with_context(|| format!("cannot encode as a QR code: {data:?}"))?;
        let modules = code.width();
        let total = modules + 2 * QUIET;
        let scale = max_height / total;
        if scale == 0 {
            bail!(
                "QR code ({modules} modules + quiet zone) does not fit in {max_height}px; shorten the text or use wider tape"
            );
        }
        let colors = code.to_colors();
        let side = total * scale;
        let top = (max_height - side) / 2 / scale * scale;
        let mut bitmap = Self::blank(side, max_height);
        for my in 0..modules {
            for mx in 0..modules {
                if colors[my * modules + mx] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            bitmap.set(
                                (mx + QUIET) * scale + dx,
                                top + (my + QUIET) * scale + dy,
                                true,
                            );
                        }
                    }
                }
            }
        }
        Ok(bitmap)
    }

    /// 端末に描くための 2 段を 1 文字に畳んだ文字列。幅 `cols` 文字・高さ `rows` 行に収まるよう間引く。
    pub fn to_halfblocks(&self, cols: usize, rows: usize) -> Vec<String> {
        if self.width == 0 || self.height == 0 || cols == 0 || rows == 0 {
            return Vec::new();
        }
        // 倍率は 2 の累乗に丸める。QR のモジュール(倍率 2・4 で描く)が縮小の境目をまたがず、つぶれない。
        let step = self
            .width
            .div_ceil(cols)
            .max(self.height.div_ceil(rows * 2))
            .max(1)
            .next_power_of_two();
        let out_w = self.width.div_ceil(step);
        let out_h = self.height.div_ceil(step);
        // 縮小の 1 マスは、元の step×step 画素の多数決で決める。「1 つでも黒なら黒」にすると、
        // QR コードのように細かい白黒が交互に並ぶ図が黒くつぶれる。
        let sample = |ox: usize, oy: usize| -> bool {
            let dark = (0..step)
                .flat_map(|dy| (0..step).map(move |dx| (dx, dy)))
                .filter(|(dx, dy)| self.get(ox * step + dx, oy * step + dy))
                .count();
            dark * 2 >= step * step
        };
        (0..out_h.div_ceil(2))
            .map(|row| {
                (0..out_w)
                    .map(
                        |col| match (sample(col, row * 2), sample(col, row * 2 + 1)) {
                            (true, true) => '█',
                            (true, false) => '▀',
                            (false, true) => '▄',
                            (false, false) => ' ',
                        },
                    )
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trip_keeps_pixels() {
        let mut b = Bitmap::blank(11, 5);
        b.set(0, 0, true);
        b.set(10, 4, true);
        b.set(3, 2, true);
        let back = Bitmap::from_png_bytes(&b.to_png_bytes().unwrap()).unwrap();
        assert_eq!(back, b);
    }

    #[test]
    fn qr_fits_tape_height_with_integer_scale() {
        let q = Bitmap::qr("https://example.com", 128).unwrap();
        let total = qrcode::QrCode::new("https://example.com").unwrap().width() + 4;
        let scale = 128 / total;
        assert_eq!(q.width(), total * scale);
        assert_eq!(q.height(), 128);
        // 1 段大きくするとはみ出す(最大の整数倍を選んでいる)。
        assert!(total * (scale + 1) > 128);
        // 上端は倍率の倍数の位置。その上と余白は白、左上のファインダーパターンの角は黒。
        let top = (128 - total * scale) / 2 / scale * scale;
        assert_eq!(top % scale, 0);
        assert!(!q.get(0, top));
        assert!(!q.get(2 * scale, top + 2 * scale - 1));
        assert!(q.get(2 * scale, top + 2 * scale));
    }

    #[test]
    fn qr_too_large_for_tape_is_an_error() {
        let long = "x".repeat(500);
        assert!(Bitmap::qr(&long, 24).is_err());
    }

    #[test]
    fn halfblocks_fold_two_rows() {
        let mut b = Bitmap::blank(2, 2);
        b.set(0, 0, true);
        b.set(1, 1, true);
        assert_eq!(b.to_halfblocks(10, 10), vec!["▀▄".to_string()]);
    }

    #[test]
    fn halfblocks_keep_a_checkerboard_of_2px_cells_at_step_2() {
        // 2px 四方の白黒の市松(QR を 2 倍で描いたのと同じ細かさ)を step 2 で縮めても、つぶれない。
        let mut b = Bitmap::blank(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                b.set(x, y, (x / 2 + y / 2) % 2 == 0);
            }
        }
        let rows = b.to_halfblocks(4, 2);
        assert_eq!(rows, vec!["▀▄▀▄".to_string(), "▀▄▀▄".to_string()]);
    }

    #[test]
    fn halfblocks_fit_both_width_and_height() {
        let b = Bitmap::blank(40, 128);
        let rows = b.to_halfblocks(80, 16);
        assert!(rows.len() <= 16, "{}", rows.len());
        assert!(rows.iter().all(|r| r.chars().count() <= 80));
    }
}
