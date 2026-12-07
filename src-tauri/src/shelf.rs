//! Screenshot shelf: new screenshots and images copied to the clipboard are
//! kept for a strip at the top of the screen, which its shortcut opens. A click
//! copies one again; dragging drops it into another app.
//!
//! macOS marks its screenshots with `kMDItemIsScreenCapture`, so a worker looks
//! in the screenshot folder for new files with that mark. Copied images are
//! saved to the cache, since the clipboard forgets them on the next copy. Text
//! copies come from the clipboard history and sit in the strip by time.

use serde::Serialize;
use specta::Type;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Shots the strip keeps, newest first.
const KEEP: usize = 12;
const LABEL: &str = "screenshot_shelf";

static ENABLED: AtomicBool = AtomicBool::new(false);
static SHOTS: Mutex<Vec<Shot>> = Mutex::new(Vec::new());

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct Shot {
    /// Absolute path of the image file.
    pub path: String,
    /// Unix seconds when it reached the strip.
    pub at: i64,
}

/// One tile: a screenshot or copied image, or a text copy from the history.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    Shot { path: String, at: i64 },
    Text { id: i64, text: String, at: i64 },
}

/// Longest text a tile gets; the tile shows a few lines of it anyway.
const TEXT_SHOWN: usize = 300;

/// Shots and text copies together, newest first.
fn merge(shots: Vec<Shot>, copies: Vec<crate::clipboard_history::Copied>) -> Vec<Item> {
    let mut items: Vec<Item> = shots
        .into_iter()
        .map(|s| Item::Shot {
            path: s.path,
            at: s.at,
        })
        .chain(copies.into_iter().map(|c| {
            Item::Text {
                id: c.id,
                text: crate::clipboard_history::shown(&c.text)
                    .chars()
                    .take(TEXT_SHOWN)
                    .collect(),
                at: c.copied_at,
            }
        }))
        .collect();
    items.sort_by_key(|item| match item {
        Item::Shot { at, .. } | Item::Text { at, .. } => std::cmp::Reverse(*at),
    });
    items
}

fn items(app: &AppHandle) -> Vec<Item> {
    merge(shots(), crate::clipboard_history::recent(app, KEEP))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Puts a shot first and returns the ones pushed past [`KEEP`].
fn push(shots: &mut Vec<Shot>, shot: Shot) -> Vec<Shot> {
    shots.retain(|s| s.path != shot.path);
    shots.insert(0, shot);
    if shots.len() > KEEP {
        shots.split_off(KEEP)
    } else {
        Vec::new()
    }
}

fn shots() -> Vec<Shot> {
    SHOTS.lock().map(|s| s.clone()).unwrap_or_default()
}

/// The pictures for the clipboard history menu, newest first.
pub(crate) fn recent_shots() -> Vec<Shot> {
    shots()
}

/// An image Escrevoz saved from the clipboard, named by the time it came.
pub(crate) fn is_saved_copy(path: &std::path::Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()))
        && path.components().any(|c| c.as_os_str() == "shelf")
}

/// Copies a picture picked in the clipboard history menu and pastes it.
pub fn paste_shot(app: &AppHandle, path: String) {
    if !shots().iter().any(|s| s.path == path) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        std::thread::spawn(move || {
            // The menu hands focus back to the app in front as it closes.
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Err(err) = macos::copy(&app, path) {
                log::error!("Failed to copy a picture from the menu: {err}");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(
                crate::settings::get_settings(&app).paste_delay_ms + 60,
            ));
            if let Err(err) = crate::clipboard::paste_clipboard(&app) {
                log::error!("Failed to paste a picture from the menu: {err}");
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, path);
}

/// Reads the setting and, on macOS, starts watching for screenshots.
pub fn start(app: &AppHandle) {
    ENABLED.store(
        crate::settings::get_settings(app).screenshot_shelf,
        Ordering::Relaxed,
    );
    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("screenshot-shelf".into())
            .spawn(move || macos::watch(app))
        {
            log::error!("Failed to start the screenshot shelf worker: {err}");
        }
    }
}

/// Adds new shots, removes the copies that fell off, and shows the strip.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn add(app: &AppHandle, new: Vec<std::path::PathBuf>) {
    let cache = macos_cache_dir(app);
    let dropped: Vec<Shot> = match SHOTS.lock() {
        Ok(mut shots) => new
            .into_iter()
            .flat_map(|path| {
                push(
                    &mut shots,
                    Shot {
                        path: path.to_string_lossy().into_owned(),
                        at: unix_now(),
                    },
                )
            })
            .collect(),
        Err(_) => return,
    };
    // Only our own saved copies; a screenshot file is the user's.
    for shot in dropped {
        if cache
            .as_ref()
            .is_some_and(|dir| std::path::Path::new(&shot.path).starts_with(dir))
        {
            let _ = std::fs::remove_file(&shot.path);
        }
    }
    // Only refreshes an open strip: popping it up on every print hid macOS's own
    // floating thumbnail and cluttered the screen. The shortcut opens it.
    let _ = app.emit("shelf-updated", ());
}

fn macos_cache_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_cache_dir().ok().map(|dir| dir.join("shelf"))
}

/// Shows the strip with what it holds (the tray's "Recent Screenshots").
pub fn show_current(app: &AppHandle) {
    // Empty still opens, so the tray item shows the strip and says why.
    let count = items(app).len().max(3);
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || macos::show(&handle, count));
    }
    let _ = app.emit("shelf-updated", ());
}

#[tauri::command]
#[specta::specta]
pub fn shelf_items(app: AppHandle) -> Vec<Item> {
    items(&app)
}

#[tauri::command]
#[specta::specta]
pub fn shelf_copy_text(app: AppHandle, id: i64) -> Result<(), String> {
    // Only listed copies, as with the files.
    let text = crate::clipboard_history::recent(&app, KEEP)
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("Not on the shelf")?
        .text;
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn shelf_copy(app: AppHandle, path: String) -> Result<(), String> {
    // Only listed shots: the webview can't make Escrevoz read any other file.
    if !shots().iter().any(|s| s.path == path) {
        return Err("Not on the shelf".into());
    }
    #[cfg(target_os = "macos")]
    return macos::copy(&app, path);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub fn shelf_hide(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_screenshot_shelf_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.screenshot_shelf = enabled;
    crate::settings::write_settings(&app, settings);
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        shelf_hide(app);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use crate::clipboard_history::macos::SKIP_TYPES;
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::{NSData, NSString};
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicIsize;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tauri::WebviewUrl;
    use tauri_nspanel::{tauri_panel, CollectionBehavior, PanelBuilder, PanelLevel, StyleMask};

    tauri_panel! {
        panel!(ShelfPanel {
            config: {
                can_become_key_window: false,
                is_floating_panel: true
            }
        })
    }

    const POLL: Duration = Duration::from_secs(1);
    /// How long a new image may wait for the screenshot mark.
    const MARK_WAIT: Duration = Duration::from_secs(10);
    const MARK: &CStr = c"com.apple.metadata:kMDItemIsScreenCapture";
    const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "heic", "tiff"];
    /// Strip geometry in points; matches `src/shelf/Shelf.css`.
    const TILE: f64 = 112.0;
    const PAD: f64 = 20.0;
    const HEIGHT: f64 = 108.0;
    const VISIBLE: usize = 8;
    /// The pasteboard change our own copy made, so it isn't shelved again.
    static OWN_COPY: AtomicIsize = AtomicIsize::new(-1);

    pub(super) fn watch(app: AppHandle) {
        // shortcut: folders read once, so a new screenshot folder needs a restart.
        let now = SystemTime::now();
        let mut folders: Vec<Folder> = screenshot_dirs()
            .into_iter()
            .map(|dir| Folder::new(dir, now))
            .collect();
        log::info!(
            "Screenshot shelf watching {:?}",
            folders.iter().map(|f| &f.dir).collect::<Vec<_>>()
        );
        let mut last = NSPasteboard::generalPasteboard().changeCount();
        loop {
            std::thread::sleep(POLL);
            let count = NSPasteboard::generalPasteboard().changeCount();
            let copied = count != last && count != OWN_COPY.load(Ordering::Relaxed);
            last = count;
            if !ENABLED.load(Ordering::Relaxed) {
                // Screenshots taken while it's off don't pile up for later.
                let now = SystemTime::now();
                folders
                    .iter_mut()
                    .for_each(|f| *f = Folder::new(f.dir.clone(), now));
                continue;
            }
            let mut new: Vec<PathBuf> = folders
                .iter_mut()
                .flat_map(Folder::new_screenshots)
                .collect();
            let mut files = Vec::new();
            if copied {
                new.extend(save_copied_image(&app));
                files.extend(copied_picture(&app));
            }
            if !new.is_empty() {
                log::info!("Screenshot shelf: {} new", new.len());
                add(&app, new);
            }
            // A picture copied in Finder joins the list too.
            if !files.is_empty() {
                log::info!("Screenshot shelf: copied picture file");
                add(&app, files);
            }
        }
    }

    /// One watched folder and how far it has been read.
    pub(super) struct Folder {
        pub dir: PathBuf,
        seen: SystemTime,
        since: SystemTime,
    }

    impl Folder {
        pub fn new(dir: PathBuf, now: SystemTime) -> Self {
            Self {
                dir,
                seen: now,
                since: now,
            }
        }

        pub fn new_screenshots(&mut self) -> Vec<PathBuf> {
            new_screenshots(&self.dir, &mut self.seen, &mut self.since)
        }
    }

    /// The folder in the screenshot settings, plus the Desktop: macOS can save
    /// to the Desktop even when the setting names another folder.
    pub(super) fn screenshot_dirs() -> Vec<PathBuf> {
        let desktop = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Desktop");
        let mut dirs = vec![screenshot_dir()];
        if !dirs.contains(&desktop) {
            dirs.push(desktop);
        }
        dirs
    }

    fn screenshot_dir() -> PathBuf {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        std::process::Command::new("/usr/bin/defaults")
            .args(["read", "com.apple.screencapture", "location"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|dir| !dir.is_empty())
            .map(|dir| match dir.strip_prefix('~') {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(dir),
            })
            .unwrap_or_else(|| home.join("Desktop"))
    }

    /// Screenshots saved after `since`, oldest first. The folder is listed only
    /// when it changed, so a busy Desktop costs one `stat` a second.
    pub(super) fn new_screenshots(
        dir: &Path,
        dir_seen: &mut SystemTime,
        since: &mut SystemTime,
    ) -> Vec<PathBuf> {
        let before = *dir_seen;
        match std::fs::metadata(dir).and_then(|m| m.modified()) {
            Ok(modified) if modified > *dir_seen => *dir_seen = modified,
            _ => return Vec::new(),
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        // macOS marks a screenshot a moment after writing it, and the mark doesn't
        // touch the folder: a fresh image without it yet is read again next poll,
        // or the newest print would wait for the one after it.
        let mut waiting = false;
        let fresh = SystemTime::now() - MARK_WAIT;
        let mut found: Vec<(SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let modified = entry.metadata().ok()?.modified().ok()?;
                if modified <= *since || !is_image(&path) {
                    return None;
                }
                if is_marked(&path) {
                    Some((modified, path))
                } else {
                    waiting |= modified > fresh;
                    None
                }
            })
            .collect();
        if waiting {
            *dir_seen = before;
        }
        found.sort();
        if let Some((latest, _)) = found.last() {
            *since = *latest;
        }
        found.into_iter().map(|(_, path)| path).collect()
    }

    fn is_image(path: &Path) -> bool {
        let image = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
        let hidden = path
            .file_name()
            .is_some_and(|n| n.as_bytes().starts_with(b"."));
        image && !hidden
    }

    fn is_marked(path: &Path) -> bool {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                MARK.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                0,
            ) >= 0
        }
    }

    /// Saves an image the user just copied, if that's what the copy was.
    fn save_copied_image(app: &AppHandle) -> Option<PathBuf> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(read_image());
        })
        .ok()?;
        let (bytes, ext) = rx.recv_timeout(Duration::from_secs(2)).ok().flatten()?;
        let dir = macos_cache_dir(app)?;
        std::fs::create_dir_all(&dir).ok()?;
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis();
        let path = dir.join(format!("{millis}.{ext}"));
        std::fs::write(&path, bytes).ok()?;
        Some(path)
    }

    fn copied_picture(app: &AppHandle) -> Option<PathBuf> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(read_picture_file());
        })
        .ok()?;
        rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
    }

    /// The picture file on the clipboard, as Finder copies one.
    /// shortcut: only the first file of a many-file copy, enough for a print.
    fn read_picture_file() -> Option<PathBuf> {
        let pasteboard = NSPasteboard::generalPasteboard();
        let types = pasteboard.types()?;
        if types
            .iter()
            .any(|t| SKIP_TYPES.contains(&t.to_string().as_str()))
        {
            return None;
        }
        let url = pasteboard.stringForType(&NSString::from_str("public.file-url"))?;
        let path = objc2_foundation::NSURL::URLWithString(&url)?.path()?;
        let path = PathBuf::from(path.to_string());
        is_picture(&path).then_some(path)
    }

    pub(super) fn is_picture(path: &Path) -> bool {
        matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "heic" | "tiff")
        )
    }

    fn read_image() -> Option<(Vec<u8>, &'static str)> {
        let pasteboard = NSPasteboard::generalPasteboard();
        let types: Vec<String> = pasteboard.types()?.iter().map(|t| t.to_string()).collect();
        let has = |kind: &str| types.iter().any(|t| t == kind);
        // A copied file or text often carries a picture of itself; skip those.
        if types.iter().any(|t| SKIP_TYPES.contains(&t.as_str()))
            || has("public.file-url")
            || has("public.utf8-plain-text")
        {
            return None;
        }
        let (kind, ext) = [("public.png", "png"), ("public.tiff", "tiff")]
            .into_iter()
            .find(|(kind, _)| has(kind))?;
        let data = pasteboard.dataForType(&NSString::from_str(kind))?;
        Some((data.to_vec(), ext))
    }

    pub(super) fn pasteboard_type(path: &str) -> &'static str {
        match Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg" | "jpeg") => "public.jpeg",
            Some("tiff") => "public.tiff",
            Some("heic") => "public.heic",
            _ => "public.png",
        }
    }

    pub(super) fn copy(app: &AppHandle, path: String) -> Result<(), String> {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let kind = pasteboard_type(&path);
        app.run_on_main_thread(move || {
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();
            let data = NSData::with_bytes(&bytes);
            pasteboard.setData_forType(Some(&data), &NSString::from_str(kind));
            OWN_COPY.store(pasteboard.changeCount(), Ordering::Relaxed);
        })
        .map_err(|e| e.to_string())
    }

    /// Top center of the screen with the pointer, sized for `count` shots.
    pub(super) fn show(app: &AppHandle, count: usize) {
        let width = count.min(VISIBLE) as f64 * TILE + PAD;
        let Some(monitor) = crate::overlay::get_monitor_with_cursor(app) else {
            return;
        };
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        let x = area.position.x as f64 / scale + (area.size.width as f64 / scale - width) / 2.0;
        let y = area.position.y as f64 / scale + 8.0;
        if app.get_webview_window(LABEL).is_none() {
            if let Err(err) = PanelBuilder::<_, ShelfPanel>::new(app, LABEL)
                .url(WebviewUrl::App("src/shelf/index.html".into()))
                .title("Screenshots")
                .level(PanelLevel::Status)
                .has_shadow(false)
                .transparent(true)
                .no_activate(true)
                .corner_radius(0.0)
                .style_mask(StyleMask::empty().borderless().nonactivating_panel())
                .with_window(|w| w.decorations(false).transparent(true).focusable(false))
                .collection_behavior(
                    CollectionBehavior::new()
                        .can_join_all_spaces()
                        .full_screen_auxiliary(),
                )
                .build()
            {
                log::error!("Failed to create the screenshot shelf: {err}");
                return;
            }
        }
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.set_size(tauri::LogicalSize::new(width, HEIGHT));
            let _ = window.set_position(tauri::LogicalPosition::new(x, y));
            let _ = window.show();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(n: usize) -> Shot {
        Shot {
            path: format!("/tmp/{n}.png"),
            at: n as i64,
        }
    }

    #[test]
    fn only_images_saved_from_the_clipboard_count_as_saved_copies() {
        use std::path::Path;
        assert!(is_saved_copy(Path::new("/cache/shelf/1765099999123.png")));
        assert!(!is_saved_copy(Path::new(
            "/Users/me/Desktop/Captura de Tela.png"
        )));
        assert!(!is_saved_copy(Path::new("/Users/me/Desktop/2024.png")));
    }

    #[test]
    fn text_copies_sit_among_the_shots_by_time() {
        let copy = |id, at| crate::clipboard_history::Copied {
            id,
            text: format!("text {id}"),
            copied_at: at,
        };
        let items = merge(vec![shot(3), shot(1)], vec![copy(7, 4), copy(8, 2)]);
        let order: Vec<i64> = items
            .iter()
            .map(|item| match item {
                Item::Shot { at, .. } | Item::Text { at, .. } => *at,
            })
            .collect();
        assert_eq!(order, vec![4, 3, 2, 1]);
        assert!(matches!(&items[0], Item::Text { id: 7, text, .. } if text == "text 7"));
    }

    #[test]
    fn keeps_the_newest_first_and_drops_the_oldest() {
        let mut shots = Vec::new();
        let mut dropped = Vec::new();
        for n in 0..=KEEP {
            dropped.extend(push(&mut shots, shot(n)));
        }
        assert_eq!(shots.len(), KEEP);
        assert_eq!(shots[0], shot(KEEP));
        assert_eq!(dropped, vec![shot(0)]);
    }

    #[test]
    fn the_same_file_moves_to_the_front() {
        let mut shots = vec![shot(1), shot(2)];
        push(&mut shots, shot(2));
        assert_eq!(shots, vec![shot(2), shot(1)]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn watches_the_desktop_too() {
        let dirs = macos::screenshot_dirs();
        let desktop = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join("Desktop");
        assert!(dirs.contains(&desktop));
        assert_eq!(dirs.iter().filter(|d| **d == desktop).count(), 1);
    }

    #[test]
    fn finds_only_new_screenshots() {
        use std::time::{Duration, SystemTime};
        let dir = std::env::temp_dir().join(format!("shelf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = SystemTime::now() - Duration::from_secs(1);
        let (mut dir_seen, mut since) = (start, start);
        let shot = dir.join("Captura de Tela.png");
        let plain = dir.join("foto.png");
        let movie = dir.join("Gravação.mov");
        for file in [&shot, &plain, &movie] {
            std::fs::write(file, b"x").unwrap();
        }
        let mark = |file: &std::path::Path| {
            let status = std::process::Command::new("xattr")
                .args(["-w", "com.apple.metadata:kMDItemIsScreenCapture", "1"])
                .arg(file)
                .status()
                .unwrap();
            assert!(status.success());
        };
        mark(&shot);
        mark(&movie);
        let found = macos::new_screenshots(&dir, &mut dir_seen, &mut since);
        assert_eq!(found, vec![shot.clone()]);
        assert!(macos::new_screenshots(&dir, &mut dir_seen, &mut since).is_empty());
        // macOS marks a print after writing it: it's still found once marked.
        std::thread::sleep(Duration::from_millis(20));
        let late = dir.join("Captura de Tela 2.png");
        std::fs::write(&late, b"x").unwrap();
        assert!(macos::new_screenshots(&dir, &mut dir_seen, &mut since).is_empty());
        mark(&late);
        assert_eq!(
            macos::new_screenshots(&dir, &mut dir_seen, &mut since),
            vec![late.clone()]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn copies_back_with_the_file_type() {
        assert_eq!(macos::pasteboard_type("/a/b.PNG"), "public.png");
        assert_eq!(macos::pasteboard_type("/a/b.jpeg"), "public.jpeg");
        assert_eq!(macos::pasteboard_type("/a/b.tiff"), "public.tiff");
    }
}
