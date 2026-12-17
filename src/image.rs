//! 配置する画像 (仕様書 §3.1 / M12)。
//!
//! PNG と JPEG を読み、描画に使う画素 ([`Pixmap`]) と、SVG へ埋め込むための元のバイト列を
//! 一緒に持つ。元のバイト列を残すのは、書き出すたびに符号化し直すと JPEG が劣化し、
//! ファイルも大きくなるため。読み込んだときのバイト列をそのまま base64 にして出す (§9)。
//!
//! 画素は読み込んだときに1回だけ展開して [`Arc`] で持つ。undo のスナップショットや
//! ヤンクで図形を複製しても、画素は複製されない。

use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use kurbo::Size;
use peniko::ImageAlphaType;
use vello_cpu::{PixelMetadata, Pixmap};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// 画素の一辺の上限。描画先の [`Pixmap`] が一辺を `u16` で持つため。
const MAX_SIDE: usize = u16::MAX as usize;

/// 読める画像の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    /// 先頭のバイト列から形式を見分ける。拡張子は当てにしない (付け間違いがよくあるため)。
    fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Self::Jpeg)
        } else {
            None
        }
    }

    /// data URI と SVG に書く MIME 型。
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// 読み込んだ画像。元のバイト列と、展開した画素を持つ。
pub struct ImageData {
    format: ImageFormat,
    encoded: Vec<u8>,
    pixmap: Arc<Pixmap>,
}

impl ImageData {
    /// バイト列から読む。形式は中身から見分ける。
    pub fn decode(encoded: Vec<u8>) -> Result<Self, ImageError> {
        let format = ImageFormat::sniff(&encoded).ok_or(ImageError::Unsupported)?;
        let pixmap = match format {
            ImageFormat::Png => decode_png(&encoded)?,
            ImageFormat::Jpeg => decode_jpeg(&encoded)?,
        };
        if pixmap.width() == 0 || pixmap.height() == 0 {
            return Err(ImageError::Decode("the image is empty".into()));
        }
        Ok(Self {
            format,
            encoded,
            pixmap: Arc::new(pixmap),
        })
    }

    /// ファイルから読む (`:image`)。
    pub fn read_file(path: &Path) -> Result<Self, ImageError> {
        let bytes = std::fs::read(path).map_err(ImageError::Io)?;
        Self::decode(bytes)
    }

    /// data URI (`data:image/png;base64,...`) から読む (SVG の `<image>`)。
    ///
    /// base64 の中の空白と改行は飛ばす。他のツールは長い base64 を折り返して書くことがある。
    /// MIME 型の宣言は見ない。中身から形式を見分けるので、宣言が食い違っていても読める。
    pub fn from_data_uri(uri: &str) -> Result<Self, ImageError> {
        let rest = uri
            .trim()
            .strip_prefix("data:")
            .ok_or(ImageError::Unsupported)?;
        let (header, payload) = rest.split_once(',').ok_or(ImageError::Unsupported)?;
        if !header.ends_with(";base64") {
            return Err(ImageError::Unsupported);
        }
        let compact: Vec<u8> = payload
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        let bytes = BASE64
            .decode(compact)
            .map_err(|error| ImageError::Decode(error.to_string()))?;
        Self::decode(bytes)
    }

    /// SVG へ埋め込む data URI。読み込んだときのバイト列をそのまま使う。
    pub fn to_data_uri(&self) -> String {
        format!(
            "data:{};base64,{}",
            self.format.mime(),
            BASE64.encode(&self.encoded)
        )
    }

    #[cfg(test)]
    pub fn format(&self) -> ImageFormat {
        self.format
    }

    /// 画素の数で測った大きさ。配置したときの大きさ (1 画素がキャンバスの 1 単位) でもある。
    pub fn size(&self) -> Size {
        Size::new(
            f64::from(self.pixmap.width()),
            f64::from(self.pixmap.height()),
        )
    }

    /// 描画に渡す画素。
    pub fn pixmap(&self) -> &Arc<Pixmap> {
        &self.pixmap
    }
}

/// 中身が同じなら同じ画像。undo のスナップショットの比較に使う。
impl PartialEq for ImageData {
    fn eq(&self, other: &Self) -> bool {
        self.format == other.format && self.encoded == other.encoded
    }
}

/// バイト列を延々と出さない。
impl fmt::Debug for ImageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = self.size();
        write!(
            f,
            "ImageData({:?}, {}x{}, {} bytes)",
            self.format,
            size.width,
            size.height,
            self.encoded.len()
        )
    }
}

fn decode_png(bytes: &[u8]) -> Result<Pixmap, ImageError> {
    Pixmap::from_png(Cursor::new(bytes)).map_err(|error| ImageError::Decode(error.to_string()))
}

fn decode_jpeg(bytes: &[u8]) -> Result<Pixmap, ImageError> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(MAX_SIDE)
        .set_max_height(MAX_SIDE);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let pixels = decoder
        .decode()
        .map_err(|error| ImageError::Decode(format!("{error:?}")))?;
    let (width, height) = decoder
        .dimensions()
        .ok_or_else(|| ImageError::Decode("no image size".into()))?;
    let (Ok(width), Ok(height)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(ImageError::TooLarge);
    };
    if pixels.len() != usize::from(width) * usize::from(height) * 4 {
        return Err(ImageError::Decode("unexpected pixel data length".into()));
    }
    // JPEG は透明を持たない。アルファは全部 255 なので、乗算済みとして渡しても同じ値になる。
    Ok(Pixmap::from_parts(
        pixels,
        width,
        height,
        PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, false),
    ))
}

/// 画像を読めなかった理由。ステータスラインに出す。
#[derive(Debug)]
pub enum ImageError {
    Io(std::io::Error),
    /// PNG でも JPEG でもない。
    Unsupported,
    /// 一辺が描画先の上限 (65535 画素) を超える。
    TooLarge,
    Decode(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Unsupported => f.write_str("not a PNG or JPEG image"),
            Self::TooLarge => write!(f, "the image is larger than {MAX_SIDE} pixels on a side"),
            Self::Decode(message) => write!(f, "broken image: {message}"),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// テスト用の PNG。左上だけ赤、残りは青。
    pub fn png(width: u16, height: u16) -> Vec<u8> {
        let mut pixmap = Pixmap::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let color = if x == 0 && y == 0 {
                    [0xff, 0x00, 0x00, 0xff]
                } else {
                    [0x00, 0x00, 0xff, 0xff]
                };
                pixmap.set_pixel(
                    x,
                    y,
                    vello_cpu::peniko::color::PremulRgba8::from_u8_array(color),
                );
            }
        }
        pixmap.into_png().expect("PNG に符号化できる")
    }

    #[test]
    fn pngを読んで大きさが分かる() {
        let image = ImageData::decode(png(3, 2)).unwrap();
        assert_eq!(image.format(), ImageFormat::Png);
        assert_eq!(image.size(), Size::new(3.0, 2.0));
        let pixel = image.pixmap().sample(0, 0);
        assert_eq!((pixel.r, pixel.g, pixel.b, pixel.a), (0xff, 0, 0, 0xff));
    }

    #[test]
    fn data_uriを往復する() {
        let image = ImageData::decode(png(4, 4)).unwrap();
        let uri = image.to_data_uri();
        assert!(uri.starts_with("data:image/png;base64,"));
        let back = ImageData::from_data_uri(&uri).unwrap();
        assert_eq!(back, image);
    }

    #[test]
    fn 折り返したbase64も読める() {
        let uri = ImageData::decode(png(4, 4)).unwrap().to_data_uri();
        let (head, body) = uri.split_once(',').unwrap();
        let wrapped: String = body
            .as_bytes()
            .chunks(16)
            .map(|chunk| std::str::from_utf8(chunk).unwrap())
            .collect::<Vec<_>>()
            .join("\n  ");
        let image = ImageData::from_data_uri(&format!("{head},\n  {wrapped}")).unwrap();
        assert_eq!(image.size(), Size::new(4.0, 4.0));
    }

    #[test]
    fn 画像でないものは読まない() {
        assert!(matches!(
            ImageData::decode(b"<svg/>".to_vec()),
            Err(ImageError::Unsupported)
        ));
        assert!(matches!(
            ImageData::from_data_uri("data:image/png,plain"),
            Err(ImageError::Unsupported)
        ));
        assert!(matches!(
            ImageData::decode(b"\x89PNG\r\n\x1a\nbroken".to_vec()),
            Err(ImageError::Decode(_))
        ));
    }

    #[test]
    fn jpegを読む() {
        let image = ImageData::decode(JPEG_2X2.to_vec()).unwrap();
        assert_eq!(image.format(), ImageFormat::Jpeg);
        assert_eq!(image.size(), Size::new(2.0, 2.0));
        assert_eq!(image.pixmap().sample(1, 1).a, 0xff);
    }

    /// 2x2 の灰色の JPEG (ベースライン)。
    const JPEG_2X2: &[u8] = include_bytes!("../tests/assets/gray-2x2.jpg");
}
