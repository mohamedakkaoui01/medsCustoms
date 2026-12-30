//! User-owned wallpaper library. Only a native picker can import a file;
//! all subsequent calls use validated IDs, never arbitrary filesystem paths.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::{Read, Write}};

pub(super) const MAX_CUSTOM: usize = 64;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    id: String,
    name: String,
    extension: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    custom: Vec<Entry>,
    #[serde(default, alias = "hidden")]
    deleted_catalog: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    custom: Vec<Preview>,
    deleted_catalog: Vec<u8>,
}

#[derive(Serialize)]
struct Preview {
    id: String,
    name: String,
    preview: String,
}

fn root() -> Result<PathBuf, String> {
    Ok(slideshow::gallery_dir()?.join("Custom"))
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_entry(entry: &Entry) -> bool {
    valid_id(&entry.id) && matches!(entry.extension.as_str(), "jpg" | "png" | "bmp")
        && !entry.name.is_empty() && entry.name.len() <= 512
}

fn image_path(root: &Path, entry: &Entry) -> PathBuf {
    root.join(format!("{}.{}", entry.id, entry.extension))
}

fn thumb_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.preview.png"))
}

fn read(root: &Path) -> Result<Index, String> {
    match fs::read(root.join("library.json")) {
        Ok(bytes) => {
            if bytes.len() > 256 * 1024 { return Err("Wallpaper library is too large".into()); }
            let index: Index = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if index.custom.len() > MAX_CUSTOM || index.custom.iter().any(|entry| !valid_entry(entry))
                || index.deleted_catalog.len() > catalog::all()?.len()
                || index.deleted_catalog.iter().any(|id| catalog::entry(*id).is_err())
            {
                return Err("Invalid wallpaper library".into());
            }
            Ok(index)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
        Err(error) => Err(error.to_string()),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension("tmp");
    let mut file = fs::File::create(&temporary).map_err(|e| e.to_string())?;
    file.write_all(bytes).and_then(|()| file.sync_all()).map_err(|e| e.to_string())?;
    drop(file);
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

fn persist(root: &Path, index: &Index) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    atomic_write(&root.join("library.json"), &serde_json::to_vec(index).map_err(|e| e.to_string())?)
}

fn view(root: &Path) -> Result<Library, String> {
    use base64::Engine;
    let index = read(root)?;
    let custom = index.custom.into_iter().filter_map(|entry| {
        let image = image_path(root, &entry);
        if !image.is_file() { return None; }
        let thumb = fs::read(thumb_path(root, &entry.id)).ok()?;
        if thumb.len() > 512 * 1024 { return None; }
        Some(Preview {
            id: entry.id,
            name: entry.name,
            preview: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(thumb)),
        })
    }).collect();
    Ok(Library { custom, deleted_catalog: index.deleted_catalog })
}

/// A native slideshow owns its source images until disabled. Editing while
/// it is active could make Windows retain deleted files.
fn editable() -> Result<(), String> {
    with_desktop(|desktop| {
        if slideshow::is_ours(desktop)? {
            Err("Turn off the wallpaper slideshow before editing its library.".into())
        } else { Ok(()) }
    })
}

#[tauri::command]
pub async fn wallpaper_library() -> Result<Library, String> {
    tauri::async_runtime::spawn_blocking(|| view(&root()?)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn import_custom_wallpaper(window: tauri::WebviewWindow, images: String) -> Result<Library, String> {
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or_default();
    let guard = ApplyGuard::acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let root = root()?;
        editable()?;
        let Some(path) = medscustoms_shell::folder::pick_image(owner, &images) else { return view(&root); };
        let path = PathBuf::from(path);
        let mut bytes = Vec::new();
        fs::File::open(&path).map_err(|e| e.to_string())?.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
            return Err("Choose an image no larger than 32 MB.".into());
        }
        // Only actual supported image signatures; ignore a misleading extension.
        let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") { "png" }
            else if bytes.starts_with(&[0xff, 0xd8, 0xff]) { "jpg" }
            else if bytes.starts_with(b"BM") { "bmp" }
            else { return Err("Choose a PNG, JPEG or BMP image.".into()); };
        let _apartment = Apartment::new()?;
        let picture = medscustoms_shell::imagery::decode(&bytes, 240, 40_000_000)
            .ok_or("This image could not be decoded or is too large.")?;
        let thumb = crate::png(picture).ok_or("Could not create wallpaper preview.")?;
        let id = format!("{:x}", Sha256::digest(&bytes));
        let mut index = read(&root)?;
        if index.custom.iter().any(|entry| entry.id == id) { return view(&root); }
        if index.custom.len() >= MAX_CUSTOM { return Err("The custom wallpaper library is full.".into()); }
        let name = path.file_stem().map(|s| s.to_string_lossy().chars().take(120).collect::<String>())
            .filter(|s| !s.is_empty()).unwrap_or_else(|| "Wallpaper".into());
        let entry = Entry { id: id.clone(), name, extension: extension.into() };
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        atomic_write(&image_path(&root, &entry), &bytes)?;
        atomic_write(&thumb_path(&root, &id), &thumb)?;
        index.custom.push(entry);
        persist(&root, &index)?;
        view(&root)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remove_custom_wallpaper(id: String) -> Result<Library, String> {
    if !valid_id(&id) { return Err("Invalid wallpaper ID".into()); }
    let guard = ApplyGuard::acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        editable()?;
        let root = root()?;
        let mut index = read(&root)?;
        if let Some(position) = index.custom.iter().position(|entry| entry.id == id) {
            let entry = index.custom.remove(position);
            persist(&root, &index)?;
            // Only our imported copy and preview, never the user's original.
            // The currently applied wallpaper is a separate persistent copy.
            let _ = fs::remove_file(image_path(&root, &entry));
            let _ = fs::remove_file(thumb_path(&root, &id));
        }
        view(&root)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remove_catalog_wallpaper(id: u8) -> Result<Library, String> {
    catalog::entry(id)?;
    let guard = ApplyGuard::acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        editable()?;
        let root = root()?;
        let mut index = read(&root)?;
        if !index.deleted_catalog.contains(&id) { index.deleted_catalog.push(id); }
        persist(&root, &index)?;
        view(&root)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn apply_custom_wallpaper(id: String) -> Result<(), String> {
    if !valid_id(&id) { return Err("Invalid wallpaper ID".into()); }
    let guard = ApplyGuard::acquire()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let root = root()?;
        let index = read(&root)?;
        let entry = index.custom.iter().find(|entry| entry.id == id).ok_or("Wallpaper not found")?;
        let from = image_path(&root, entry);
        let applied = root.join("Applied");
        fs::create_dir_all(&applied).map_err(|e| e.to_string())?;
        let to = image_path(&applied, entry);
        // Windows must retain a surviving source if this library entry is removed.
        if !to.is_file() { fs::copy(from, &to).map_err(|e| e.to_string())?; }
        set_static(&to)?;
        medscustoms_shell::dock_link::notify_wallpaper_changed();
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

pub(super) fn slideshow_items() -> Result<(Vec<u8>, Vec<PathBuf>), String> {
    let root = root()?;
    let index = read(&root)?;
    Ok((index.deleted_catalog, index.custom.iter().map(|entry| image_path(&root, entry)).filter(|path| path.is_file()).collect()))
}

pub(super) fn preserve_current(path: &Path) -> Result<PathBuf, String> {
    let gallery = slideshow::gallery_dir()?;
    if !owns_custom(&gallery, path) { return Ok(path.to_owned()); }
    let applied = root()?.join("Applied");
    fs::create_dir_all(&applied).map_err(|e| e.to_string())?;
    let filename = path.file_name().ok_or("Invalid wallpaper filename")?;
    let copy = applied.join(filename);
    if !copy.is_file() { fs::copy(path, &copy).map_err(|e| e.to_string())?; }
    Ok(copy)
}

pub(super) fn owns_custom(gallery: &Path, path: &Path) -> bool {
    let parent = gallery.join("Custom");
    path.parent().is_some_and(|actual| actual.to_string_lossy().eq_ignore_ascii_case(&parent.to_string_lossy()))
        && path.file_stem().and_then(|s| s.to_str()).is_some_and(valid_id)
        && path.extension().and_then(|s| s.to_str()).is_some_and(|s| matches!(s, "jpg" | "png" | "bmp"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_hash_named_owned_images_are_accepted() {
        let root = Path::new("gallery");
        let id = "a".repeat(64);
        assert!(valid_id(&id));
        assert!(!valid_id("../test.jpg"));
        assert!(owns_custom(root, &root.join("Custom").join(format!("{id}.jpg"))));
        assert!(!owns_custom(root, &root.join("Custom").join(format!("{id}.exe"))));
        assert!(!owns_custom(root, &root.join(format!("{id}.jpg"))));
    }
}

/// Bundled assets are immutable; a deletion is a permanent per-user
/// exclusion, including direct apply and slideshow requests.
pub(super) fn catalog_available(id: u8) -> Result<bool, String> {
    Ok(!read(&root()?)?.deleted_catalog.contains(&id))
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    #[test]
    fn legacy_hidden_entries_migrate_to_permanent_deletions() {
        let index: Index = serde_json::from_str(r#"{"custom":[],"hidden":[1,2]}"#).unwrap();
        assert_eq!(index.deleted_catalog, vec![1, 2]);
        let serialized = serde_json::to_string(&index).unwrap();
        assert!(serialized.contains("deleted_catalog"));
        assert!(!serialized.contains("hidden"));
    }
}
