//! HK Live Wallpaper — core library.
//!
//! Made with ❤️ by HotShells WSP — <https://www.hotshells.net>
//!
//! hk-core is the platform-independent heart of the app:
//!
//! - [`Vault`]: silent copy-on-add media storage (SHA-256 deduplicated,
//!   sharded under `media/`), SQLite metadata, favorites, search,
//!   ordered playlists, typed [`Settings`], and integrity checking
//!   via [`Vault::verify_library`].
//! - `.hkvault` backup/restore ([`Vault::export_hkvault`] /
//!   [`Vault::import_hkvault`]) with hash verification before insert.
//! - Pure logic: [`ShuffleBag`] / [`next_shuffled`] (no immediate
//!   repeats, seedable) and [`RotationTimer`].
//! - Platform contracts for the host/renderer crates:
//!   [`WallpaperHost`] and [`MediaRenderer`].
//!
//! Thumbnail *paths* are reserved (`thumbs/<sha256>.jpg`); decoding and
//! caching live in the GUI crate (M2) so hk-core stays codec-free.

#[cfg(feature = "vault")]
pub mod archive;
pub mod cover;
pub mod error;
pub mod governor;
pub mod media;
pub mod rotation;
pub mod settings;
pub mod shuffle;
pub mod traits;
#[cfg(feature = "vault")]
pub mod vault;

#[cfg(feature = "vault")]
pub use archive::{
    ImportReport, Manifest, ManifestPlaylist, ManifestWallpaper, HKVAULT_FORMAT_VERSION,
    MANIFEST_NAME,
};
pub use error::{Error, Result};
pub use media::{AddOutcome, LibraryIssue, MediaKind, Playlist, Wallpaper};
pub use rotation::RotationTimer;
pub use settings::{Settings, SETTINGS_KEY};
pub use shuffle::{next_shuffled, ShuffleBag, XorShift64};
pub use traits::{
    DisplayInfo, HostCapabilities, MediaRenderer, RendererHealth, RendererState, WallpaperHost,
};
#[cfg(feature = "vault")]
pub use vault::{sha256_bytes, sha256_file, sha256_reader, Vault};

/// Product name, for UI/about surfaces.
pub const APP_NAME: &str = "HK Live Wallpaper";
/// Credit line: Made with ❤️ by HotShells WSP.
pub const MADE_BY: &str = "Made with ❤️ by HotShells WSP";
pub const HOMEPAGE: &str = "https://www.hotshells.net";
