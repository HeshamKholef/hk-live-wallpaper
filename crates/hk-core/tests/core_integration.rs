//! Integration tests for hk-core, using real temp dirs and small fake
//! media files (real extensions, distinct bytes).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hk_core::{
    next_shuffled, Error, LibraryIssue, MediaKind, RotationTimer, Settings, ShuffleBag, Vault,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("hk-core-test-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn media_kind_detection() {
    for ext in ["png", "JPG", "jpeg", "webp", "bmp", ".png"] {
        assert_eq!(MediaKind::from_extension(ext).unwrap(), MediaKind::Image);
    }
    assert_eq!(MediaKind::from_extension("gif").unwrap(), MediaKind::Gif);
    for ext in ["mp4", "webm", "mkv", "mov", "avi"] {
        assert_eq!(MediaKind::from_extension(ext).unwrap(), MediaKind::Video);
    }
    assert!(matches!(
        MediaKind::from_extension("txt"),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        MediaKind::from_extension(""),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn add_and_dedupe() {
    let tmp = TempDir::new("add");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    assert!(vault.media_dir().is_dir());
    assert!(vault.thumbs_dir().is_dir());
    assert!(vault.db_path().is_file());

    let src = tmp.write("Sunset.PNG", b"fake-png-bytes-001");
    let outcome = vault.add_file(&src).unwrap();
    assert!(!outcome.duplicate);
    let w = &outcome.wallpaper;
    assert_eq!(w.kind, MediaKind::Image);
    assert_eq!(w.original_name, "Sunset.PNG");
    assert_eq!(w.size_bytes, 18);
    assert_eq!(w.sha256.len(), 64);
    // media/<first2>/<sha256>.<ext>, forward slashes, lowercased ext.
    assert_eq!(
        w.stored_rel_path,
        format!("media/{}/{}.png", &w.sha256[..2], w.sha256)
    );
    let stored = vault.stored_path(w);
    assert_eq!(std::fs::read(&stored).unwrap(), b"fake-png-bytes-001");
    // Original untouched.
    assert_eq!(std::fs::read(&src).unwrap(), b"fake-png-bytes-001");

    // Same contents under a different name: duplicate, no second copy/row.
    let copy = tmp.write("elsewhere/copy.png", b"fake-png-bytes-001");
    let dup = vault.add_file(&copy).unwrap();
    assert!(dup.duplicate);
    assert_eq!(dup.wallpaper.id, w.id);
    assert_eq!(vault.list_wallpapers().unwrap().len(), 1);

    // Different contents + video/gif kinds.
    let vid = tmp.write("loop.mp4", b"fake-video-bytes");
    let gif = tmp.write("dance.gif", b"fake-gif-bytes");
    assert_eq!(
        vault.add_file(&vid).unwrap().wallpaper.kind,
        MediaKind::Video
    );
    assert_eq!(vault.add_file(&gif).unwrap().wallpaper.kind, MediaKind::Gif);
    assert_eq!(vault.list_wallpapers().unwrap().len(), 3);

    // Unknown extension and missing file are typed errors.
    let txt = tmp.write("notes.txt", b"hello");
    assert!(matches!(vault.add_file(&txt), Err(Error::Unsupported(_))));
    assert!(matches!(
        vault.add_file(&tmp.path().join("nope.png")),
        Err(Error::NotFound(_))
    ));
    assert_eq!(vault.list_wallpapers().unwrap().len(), 3);
}

#[test]
fn search_favorite_remove() {
    let tmp = TempDir::new("search");
    let root = tmp.path().join("vault");
    let vault = Vault::open(&root).unwrap();
    let a = vault
        .add_file(&tmp.write("Cairo Nights.jpg", b"aaa"))
        .unwrap()
        .wallpaper;
    let b = vault
        .add_file(&tmp.write("cairo dawn.jpg", b"bbb"))
        .unwrap()
        .wallpaper;
    let c = vault
        .add_file(&tmp.write("Alexandria.jpg", b"ccc"))
        .unwrap()
        .wallpaper;

    // Case-insensitive substring.
    let hits = vault.search("CAIRO").unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|w| w.id == a.id));
    assert!(hits.iter().any(|w| w.id == b.id));
    assert_eq!(vault.search("alex").unwrap()[0].id, c.id);
    assert!(vault.search("nowhere").unwrap().is_empty());
    // LIKE wildcards in the query are literal.
    assert!(vault.search("%").unwrap().is_empty());

    vault.set_favorite(a.id, true).unwrap();
    assert!(vault.get(a.id).unwrap().favorite);
    assert!(matches!(
        vault.set_favorite(9999, true),
        Err(Error::NotFound(_))
    ));

    // Favorite survives reopening the vault.
    drop(vault);
    let vault = Vault::open(&root).unwrap();
    assert!(vault.get(a.id).unwrap().favorite);

    // Remove deletes row, stored file and playlist references.
    let playlist = vault.create_playlist("Favs").unwrap();
    vault.add_to_playlist(playlist.id, a.id).unwrap();
    vault.add_to_playlist(playlist.id, b.id).unwrap();
    let stored = vault.stored_path(&vault.get(a.id).unwrap());
    vault.remove(a.id).unwrap();
    assert!(!stored.exists());
    assert!(matches!(vault.get(a.id), Err(Error::NotFound(_))));
    let remaining = vault.playlist_items(playlist.id).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, b.id);
    assert!(matches!(vault.remove(a.id), Err(Error::NotFound(_))));
}

#[test]
fn playlist_order() {
    let tmp = TempDir::new("playlist");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let ids: Vec<i64> = (0..4)
        .map(|i| {
            vault
                .add_file(&tmp.write(&format!("w{i}.png"), format!("bytes-{i}").as_bytes()))
                .unwrap()
                .wallpaper
                .id
        })
        .collect();

    let playlist = vault.create_playlist("Evening").unwrap();
    assert!(matches!(
        vault.create_playlist("Evening"),
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        vault.create_playlist("   "),
        Err(Error::InvalidInput(_))
    ));

    // Insert in a deliberate order; items come back in that order.
    for id in [ids[2], ids[0], ids[3], ids[1]] {
        vault.add_to_playlist(playlist.id, id).unwrap();
    }
    // Re-adding is a no-op, position kept.
    vault.add_to_playlist(playlist.id, ids[0]).unwrap();
    let order: Vec<i64> = vault
        .playlist_items(playlist.id)
        .unwrap()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(order, vec![ids[2], ids[0], ids[3], ids[1]]);
    assert_eq!(vault.playlist_item_ids(playlist.id).unwrap(), order);

    // Removing the middle closes the gap, order of the rest preserved.
    vault.remove_from_playlist(playlist.id, ids[0]).unwrap();
    let order: Vec<i64> = vault
        .playlist_items(playlist.id)
        .unwrap()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(order, vec![ids[2], ids[3], ids[1]]);
    assert!(matches!(
        vault.remove_from_playlist(playlist.id, ids[0]),
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        vault.add_to_playlist(playlist.id, 9999),
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        vault.playlist_items(9999),
        Err(Error::NotFound(_))
    ));

    assert_eq!(vault.list_playlists().unwrap().len(), 1);
}

#[test]
fn shuffle_no_immediate_repeat() {
    let ids = vec![10, 20, 30, 40, 50];

    // ShuffleBag: many draws, never an immediate repeat, and every
    // aligned block of len draws is a full permutation.
    let mut bag = ShuffleBag::new(ids.clone(), 42);
    let draws: Vec<i64> = (0..5000).map(|_| bag.next().unwrap()).collect();
    for pair in draws.windows(2) {
        assert_ne!(pair[0], pair[1], "immediate repeat in ShuffleBag");
    }
    for cycle in draws.chunks(ids.len()) {
        let mut sorted = cycle.to_vec();
        sorted.sort_unstable();
        assert_eq!(sorted, ids);
    }

    // Deterministic: same seed, same sequence.
    let mut bag2 = ShuffleBag::new(ids.clone(), 42);
    let draws2: Vec<i64> = (0..100).map(|_| bag2.next().unwrap()).collect();
    assert_eq!(draws2, draws[..100]);

    // next_shuffled with caller-owned state.
    let mut state = 7u64;
    let mut last = None;
    for _ in 0..5000 {
        let pick = next_shuffled(&ids, last, &mut state).unwrap();
        assert_ne!(Some(pick), last);
        last = Some(pick);
    }

    // Degenerate cases.
    assert_eq!(next_shuffled(&[], None, &mut state), None);
    assert_eq!(next_shuffled(&[9], Some(9), &mut state), Some(9));
    let mut single = ShuffleBag::new(vec![9], 1);
    assert_eq!(single.next(), Some(9));
    assert_eq!(single.next(), Some(9));
    let mut empty = ShuffleBag::new(vec![], 1);
    assert_eq!(empty.next(), None);
}

#[test]
fn rotation_due_logic() {
    // Disabled: never due.
    let mut timer = RotationTimer::new(0, 1000);
    assert!(!timer.is_enabled());
    assert!(!timer.due(1000));
    assert!(!timer.due(i64::MAX - 1));
    assert_eq!(timer.remaining_secs(5000), None);

    // Enabled: due exactly at the interval, not before.
    timer = RotationTimer::starting_now(60, 1000);
    assert!(timer.is_enabled());
    assert!(!timer.due(1000));
    assert!(!timer.due(1059));
    assert!(timer.due(1060));
    assert!(timer.due(9999));
    assert_eq!(timer.remaining_secs(1030), Some(30));
    assert_eq!(timer.remaining_secs(1060), Some(0));

    // mark_switched restarts the interval.
    timer.mark_switched(2000);
    assert!(!timer.due(2059));
    assert!(timer.due(2060));

    // Clock moving backwards is never due.
    assert!(!timer.due(1500));
}

#[test]
fn settings_roundtrip() {
    let tmp = TempDir::new("settings");
    let root = tmp.path().join("vault");
    let vault = Vault::open(&root).unwrap();

    // Defaults before anything is saved.
    let defaults = vault.load_settings().unwrap();
    assert_eq!(defaults, Settings::default());
    assert_eq!(defaults.rotation_interval_secs, 0);
    assert!(!defaults.shuffle);
    assert_eq!(defaults.fps_cap, 30);
    assert!(defaults.pause_on_fullscreen);
    assert!(defaults.pause_on_battery);

    let custom = Settings {
        rotation_interval_secs: 900,
        shuffle: true,
        fps_cap: 60,
        pause_on_fullscreen: false,
        pause_on_battery: true,
        ..Settings::default()
    };
    vault.save_settings(&custom).unwrap();
    assert_eq!(vault.load_settings().unwrap(), custom);

    // Persisted as JSON in the settings table.
    let raw = vault.get_setting(hk_core::SETTINGS_KEY).unwrap().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["fps_cap"], 60);
    assert_eq!(parsed["shuffle"], true);

    // Survives reopen; raw key/value access works too.
    vault.set_setting("ui_theme", "dark").unwrap();
    drop(vault);
    let vault = Vault::open(&root).unwrap();
    assert_eq!(vault.load_settings().unwrap(), custom);
    assert_eq!(
        vault.get_setting("ui_theme").unwrap().as_deref(),
        Some("dark")
    );
    assert_eq!(vault.get_setting("missing").unwrap(), None);

    // Invalid settings are rejected, not stored.
    let bad = Settings {
        fps_cap: 0,
        ..Settings::default()
    };
    assert!(matches!(
        vault.save_settings(&bad),
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(vault.load_settings().unwrap(), custom);
}

#[test]
fn verify_detects_missing_and_corrupt() {
    let tmp = TempDir::new("verify");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let a = vault
        .add_file(&tmp.write("a.png", b"aaaa"))
        .unwrap()
        .wallpaper;
    let b = vault
        .add_file(&tmp.write("b.png", b"bbbb"))
        .unwrap()
        .wallpaper;
    let _c = vault
        .add_file(&tmp.write("c.png", b"cccc"))
        .unwrap()
        .wallpaper;
    assert!(vault.verify_library().unwrap().is_empty());

    // Tamper with one stored file, delete another.
    std::fs::write(vault.stored_path(&a), b"evil").unwrap();
    std::fs::remove_file(vault.stored_path(&b)).unwrap();

    let issues = vault.verify_library().unwrap();
    assert_eq!(issues.len(), 2);
    let corrupt = issues
        .iter()
        .find(|i| i.wallpaper_id() == a.id)
        .expect("corrupt issue for a");
    match corrupt {
        LibraryIssue::Corrupt {
            expected, actual, ..
        } => {
            assert_eq!(expected, &a.sha256);
            assert_eq!(actual, &hk_core::sha256_bytes(b"evil"));
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    let missing = issues
        .iter()
        .find(|i| i.wallpaper_id() == b.id)
        .expect("missing issue for b");
    match missing {
        LibraryIssue::Missing { path, .. } => assert_eq!(path, &b.stored_rel_path),
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn thumbnail_path_helper() {
    let tmp = TempDir::new("thumb");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let w = vault
        .add_file(&tmp.write("a.png", b"aaaa"))
        .unwrap()
        .wallpaper;
    let thumb = vault.thumbnail_path(&w);
    assert_eq!(thumb, vault.thumbs_dir().join(format!("{}.jpg", w.sha256)));
    // Path is reserved; decoding is M2, so no file is faked.
    assert!(!thumb.exists());
    assert_eq!(vault.ensure_thumb_dir().unwrap(), vault.thumbs_dir());
    assert!(vault.thumbs_dir().is_dir());
}

/// Build a populated vault and export it; returns (tmp, archive path).
fn exported_archive(label: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new(label);
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let a = vault
        .add_file(&tmp.write("Nile Sunset.jpg", b"sunset-bytes"))
        .unwrap()
        .wallpaper;
    let b = vault
        .add_file(&tmp.write("waves.mp4", b"waves-video-bytes"))
        .unwrap()
        .wallpaper;
    let c = vault
        .add_file(&tmp.write("sparkle.gif", b"sparkle-gif"))
        .unwrap()
        .wallpaper;
    vault.set_favorite(b.id, true).unwrap();
    let playlist = vault.create_playlist("Chill").unwrap();
    for id in [c.id, a.id, b.id] {
        vault.add_to_playlist(playlist.id, id).unwrap();
    }
    vault.create_playlist("Empty One").unwrap();
    vault
        .save_settings(&Settings {
            rotation_interval_secs: 300,
            shuffle: true,
            fps_cap: 24,
            pause_on_fullscreen: true,
            pause_on_battery: false,
            ..Settings::default()
        })
        .unwrap();

    let archive = tmp.path().join("backup.hkvault");
    vault.export_hkvault(&archive).unwrap();
    assert!(archive.is_file());
    (tmp, archive)
}

#[test]
fn export_import_roundtrip() {
    let (_tmp, archive) = exported_archive("roundtrip");
    let tmp2 = TempDir::new("roundtrip-dest");
    let vault = Vault::open(&tmp2.path().join("vault")).unwrap();

    let report = vault.import_hkvault(&archive).unwrap();
    assert_eq!(report.imported, 3);
    assert_eq!(report.duplicates_skipped, 0);
    assert_eq!(report.playlists_restored, 2);
    assert!(report.settings_restored);

    let wallpapers = vault.list_wallpapers().unwrap();
    assert_eq!(wallpapers.len(), 3);
    let waves = wallpapers
        .iter()
        .find(|w| w.original_name == "waves.mp4")
        .unwrap();
    assert!(waves.favorite, "favorite flag preserved");
    assert_eq!(waves.kind, MediaKind::Video);
    assert_eq!(
        std::fs::read(vault.stored_path(waves)).unwrap(),
        b"waves-video-bytes"
    );
    assert!(vault.verify_library().unwrap().is_empty());

    // Playlist order + membership preserved (ids remapped via sha256).
    let playlists = vault.list_playlists().unwrap();
    assert_eq!(playlists.len(), 2);
    let chill = playlists.iter().find(|p| p.name == "Chill").unwrap();
    let names: Vec<String> = vault
        .playlist_items(chill.id)
        .unwrap()
        .iter()
        .map(|w| w.original_name.clone())
        .collect();
    assert_eq!(names, vec!["sparkle.gif", "Nile Sunset.jpg", "waves.mp4"]);
    let empty = playlists.iter().find(|p| p.name == "Empty One").unwrap();
    assert!(vault.playlist_items(empty.id).unwrap().is_empty());

    // Settings preserved.
    let settings = vault.load_settings().unwrap();
    assert_eq!(settings.rotation_interval_secs, 300);
    assert!(settings.shuffle);
    assert_eq!(settings.fps_cap, 24);
    assert!(!settings.pause_on_battery);

    // Re-importing the same archive: everything is a duplicate.
    let report = vault.import_hkvault(&archive).unwrap();
    assert_eq!(report.imported, 0);
    assert_eq!(report.duplicates_skipped, 3);
    assert_eq!(vault.list_wallpapers().unwrap().len(), 3);
    // Playlist not duplicated or reordered by the second import.
    let names: Vec<String> = vault
        .playlist_items(chill.id)
        .unwrap()
        .iter()
        .map(|w| w.original_name.clone())
        .collect();
    assert_eq!(names, vec!["sparkle.gif", "Nile Sunset.jpg", "waves.mp4"]);
}

#[test]
fn import_rejects_hash_mismatched_archive() {
    let (_tmp, archive) = exported_archive("tamper");

    // Rewrite the zip with one media entry's bytes flipped (same size,
    // so only the SHA-256 check can catch it), manifest untouched.
    let tampered = _tmp.path().join("tampered.hkvault");
    {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive).unwrap()).unwrap();
        let mut entries: HashMap<String, Vec<u8>> = HashMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            entries.insert(entry.name().unwrap().into_owned(), bytes);
        }
        let media_name = entries
            .keys()
            .find(|n| n.starts_with("media/"))
            .expect("archive has media entries")
            .clone();
        let bytes = entries.get_mut(&media_name).unwrap();
        bytes[0] ^= 0xFF;

        let out = std::fs::File::create(&tampered).unwrap();
        let mut writer = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        // Manifest first, like a real export.
        let manifest = entries.remove("manifest.json").unwrap();
        writer.start_file("manifest.json", options).unwrap();
        writer.write_all(&manifest).unwrap();
        for (name, bytes) in entries {
            // Only relative forward-slash paths in the archive.
            assert!(!name.contains('\\') && !name.starts_with('/'));
            writer.start_file(&name, options).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    let tmp2 = TempDir::new("tamper-dest");
    let vault = Vault::open(&tmp2.path().join("vault")).unwrap();
    let err = vault.import_hkvault(&tampered).unwrap_err();
    assert!(
        matches!(err, Error::HashMismatch { .. }),
        "expected HashMismatch, got {err:?}"
    );
    // Nothing at all was inserted: no wallpapers, playlists or settings.
    assert!(vault.list_wallpapers().unwrap().is_empty());
    assert!(vault.list_playlists().unwrap().is_empty());
    assert_eq!(vault.load_settings().unwrap(), Settings::default());

    // A missing archive is a typed error too.
    assert!(matches!(
        vault.import_hkvault(&tmp2.path().join("nope.hkvault")),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn playlist_rename_and_reorder() {
    let tmp = TempDir::new("rename-reorder");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let a = vault
        .add_file(&tmp.write("a.png", b"aaa-111"))
        .unwrap()
        .wallpaper;
    let b = vault
        .add_file(&tmp.write("b.png", b"bbb-222"))
        .unwrap()
        .wallpaper;
    let c = vault
        .add_file(&tmp.write("c.png", b"ccc-333"))
        .unwrap()
        .wallpaper;
    let pl = vault.create_playlist("Morning").unwrap();
    for w in [&a, &b, &c] {
        vault.add_to_playlist(pl.id, w.id).unwrap();
    }

    // Rename works, trims, and rejects collisions/empties.
    let renamed = vault.rename_playlist(pl.id, "  Evening  ").unwrap();
    assert_eq!(renamed.name, "Evening");
    let other = vault.create_playlist("Night").unwrap();
    assert!(vault.rename_playlist(other.id, "Evening").is_err());
    assert!(vault.rename_playlist(pl.id, "   ").is_err());

    // Reorder to an exact permutation works and persists.
    vault
        .reorder_playlist_items(pl.id, &[c.id, a.id, b.id])
        .unwrap();
    assert_eq!(
        vault.playlist_item_ids(pl.id).unwrap(),
        vec![c.id, a.id, b.id]
    );

    // Non-permutations are rejected and leave the order untouched.
    assert!(vault.reorder_playlist_items(pl.id, &[a.id, b.id]).is_err());
    assert!(vault
        .reorder_playlist_items(pl.id, &[a.id, b.id, 9999])
        .is_err());
    assert_eq!(
        vault.playlist_item_ids(pl.id).unwrap(),
        vec![c.id, a.id, b.id]
    );
}

#[test]
fn settings_display_assignments_roundtrip() {
    let tmp = TempDir::new("settings-assign");
    let vault = Vault::open(&tmp.path().join("vault")).unwrap();
    let mut settings = vault.load_settings().unwrap();
    settings
        .display_assignments
        .insert("HDMI-A-1".to_string(), 42);
    settings.active_playlist_id = Some(7);
    vault.save_settings(&settings).unwrap();
    assert_eq!(vault.load_settings().unwrap(), settings);

    // Old JSON without the M2 fields still loads with defaults.
    vault
        .set_setting(hk_core::SETTINGS_KEY, "{\"fps_cap\":24}")
        .unwrap();
    let loaded = vault.load_settings().unwrap();
    assert_eq!(loaded.fps_cap, 24);
    assert!(loaded.display_assignments.is_empty());
}
