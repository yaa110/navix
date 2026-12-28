//! Dynamic operating-system font fallback for codepoints missing from the
//! configured terminal fonts and their bundled fallback families.
//!
//! macOS resolves a face through CoreText (`CTFontCreateForString`); Linux
//! resolves it through Fontconfig (`FcFontSort` + charset coverage). Resolved
//! faces are cached per codepoint and loaded into the active `fontdb` database
//! so shaping and rasterization use the real fallback face.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use cosmic_text::{FontSystem, Weight, fontdb};
use rustc_hash::FxHashMap;

/// A font face reported by the platform fallback resolver.
#[derive(Clone, Debug)]
struct ResolvedFace {
    post_script_name: Option<String>,
    family: Option<String>,
    path: Option<PathBuf>,
    index: Option<u32>,
}

/// Runtime OS fallback resolver and per-codepoint face cache.
#[derive(Default)]
pub(crate) struct SystemFallback {
    resolved: FxHashMap<char, Option<fontdb::ID>>,
    /// Bumped whenever a previously unresolved codepoint gains a positive
    /// face, so callers can discard stale `.notdef` caches.
    generation: u64,
    #[cfg(target_os = "macos")]
    platform: macos::Platform,
    #[cfg(target_os = "linux")]
    platform: linux::Platform,
}

impl SystemFallback {
    /// Clears cached face ids. Called when the terminal is reconfigured and a
    /// new `FontSystem`/`fontdb` is installed.
    pub(crate) fn clear(&mut self) {
        self.resolved.clear();
        self.generation = 0;
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Resolves a face covering `text` or returns a cached negative result.
    ///
    /// The cache is keyed by the first character of the missing cluster. If a
    /// cached face no longer covers an extended cluster, the OS resolver is
    /// queried again with the full cluster text.
    pub(crate) fn resolve(
        &mut self,
        font_system: &mut FontSystem,
        text: &str,
    ) -> Option<fontdb::ID> {
        let key = text.chars().next()?;
        let single_codepoint = text.chars().nth(1).is_none();
        if let Some(&cached) = self.resolved.get(&key) {
            match cached {
                Some(id) if face_covers(font_system, id, text) => return Some(id),
                None if single_codepoint => return None,
                _ => {},
            }
        }

        let Some(face) = self.resolve_os(text) else {
            if single_codepoint {
                self.resolved.insert(key, None);
            }
            return None;
        };
        let Some(id) = load_face(font_system, face) else {
            if single_codepoint {
                self.resolved.insert(key, None);
            }
            return None;
        };
        if !face_covers(font_system, id, text) {
            if single_codepoint {
                self.resolved.insert(key, None);
            }
            return None;
        }
        if self.resolved.insert(key, Some(id)) != Some(Some(id)) {
            self.generation = self.generation.wrapping_add(1);
        }
        Some(id)
    }

    fn resolve_os(&mut self, text: &str) -> Option<ResolvedFace> {
        #[cfg(target_os = "macos")]
        {
            self.platform.resolve(text)
        }
        #[cfg(target_os = "linux")]
        {
            self.platform.resolve(text)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = text;
            None
        }
    }
}

/// Characters which do not require a real cmap entry in the fallback font
/// (default-ignorables, variation selectors, controls).
fn needs_charset_coverage(ch: char) -> bool {
    let cp = ch as u32;
    if ch.is_control() || ch.is_whitespace() {
        return false;
    }
    !matches!(
        cp,
        0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF
    )
}

fn face_covers(font_system: &mut FontSystem, id: fontdb::ID, text: &str) -> bool {
    let Some(font) = font_system.get_font(id, Weight::NORMAL) else {
        return false;
    };
    let charmap = font.as_swash().charmap();
    text.chars()
        .filter(|&ch| needs_charset_coverage(ch))
        .all(|ch| charmap.map(ch) != 0)
}

fn source_path(source: &fontdb::Source) -> Option<&Path> {
    match source {
        fontdb::Source::File(path) => Some(path),
        fontdb::Source::SharedFile(path, _) => Some(path),
        fontdb::Source::Binary(_) => None,
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .zip(std::fs::canonicalize(b).ok())
            .is_some_and(|(a, b)| a == b)
}

fn find_face(db: &fontdb::Database, face: &ResolvedFace) -> Option<fontdb::ID> {
    if let Some(name) = face
        .post_script_name
        .as_deref()
        .filter(|name| !name.is_empty())
        && let Some(found) = db
            .faces()
            .find(|candidate| candidate.post_script_name.eq_ignore_ascii_case(name))
    {
        return Some(found.id);
    }

    if let Some(path) = face.path.as_deref()
        && let Some(found) = db.faces().find(|candidate| {
            face.index.is_none_or(|index| candidate.index == index)
                && source_path(&candidate.source)
                    .is_some_and(|candidate| paths_equal(candidate, path))
        })
    {
        return Some(found.id);
    }

    if let Some(family) = face.family.as_deref().filter(|family| !family.is_empty())
        && let Some(found) = db.faces().find(|candidate| {
            candidate
                .families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    {
        return Some(found.id);
    }

    None
}

fn load_face(font_system: &mut FontSystem, face: ResolvedFace) -> Option<fontdb::ID> {
    if let Some(id) = find_face(font_system.db(), &face) {
        return Some(id);
    }

    let path = face.path.as_deref()?;
    let before: HashSet<fontdb::ID> = font_system
        .db()
        .faces()
        .map(|candidate| candidate.id)
        .collect();
    font_system.db_mut().load_font_file(path).ok()?;

    if let Some(id) = find_face(font_system.db(), &face) {
        return Some(id);
    }
    if let Some(found) = font_system.db().faces().find(|candidate| {
        !before.contains(&candidate.id) && face.index.is_none_or(|index| candidate.index == index)
    }) {
        return Some(found.id);
    }
    font_system
        .db()
        .faces()
        .find(|candidate| !before.contains(&candidate.id))
        .map(|candidate| candidate.id)
}

fn is_last_resort(face: &ResolvedFace) -> bool {
    let contains = |value: &str| {
        let lower = value.to_ascii_lowercase();
        lower.contains("lastresort") || lower.contains("last resort")
    };
    face.post_script_name.as_deref().is_some_and(contains)
        || face.family.as_deref().is_some_and(contains)
        || face
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(contains)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ptr;

    use objc2_core_foundation::{CFRange, CFRetained, CFString, CFURL};
    use objc2_core_text::{CTFont, CTFontUIFontType, kCTFontURLAttribute};

    use super::{ResolvedFace, is_last_resort};

    #[derive(Default)]
    pub(super) struct Platform {
        base: Option<CFRetained<CTFont>>,
    }

    impl Platform {
        pub(super) fn resolve(&mut self, text: &str) -> Option<ResolvedFace> {
            let base = self.base.get_or_insert_with(|| {
                // SAFETY: CoreText UI font creation and fallback creation are
                // valid to call with the supplied string and null matrix.
                unsafe {
                    CTFont::new_ui_font_for_language(CTFontUIFontType::User, 16.0, None)
                        .or_else(|| {
                            Some(CTFont::with_name(
                                &CFString::from_str("Helvetica"),
                                16.0,
                                ptr::null(),
                            ))
                        })
                        .expect("CoreText must expose a base system font")
                }
            });

            let cf_text = CFString::from_str(text);
            let length = cf_text.length();
            if length <= 0 {
                return None;
            }
            let fallback = unsafe {
                base.for_string(
                    &cf_text,
                    CFRange {
                        location: 0,
                        length,
                    },
                )
            };

            // SAFETY: CTFontCopy* accessors return retained CF objects owned by
            // the returned font reference.
            let post_script_name = unsafe { fallback.post_script_name().to_string() };
            let family = unsafe { fallback.family_name().to_string() };
            let path = unsafe { fallback.attribute(kCTFontURLAttribute) }
                .and_then(|attribute| attribute.downcast::<CFURL>().ok())
                .and_then(|url| url.to_file_path());

            let face = ResolvedFace {
                post_script_name: Some(post_script_name).filter(|name| !name.is_empty()),
                family: Some(family).filter(|family| !family.is_empty()),
                path,
                index: None,
            };
            (!is_last_resort(&face)).then_some(face)
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        ffi::{CStr, c_char, c_int, c_void},
        ptr,
    };

    use super::{ResolvedFace, is_last_resort, needs_charset_coverage};

    const FC_FILE: &[u8] = b"file\0";
    const FC_INDEX: &[u8] = b"index\0";
    const FC_FAMILY: &[u8] = b"family\0";
    const FC_CHARSET: &[u8] = b"charset\0";
    const FC_POSTSCRIPT_NAME: &[u8] = b"postscriptname\0";

    #[repr(C)]
    struct FcFontSet {
        nfont: c_int,
        sfont: c_int,
        fonts: *mut *mut c_void,
    }

    type InitConfigFn = unsafe extern "C" fn() -> *mut c_void;
    type ConfigDestroyFn = unsafe extern "C" fn(*mut c_void);
    type PatternCreateFn = unsafe extern "C" fn() -> *mut c_void;
    type PatternDestroyFn = unsafe extern "C" fn(*mut c_void);
    type DefaultSubstituteFn = unsafe extern "C" fn(*mut c_void);
    type FontSortFn = unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        c_int,
        *mut *mut c_void,
        *mut c_int,
    ) -> *mut FcFontSet;
    type FontSetDestroyFn = unsafe extern "C" fn(*mut FcFontSet);
    type PatternGetStringFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_char) -> c_int;
    type PatternGetIntegerFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_int) -> c_int;
    type PatternGetCharSetFn =
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void) -> c_int;
    type CharSetHasCharFn = unsafe extern "C" fn(*mut c_void, u32) -> c_int;

    struct FontconfigApi {
        handle: *mut c_void,
        config: *mut c_void,
        config_destroy: Option<ConfigDestroyFn>,
        pattern_create: PatternCreateFn,
        pattern_destroy: PatternDestroyFn,
        default_substitute: Option<DefaultSubstituteFn>,
        font_sort: FontSortFn,
        font_set_destroy: FontSetDestroyFn,
        pattern_get_string: PatternGetStringFn,
        pattern_get_integer: PatternGetIntegerFn,
        pattern_get_char_set: PatternGetCharSetFn,
        char_set_has_char: CharSetHasCharFn,
    }

    impl Drop for FontconfigApi {
        fn drop(&mut self) {
            if !self.config.is_null()
                && let Some(destroy) = self.config_destroy
            {
                // SAFETY: `config` was returned by FcInitLoadConfigAndFonts.
                unsafe { destroy(self.config) };
            }
            if !self.handle.is_null() {
                // SAFETY: `handle` came from dlopen in this module.
                unsafe { libc::dlclose(self.handle) };
            }
        }
    }

    #[derive(Default)]
    pub(super) struct Platform {
        api: Option<FontconfigApi>,
        init_attempted: bool,
    }

    impl Platform {
        fn api(&mut self) -> Option<&FontconfigApi> {
            if !self.init_attempted {
                self.init_attempted = true;
                self.api = FontconfigApi::load();
            }
            self.api.as_ref()
        }

        pub(super) fn resolve(&mut self, text: &str) -> Option<ResolvedFace> {
            let required: Vec<u32> = text
                .chars()
                .filter(|&ch| needs_charset_coverage(ch))
                .map(|ch| ch as u32)
                .collect();
            if required.is_empty() {
                return None;
            }
            let api = self.api()?;
            // SAFETY: All function pointers come from a successfully dlopened
            // libfontconfig and are called with libfontconfig-owned objects.
            unsafe { api.resolve(&required) }
        }
    }

    impl FontconfigApi {
        fn load() -> Option<Self> {
            let handle = ["libfontconfig.so.1\0", "libfontconfig.so\0"]
                .into_iter()
                .find_map(|name| unsafe {
                    let handle =
                        libc::dlopen(name.as_ptr().cast(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
                    (!handle.is_null()).then_some(handle)
                })?;

            unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &[u8]) -> Option<T> {
                // SAFETY: dlsym returns a symbol pointer; `T` is a function
                // pointer type with the same representation on supported
                // Linux ABIs.
                let symbol = unsafe { libc::dlsym(handle, name.as_ptr().cast()) };
                (!symbol.is_null()).then(|| unsafe { std::mem::transmute_copy(&symbol) })
            }

            let required = (|| unsafe {
                Some((
                    symbol::<InitConfigFn>(handle, b"FcInitLoadConfigAndFonts\0")?,
                    symbol::<PatternCreateFn>(handle, b"FcPatternCreate\0")?,
                    symbol::<PatternDestroyFn>(handle, b"FcPatternDestroy\0")?,
                    symbol::<FontSortFn>(handle, b"FcFontSort\0")?,
                    symbol::<FontSetDestroyFn>(handle, b"FcFontSetDestroy\0")?,
                    symbol::<PatternGetStringFn>(handle, b"FcPatternGetString\0")?,
                    symbol::<PatternGetIntegerFn>(handle, b"FcPatternGetInteger\0")?,
                    symbol::<PatternGetCharSetFn>(handle, b"FcPatternGetCharSet\0")?,
                    symbol::<CharSetHasCharFn>(handle, b"FcCharSetHasChar\0")?,
                ))
            })();
            let Some((
                init_config,
                pattern_create,
                pattern_destroy,
                font_sort,
                font_set_destroy,
                pattern_get_string,
                pattern_get_integer,
                pattern_get_char_set,
                char_set_has_char,
            )) = required
            else {
                unsafe { libc::dlclose(handle) };
                return None;
            };

            let config = unsafe { init_config() };
            if config.is_null() {
                unsafe { libc::dlclose(handle) };
                return None;
            }
            let config_destroy = unsafe { symbol::<ConfigDestroyFn>(handle, b"FcConfigDestroy\0") };
            let default_substitute =
                unsafe { symbol::<DefaultSubstituteFn>(handle, b"FcDefaultSubstitute\0") };

            Some(Self {
                handle,
                config,
                config_destroy,
                pattern_create,
                pattern_destroy,
                default_substitute,
                font_sort,
                font_set_destroy,
                pattern_get_string,
                pattern_get_integer,
                pattern_get_char_set,
                char_set_has_char,
            })
        }

        unsafe fn resolve(&self, required: &[u32]) -> Option<ResolvedFace> {
            if self.config.is_null() {
                return None;
            }
            let pattern = unsafe { (self.pattern_create)() };
            if pattern.is_null() {
                return None;
            }
            if let Some(substitute) = self.default_substitute {
                unsafe { substitute(pattern) };
            }
            let mut result = 0;
            let font_set =
                unsafe { (self.font_sort)(self.config, pattern, 0, ptr::null_mut(), &mut result) };
            unsafe { (self.pattern_destroy)(pattern) };
            if font_set.is_null() {
                return None;
            }

            let mut chosen = None;
            unsafe {
                let font_set_ref = &*font_set;
                if font_set_ref.nfont > 0 && !font_set_ref.fonts.is_null() {
                    for index in 0..font_set_ref.nfont as isize {
                        let candidate = *font_set_ref.fonts.offset(index);
                        if candidate.is_null() || !self.pattern_covers(candidate, required) {
                            continue;
                        }
                        let post_script_name = self.get_string(candidate, FC_POSTSCRIPT_NAME);
                        let family = self.get_string(candidate, FC_FAMILY);
                        let path = self.get_string(candidate, FC_FILE).map(Into::into);
                        let index =
                            self.get_integer(candidate, FC_INDEX).unwrap_or(0).max(0) as u32;
                        let face = ResolvedFace {
                            post_script_name,
                            family,
                            path,
                            index: Some(index),
                        };
                        if is_last_resort(&face) {
                            continue;
                        }
                        chosen = Some(face);
                        break;
                    }
                }
            }
            unsafe { (self.font_set_destroy)(font_set) };
            chosen
        }

        unsafe fn pattern_covers(&self, pattern: *mut c_void, required: &[u32]) -> bool {
            let mut charset: *mut c_void = ptr::null_mut();
            let result = unsafe {
                (self.pattern_get_char_set)(pattern, FC_CHARSET.as_ptr().cast(), 0, &mut charset)
            };
            if result != 0 || charset.is_null() {
                return false;
            }
            required
                .iter()
                .all(|&cp| unsafe { (self.char_set_has_char)(charset, cp) } != 0)
        }

        unsafe fn get_string(&self, pattern: *mut c_void, key: &[u8]) -> Option<String> {
            let mut value: *mut c_char = ptr::null_mut();
            let result =
                unsafe { (self.pattern_get_string)(pattern, key.as_ptr().cast(), 0, &mut value) };
            if result != 0 || value.is_null() {
                return None;
            }
            Some(
                unsafe { CStr::from_ptr(value) }
                    .to_string_lossy()
                    .into_owned(),
            )
        }

        unsafe fn get_integer(&self, pattern: *mut c_void, key: &[u8]) -> Option<i32> {
            let mut value: c_int = 0;
            let result =
                unsafe { (self.pattern_get_integer)(pattern, key.as_ptr().cast(), 0, &mut value) };
            (result == 0).then_some(value)
        }
    }
}

#[cfg(test)]
mod tests {
    use cosmic_text::{FontSystem, fontdb};

    use super::SystemFallback;

    fn minimal_font_system() -> FontSystem {
        let mut db = fontdb::Database::new();
        db.load_font_data(
            include_bytes!("../../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf").to_vec(),
        );
        FontSystem::new_with_locale_and_db("en-US".to_string(), db)
    }

    #[test]
    fn failed_cluster_lookup_does_not_poison_base_codepoint_cache() {
        let mut font_system = minimal_font_system();
        let base = "\u{a9b2}";
        let mut fallback = SystemFallback::default();
        let Some(base_face) = fallback.resolve(&mut font_system, base) else {
            return;
        };

        let failing_cluster = "\u{a9b2}\u{10ffff}";
        assert!(
            fallback
                .resolve(&mut font_system, failing_cluster)
                .is_none(),
            "cluster containing an unmapped noncharacter must not resolve"
        );
        assert_eq!(
            fallback.resolve(&mut font_system, base),
            Some(base_face),
            "failed multi-char lookup must not overwrite the cached base face"
        );

        let mut fresh = SystemFallback::default();
        assert!(fresh.resolve(&mut font_system, failing_cluster).is_none());
        assert_eq!(
            fresh.resolve(&mut font_system, base),
            Some(base_face),
            "failed multi-char lookup must not poison a fresh cache for the base char"
        );
    }
}
