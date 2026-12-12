//! Example native extension. The processor only needs a reader.
use std::io::{self, Read};

/// Count LF-delimited records, including a final unterminated line.
pub fn count(mut input: impl Read) -> io::Result<u64> {
    let mut buf = vec![0; 65536];
    let mut count = 0;
    let mut trailing = false;
    loop {
        let len = input.read(&mut buf)?;
        if len == 0 {
            return Ok(count + u64::from(trailing));
        }
        count += buf[..len].iter().filter(|b| **b == b'\n').count() as u64;
        trailing = buf[len - 1] != b'\n';
    }
}
#[test]
fn lines() {
    assert_eq!(count(&b""[..]).unwrap(), 0);
    assert_eq!(count(&b"a\r\nb"[..]).unwrap(), 2);
    assert_eq!(count(&b"a\nb\n"[..]).unwrap(), 2);
}
