//! Independently compiled streaming processors, using only the public SDK.
#![forbid(unsafe_code)]
use relay_sdk::{Context, Error, Manifest, Output, Processor, Report, json};
use std::io::{Read, Write};

pub struct Lines;
pub struct Normalize;
pub static PROCESSORS: &[&dyn Processor] = &[&Lines, &Normalize];

impl Processor for Lines {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "line_count",
            name: "Line count",
            category: "Data",
            version: "1.0.0",
            description: "Count LF-delimited lines and expose {lines}.",
            output: Output::Forward,
            schema: json!({"type":"object","properties":{},"required":[],"additionalProperties":false}),
        }
    }
    fn process(
        &self,
        ctx: &Context<'_>,
        input: &mut dyn Read,
        _: Option<&mut dyn Write>,
    ) -> Result<Report, Error> {
        let mut buf = vec![0; 65536];
        let mut count = 0u64;
        let mut trailing = false;
        loop {
            ctx.check()?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            count += buf[..n].iter().filter(|b| **b == b'\n').count() as u64;
            trailing = buf[n - 1] != b'\n';
        }
        count += u64::from(trailing);
        Ok(Report {
            detail: format!("{count} lines"),
            variables: [("lines".to_owned(), count.to_string())].into(),
            filename: None,
        })
    }
}

impl Processor for Normalize {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "normalize_lines",
            name: "Normalize line endings",
            category: "Data",
            version: "1.0.0",
            description: "Convert CRLF and CR to LF or CRLF in byte-oriented text.",
            output: Output::Replace,
            schema: json!({"type":"object","properties":{"style":{"type":"string","enum":["LF","CRLF"],"default":"LF"}},"required":[],"additionalProperties":false}),
        }
    }
    fn process(
        &self,
        ctx: &Context<'_>,
        input: &mut dyn Read,
        output: Option<&mut dyn Write>,
    ) -> Result<Report, Error> {
        let writer = output.ok_or(Error::Invalid("Writer required"))?;
        let ending: &[u8] = match ctx.config["style"].as_str() {
            None | Some("LF") => b"\n",
            Some("CRLF") => b"\r\n",
            _ => return Err(Error::Invalid("Unsupported line ending")),
        };
        let mut src = vec![0; 65536];
        let mut dst = Vec::with_capacity(src.len() * 2);
        let mut cr = false;
        loop {
            ctx.check()?;
            let n = input.read(&mut src)?;
            if n == 0 {
                break;
            }
            dst.clear();
            for &byte in &src[..n] {
                match byte {
                    b'\n' if cr => {}
                    b'\n' | b'\r' => dst.extend_from_slice(ending),
                    _ => dst.push(byte),
                }
                cr = byte == b'\r';
            }
            writer.write_all(&dst)?;
        }
        Ok(Report {
            detail: "Normalized line endings".into(),
            ..Report::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    #[test]
    fn streaming_contract() {
        let flag = AtomicBool::new(false);
        let ctx = Context {
            job: "j",
            node: "n",
            filename: "x",
            size: 0,
            variables: &Default::default(),
            config: &json!({"style":"CRLF"}),
            cancellation: &flag,
        };
        for (mut input, expected) in [
            (&b""[..], "0"),
            (&b"a\r\nb"[..], "2"),
            (&b"a\nb\n"[..], "2"),
        ] {
            assert_eq!(
                Lines.process(&ctx, &mut input, None).unwrap().variables["lines"],
                expected
            );
        }
        let mut src = vec![b'x'; 65535];
        src.extend_from_slice(b"\r\na\rb\n\n\r");
        let mut bytes = Vec::new();
        Normalize
            .process(&ctx, &mut &src[..], Some(&mut bytes))
            .unwrap();
        assert_eq!(&bytes[65535..], b"\r\na\r\nb\r\n\r\n\r\n");
        flag.store(true, Ordering::Release);
        assert!(matches!(
            Lines.process(&ctx, &mut &src[..], None),
            Err(Error::Cancelled)
        ));
    }
}
