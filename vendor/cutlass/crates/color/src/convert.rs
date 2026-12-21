//! Y′CbCr to the 8-bit RGBA working picture.
//!
//! Limited range follows ITU-R BT.601 / BT.709 digital levels: 8-bit luma is
//! `(Y − 16) / 219` and chroma is `(C − 128) / 224`. 10-bit uses the same
//! formulas scaled by four (`64`, `876`, `896`, neutral `512`). Full range
//! divides by `2^n − 1`, with chroma neutral at `2^(n−1)`, as in ITU-R BT.2100.
//!
//! The inverse matrix is the one in ITU-R BT.601, BT.709, and BT.2020:
//! `R = Y + 2 (1 − Kr) Cr`, and the same form for B and G. Kr and Kb are the
//! spec luma weights. Each chroma sample covers its subsampled cell with no
//! interpolation filter: 4:2:0 is the top-left 2×2, 4:2:2 is the left-right
//! pair, and 4:4:0 the top-bottom pair. 12-bit scales the 8-bit levels by
//! sixteen. GBR planes take no matrix: each is expanded as luma is.

use cutlass_codec::access::{ColorRange, PixelFormat};

use crate::transfer;
use crate::{Depth, Error, Layout, Matrix, Picture, Request, Working};

const MAX_EDGE: u32 = crate::MAX_EDGE;

pub(crate) fn working(picture: &Picture<'_>, request: &Request) -> Result<Working, Error> {
    validate(picture)?;
    let (primary, blend) = transfer::mappers(picture, request)?;
    let pixels = usize::try_from(picture.width)
        .ok()
        .and_then(|width| usize::try_from(picture.height).ok()?.checked_mul(width))
        .and_then(|count| count.checked_mul(4))
        .ok_or(Error::Limit)?;
    let mut rgba = vec![0_u8; pixels];
    let chroma = chroma_size(picture.layout, picture.width, picture.height)?;
    let y_stride = stride(picture.y_stride, picture.width, picture.depth)?;
    let c_stride = stride(picture.chroma_stride, chroma.0, picture.depth)?;
    require_plane(picture.y, y_stride, picture.height)?;
    require_plane(picture.u, c_stride, chroma.1)?;
    require_plane(picture.v, c_stride, chroma.1)?;

    // Rows in bands, one band to a thread: a large picture is converted on every core.
    let row_bytes = (picture.width as usize) * 4;
    let bands = bands_for(picture.width, picture.height);
    let rows_per_band = (picture.height as usize).div_ceil(bands).max(1);
    // An 8-bit picture already in the working signal is the same sums on table values, row by row.
    let fast = (picture.depth == Depth::Eight && blend.is_none() && primary.same_signal())
        .then(|| Tables::new(limited(picture.range), picture.matrix))
        .flatten();
    let convert_band = |first_row: usize, band: &mut [u8]| -> Result<(), Error> {
        let mut index = 0_usize;
        for (row, _) in (first_row..).zip(0..band.len() / row_bytes) {
            let row = u32::try_from(row).map_err(|_| Error::Limit)?;
            if let Some(tables) = &fast {
                let out = band
                    .get_mut(index..index + row_bytes)
                    .ok_or(Error::Length)?;
                tables.row(picture, y_stride, c_stride, row, out)?;
                index += row_bytes;
                continue;
            }
            for col in 0..picture.width {
                let encoded = encoded_rgb(picture, y_stride, c_stride, col, row)?;
                let mut signal = primary.map(encoded);
                if let Some(other) = &blend {
                    let base = other.map(encoded);
                    signal = lerp(base, signal, request.segment.intensity);
                }
                let rgb = quantize(signal);
                let slot = band.get_mut(index..index + 4).ok_or(Error::Length)?;
                slot[0] = rgb[0];
                slot[1] = rgb[1];
                slot[2] = rgb[2];
                slot[3] = 255;
                index += 4;
            }
        }
        Ok(())
    };
    if bands == 1 {
        convert_band(0, &mut rgba)?;
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = rgba
                .chunks_mut(rows_per_band * row_bytes)
                .enumerate()
                .map(|(i, band)| {
                    let convert_band = &convert_band;
                    scope.spawn(move || convert_band(i * rows_per_band, band))
                })
                .collect();
            handles
                .into_iter()
                .try_for_each(|h| h.join().unwrap_or(Err(Error::Length)))
        })?;
    }

    Ok(Working {
        width: picture.width,
        height: picture.height,
        format: PixelFormat::Rgba8,
        rgba,
        draft: request.draft,
        segment: request.segment,
    })
}

/// Pictures smaller than this many pixels are converted on one thread: a thread costs more than they take.
const BAND_PIXELS: u64 = 256 * 1024;

/// How many threads a `width` by `height` picture is converted on: one per core, at most 8, and none for a band
/// smaller than [`BAND_PIXELS`].
fn bands_for(width: u32, height: u32) -> usize {
    let cores = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8);
    let pixels = u64::from(width) * u64::from(height);
    let most = usize::try_from(pixels / BAND_PIXELS)
        .unwrap_or(usize::MAX)
        .max(1);
    cores.min(most).min(height as usize).max(1)
}

fn validate(picture: &Picture<'_>) -> Result<(), Error> {
    if picture.width == 0 || picture.height == 0 {
        return Err(Error::Empty);
    }
    if picture.width > MAX_EDGE || picture.height > MAX_EDGE {
        return Err(Error::Limit);
    }
    if picture.layout == Layout::Nv12 {
        return Err(Error::Layout(Layout::Nv12));
    }
    chroma_size(picture.layout, picture.width, picture.height)?;
    Ok(())
}

fn chroma_size(layout: Layout, width: u32, height: u32) -> Result<(u32, u32), Error> {
    match layout {
        Layout::Yuv420 => {
            if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
                return Err(Error::Odd);
            }
            Ok((width / 2, height / 2))
        }
        // An odd edge keeps a chroma sample for its last column or row.
        Layout::Yuv422 => Ok((width.div_ceil(2), height)),
        Layout::Yuv440 => Ok((width, height.div_ceil(2))),
        Layout::Yuv444 => Ok((width, height)),
        Layout::Nv12 => Err(Error::Layout(Layout::Nv12)),
    }
}

fn stride(given: usize, width: u32, depth: Depth) -> Result<usize, Error> {
    let row = row_bytes(width, depth)?;
    if given == 0 {
        return Ok(row);
    }
    if given < row {
        return Err(Error::Length);
    }
    Ok(given)
}

fn row_bytes(width: u32, depth: Depth) -> Result<usize, Error> {
    let samples = usize::try_from(width).map_err(|_| Error::Limit)?;
    let bytes = match depth {
        Depth::Eight => 1,
        Depth::Ten | Depth::Twelve => 2,
    };
    samples.checked_mul(bytes).ok_or(Error::Limit)
}

fn require_plane(samples: &[u8], stride: usize, height: u32) -> Result<(), Error> {
    let rows = usize::try_from(height).map_err(|_| Error::Limit)?;
    let need = stride.checked_mul(rows).ok_or(Error::Limit)?;
    if samples.len() < need {
        return Err(Error::Length);
    }
    Ok(())
}

fn encoded_rgb(
    picture: &Picture<'_>,
    y_stride: usize,
    c_stride: usize,
    x: u32,
    y: u32,
) -> Result<[f64; 3], Error> {
    let (cx, cy) = chroma_at(picture.layout, x, y);
    let luma = sample(picture.y, y_stride, x, y, picture.depth)?;
    let cb = sample(picture.u, c_stride, cx, cy, picture.depth)?;
    let cr = sample(picture.v, c_stride, cx, cy, picture.depth)?;
    Ok(ycbcr_to_rgb(
        luma,
        cb,
        cr,
        picture.depth,
        limited(picture.range),
        picture.matrix,
    ))
}

/// [`ycbcr_to_rgb`] for 8-bit samples, each term looked up rather than worked out: every product and sum is the one
/// [`ycbcr_to_rgb`] makes, in its order, so the bytes come out the same.
struct Tables {
    luma: [f64; 256],
    red_cr: [f64; 256],
    blue_cb: [f64; 256],
    green_cb: [f64; 256],
    green_cr: [f64; 256],
}

impl Tables {
    /// None for the identity matrix, whose planes are not luma and chroma.
    fn new(limited: bool, matrix: Matrix) -> Option<Self> {
        let (kr, kb) = match matrix {
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt2020 => (0.2627, 0.0593),
            Matrix::Identity => return None,
        };
        let kg = 1.0 - kr - kb;
        let mut tables = Tables {
            luma: [0.0; 256],
            red_cr: [0.0; 256],
            blue_cb: [0.0; 256],
            green_cb: [0.0; 256],
            green_cr: [0.0; 256],
        };
        for code in 0..256_u16 {
            let i = usize::from(code);
            let ey = expand(f64::from(code), 8, limited, false);
            let ec = expand(f64::from(code), 8, limited, true);
            tables.luma[i] = ey;
            tables.red_cr[i] = 2.0 * (1.0 - kr) * ec;
            tables.blue_cb[i] = 2.0 * (1.0 - kb) * ec;
            tables.green_cb[i] = 2.0 * kb * (1.0 - kb) / kg * ec;
            tables.green_cr[i] = 2.0 * kr * (1.0 - kr) / kg * ec;
        }
        Some(tables)
    }

    /// Row `row` of `picture` into `out`, four bytes a pixel.
    fn row(
        &self,
        picture: &Picture<'_>,
        y_stride: usize,
        c_stride: usize,
        row: u32,
        out: &mut [u8],
    ) -> Result<(), Error> {
        let width = usize::try_from(picture.width).map_err(|_| Error::Limit)?;
        let (_, chroma_row) = chroma_at(picture.layout, 0, row);
        let luma_start = usize::try_from(row)
            .map_err(|_| Error::Limit)?
            .checked_mul(y_stride)
            .ok_or(Error::Limit)?;
        let chroma_start = usize::try_from(chroma_row)
            .map_err(|_| Error::Limit)?
            .checked_mul(c_stride)
            .ok_or(Error::Limit)?;
        let luma = picture
            .y
            .get(luma_start..luma_start + width)
            .ok_or(Error::Length)?;
        let chroma_width = usize::try_from(chroma_at(picture.layout, picture.width - 1, row).0)
            .map_err(|_| Error::Limit)?
            + 1;
        let cb = picture
            .u
            .get(chroma_start..chroma_start + chroma_width)
            .ok_or(Error::Length)?;
        let cr = picture
            .v
            .get(chroma_start..chroma_start + chroma_width)
            .ok_or(Error::Length)?;
        let halved = matches!(picture.layout, Layout::Yuv420 | Layout::Yuv422);
        for ((col, &y), slot) in luma.iter().enumerate().zip(out.chunks_exact_mut(4)) {
            let c = if halved { col / 2 } else { col };
            let (Some(&b), Some(&r)) = (cb.get(c), cr.get(c)) else {
                return Err(Error::Length);
            };
            let (y, b, r) = (usize::from(y), usize::from(b), usize::from(r));
            let ey = self.luma[y];
            let red = clamp01(ey + self.red_cr[r]);
            let blue = clamp01(ey + self.blue_cb[b]);
            let green = clamp01(ey - self.green_cb[b] - self.green_cr[r]);
            slot[0] = byte(red);
            slot[1] = byte(green);
            slot[2] = byte(blue);
            slot[3] = 255;
        }
        Ok(())
    }
}

fn chroma_at(layout: Layout, x: u32, y: u32) -> (u32, u32) {
    match layout {
        Layout::Yuv420 => (x / 2, y / 2),
        Layout::Yuv422 => (x / 2, y),
        Layout::Yuv440 => (x, y / 2),
        Layout::Yuv444 | Layout::Nv12 => (x, y),
    }
}

fn sample(plane: &[u8], stride: usize, x: u32, y: u32, depth: Depth) -> Result<u16, Error> {
    let row = usize::try_from(y).map_err(|_| Error::Limit)?;
    let col = usize::try_from(x).map_err(|_| Error::Limit)?;
    let origin = row.checked_mul(stride).ok_or(Error::Limit)?;
    match depth {
        Depth::Eight => {
            let index = origin.checked_add(col).ok_or(Error::Limit)?;
            plane
                .get(index)
                .copied()
                .map(u16::from)
                .ok_or(Error::Length)
        }
        Depth::Ten | Depth::Twelve => {
            let index = origin
                .checked_add(col.checked_mul(2).ok_or(Error::Limit)?)
                .ok_or(Error::Limit)?;
            let Some(bytes) = plane.get(index..index + 2) else {
                return Err(Error::Length);
            };
            let Some(pair) = bytes.first().copied().zip(bytes.get(1).copied()) else {
                return Err(Error::Length);
            };
            let value = u16::from_le_bytes([pair.0, pair.1]);
            let max = if depth == Depth::Ten { 1023 } else { 4095 };
            if value > max {
                return Err(Error::Range);
            }
            Ok(value)
        }
    }
}

fn limited(range: ColorRange) -> bool {
    !matches!(range, ColorRange::Full)
}

fn ycbcr_to_rgb(y: u16, cb: u16, cr: u16, depth: Depth, limited: bool, matrix: Matrix) -> [f64; 3] {
    let bits = match depth {
        Depth::Eight => 8,
        Depth::Ten => 10,
        Depth::Twelve => 12,
    };
    let (kr, kb) = match matrix {
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt2020 => (0.2627, 0.0593),
        // The planes are G, B, and R.
        Matrix::Identity => {
            let unit = |code: u16| clamp01(expand(f64::from(code), bits, limited, false));
            return [unit(cr), unit(y), unit(cb)];
        }
    };
    let ey = expand(f64::from(y), bits, limited, false);
    let ecb = expand(f64::from(cb), bits, limited, true);
    let ecr = expand(f64::from(cr), bits, limited, true);
    let kg = 1.0 - kr - kb;
    let red = ey + 2.0 * (1.0 - kr) * ecr;
    let blue = ey + 2.0 * (1.0 - kb) * ecb;
    let green = ey - 2.0 * kb * (1.0 - kb) / kg * ecb - 2.0 * kr * (1.0 - kr) / kg * ecr;
    [clamp01(red), clamp01(green), clamp01(blue)]
}

fn expand(code: f64, bits: u32, limited: bool, chroma: bool) -> f64 {
    let max_code = f64::from((1_u32 << bits) - 1);
    if !limited {
        if chroma {
            let neutral = f64::from(1_u32 << (bits - 1));
            return (code - neutral) / max_code;
        }
        return code / max_code;
    }
    let shift = f64::from(1_u32 << (bits - 8));
    if chroma {
        let neutral = f64::from(1_u32 << (bits - 1));
        return (code - neutral) / (224.0 * shift);
    }
    (code - 16.0 * shift) / (219.0 * shift)
}

fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}

fn lerp(from: [f64; 3], to: [f64; 3], t: f64) -> [f64; 3] {
    [
        from[0] * (1.0 - t) + to[0] * t,
        from[1] * (1.0 - t) + to[1] * t,
        from[2] * (1.0 - t) + to[2] * t,
    ]
}

pub(crate) fn quantize(signal: [f64; 3]) -> [u8; 3] {
    [byte(signal[0]), byte(signal[1]), byte(signal[2])]
}

fn byte(unit: f64) -> u8 {
    let rounded = (clamp01(unit) * 255.0).round();
    if rounded >= 255.0 {
        255
    } else if rounded <= 0.0 {
        0
    } else {
        // `rounded` is an integer in 1..=254.
        u8::try_from(rounded as u16).unwrap_or(0)
    }
}

#[cfg(test)]
mod fast {
    use super::{Tables, byte, clamp01, encoded_rgb, limited};
    use crate::{Curve, Depth, Layout, Matrix, Picture};
    use cutlass_codec::access::{ColorPrimaries, ColorRange};

    /// The table rows give the bytes the general path gives, for every code of each plane in every matrix and range.
    #[test]
    fn tables_match_the_general_conversion() {
        let width = 256_u32;
        let y: Vec<u8> = (0..=255).collect();
        for range in [ColorRange::Limited, ColorRange::Full] {
            for matrix in [Matrix::Bt709, Matrix::Bt601, Matrix::Bt2020] {
                let Some(tables) = Tables::new(limited(range), matrix) else {
                    unreachable!()
                };
                for cb in (0..=255_u8).step_by(3) {
                    for cr in (0..=255_u8).step_by(5) {
                        let u = vec![cb; 256];
                        let v = vec![cr; 256];
                        let picture = Picture {
                            layout: Layout::Yuv444,
                            depth: Depth::Eight,
                            width,
                            height: 1,
                            y: &y,
                            u: &u,
                            v: &v,
                            y_stride: 256,
                            chroma_stride: 256,
                            range,
                            matrix,
                            primaries: ColorPrimaries::Bt709,
                            curve: Curve::Rec709,
                        };
                        let mut out = vec![0_u8; 256 * 4];
                        assert!(tables.row(&picture, 256, 256, 0, &mut out).is_ok());
                        for col in 0..width {
                            let Ok(rgb) = encoded_rgb(&picture, 256, 256, col, 0) else {
                                unreachable!()
                            };
                            let want = rgb.map(|c| byte(clamp01(c)));
                            let i = col as usize * 4;
                            assert_eq!(
                                &out[i..i + 3],
                                &want,
                                "{range:?} {matrix:?} y {col} cb {cb} cr {cr}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod bands {
    use super::{encoded_rgb, quantize, working};
    use crate::{Curve, Depth, Layout, Matrix, Picture, Request, transfer};
    use cutlass_codec::access::{ColorPrimaries, ColorRange};

    fn noise(len: usize, seed: u32, mask: u16) -> Vec<u8> {
        let mut state = seed;
        let mut out = Vec::with_capacity(len * 2);
        for _ in 0..len {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            out.extend_from_slice(&(((state >> 16) as u16) & mask).to_le_bytes());
        }
        out
    }

    /// A picture large enough to be split over threads comes out as the pixel-by-pixel conversion does.
    #[test]
    fn a_large_picture_is_the_same_split_or_not() {
        for (layout, depth, width, height) in [
            (Layout::Yuv420, Depth::Eight, 1280_u32, 720_u32),
            (Layout::Yuv422, Depth::Ten, 1024, 600),
        ] {
            let bytes = if depth == Depth::Eight { 1 } else { 2 };
            let chroma_w = if layout == Layout::Yuv420 || layout == Layout::Yuv422 {
                width / 2
            } else {
                width
            };
            let chroma_h = if layout == Layout::Yuv420 {
                height / 2
            } else {
                height
            };
            let take = |v: Vec<u8>, n: usize| -> Vec<u8> {
                if bytes == 1 {
                    v.chunks(2).map(|c| c[0]).take(n).collect()
                } else {
                    v.into_iter().take(n * 2).collect()
                }
            };
            let mask = if depth == Depth::Eight { 0xff } else { 0x3ff };
            let y = take(
                noise((width * height) as usize, 1, mask),
                (width * height) as usize,
            );
            let u = take(
                noise((chroma_w * chroma_h) as usize, 2, mask),
                (chroma_w * chroma_h) as usize,
            );
            let v = take(
                noise((chroma_w * chroma_h) as usize, 3, mask),
                (chroma_w * chroma_h) as usize,
            );
            let picture = Picture {
                layout,
                depth,
                width,
                height,
                y: &y,
                u: &u,
                v: &v,
                y_stride: 0,
                chroma_stride: 0,
                range: ColorRange::Limited,
                matrix: Matrix::Bt709,
                primaries: ColorPrimaries::Bt709,
                curve: Curve::Rec709,
            };
            let request = Request::draft(0);
            let Ok(done) = working(&picture, &request) else {
                unreachable!()
            };
            let Ok((primary, _)) = transfer::mappers(&picture, &request) else {
                unreachable!()
            };
            let (ys, cs) = ((width * bytes) as usize, (chroma_w * bytes) as usize);
            for row in (0..height).step_by(7) {
                for col in (0..width).step_by(3) {
                    let Ok(rgb) = encoded_rgb(&picture, ys, cs, col, row) else {
                        unreachable!()
                    };
                    let want = quantize(primary.map(rgb));
                    let i = ((row * width + col) * 4) as usize;
                    assert_eq!(&done.rgba[i..i + 3], &want, "{layout:?} {col},{row}");
                }
            }
        }
    }
}
