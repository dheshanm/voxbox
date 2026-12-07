//! Decompressing a whole gzip file held in memory, reporting progress: the browser's worker does this for a
//! `.nii.gz` before handing the bytes to the page. Several gzip members one after another are read as one stream, as
//! everywhere else in voxbox (`flate2::read::MultiGzDecoder`).

use std::io::{self, Read};

use flate2::read::MultiGzDecoder;

/// Report progress at least this often (compressed bytes).
pub const PROGRESS_EVERY: u64 = 4 << 20;

/// Whether `data` starts like a gzip file.
pub fn is_gzip(data: &[u8]) -> bool {
    data.starts_with(&[0x1f, 0x8b])
}

/// The whole of gzip `data`, decompressed. `progress` gets the compressed bytes read so far, every
/// [`PROGRESS_EVERY`] bytes or so and once at the end.
pub fn gunzip(data: &[u8], progress: impl FnMut(u64)) -> io::Result<Vec<u8>> {
    let hint = data.len().checked_sub(4).map_or(0, |i| size_hint(data[i..].try_into().unwrap_or_default()));
    gunzip_from(data, data.len() as u64, hint, progress)
}

/// The decompressed size a gzip file's last four bytes give (its last member's size, mod 4 GiB).
pub fn size_hint(trailer: [u8; 4]) -> usize {
    u32::from_le_bytes(trailer) as usize
}

/// [`gunzip`] from a reader of `total` compressed bytes, without holding them all at once (the browser's worker reads
/// the page's buffer a piece at a time). `hint`: the expected size ([`size_hint`]), for one allocation instead of
/// many; a hint only, as a corrupt or multi-member file can say anything.
pub fn gunzip_from<R: Read>(r: R, total: u64, hint: usize, mut progress: impl FnMut(u64)) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let _ = out.try_reserve_exact(hint.min((total as usize).saturating_mul(64)));
    let mut counted = Counting { inner: r, read: 0, reported: 0, progress: &mut progress };
    MultiGzDecoder::new(&mut counted).read_to_end(&mut out)?;
    progress(total);
    Ok(out)
}

/// A reader that reports how much has been read through it.
struct Counting<'a, R, F: FnMut(u64)> {
    inner: R,
    read: u64,
    reported: u64,
    progress: &'a mut F,
}

impl<R: Read, F: FnMut(u64)> Read for Counting<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        if self.read - self.reported >= PROGRESS_EVERY {
            self.reported = self.read;
            (self.progress)(self.read);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// Bytes that don't compress much (so the compressed file is big enough to report progress along the way).
    fn noise(n: usize) -> Vec<u8> {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn one_member_with_progress_along_the_way() {
        let raw = noise(10 << 20);
        let z = gz(&raw);
        assert!(is_gzip(&z) && !is_gzip(&raw[..2]));
        let mut seen = Vec::new();
        assert_eq!(gunzip(&z, |n| seen.push(n)).unwrap(), raw);
        assert!(seen.len() >= 3, "along the way and at the end: {seen:?}");
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "never backwards: {seen:?}");
        assert_eq!(*seen.last().unwrap(), z.len() as u64, "all of it, at the end");
    }

    #[test]
    fn members_one_after_another_are_one_file() {
        // as pigz -i, or `cat a.gz b.gz`, writes them
        let (a, b) = (b"header and the first half ".repeat(1000), b"the second half".repeat(1000));
        let mut z = gz(&a);
        z.extend(gz(&b));
        let out = gunzip(&z, |_| {}).unwrap();
        assert_eq!(out, [a, b].concat());
    }

    #[test]
    fn a_truncated_file_is_an_error() {
        let z = gz(&noise(1 << 16));
        assert!(gunzip(&z[..z.len() / 2], |_| {}).is_err());
    }
}
