//! Reads the system audio the preview needs from the WAV file `pw-record`
//! is still writing. Its header sizes are only fixed when it exits, so the
//! reader finds the `data` chunk and follows the file's length instead.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

const HEADER_SCAN_BYTES: usize = 4096;
const DATA_TAG: &[u8] = b"data";
/// The tag is followed by the chunk's 4-byte size.
const DATA_TAG_AND_SIZE: usize = 8;

pub struct SystemTail {
    path: PathBuf,
    frame_bytes: u64,
    /// Next byte to read; `None` until the header has been seen.
    offset: Option<u64>,
    warned: bool,
}

impl SystemTail {
    pub fn new(path: PathBuf, channels: u16) -> Self {
        Self {
            path,
            frame_bytes: u64::from(channels.max(1)) * 2,
            offset: None,
            warned: false,
        }
    }

    /// Whole frames appended since the last call. The first call that finds
    /// the header starts at the file's current end: no backfill.
    pub fn read_new(&mut self) -> Vec<i16> {
        match self.try_read_new() {
            Ok(samples) => samples,
            Err(e) => {
                if !self.warned {
                    self.warned = true;
                    log::warn!("live preview: reading system audio failed: {}", e);
                }
                Vec::new()
            }
        }
    }

    fn try_read_new(&mut self) -> std::io::Result<Vec<i16>> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let len = file.metadata()?.len();
        let Some(offset) = self.offset else {
            if let Some(data_start) = find_data_start(&mut file)? {
                let frames = len.saturating_sub(data_start) / self.frame_bytes;
                self.offset = Some(data_start + frames * self.frame_bytes);
            }
            return Ok(Vec::new());
        };
        let whole = len.saturating_sub(offset) / self.frame_bytes * self.frame_bytes;
        if whole == 0 {
            return Ok(Vec::new());
        }
        let mut bytes = vec![0u8; whole as usize];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes)?;
        self.offset = Some(offset + whole);
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect())
    }
}

/// Byte offset of the first sample, once the header holds the `data` chunk.
fn find_data_start(file: &mut File) -> std::io::Result<Option<u64>> {
    let mut head = Vec::with_capacity(HEADER_SCAN_BYTES);
    file.take(HEADER_SCAN_BYTES as u64).read_to_end(&mut head)?;
    Ok(head
        .windows(DATA_TAG.len())
        .position(|w| w == DATA_TAG)
        .map(|at| at + DATA_TAG_AND_SIZE)
        .filter(|&start| start <= head.len())
        .map(|start| start as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    fn header() -> Vec<u8> {
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&48000u32.to_le_bytes());
        h.extend_from_slice(&192000u32.to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data\0\0\0\0");
        h
    }

    fn append(path: &Path, bytes: &[u8]) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        f.write_all(bytes).unwrap();
    }

    fn samples(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn returns_nothing_until_the_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.sys.wav");
        let mut tail = SystemTail::new(path.clone(), 2);
        assert!(tail.read_new().is_empty());
        append(&path, &header());
        assert!(tail.read_new().is_empty());
        append(&path, &samples(&[1, 2]));
        assert_eq!(tail.read_new(), vec![1, 2]);
    }

    #[test]
    fn skips_audio_written_before_it_first_saw_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.sys.wav");
        append(&path, &header());
        append(&path, &samples(&[7, 8, 9, 10]));
        let mut tail = SystemTail::new(path.clone(), 2);
        assert!(tail.read_new().is_empty());
        append(&path, &samples(&[1, 2]));
        assert_eq!(tail.read_new(), vec![1, 2]);
    }

    #[test]
    fn keeps_a_partial_frame_for_the_next_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.sys.wav");
        append(&path, &header());
        let mut tail = SystemTail::new(path.clone(), 2);
        assert!(tail.read_new().is_empty());
        append(&path, &samples(&[1, 2, 3]));
        assert_eq!(tail.read_new(), vec![1, 2]);
        append(&path, &samples(&[4]));
        assert_eq!(tail.read_new(), vec![3, 4]);
    }

    #[test]
    fn waits_for_the_data_tag() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.sys.wav");
        let full = header();
        append(&path, &full[..12]);
        let mut tail = SystemTail::new(path.clone(), 2);
        assert!(tail.read_new().is_empty());
        append(&path, &full[12..]);
        assert!(tail.read_new().is_empty());
        append(&path, &samples(&[5, 6]));
        assert_eq!(tail.read_new(), vec![5, 6]);
    }
}
