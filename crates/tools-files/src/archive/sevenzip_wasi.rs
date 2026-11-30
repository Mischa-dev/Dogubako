//! In-process 7z handling inside the browser's per-job filesystem.
use super::formats::Entry;
use super::safe::Extractor;
use crate::util::fmt_time_utc;
use dogubako_core::prelude::*;
use sevenz_rust2::{
    encoder_options::{AesEncoderOptions, Lzma2Options},
    ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderMethod, EntryDecision,
};
use std::fs::File;
use std::path::Path;

fn archive_error(error: sevenz_rust2::Error) -> ToolError {
    use sevenz_rust2::Error;
    match error {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => {
            ToolError::invalid("password", "The archive needs its correct password")
        }
        Error::MaxMemLimited { .. } => ToolError::limit("7z decoder needs more than 128 MiB"),
        _ => ToolError::invalid("input", format!("cannot process 7z: {error}")),
    }
}

fn open(path: &Path, password: Option<&str>, max_entries: u64) -> ToolResult<ArchiveReader<File>> {
    let reader = ArchiveReader::new_with_memory_limit(
        File::open(path)?,
        password.unwrap_or_default().into(),
        128 * 1024,
    )
    .map_err(archive_error)?;
    if reader.archive().files.len() as u64 > max_entries {
        return Err(ToolError::limit(format!(
            "archive has more than {max_entries} entries"
        )));
    }
    Ok(reader)
}

fn kind(entry: &ArchiveEntry) -> &'static str {
    let attributes = entry.windows_attributes;
    // The high 16 bits can carry a POSIX file mode. Windows reparse points
    // (junctions and other links) also require special handling.
    if entry.is_anti_item {
        return "special";
    }
    if attributes & 0x400 != 0 {
        return "symlink";
    }
    match (attributes >> 16) & 0o170000 {
        0o120000 => "symlink",
        0o060000 | 0o020000 => "device",
        0o010000 | 0o140000 => "special",
        0o040000 => "dir",
        _ if entry.is_directory => "dir",
        _ => "file",
    }
}

pub async fn list(
    ctx: &ToolContext,
    path: &Path,
    password: Option<&str>,
) -> ToolResult<Vec<Entry>> {
    let reader = open(path, password, ctx.limits().max_extract_entries)?;
    let archive = reader.archive();
    Ok(archive
        .files
        .iter()
        .enumerate()
        .map(|(index, e)| Entry {
            name: e.name.clone(),
            size: e.size,
            compressed: (e.compressed_size > 0).then_some(e.compressed_size),
            modified: e
                .has_last_modified_date
                .then(|| fmt_time_utc(e.last_modified_date.into())),
            kind: kind(e),
            encrypted: archive.is_file_encrypted(index),
            link: None,
        })
        .collect())
}

pub async fn extract(
    _ctx: &ToolContext,
    ex: &mut Extractor<'_>,
    path: &Path,
    password: Option<&str>,
) -> ToolResult<()> {
    let mut reader = open(path, password, ex.max_entries)?;
    // A solid block may require decoding skipped entries, too. Bound both the
    // declared blocks and the actual regular-file bytes written by Extractor.
    let total = reader
        .archive()
        .blocks
        .iter()
        .fold(0u64, |n, block| n.saturating_add(block.get_unpack_size()));
    if total > ex.max_bytes {
        return Err(ToolError::limit("7z archive exceeds the extraction limit"));
    }
    let mut failed = None;
    reader
        .for_each_entries_with_decision(|e, data| {
            let kind = kind(e);
            let result = ex.count_entry().and_then(|()| {
                match kind {
                    "dir" => ex.add_dir(&e.name),
                    "file" => return ex.add_file(&e.name, data),
                    _ => ex.skip(&e.name, format!("{kind} entry (not extracted)")),
                }
                Ok(())
            });
            if let Err(error) = result {
                failed = Some(error);
                return Ok(EntryDecision::Stop);
            }
            Ok(EntryDecision::Continue)
        })
        .map_err(archive_error)?;
    if let Some(error) = failed {
        return Err(error);
    }
    Ok(())
}

pub async fn create(
    ctx: &ToolContext,
    files: &[InputFile],
    names: &[String],
    out: &Path,
    level: Option<u32>,
    password: Option<&str>,
) -> ToolResult<()> {
    let level = level.unwrap_or(5);
    if level > 6 {
        return Err(ToolError::invalid(
            "level",
            "Browser 7z compression supports levels 0–6",
        ));
    }
    let mut writer = ArchiveWriter::new(File::create(out)?).map_err(archive_error)?;
    // Each independently encrypted stream needs its own salt and IV,
    // including the header written by finish(). Match 7-Zip's KDF cost.
    let methods = || {
        let mut methods = Vec::new();
        if let Some(password) = password {
            let mut aes = AesEncoderOptions::new(password.into());
            aes.num_cycles_power = 19;
            methods.push(aes.into());
        }
        methods.push(if level == 0 {
            EncoderMethod::COPY.into()
        } else {
            Lzma2Options::from_level(level).into()
        });
        methods
    };
    for (i, (f, name)) in files.iter().zip(names).enumerate() {
        ctx.progress(i as f32 / files.len() as f32, name.clone());
        writer.set_content_methods(methods());
        let mut entry = ArchiveEntry::new_file(name);
        if let Ok(modified) = super::mtime(&f.path).try_into() {
            entry.has_last_modified_date = true;
            entry.last_modified_date = modified;
        }
        writer
            .push_archive_entry(entry, Some(File::open(&f.path)?))
            .map_err(archive_error)?;
    }
    if password.is_some() {
        writer.set_content_methods(methods());
        writer.set_encrypt_header(true);
    }
    writer.finish()?;
    Ok(())
}
