//! Downloads only an explicit, uncached selection. No startup or idle work.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};

use super::catalog::Wallpaper;

static TEMPORARY: AtomicU64 = AtomicU64::new(0);

fn matches(path: &Path, asset: &Wallpaper) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.len() == asset.bytes)
    {
        return false;
    }
    let mut reader = file.take(asset.bytes + 1);
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 8192];
    let mut size = 0;
    loop {
        let Ok(read) = reader.read(&mut buffer) else {
            return false;
        };
        if read == 0 {
            break;
        }
        size += read as u64;
        digest.update(&buffer[..read]);
    }
    size == asset.bytes && format!("{:x}", digest.finalize()) == asset.sha256
}

/// Reuse a previously selected original when preparing the persistent Windows
/// slideshow source. The destination is still verified before it is published.
pub(super) fn copy_cached(
    asset: &Wallpaper,
    root: &Path,
    output: &mut fs::File,
) -> Result<bool, String> {
    let path = root.join(&asset.name);
    if !matches(&path, asset) {
        return Ok(false);
    }
    let input = fs::File::open(path).map_err(|error| error.to_string())?;
    copy_body(input, output, asset.bytes)?;
    Ok(true)
}

pub(super) fn copy_body(
    reader: impl Read,
    file: &mut fs::File,
    expected: u64,
) -> Result<(), String> {
    // Content-Length can be absent or dishonest; bound the actual stream too.
    let written =
        std::io::copy(&mut reader.take(expected + 1), file).map_err(|error| error.to_string())?;
    if written != expected {
        return Err("Incomplete or oversized wallpaper download".into());
    }
    Ok(())
}

pub(super) fn download(asset: &Wallpaper, file: &mut fs::File) -> Result<(), String> {
    let image: &[u8] = match asset.id {
        1 => include_bytes!("../../../wallpapers/desktop-01.jpg"),
        2 => include_bytes!("../../../wallpapers/replacements/desktop-02.jpg"),
        3 => include_bytes!("../../../wallpapers/replacements/desktop-03.jpg"),
        4 => include_bytes!("../../../wallpapers/desktop-04.jpg"),
        5 => include_bytes!("../../../wallpapers/replacements/desktop-05.jpg"),
        6 => include_bytes!("../../../wallpapers/replacements/desktop-06.jpg"),
        7 => include_bytes!("../../../wallpapers/replacements/desktop-07.jpg"),
        8 => include_bytes!("../../../wallpapers/replacements/desktop-08-v2.jpg"),
        9 => include_bytes!("../../../wallpapers/desktop-09.jpg"),
        10 => include_bytes!("../../../wallpapers/replacements/desktop-10.jpg"),
        11 => include_bytes!("../../../wallpapers/desktop-11.jpg"),
        12 => include_bytes!("../../../wallpapers/replacements/desktop-12.jpg"),
        13 => include_bytes!("../../../wallpapers/desktop-13.jpg"),
        14 => include_bytes!("../../../wallpapers/desktop-14.jpg"),
        15 => include_bytes!("../../../wallpapers/desktop-15.jpg"),
        16 => include_bytes!("../../../wallpapers/desktop-16.jpg"),
        17 => include_bytes!("../../../wallpapers/desktop-17.jpg"),
        18 => include_bytes!("../../../wallpapers/desktop-18.jpg"),
        19 => include_bytes!("../../../wallpapers/desktop-19.jpg"),
        20 => include_bytes!("../../../wallpapers/desktop-20.jpg"),
        21 => include_bytes!("../../../wallpapers/desktop-21.jpg"),
        22 => include_bytes!("../../../wallpapers/desktop-22.jpg"),
        23 => include_bytes!("../../../wallpapers/desktop-23.jpg"),
        24 => include_bytes!("../../../wallpapers/desktop-24.jpg"),
        _ => return Err("Unknown wallpaper".into()),
    };
    copy_body(image, file, asset.bytes)
}

pub(super) fn materialize(
    asset: &Wallpaper,
    root: &Path,
    fetch: impl FnOnce(&Wallpaper, &mut fs::File) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let destination = root.join(&asset.name);
    // Also reuses images cached by older, fully offline versions of medsCustoms.
    if matches(&destination, asset) {
        return Ok(destination);
    }
    fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let temporary = root.join(format!(
        ".{}-{}-{}.tmp",
        asset.name,
        std::process::id(),
        TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), String> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        fetch(asset, &mut file)?;
        file.flush()
            .and_then(|()| file.sync_all())
            .map_err(|error| error.to_string())?;
        drop(file);
        // Exact length + SHA-256 verifies the known JPEG, without decoding
        // a full-resolution image or trusting a server's Content-Type.
        if !matches(&temporary, asset) {
            return Err("Wallpaper integrity check failed".into());
        }
        fs::rename(&temporary, &destination).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    Ok(destination)
}
