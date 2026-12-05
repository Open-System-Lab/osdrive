//! Folder navigation and "open this file" as plain state + seams: no gpui, no network.
//! Reference: `Skykeep/src/screens/DriveView.tsx` (`setTrail`, crumbs, row activation).

use crate::provider::{ItemId, ItemKind, RemoteFile};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One breadcrumb. The root crumb has no id: it *is* the provider root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub name: String,
    pub id: Option<ItemId>,
}

/// Two clicks on the same row within this are one double-click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The trail plus which row is selected. `ui` only renders this.
#[derive(Debug, Clone)]
pub struct Nav {
    pub trail: Vec<Crumb>,
    pub selected: Option<usize>,
    /// The last first-click: `(row, when)`, the half of the double-click window.
    last_click: Option<(usize, Instant)>,
}

impl Nav {
    /// Root crumb only, nothing selected — `DriveView`'s initial trail.
    pub fn new(root: impl Into<String>) -> Self {
        Self {
            trail: vec![Crumb { name: root.into(), id: None }],
            selected: None,
            last_click: None,
        }
    }

    /// Folder the list must load; `None` means the provider root.
    pub fn folder(&self) -> Option<ItemId> {
        self.trail.last().and_then(|c| c.id.clone())
    }

    /// Double-click / Enter on row `index`: push a crumb for a folder (true) or do
    /// nothing for a file (false — the caller opens it).
    pub fn enter(&mut self, items: &[RemoteFile], index: usize) -> bool {
        let Some(item) = items.get(index) else { return false };
        if item.kind != ItemKind::Folder {
            return false;
        }
        self.trail.push(Crumb { name: item.name.clone(), id: Some(item.id.clone()) });
        self.selected = None;
        true
    }

    /// Click crumb `depth` (0 = leading): drop every crumb after it.
    pub fn go_to(&mut self, depth: usize) {
        self.trail.truncate(depth + 1);
        self.selected = None;
    }

    /// Backspace: one level up, never past the root.
    pub fn up(&mut self) {
        if self.trail.len() > 1 {
            self.trail.pop();
            self.selected = None;
        }
    }

    /// Up/Down: move the selection, clamped; a first Down selects the first row.
    pub fn step(&mut self, delta: isize, len: usize) {
        if len == 0 {
            self.selected = None;
            return;
        }
        let cur = match self.selected {
            Some(s) => s as isize,
            None if delta > 0 => -1,
            None => len as isize,
        };
        self.selected = Some((cur + delta).clamp(0, len as isize - 1) as usize);
    }

    /// Single click: select the row, and report whether it doubles the last one.
    /// `now` is a parameter so tests pin the window instead of sleeping.
    pub fn click(&mut self, index: usize, now: Instant) -> bool {
        let double = matches!(
            self.last_click,
            Some((i, t)) if i == index && now.duration_since(t) < DOUBLE_CLICK
        );
        self.last_click = if double { None } else { Some((index, now)) };
        self.select(index);
        double
    }

    pub fn select(&mut self, index: usize) {
        self.selected = Some(index);
    }

    /// Escape.
    pub fn clear(&mut self) {
        self.selected = None;
    }
}

/// Where a downloaded file lands before the desktop takes it.
/// `ponytail:` one flat temp dir keyed by name — the same name in two folders overwrites;
/// upgrade path: suffix the folder id when opens must coexist.
pub fn temp_target(name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    std::env::temp_dir().join(format!("osdrive-{safe}"))
}

/// Seam: hands a local file to the desktop. The window uses [`Desktop`]; tests record.
pub trait Opener {
    fn open(&mut self, path: &Path) -> Result<(), String>;
}

/// `xdg-open`, the Linux desktop handler. Failure is an `Err`, never a panic.
pub struct Desktop;

impl Opener for Desktop {
    fn open(&mut self, path: &Path) -> Result<(), String> {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(drop)
            .map_err(|e| format!("xdg-open: {e}"))
    }
}

/// Download `item` through `download`, then hand the temp file to `opener`.
/// Every failure comes back as `Err` for the caller to show in-window.
pub fn open_item<O: Opener>(
    item: &RemoteFile,
    download: impl FnOnce(&ItemId, &Path) -> Result<(), String>,
    opener: &mut O,
) -> Result<PathBuf, String> {
    if item.kind != ItemKind::File {
        return Err(format!("{} is a folder", item.name));
    }
    if item.is_cloud_native || !item.capabilities.can_download {
        return Err(format!(
            "{} is a cloud-native document ({}); it cannot be opened as a file",
            item.name,
            item.mime_type.as_deref().unwrap_or("unknown type")
        ));
    }
    let path = temp_target(&item.name);
    download(&item.id, &path)?;
    opener.open(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ItemCapabilities;
    use std::cell::RefCell;

    fn item(name: &str, folder: bool) -> RemoteFile {
        RemoteFile {
            id: ItemId(format!("id-{name}")),
            name: name.into(),
            kind: if folder { ItemKind::Folder } else { ItemKind::File },
            parent_id: None,
            trashed: false,
            is_cloud_native: false,
            capabilities: ItemCapabilities { can_download: true, ..ItemCapabilities::default() },
            size: Some(3),
            mime_type: Some("text/plain".into()),
            created_at: None,
            modified_at: None,
            hash: None,
            etag: None,
        }
    }

    #[test]
    fn folder_id_drives_the_list() {
        let items = vec![item("Docs", true), item("notes.txt", false)];
        let mut nav = Nav::new("iCloud Drive");
        // A file does not navigate and does not push a crumb.
        assert!(!nav.enter(&items, 1));
        assert_eq!(nav.trail.len(), 1);
        // A folder pushes one crumb and its id is what the list reloads from.
        assert!(nav.enter(&items, 0));
        assert_eq!(nav.folder(), Some(ItemId("id-Docs".into())));
        assert_eq!(nav.trail.len(), 2);
        assert_eq!(nav.trail[1].name, "Docs");
        // Selection clears on navigation, as `setTrail` does.
        nav.select(1);
        assert!(nav.enter(&items, 0));
        assert_eq!(nav.selected, None, "selection clears on navigation");
        // Out-of-range is a no-op, not a panic.
        assert!(!nav.enter(&items, 99));
    }

    #[test]
    fn breadcrumb_stack_push_pop() {
        let items = vec![item("A", true), item("B", true)];
        let mut nav = Nav::new("iCloud Drive");
        assert!(nav.enter(&items, 0));
        assert!(nav.enter(&items, 0));
        assert_eq!(nav.trail.len(), 3);
        // Clicking a crumb drops everything after it.
        nav.go_to(1);
        assert_eq!(nav.trail.len(), 2);
        assert_eq!(nav.trail[1].name, "A");
        nav.go_to(0);
        assert_eq!(nav.trail.len(), 1);
        assert_eq!(nav.folder(), None);
        // Backspace never pops the root.
        nav.up();
        nav.up();
        assert_eq!(nav.trail.len(), 1);
        nav.go_to(1);
        nav.up();
        assert_eq!(nav.folder(), None);
    }

    #[test]
    fn up_down_enter_escape_select() {
        let mut nav = Nav::new("iCloud Drive");
        nav.step(1, 3);
        assert_eq!(nav.selected, Some(0));
        nav.step(1, 3);
        assert_eq!(nav.selected, Some(1));
        nav.step(-1, 3);
        assert_eq!(nav.selected, Some(0));
        nav.step(-1, 3);
        assert_eq!(nav.selected, Some(0), "clamped at the top");
        nav.step(1, 3);
        nav.step(1, 3);
        nav.step(1, 3);
        assert_eq!(nav.selected, Some(2), "clamped at the bottom");
        nav.clear();
        assert_eq!(nav.selected, None);
        nav.step(1, 0);
        assert_eq!(nav.selected, None, "empty listing selects nothing");
    }

    #[test]
    fn double_click_window_opens_once() {
        let mut nav = Nav::new("iCloud Drive");
        let t0 = Instant::now();
        // The first click only selects.
        assert!(!nav.click(1, t0));
        assert_eq!(nav.selected, Some(1));
        // A second click on the same row inside the window is the double-click.
        assert!(nav.click(1, t0 + Duration::from_millis(120)));
        // A different row starts a new pair.
        assert!(!nav.click(2, t0 + Duration::from_millis(200)));
        // Past the window it is a fresh first click.
        assert!(!nav.click(2, t0 + Duration::from_millis(900)));
        assert!(nav.click(2, t0 + Duration::from_millis(1000)));
        // The pair is consumed: a third click does not open twice.
        assert!(!nav.click(2, t0 + Duration::from_millis(1050)));
        assert_eq!(nav.selected, Some(2));
    }

    /// Records what the seam was asked to do.
    struct Recording {
        opened: RefCell<Vec<PathBuf>>,
        fail: bool,
    }

    impl Opener for Recording {
        fn open(&mut self, path: &Path) -> Result<(), String> {
            if self.fail {
                return Err("xdg-open: no desktop".into());
            }
            self.opened.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    #[test]
    fn open_item_downloads_to_temp_then_opens() {
        let file = item("notes.txt", false);
        let dest: RefCell<Option<PathBuf>> = RefCell::new(None);
        let mut opener = Recording { opened: RefCell::new(Vec::new()), fail: false };
        let path = open_item(
            &file,
            |id, dest_path| {
                assert_eq!(id, &ItemId("id-notes.txt".into()), "downloads the row's id");
                std::fs::write(dest_path, b"hi").unwrap();
                *dest.borrow_mut() = Some(dest_path.to_path_buf());
                Ok(())
            },
            &mut opener,
        )
        .unwrap();
        assert_eq!(path, temp_target("notes.txt"));
        assert!(path.starts_with(std::env::temp_dir()), "temp path, not the cwd");
        assert_eq!(dest.borrow().as_ref(), Some(&path), "download wrote that path");
        assert_eq!(*opener.opened.borrow(), vec![path], "opener got the same path");
    }

    #[test]
    fn download_failure_never_reaches_the_opener() {
        let file = item("budget.csv", false);
        let mut opener = Recording { opened: RefCell::new(Vec::new()), fail: false };
        let err = open_item(&file, |_, _| Err("403 forbidden".into()), &mut opener).unwrap_err();
        assert!(err.contains("403"), "{err}");
        assert!(opener.opened.borrow().is_empty());
    }

    #[test]
    fn opener_failure_is_an_error_not_a_panic() {
        let file = item("notes.txt", false);
        let mut opener = Recording { opened: RefCell::new(Vec::new()), fail: true };
        let err = open_item(&file, |_, _| Ok(()), &mut opener).unwrap_err();
        assert!(err.contains("xdg-open"), "{err}");
        // A folder and a cloud-native file are refused before any download starts.
        assert!(open_item(&item("Docs", true), |_, _| Ok(()), &mut opener).is_err());
        let mut cloud = item("report.gdoc", false);
        cloud.is_cloud_native = true;
        assert!(open_item(&cloud, |_, _| Ok(()), &mut opener).is_err());
        assert!(opener.opened.borrow().is_empty());
    }
}
