//! Reading the tail of a log file without loading the whole file.

use std::io::SeekFrom;
use std::path::Path;

use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::error::Result;

const CHUNK: u64 = 64 * 1024;

/// Returns the last `lines` lines of `path` (without line terminators).
///
/// The file is read backwards in 64 KiB chunks, so the cost depends on the
/// size of the tail, not of the file. A missing file yields no lines: a
/// process that never wrote anything has no log yet.
pub async fn tail_lines(path: &Path, lines: usize) -> Result<Vec<String>> {
    if lines == 0 {
        return Ok(Vec::new());
    }
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let len = file.metadata().await?.len();
    let mut end = len;
    let mut buffer: Vec<u8> = Vec::new();

    // Read until the buffer holds `lines` newlines before its last line, or the file start.
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        let size = usize::try_from(end - start).unwrap_or(0);
        let mut chunk = vec![0_u8; size];
        file.seek(SeekFrom::Start(start)).await?;
        file.read_exact(&mut chunk).await?;
        chunk.extend_from_slice(&buffer);
        buffer = chunk;
        end = start;

        let trailing = usize::from(buffer.last() == Some(&b'\n'));
        #[allow(clippy::naive_bytecount)] // tail sizes are small; no extra dependency
        let newlines = buffer.iter().filter(|&&byte| byte == b'\n').count();
        if newlines >= lines + trailing {
            break;
        }
    }

    let text = String::from_utf8_lossy(&buffer);
    let mut all: Vec<&str> = text.split('\n').collect();
    if all.last() == Some(&"") {
        all.pop();
    }
    let skip = all.len().saturating_sub(lines);
    Ok(all[skip..]
        .iter()
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn returns_last_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("a.log");
        std::fs::write(&path, "1\n2\n3\n4\n").expect("write");
        assert_eq!(tail_lines(&path, 2).await.expect("tail"), vec!["3", "4"]);
        assert_eq!(tail_lines(&path, 10).await.expect("tail").len(), 4);
        assert_eq!(tail_lines(&path, 0).await.expect("tail").len(), 0);
    }

    #[tokio::test]
    async fn handles_missing_trailing_newline_crlf_and_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("b.log");
        std::fs::write(&path, "a\r\nb\r\nc").expect("write");
        assert_eq!(tail_lines(&path, 2).await.expect("tail"), vec!["b", "c"]);
        let missing = tail_lines(&dir.path().join("none"), 3).await;
        assert_eq!(missing.expect("missing").len(), 0);
    }

    #[tokio::test]
    async fn spans_many_chunks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big.log");
        let content = (0..50_000).fold(String::new(), |mut acc, i| {
            acc.push_str("line-");
            acc.push_str(&i.to_string());
            acc.push('\n');
            acc
        });
        std::fs::write(&path, content).expect("write");
        let tail = tail_lines(&path, 20_000).await.expect("tail");
        assert_eq!(tail.len(), 20_000);
        assert_eq!(tail[0], "line-30000");
        assert_eq!(tail[19_999], "line-49999");
    }
}
