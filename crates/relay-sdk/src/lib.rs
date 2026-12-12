//! Relay processor contract, major version 1. Trusted, statically linked Rust.
//! Implementations receive scoped streams, never a service directory or credentials.
#![forbid(unsafe_code)]
pub use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Preserve the input bytes. No writer is provided.
    Forward,
    /// Write one new file through the supplied bounded writer.
    Replace,
}

pub struct Manifest {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub version: &'static str,
    pub schema: Value,
    pub output: Output,
}

impl Manifest {
    pub fn document(&self) -> Value {
        let permissions = match self.output {
            Output::Forward => vec!["artifact:read"],
            Output::Replace => vec!["artifact:read", "scratch:write"],
        };
        json!({"id":self.id,"name":self.name,"category":self.category,"description":self.description,
            "version":self.version,"sdk":1,"schema":self.schema,"permissions":permissions,
            "requirements":[],"input":"file","output":"file"})
    }
}

pub struct Context<'a> {
    pub job: &'a str,
    pub node: &'a str,
    pub filename: &'a str,
    pub size: u64,
    pub variables: &'a BTreeMap<String, String>,
    pub config: &'a Value,
    pub cancellation: &'a AtomicBool,
}
impl Context<'_> {
    pub fn check(&self) -> Result<(), Error> {
        if self.cancellation.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Messages appear in job history. Never include secrets or payload data.
#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Io(io::Error),
    Cancelled,
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
#[derive(Default, Debug)]
pub struct Report {
    pub detail: String,
    pub variables: BTreeMap<String, String>,
    pub filename: Option<String>,
}

/// The host validates configuration before invocation and publishes only on success.
/// An implementation must be safe to run on multiple worker threads concurrently.
pub trait Processor: Sync + Send {
    fn manifest(&self) -> Manifest;
    fn process(
        &self,
        ctx: &Context<'_>,
        input: &mut dyn Read,
        output: Option<&mut dyn Write>,
    ) -> Result<Report, Error>;
}
