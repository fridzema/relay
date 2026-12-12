//! Static registration is an operator trust decision. The SDK is not a sandbox.
use super::*;
use relay_sdk::{Output, Processor};
use std::io::{self, Write};

pub(super) fn registered() -> impl Iterator<Item = &'static dyn Processor> {
    relay_text::PROCESSORS.iter().copied()
}

const MAX_OUTPUT: u64 = 512 * 1024 * 1024;
struct Limited {
    file: std::fs::File,
    remaining: u64,
    overflow: bool,
}
impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            self.overflow = true;
            return Err(io::Error::other("Native output exceeds limit"));
        }
        let n = self.file.write(buf)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub(super) fn run(
    node: &Node,
    mut input: Artifact,
    path: &Path,
    job: &str,
    cancel: &AtomicBool,
) -> Result<(Artifact, String)> {
    let processor = registered()
        .find(|p| p.manifest().id == node.kind)
        .context("unknown processor")?;
    let mut reader = std::fs::File::open(&input.path)?;
    let ctx = relay_sdk::Context {
        job,
        node: &node.id,
        filename: &input.name,
        size: reader.metadata()?.len(),
        variables: &input.vars,
        config: &node.config,
        cancellation: cancel,
    };
    let mut writer = match processor.manifest().output {
        Output::Forward => None,
        Output::Replace => Some(Limited {
            file: std::fs::File::create_new(path)?,
            remaining: MAX_OUTPUT,
            overflow: false,
        }),
    };
    let report = processor.process(
        &ctx,
        &mut reader,
        writer.as_mut().map(|w| w as &mut dyn Write),
    );
    ensure!(
        !writer.as_ref().is_some_and(|w| w.overflow),
        "Native output exceeds limit"
    );
    let report = match report {
        Ok(report) => report,
        Err(relay_sdk::Error::Io(e)) => return Err(e.into()),
        Err(relay_sdk::Error::Invalid(reason)) => bail!("{reason}"),
        Err(relay_sdk::Error::Cancelled) => bail!("Processor cancelled"),
    };
    ensure!(!cancel.load(Ordering::Acquire), "Processor cancelled");
    ensure!(
        report.detail.len() <= 1024
            && report.variables.len() <= 64
            && report
                .variables
                .iter()
                .all(|(k, v)| identifier(k) && v.len() <= 240),
        "Invalid processor report"
    );
    if let Some(name) = report.filename {
        safe_name(&name)?;
        input.name = name;
    }
    if let Some(mut file) = writer {
        file.flush()?;
        input.path = path.to_owned();
    }
    input.vars.extend(report.variables);
    Ok((input, report.detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_output() -> Result<()> {
        let mut writer = Limited {
            file: tempfile::tempfile()?,
            remaining: 2,
            overflow: false,
        };
        writer.write_all(b"ok")?;
        assert!(writer.write_all(b"x").is_err());
        assert!(writer.overflow);
        assert_eq!(writer.file.metadata()?.len(), 2);
        Ok(())
    }
}
