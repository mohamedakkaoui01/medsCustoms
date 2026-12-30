//! Enumerate the exact Windows media source identities on a bounded MTA worker.
use serde::Serialize;
use std::{sync::mpsc, time::Duration};
use windows::{
    Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

#[derive(Serialize)]
pub struct MediaSource {
    id: String,
    name: String,
}

fn enumerate() -> Result<Vec<MediaSource>, String> {
    // SAFETY: The blocking worker owns the WinRT apartment until all objects drop.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| e.to_string())?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) { unsafe { RoUninitialize() }; }
    }
    let _apartment = Apartment;
    let op = Manager::RequestAsync().map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    op.SetCompleted(&windows_future::AsyncOperationCompletedHandler::<Manager>::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    })).map_err(|e| e.to_string())?;
    if rx.recv_timeout(Duration::from_secs(3)).is_err() {
        let _ = op.Cancel();
        return Err("Windows media discovery timed out".into());
    }
    let manager = op.GetResults().map_err(|e| e.to_string())?;
    let sessions = manager.GetSessions().map_err(|e| e.to_string())?;
    let mut sources: Vec<MediaSource> = Vec::new();
    for session in sessions {
        let Ok(id) = session.SourceAppUserModelId() else { continue; };
        let id = id.to_string_lossy();
        if id.is_empty() || id.len() > 512 || sources.iter().any(|source| source.id.eq_ignore_ascii_case(&id)) { continue; }
        let name = if id.contains(['\\', '/', ':']) {
            medscustoms_shell::names::display_name(&id)
        } else {
            medscustoms_shell::names::shell_display_name(&format!("shell:AppsFolder\\{id}"))
                .unwrap_or_else(|| medscustoms_shell::names::display_name(&id))
        };
        sources.push(MediaSource { id, name });
    }
    sources.sort_by_key(|source| source.name.to_ascii_lowercase());
    Ok(sources)
}

#[tauri::command]
pub async fn media_sources() -> Result<Vec<MediaSource>, String> {
    tauri::async_runtime::spawn_blocking(enumerate).await.map_err(|e| e.to_string())?
}
