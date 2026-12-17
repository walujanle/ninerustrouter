use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use router_db::Paths;
use router_db::rusqlite::{Connection, OpenFlags};

const BACKUP_DIR_ENV: &str = "NINERUSTROUTER_BACKUP_DIR";

pub fn run() -> Result<()> {
    print!("Create a data backup? [Y/n] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0
        || !matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "" | "y" | "yes"
        )
    {
        println!("Backup cancelled.");
        return Ok(());
    }

    let directory = backup_directory()?;
    let data_file = Paths::from_env().data_file;
    let conn = Connection::open_with_flags(
        &data_file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("could not open database at {}", data_file.display()))?;
    let json = router_db::export::export_backup_json(&conn)
        .with_context(|| format!("could not export database at {}", data_file.display()))?;
    let path = save_backup(&directory, json.as_bytes()).with_context(|| {
        format!(
            "could not save backup in {}. Set {BACKUP_DIR_ENV} to use a different directory",
            directory.display()
        )
    })?;
    println!("Backup saved to {}", path.display());
    Ok(())
}

fn backup_directory() -> Result<PathBuf> {
    if let Some(directory) = std::env::var_os(BACKUP_DIR_ENV).filter(|path| !path.is_empty()) {
        return Ok(directory.into());
    }

    // Only this option is loaded from .env, so the database source is resolved
    // the same way as it is for the server.
    match dotenvy::from_path_iter(".env") {
        Ok(entries) => {
            for entry in entries {
                let (key, value) = entry.context("could not parse .env")?;
                if key == BACKUP_DIR_ENV && !value.is_empty() {
                    return Ok(value.into());
                }
            }
        }
        Err(dotenvy::Error::Io(error)) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("could not read .env"),
    }

    #[cfg(windows)]
    let directory = dirs::home_dir()
        .context("could not find the Windows user profile directory")?
        .join("Backups")
        .join("NineRustRouter");
    #[cfg(target_os = "android")]
    let directory = dirs::home_dir()
        .context("could not find the Termux home directory")?
        .join("backups")
        .join("ninerustrouter");
    #[cfg(not(any(windows, target_os = "android")))]
    let directory = PathBuf::from("/home/backups/ninerustrouter");

    Ok(directory)
}

fn save_backup(directory: &Path, json: &[u8]) -> io::Result<PathBuf> {
    router_db::paths::create_private_dir(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(json)?;
    file.as_file().sync_all()?;

    let stamp = router_db::time::now_iso().replace(['.', ':'], "-");
    let stem = format!("ninerustrouter-backup-{stamp}");
    let mut path = directory.join(format!("{stem}.json"));
    let mut suffix = 2;
    loop {
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                file = error.file;
                path.set_file_name(format!("{stem}-{suffix}.json"));
                suffix += 1;
            }
            Err(error) => return Err(error.error),
        }
    }
}
