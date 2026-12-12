use super::*;
use cap_std::fs::{Dir, OpenOptions};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
};

fn render(template: &str, a: &Artifact, job: &str) -> Result<String> {
    let path = Path::new(&a.name);
    let mut rest = template;
    let mut result = String::new();
    while let Some((before, after)) = rest.split_once('{') {
        result.push_str(before);
        let (key, next) = after.split_once('}').context("unclosed template")?;
        result.push_str(match key {
            "job" => job,
            "name" => &a.name,
            "stem" => path.file_stem().and_then(|s| s.to_str()).unwrap_or(""),
            "ext" => path.extension().and_then(|s| s.to_str()).unwrap_or(""),
            key => a.vars.get(key).context("unknown variable")?,
        });
        rest = next;
    }
    result.push_str(rest);
    ensure!(result.len() <= 240, "template result too long");
    Ok(result)
}
fn digest(input: impl Read) -> Result<String> {
    Ok(blake3::Hasher::new()
        .update_reader(input)?
        .finalize()
        .to_hex()
        .to_string())
}

fn publish(
    root: &Path,
    a: &Artifact,
    folder: &str,
    name: &str,
    overwrite: bool,
    cancel: &AtomicBool,
) -> Result<String> {
    safe_name(name)?;
    let base = root.join("outbox");
    fs::create_dir_all(&base)?;
    ensure!(!base.is_symlink(), "outbox is a symlink");
    let mut dir = Dir::open_ambient_dir(base, cap_std::ambient_authority())?;
    for segment in folder.split('/') {
        safe_name(segment)?;
        match dir.create_dir(segment) {
            Ok(()) => {
                dir.open(".")?.sync_all()?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        ensure!(
            dir.symlink_metadata(segment)?.is_dir(),
            "unsafe destination component"
        );
        dir = dir.open_dir(segment)?;
    }
    let tmp = format!(".relay-{}", uuid::Uuid::new_v4());
    let mut dest = dir.open_with(&tmp, OpenOptions::new().write(true).create_new(true))?;
    let result = (|| -> Result<_> {
        let mut src = File::open(&a.path)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0; 128 * 1024];
        loop {
            ensure!(!cancel.load(Ordering::Acquire), "delivery cancelled");
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            dest.write_all(&buf[..n])?;
        }
        dest.sync_all()?;
        drop(dest);
        let hash = hasher.finalize().to_hex().to_string();
        ensure!(
            digest(dir.open(&tmp)?)? == hash,
            "delivery checksum mismatch"
        );
        ensure!(!cancel.load(Ordering::Acquire), "delivery cancelled");
        if overwrite {
            dir.rename(&tmp, &dir, name)?;
        } else if let Err(e) = dir.hard_link(&tmp, &dir, name) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
            ensure!(
                dir.symlink_metadata(name)?.is_file() && digest(dir.open(name)?)? == hash,
                "destination collision"
            );
        }
        Ok(format!("{folder}/{name} · BLAKE3 {hash}"))
    })();
    if !overwrite || result.is_err() {
        let _ = dir.remove_file(&tmp);
    }
    dir.open(".")?.sync_all()?;
    result
}
pub(super) fn process(
    n: &Node,
    inputs: Vec<Artifact>,
    dir: &Path,
    root: &Path,
    job: &str,
    cancel: &AtomicBool,
) -> Result<(Artifact, String)> {
    let mut a = inputs[0].clone();
    let c = &n.config;
    let txt = |k: &str| c[k].as_str().unwrap_or_default();
    let kind = n.kind.as_str();
    let meta = fs::metadata(&a.path)?;
    ensure!(meta.is_file(), "missing input");
    let size = meta.len();
    let mime = mime_guess::from_path(&a.name)
        .first_or_octet_stream()
        .to_string();
    let mut msg = String::from("ok");
    let out = dir.join(uuid::Uuid::new_v4().to_string());
    let mut extension = None;
    match kind {
        "deliver" => {
            let folder = render(txt("folder"), &a, job)?;
            let name = render(c["filename"].as_str().unwrap_or("{name}"), &a, job)?;
            msg = publish(root, &a, &folder, &name, c["overwrite"] == true, cancel)?;
        }
        "exists" | "split" => {}
        "line_count" => {
            let count = super::line_count::count(File::open(&a.path)?)?;
            msg = format!("{count} lines");
            a.vars.insert("lines".to_owned(), count.to_string());
        }
        "rename" => {
            a.name = render(txt("filename"), &a, job)?;
            safe_name(&a.name)?;
        }
        "condition" => ensure!(
            render(txt("value"), &a, job)? == render(txt("equals"), &a, job)?,
            "condition did not match"
        ),
        "set" => {
            a.vars
                .insert(txt("key").into(), render(txt("value"), &a, job)?);
        }
        "size" => ensure!(
            (c["min"].as_u64().unwrap_or(0)..=c["max"].as_u64().unwrap_or(u64::MAX))
                .contains(&size),
            "size out of range"
        ),
        "pattern" => ensure!(
            glob::Pattern::new(txt("pattern"))?.matches(&a.name),
            "filename mismatch"
        ),
        "extension" => ensure!(
            render("{ext}", &a, job)?
                .eq_ignore_ascii_case(txt("extension").trim_start_matches('.')),
            "extension mismatch"
        ),
        "mime" => ensure!(mime == txt("mime"), "media type mismatch"),
        "checksum" => ensure!(
            digest(File::open(&a.path)?)?.eq_ignore_ascii_case(txt("hash")),
            "checksum mismatch"
        ),
        "metadata" => {
            let hash = digest(File::open(&a.path)?)?;
            msg = format!("{size} bytes · {mime} · BLAKE3 {hash}");
            a.vars.extend([
                ("size".into(), size.to_string()),
                ("hash".into(), hash),
                ("mime".into(), mime),
            ]);
        }
        "copy" => {
            fs::copy(&a.path, &out)?;
            ensure!(
                digest(File::open(&a.path)?)? == digest(File::open(&out)?)?,
                "copy checksum mismatch"
            );
        }
        "merge" => {
            let mut f = File::create(&out)?;
            let mut total = 0;
            for b in inputs {
                let mut input = File::open(b.path)?;
                total += input.metadata()?.len();
                ensure!(total <= 512 * 1024 * 1024, "merged data exceeds 512 MiB");
                io::copy(&mut input, &mut f)?;
            }
        }
        "archive" => {
            let mut zip = zip::ZipWriter::new(File::create(&out)?);
            zip.start_file(
                &a.name,
                zip::write::SimpleFileOptions::default().large_file(true),
            )?;
            io::copy(&mut File::open(&a.path)?, &mut zip)?;
            zip.finish()?;
            extension = Some("zip");
        }
        "extract" => {
            ensure!(size <= 8 * 1024 * 1024, "ZIP exceeds 8 MiB");
            let mut archive = zip::ZipArchive::new(File::open(&a.path)?)?;
            ensure!(archive.len() == 1, "expected one ZIP entry");
            let f = archive.by_index(0)?;
            safe_name(&f.name()?)?;
            ensure!(
                f.is_file() && !f.is_symlink() && f.size() <= 32 * 1024 * 1024,
                "unsafe ZIP entry"
            );
            a.name = f.name()?.into_owned();
            let expected = f.size();
            ensure!(
                io::copy(&mut f.take(32 * 1024 * 1024 + 1), &mut File::create(&out)?)? == expected,
                "invalid ZIP length"
            );
        }
        "thumbnail" | "resize" | "convert" | "image_metadata" => {
            ensure!(size <= 32 * 1024 * 1024, "encoded image exceeds 32 MiB");
            let (w, h) = image::ImageReader::open(&a.path)?
                .with_guessed_format()?
                .into_dimensions()?;
            ensure!(
                u64::from(w) * u64::from(h) <= 16_000_000,
                "image exceeds pixel limit"
            );
            if kind == "image_metadata" {
                msg = format!("{w} × {h}");
                a.vars.extend([
                    ("width".into(), w.to_string()),
                    ("height".into(), h.to_string()),
                ]);
            } else {
                let mut reader = image::ImageReader::open(&a.path)?.with_guessed_format()?;
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(128 * 1024 * 1024);
                reader.limits(limits);
                let mut img = reader.decode()?;
                if kind != "convert" {
                    img = img.thumbnail(
                        c["width"].as_u64().unwrap_or(256) as u32,
                        c["height"].as_u64().unwrap_or(256) as u32,
                    );
                }
                let fmt = c["format"].as_str().unwrap_or("png");
                extension = Some(fmt);
                img.save_with_format(
                    &out,
                    image::ImageFormat::from_extension(fmt).context("invalid image format")?,
                )?;
            }
        }
        "json" | "json_schema" | "json_to_csv" | "csv" | "csv_to_json" | "xml" => {
            ensure!(
                size <= 2 * 1024 * 1024,
                "data processor input exceeds 2 MiB"
            );
            let raw = fs::read(&a.path)?;
            match kind {
                "csv" | "csv_to_json" => {
                    let mut reader = csv::Reader::from_reader(raw.as_slice());
                    let headers = reader.headers()?.clone();
                    ensure!(
                        !headers.is_empty()
                            && headers.len() <= 256
                            && headers.iter().collect::<BTreeSet<_>>().len() == headers.len(),
                        "invalid CSV headers"
                    );
                    let mut rows = Vec::new();
                    for (i, r) in reader.records().enumerate() {
                        let r = r?;
                        ensure!((i + 1) * headers.len() <= 100000, "CSV cell limit exceeded");
                        if kind == "csv_to_json" {
                            ensure!(
                                (i + 1) * headers.as_slice().len() <= 4 * 1024 * 1024,
                                "CSV header expansion exceeds limit"
                            );
                            rows.push(Value::Object(
                                headers
                                    .iter()
                                    .zip(&r)
                                    .map(|(k, v)| (k.to_owned(), Value::from(v)))
                                    .collect(),
                            ));
                        }
                    }
                    if kind == "csv_to_json" {
                        fs::write(&out, serde_json::to_vec(&rows)?)?;
                        extension = Some("json");
                    }
                }
                "xml" => xml(&raw)?,
                _ => {
                    let data: Value = serde_json::from_slice(&raw)?;
                    match kind {
                        "json_schema" => ensure!(
                            registry::schema(txt("schema"))?.is_valid(&data),
                            "JSON Schema mismatch"
                        ),
                        "json_to_csv" => {
                            let rows = data.as_array().context("expected array")?;
                            let first = rows
                                .first()
                                .and_then(Value::as_object)
                                .context("expected nonempty array of objects")?;
                            ensure!(!first.is_empty(), "empty columns");
                            let mut writer = csv::Writer::from_path(&out)?;
                            writer.write_record(first.keys())?;
                            for row in rows {
                                let row = row.as_object().context("expected object")?;
                                ensure!(
                                    row.keys().eq(first.keys())
                                        && row.values().all(|v| !v.is_object() && !v.is_array()),
                                    "expected uniform flat records"
                                );
                                writer.write_record(row.values().map(|v| {
                                    v.as_str()
                                        .map(String::from)
                                        .unwrap_or_else(|| v.to_string())
                                }))?;
                            }
                            writer.flush()?;
                            extension = Some("csv");
                        }
                        _ => {
                            serde_json::to_writer_pretty(File::create(&out)?, &data)?;
                            extension = Some("json");
                        }
                    }
                }
            }
        }
        _ => bail!("unknown processor"),
    }
    if out.try_exists()? {
        a.path = out;
    }
    if let Some(ext) = extension {
        a.name = Path::new(&a.name)
            .with_extension(ext)
            .to_string_lossy()
            .into_owned();
        safe_name(&a.name)?;
    }
    Ok((a, msg))
}

fn xml(raw: &[u8]) -> Result<()> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(std::str::from_utf8(raw)?);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0u32;
    let mut roots = 0;
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) => {
                if depth == 0 {
                    roots += 1;
                }
                for a in e.attributes() {
                    a?;
                }
                // Empty elements will also emit an End event when expansion is enabled.
                depth += 1;
                ensure!(depth <= 128, "XML exceeds maximum depth");
            }
            Event::End(_) => depth = depth.checked_sub(1).context("invalid closing tag")?,
            Event::DocType(_) => bail!("DTD not allowed"),
            Event::Text(t) if depth == 0 => {
                ensure!(
                    t.as_bytes().iter().all(u8::is_ascii_whitespace),
                    "unexpected text"
                )
            }
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(
        depth == 0 && roots == 1,
        "expected one complete XML document"
    );
    Ok(())
}
