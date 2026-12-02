use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use crate::adapter::{skip, string_of, u32_of, u64_of};

pub(crate) struct TokenEmbeddings {
    file: Mutex<File>,
    start: u64,
    columns: usize,
    rows: u64,
    row_bytes: usize,
    kind: u32,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid GGUF token embedding tensor",
    )
}

impl TokenEmbeddings {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let mut input = BufReader::new(File::open(path)?);
        let mut magic = [0; 4];
        input.read_exact(&mut magic)?;
        if magic != *b"GGUF" || !matches!(u32_of(&mut input).map_err(|_| invalid())?, 2 | 3) {
            return Err(invalid());
        }
        let tensors = u64_of(&mut input).map_err(|_| invalid())?;
        let keys = u64_of(&mut input).map_err(|_| invalid())?;
        if tensors > 100_000 || keys > 4096 {
            return Err(invalid());
        }
        let mut alignment = 32_u64;
        for _ in 0..keys {
            let key = string_of(&mut input).map_err(|_| invalid())?;
            let ty = u32_of(&mut input).map_err(|_| invalid())?;
            if key == "general.alignment" && ty == 4 {
                alignment = u64::from(u32_of(&mut input).map_err(|_| invalid())?);
            } else {
                skip(&mut input, ty).map_err(|_| invalid())?;
            }
        }
        if !alignment.is_power_of_two() || alignment > 65_536 {
            return Err(invalid());
        }
        let mut found = None;
        for _ in 0..tensors {
            let name = string_of(&mut input).map_err(|_| invalid())?;
            let rank = u32_of(&mut input).map_err(|_| invalid())?;
            if !(1..=4).contains(&rank) {
                return Err(invalid());
            }
            let mut dims = [0; 4];
            for dim in dims.iter_mut().take(rank as usize) {
                *dim = u64_of(&mut input).map_err(|_| invalid())?;
            }
            let kind = u32_of(&mut input).map_err(|_| invalid())?;
            let offset = u64_of(&mut input).map_err(|_| invalid())?;
            if name == "token_embd.weight" && rank == 2 {
                found = Some((dims[0], dims[1], kind, offset));
            }
        }
        let (columns, rows, kind, offset) = found.ok_or_else(invalid)?;
        if columns == 0 || columns > 131_072 || rows == 0 {
            return Err(invalid());
        }
        let row_bytes = match kind {
            0 => columns * 4,
            1 | 30 => columns * 2,
            2 | 8 if columns.is_multiple_of(32) => columns / 32 * if kind == 2 { 18 } else { 34 },
            _ => return Err(invalid()),
        };
        let aligned = input
            .stream_position()?
            .checked_next_multiple_of(alignment)
            .ok_or_else(invalid)?;
        let start = aligned.checked_add(offset).ok_or_else(invalid)?;
        let end = start
            .checked_add(rows.checked_mul(row_bytes).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        if end > input.get_ref().metadata()?.len() {
            return Err(invalid());
        }
        Ok(Self {
            file: Mutex::new(input.into_inner()),
            start,
            columns: columns as usize,
            rows,
            row_bytes: row_bytes as usize,
            kind,
        })
    }

    pub(crate) fn mean(&self, token_ids: impl IntoIterator<Item = i32>) -> Option<Vec<f32>> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let mut buffer = vec![0; self.row_bytes];
        let mut sum = vec![0.0; self.columns];
        let mut count = 0;
        for token in token_ids {
            let row = u64::try_from(token).ok()?;
            if row >= self.rows {
                return None;
            }
            file.seek(SeekFrom::Start(self.start + row * self.row_bytes as u64))
                .ok()?;
            file.read_exact(&mut buffer).ok()?;
            add_row(self.kind, &buffer, &mut sum);
            count += 1;
        }
        if count == 0 {
            return None;
        }
        for value in &mut sum {
            *value /= count as f32;
            if !value.is_finite() {
                return None;
            }
        }
        Some(sum)
    }
}

fn half(bits: u16) -> f32 {
    let exponent = (bits >> 10) & 31;
    let fraction = u32::from(bits & 1023);
    let sign = u32::from(bits & 0x8000) << 16;
    match exponent {
        0 => f32::from_bits(sign | (127 - 24) << 23) * fraction as f32,
        31 => f32::from_bits(sign | 255 << 23 | fraction << 13),
        _ => f32::from_bits(sign | (u32::from(exponent) + 112) << 23 | fraction << 13),
    }
}

fn add_row(kind: u32, raw: &[u8], sum: &mut [f32]) {
    match kind {
        0 => {
            for (out, chunk) in sum.iter_mut().zip(raw.chunks_exact(4)) {
                *out += f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
        }
        1 | 30 => {
            for (out, chunk) in sum.iter_mut().zip(raw.chunks_exact(2)) {
                let bits = u16::from_le_bytes([chunk[0], chunk[1]]);
                *out += if kind == 1 {
                    half(bits)
                } else {
                    f32::from_bits(u32::from(bits) << 16)
                };
            }
        }
        _ => {
            let width = if kind == 2 { 18 } else { 34 };
            for (out, chunk) in sum.chunks_exact_mut(32).zip(raw.chunks_exact(width)) {
                let scale = half(u16::from_le_bytes([chunk[0], chunk[1]]));
                if kind == 2 {
                    for (i, byte) in chunk[2..].iter().enumerate() {
                        out[i] += scale * (f32::from(byte & 15) - 8.0);
                        out[i + 16] += scale * (f32::from(byte >> 4) - 8.0);
                    }
                } else {
                    for (value, byte) in out.iter_mut().zip(&chunk[2..]) {
                        *value += scale * f32::from(i8::from_le_bytes([*byte]));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::fixture::{Fixture, write};

    #[test]
    fn reads_named_input_rows_and_averages_subtokens() {
        let path = std::env::temp_dir().join(format!(
            "centraid-test-embeddings-{}.gguf",
            std::process::id()
        ));
        write(
            &path,
            &Fixture {
                architecture: "qwen35",
                general_type: "model",
                adapter_type: "",
                alpha: 0.0,
                tensors: vec![(
                    "token_embd.weight".into(),
                    [2, 3],
                    vec![1.0, 3.0, 3.0, 7.0, 99.0, 4.0],
                )],
            },
        )
        .unwrap();
        let matrix = TokenEmbeddings::open(&path).unwrap();
        assert_eq!(matrix.mean([0, 1]), Some(vec![2.0, 5.0]));
        assert!(matrix.mean([3]).is_none());
        drop(matrix);
        std::fs::remove_file(&path).unwrap();
        let mut block = vec![0, 60];
        block.extend([0x97; 16]);
        let mut out = [0.0; 32];
        add_row(2, &block, &mut out);
        assert_eq!(&out[..16], &[-1.0; 16]);
        assert_eq!(&out[16..], &[1.0; 16]);
    }
}
