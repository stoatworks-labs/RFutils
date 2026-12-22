//! What fonts this computer has, for `[font_helper]` (see font_helper.rs).
//!
//! Enumeration goes through `font-kit`, which reads the platform's own font
//! registry — CoreText, DirectWrite, fontconfig. Deliberately not a crate that
//! parses every font file on disk: a working machine has thousands of them and
//! the OS has already indexed them.
//!
//! Lifted from PowerPoint Font Manager's desktop app (`src-tauri/src/fonts.rs`
//! there), which is the reference: the reply's shape is that app's `Inventory`
//! and the pages that read it are written against it. Enumeration only —
//! nothing here installs or changes a font.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use font_kit::handle::Handle;
use font_kit::source::SystemSource;
use serde::Serialize;

/// Case/punctuation-insensitive key, matching `normalizeKey` in the frontend.
fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        let c = if ch == '-' || ch == '_' || ch == ',' {
            ' '
        } else {
            ch
        };
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            for lower in c.to_lowercase() {
                out.push(lower);
            }
            last_space = false;
        }
    }
    out.trim().to_string()
}

/// Where one installed face's file actually lives.
///
/// Reported so the frontend can tell an OS-bundled font from one Creative
/// Cloud syncs into its own directory. That distinction is the whole reason
/// this exists: an Adobe-synced face registers with the OS like any other, so
/// "installed" on the authoring machine says nothing about the venue. The rule
/// that reads these paths lives in the page (PowerPoint Font Manager's `src/platform/adobe-sync.ts`) — this side
/// reports the fact and does not interpret it, so there is only ever one
/// definition of what a synced path looks like.
#[derive(Serialize, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct FamilyFile {
    pub family: String,
    pub path: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    /// Every installed family name.
    pub families: Vec<String>,
    /// Full and PostScript names, for the families relevant to the request.
    pub faces: Vec<String>,
    /// Where those families' files are — plus everything Creative Cloud has
    /// synced onto this machine, asked about or not.
    ///
    /// Scoped to the request for the same reason faces are: this machine has
    /// 11,630 font files and the deck asked about five of them. The sync store
    /// is included whole because it is small and because it is the one place
    /// whose contents are interesting regardless of what the deck says.
    pub family_files: Vec<FamilyFile>,
}

/// Load a handle and collect its face names, ignoring anything unreadable.
///
/// A handful of system fonts fail to load — datafork suitcases, fonts the
/// process has no read permission for. One bad face must not take out the
/// whole inventory, so failures are dropped silently.
///
/// Returns the family name read from the file, for the one caller that has a
/// handle without knowing which family produced it.
fn push_face_names(handle: &Handle, into: &mut BTreeSet<String>) -> Option<String> {
    let font = handle.load().ok()?;
    into.insert(font.full_name());
    if let Some(ps) = font.postscript_name() {
        into.insert(ps);
    }
    Some(font.family_name())
}

/// The file a handle points at, when it points at one.
///
/// `Handle::Memory` faces have no path — font-kit materialised the bytes — so
/// they are simply absent rather than reported with a made-up location.
fn handle_path(handle: &Handle) -> Option<String> {
    match handle {
        Handle::Path { path, .. } => Some(path.display().to_string()),
        Handle::Memory { .. } => None,
    }
}

/// Where a family's files actually live.
///
/// **font-kit cannot answer this on macOS.** Its CoreText source returns
/// `Handle::Memory` for every installed face — measured here, all 69 faces of
/// Arial, Gill Sans and Helvetica Neue — so `handle_path` finds nothing and the
/// synced-font check would silently never fire. CoreText itself does know: the
/// font descriptor carries a URL, which is how Creative Cloud registers its
/// faces in the first place.
#[cfg(target_os = "macos")]
fn family_file_paths(family: &str) -> Vec<PathBuf> {
    let Some(collection) = core_text::font_collection::create_for_family(family) else {
        return Vec::new();
    };
    let Some(descriptors) = collection.get_descriptors() else {
        return Vec::new();
    };

    let mut out: Vec<PathBuf> = Vec::new();
    for descriptor in descriptors.iter() {
        if let Some(path) = descriptor.font_path() {
            // Faces of one family routinely share a .ttc, so the same file
            // comes back many times over.
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// Not needed off macOS: font-kit's DirectWrite and fontconfig sources both
/// build `Handle::Path`, so the paths already arrive with the handles.
#[cfg(not(target_os = "macos"))]
fn family_file_paths(_family: &str) -> Vec<PathBuf> {
    Vec::new()
}

/// The directories Creative Cloud syncs desktop faces into.
///
/// ```text
/// macOS    ~/Library/Application Support/Adobe/CoreSync/plugins/livetype/.r
/// Windows  %APPDATA%\Adobe\CoreSync\plugins\livetype\r
/// ```
///
/// Both leaf spellings are tried on both platforms. The dot is the documented
/// difference between them, and it is not worth a wrong answer if Adobe ever
/// swaps one for the other.
///
/// This is the one place in the Rust side that knows what the sync store is.
/// It *locates* the store; deciding whether a given path is inside one is the
/// page's rule (`adobe-sync.ts`, as above). Keep the two in step.
fn adobe_sync_dirs() -> Vec<PathBuf> {
    // Stays empty off macOS and Windows, where there is no Creative Cloud.
    #[allow(unused_mut)]
    let mut roots: Vec<PathBuf> = Vec::new();

    // Read from the environment rather than through a directories crate: two
    // well-known variables do not earn the shell another dependency.
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Library").join("Application Support"));
    }
    #[cfg(target_os = "windows")]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(appdata));
    }

    let mut dirs_out = Vec::new();
    for root in roots {
        let livetype = root
            .join("Adobe")
            .join("CoreSync")
            .join("plugins")
            .join("livetype");
        for leaf in [".r", "r"] {
            let dir = livetype.join(leaf);
            if dir.is_dir() {
                dirs_out.push(dir);
            }
        }
    }
    dirs_out
}

/// Every font Creative Cloud has synced onto this machine, by family.
///
/// Read straight from the store rather than inferred from the OS font list,
/// for two reasons. The filenames in there are deliberately obfuscated —
/// `2ZQVDGB`, no extension — so the family name has to come out of the file's
/// own name table. And this keeps working on a platform whose font API declines
/// to say where a face lives, which is exactly what macOS does.
///
/// Cost is proportional to how many fonts the user has activated, not to how
/// many are installed: an empty store costs one `read_dir`.
fn adobe_sync_store() -> Vec<FamilyFile> {
    use font_kit::font::Font;

    let mut out = Vec::new();
    for dir in adobe_sync_dirs() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            // Anything that is not a font — .DS_Store, Adobe's own bookkeeping
            // files — simply fails to parse and is skipped.
            if let Ok(font) = Font::from_path(&path, 0) {
                out.push(FamilyFile {
                    family: font.family_name(),
                    path: path.display().to_string(),
                });
            }
        }
    }
    out
}

/// Build an inventory.
///
/// Family enumeration is cheap and returned in full. Face names are **not** —
/// loading all 11k fonts to read their name tables takes seconds. So faces are
/// resolved only for the families the caller actually asked about, which is a
/// handful per deck. File paths follow the same rule, and cost about the same:
/// measured at 199 ms for 2,232 families and 69 faces, unchanged by adding them.
///
/// `wanted` is the raw font names from the deck, e.g. `Helvetica Neue Medium`.
pub fn inventory(wanted: &[String]) -> Result<Inventory, String> {
    let source = SystemSource::new();
    let families = source
        .all_families()
        .map_err(|e| format!("Could not list installed font families: {e}"))?;

    let normalized: Vec<(String, &String)> = families.iter().map(|f| (norm(f), f)).collect();
    let mut faces: BTreeSet<String> = BTreeSet::new();
    let mut family_files: BTreeSet<FamilyFile> = BTreeSet::new();
    // Families the request actually reached, so their files can be located
    // afterwards in one pass rather than per matching rule.
    let mut matched: BTreeSet<String> = BTreeSet::new();

    for want in wanted {
        let want_key = norm(want);

        // A PostScript name is an exact, indexed lookup — try it first.
        if let Ok(handle) = source.select_by_postscript_name(want) {
            // This branch carries the Adobe case on its own. A synced face is
            // often written into a deck by its PostScript name
            // (`ProximaNova-Regular`), which no family-prefix match reaches.
            if let Some(family) = push_face_names(&handle, &mut faces) {
                if let Some(path) = handle_path(&handle) {
                    family_files.insert(FamilyFile {
                        family: family.clone(),
                        path,
                    });
                }
                matched.insert(family);
            }
        }

        // Then any family whose name is a prefix of what was asked for, which
        // is what `Helvetica Neue Medium` -> `Helvetica Neue` looks like.
        for (key, family) in &normalized {
            let prefix_match = want_key == *key
                || (want_key.starts_with(key.as_str())
                    && want_key.as_bytes().get(key.len()) == Some(&b' '));
            if !prefix_match {
                continue;
            }
            if let Ok(fam) = source.select_family_by_name(family) {
                for handle in fam.fonts() {
                    let _ = push_face_names(handle, &mut faces);
                    if let Some(path) = handle_path(handle) {
                        // The enumerated family name, not the one inside the
                        // file: this is the string the frontend matched
                        // against, so it is the string it can look up.
                        family_files.insert(FamilyFile {
                            family: (*family).clone(),
                            path,
                        });
                    }
                }
                matched.insert((*family).clone());
            }
        }
    }

    // Where those families live, for the platforms whose handles do not say.
    for family in &matched {
        for path in family_file_paths(family) {
            family_files.insert(FamilyFile {
                family: family.clone(),
                path: path.display().to_string(),
            });
        }
    }

    // And what Creative Cloud has synced here, whether or not the deck asked
    // for it. This is the half that does not depend on the OS font API
    // reporting a location at all — it reads the store itself.
    for file in adobe_sync_store() {
        family_files.insert(file);
    }

    Ok(Inventory {
        families,
        faces: faces.into_iter().collect(),
        family_files: family_files.into_iter().collect(),
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_matches_the_page_key() {
        assert_eq!(norm("Helvetica-Neue"), "helvetica neue");
        assert_eq!(norm("  Gill   Sans  "), "gill sans");
        assert_eq!(norm("Times_New_Roman"), "times new roman");
    }

    #[test]
    fn sync_dirs_are_real_directories_under_the_documented_path() {
        for dir in adobe_sync_dirs() {
            assert!(dir.is_dir(), "{dir:?} was returned but does not exist");
            let path = dir.to_string_lossy().to_lowercase();
            assert!(
                path.contains("adobe") && path.contains("coresync") && path.contains("livetype"),
                "{dir:?} is not the CoreSync store",
            );
        }
    }
}
