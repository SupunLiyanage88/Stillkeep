//! Large lossless images: sample scanlines while decrypting. Never allocate
//! the original pixel grid or a file-sized plaintext input buffer.
use crate::{AppState, RANGE_LIMIT, VaultError, edit_vault, playback};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use tauri::{AppHandle, Manager, ipc::Response};

struct Source<'a> {
    state: &'a AppState,
    token: &'a str,
    size: u64,
    position: u64,
}

impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let end = self.position
            + (self.size - self.position)
                .min(RANGE_LIMIT)
                .min(buf.len() as u64);
        let data = playback::read(self.state, self.token, self.position, end)
            .map_err(|_| io::Error::other("Image stream ended."))?;
        buf[..data.len()].copy_from_slice(&data);
        self.position = end;
        Ok(data.len())
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.position.checked_add_signed(n),
        }
        .filter(|n| *n <= self.size)
        .ok_or_else(|| io::Error::other("Invalid image offset."))?;
        Ok(self.position)
    }
}

struct Preview {
    width: usize,
    height: usize,
    output: Vec<u8>,
    columns: Vec<usize>,
    source_height: usize,
    row: usize,
}

impl Preview {
    fn new(w: usize, h: usize, thumbnail: bool) -> Result<Self, VaultError> {
        if w == 0 || h == 0 || w.max(h) > 250_000 || w.saturating_mul(h) > 800_000_000 {
            return Err(VaultError::PreviewUnavailable);
        }
        let edge = if thumbnail { 384.0 } else { 4096.0 };
        let scale = (edge / w.max(h) as f64)
            .min((8_000_000.0 / (w * h) as f64).sqrt())
            .min(1.0);
        let width = ((w as f64 * scale).round() as usize).max(1);
        let height = ((h as f64 * scale).round() as usize).max(1);
        // The first 16 bytes report the original and rendered pixel sizes.
        let mut output = Vec::with_capacity(16 + width * height * 4);
        for n in [w, h, width, height] {
            output.extend_from_slice(&(n as u32).to_le_bytes());
        }
        output.resize(16 + width * height * 4, 0);
        let columns = (0..width).map(|x| (2 * x + 1) * w / (2 * width)).collect();
        Ok(Self {
            width,
            height,
            output,
            columns,
            source_height: h,
            row: 0,
        })
    }

    fn sample(&mut self, y: usize, line: &[u8], channels: usize, bmp: bool, inverted: bool) {
        if self.row == self.height
            || y != (2 * self.row + 1) * self.source_height / (2 * self.height)
        {
            return;
        }
        let dest_y = if inverted {
            self.height - 1 - self.row
        } else {
            self.row
        };
        let start = 16 + dest_y * self.width * 4;
        for (&x, dest) in self
            .columns
            .iter()
            .zip(self.output[start..].chunks_exact_mut(4))
        {
            let pixel = &line[x * channels..][..channels];
            let rgba = match pixel {
                [v] => [*v, *v, *v, 255],
                [v, a] => [*v, *v, *v, *a],
                [b, g, r, ..] if bmp => [*r, *g, *b, 255],
                [r, g, b] => [*r, *g, *b, 255],
                [r, g, b, a] => [*r, *g, *b, *a],
                _ => unreachable!(),
            };
            dest.copy_from_slice(&rgba);
        }
        self.row += 1;
    }
}

fn png_preview<R: io::BufRead + Seek>(input: &mut R, thumb: bool) -> Result<Vec<u8>, VaultError> {
    let mut decoder = png::Decoder::new_with_limits(input, png::Limits { bytes: 32 << 20 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|_| VaultError::PreviewUnavailable)?;
    let info = reader.info();
    if info.interlaced || info.animation_control.is_some() {
        return Err(VaultError::PreviewUnavailable);
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let mut preview = Preview::new(w, h, thumb)?;
    let channels = reader.output_color_type().0.samples();
    for y in 0..h {
        let row = reader
            .next_row()
            .map_err(|_| VaultError::FileCorrupt)?
            .ok_or(VaultError::FileCorrupt)?;
        if row.data().len() != w * channels {
            return Err(VaultError::FileCorrupt);
        }
        preview.sample(y, row.data(), channels, false, false);
    }
    reader.finish().map_err(|_| VaultError::FileCorrupt)?;
    Ok(preview.output)
}

fn bmp_preview<R: Read + Seek>(input: &mut R, thumb: bool) -> Result<Vec<u8>, VaultError> {
    let mut header = [0u8; 54];
    input.read_exact(&mut header)?;
    let field = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let offset = field(10);
    if &header[..2] != b"BM"
        || field(14) < 40
        || offset < 54
        || field(30) != 0
        || header[26..28] != [1, 0]
        || !matches!(header[28..30], [24 | 32, 0])
    {
        return Err(VaultError::PreviewUnavailable);
    }
    let w = field(18) as usize;
    let height = field(22) as i32;
    let h = height.unsigned_abs() as usize;
    let mut preview = Preview::new(w, h, thumb)?;
    let channels = header[28] as usize / 8;
    let mut row = vec![0; (w * channels).next_multiple_of(4)];
    input.seek(SeekFrom::Start(offset as u64))?;
    for y in 0..h {
        input.read_exact(&mut row)?;
        preview.sample(y, &row, channels, true, height > 0);
    }
    Ok(preview.output)
}

#[tauri::command]
pub async fn vault_raster(
    app: AppHandle,
    token: String,
    thumbnail: bool,
) -> Result<Response, VaultError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let info = edit_vault(&state, |vault| vault.media_info(&token))?;
        let source = Source {
            state: &state,
            token: &token,
            size: info.size,
            position: 0,
        };
        let mut reader = BufReader::with_capacity(RANGE_LIMIT as usize, source);
        let output = match info.mime {
            "image/png" => png_preview(&mut reader, thumbnail)?,
            "image/bmp" => bmp_preview(&mut reader, thumbnail)?,
            _ => return Err(VaultError::PreviewUnavailable),
        };
        // Even if the decoder stopped at an end marker, verify the final record.
        io::copy(&mut reader, &mut io::sink())?;
        edit_vault(&state, |vault| vault.media_info(&token))?;
        Ok(Response::new(output))
    })
    .await
    .map_err(|_| VaultError::PreviewUnavailable)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn downscales_png_and_preserves_transparency_and_original_size() {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 768, 16);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[34, 66, 10, 127].repeat(768 * 16))
                .unwrap();
        }
        let output = png_preview(&mut Cursor::new(png), true).unwrap();
        assert_eq!(&output[..4], &768u32.to_le_bytes());
        assert_eq!(&output[8..12], &384u32.to_le_bytes());
        assert_eq!(output.len(), 16 + 384 * 8 * 4);
        assert!(output[16..].chunks_exact(4).all(|p| p == [34, 66, 10, 127]));
    }

    #[test]
    fn bmp_respects_row_padding_bottom_up_order_and_truncation() {
        let mut bmp = vec![0; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = 1;
        bmp[22] = 2;
        bmp[26] = 1;
        bmp[28] = 24;
        bmp.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        let output = bmp_preview(&mut Cursor::new(&bmp), false).unwrap();
        assert_eq!(&output[16..], &[6, 5, 4, 255, 3, 2, 1, 255]);
        bmp.pop();
        assert!(bmp_preview(&mut Cursor::new(&bmp), false).is_err());
        assert!(Preview::new(usize::MAX, 1, false).is_err());
    }
}
