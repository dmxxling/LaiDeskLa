//! v2.10.6: broken-shortcut repair — platform-neutral decision logic.
//!
//! The Windows side (`win32_icon_repair.rs`) reads each zone `.lnk` through
//! `IShellLinkW`, asks this module whether the recorded target is really
//! broken, searches the registry uninstall entries and the program folders and
//! lets this module score/choose the replacement. Everything here is pure so
//! the rules (env-variable expansion, `shell:`/URL/UWP non-repair, same-name
//! exe scoring, unique vs ambiguous, never delete) run under `cargo test` on
//! any host.
//!
//! Safety contract enforced by these rules:
//! - only filesystem `.exe` targets whose file is missing are candidates;
//! - a shortcut is rewired only when one candidate is clearly best;
//! - a shortcut is **never** deleted, and everything else is reported.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How deep the program-folder search walks below each root.
pub const MAX_SCAN_DEPTH: usize = 4;
/// Upper bound of directories visited per repair run (never a full disk scan).
pub const MAX_DIRS_VISITED: usize = 40_000;
/// Upper bound of candidate executables kept per shortcut.
pub const MAX_CANDIDATES_PER_LINK: usize = 16;
/// Extra score the best candidate must have over the runner-up to count as
/// "the obvious replacement"; below it the shortcut is reported, not touched.
pub const UNIQUE_SCORE_MARGIN: i32 = 15;
/// Minimum keyword length considered when matching directory/app names.
const MIN_KEYWORD_LEN: usize = 3;

/// Where a candidate executable was found (bonus order in [`score_candidate`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateSource {
    /// `InstallLocation` of an uninstall entry.
    RegistryInstallLocation,
    /// `DisplayIcon` of an uninstall entry.
    RegistryDisplayIcon,
    /// Recursive scan of the program folders.
    ProgramFilesScan,
}

impl CandidateSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RegistryInstallLocation => "registry-install-location",
            Self::RegistryDisplayIcon => "registry-display-icon",
            Self::ProgramFilesScan => "program-files-scan",
        }
    }

    fn bonus(self) -> i32 {
        match self {
            Self::RegistryInstallLocation => 25,
            Self::RegistryDisplayIcon => 18,
            Self::ProgramFilesScan => 0,
        }
    }
}

/// What the shortcut's recorded target actually is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetVerdict {
    /// The shortcut has no target string (`IShellLinkW::GetPath` empty).
    Empty,
    /// Network / namespace / store-app target that must never be "repaired"
    /// (`shell:...`, `::{CLSID}`, `ms-...:`, `http(s)://`, UWP AUMID).
    NotFilesystem { scheme: String },
    /// Filesystem target that exists (after `%VAR%` expansion).
    Present { resolved: String },
    /// Filesystem target that is gone. `exe_name` is `Some` when the target
    /// looks like an executable we may be able to relocate.
    Missing {
        resolved: String,
        exe_name: Option<String>,
    },
}

impl TargetVerdict {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing { .. })
    }

    pub fn is_repairable(&self) -> bool {
        matches!(self, Self::Missing { exe_name: Some(_), .. })
    }

    pub fn log_name(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::NotFilesystem { .. } => "not-filesystem",
            Self::Present { .. } => "present",
            Self::Missing { .. } => "missing",
        }
    }
}

/// v2.10.7: measured icon facts of one shortcut whose target exists. Filled by
/// the Windows side (`ExtractIconExW` / `SHGetFileInfoW`) so the decision
/// stays pure and unit-tested here.
///
/// v2.10.8 adds the system-image-list index comparison (`SHGFI_SYSICONINDEX`),
/// which is independent of alpha/DPI/bit depth, and the rendered-pixel
/// difference ratio as a tolerant second-level check behind it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct IconProbe {
    /// `ExtractIconExW(icon_path, icon_index)` produced an icon.
    pub icon_extractable: bool,
    /// `ExtractIconExW(target_exe, 0)` produced an icon.
    pub target_extractable: bool,
    /// `SHGetFileInfoW(lnk, SHGFI_ICON | SHGFI_LARGEICON)` produced a handle.
    pub shell_icon_handle: bool,
    /// That shell icon is (exactly or within tolerance) the Shell's generic
    /// unknown-file white-paper icon.
    pub shell_generic_white: bool,
    /// v2.10.8: `SHGetFileInfoW(lnk, SHGFI_SYSICONINDEX | SHGFI_LARGEICON)`
    /// returned this `iIcon` in the system image list.
    pub shgfi_sysindex: Option<i32>,
    /// v2.10.8: `iIcon` of the unknown-extension probe
    /// (`laideskla_icon_probe.zzzlaideskla`, `SHGFI_USEFILEATTRIBUTES`).
    pub white_sysindex: Option<i32>,
    /// v2.10.8: fraction (0.0–1.0) of pixels that differ between the rendered
    /// `.lnk` icon and the rendered generic white-paper probe.
    pub pixel_diff_ratio: f32,
    /// v2.10.17: the icon the **partition view itself** would draw (the system
    /// image-list entry at the view's icon size) renders the generic white
    /// paper, or could not be extracted at all. App's real-machine check
    /// proved the `.lnk` and its target exe are intact for Aida64 / VirtualBox /
    /// Sandboxie while the view's own extraction fails; all SHGetFileInfo probes
    /// above passed, which is why these three never appeared in the repair list.
    pub zone_view_white_or_failed: bool,
}

/// v2.10.8: per-channel tolerance (0–255) when comparing two rendered icons.
pub const ICON_PIXEL_CHANNEL_TOLERANCE: u8 = 24;
/// v2.10.8: rendered icons whose differing-pixel fraction is at or below this
/// ratio count as the same (generic white-paper) icon.
pub const GENERIC_WHITE_MAX_DIFF_RATIO: f32 = 0.02;

/// v2.10.8: combines every white-paper signal of an [`IconProbe`]:
/// 1. the exact-or-tolerant pixel verdict set by the Windows side;
/// 2. the system image list index equality (`SHGFI_SYSICONINDEX`), which is
///    independent of alpha channel, bit depth and DPI scaling;
/// 3. the rendered pixel difference ratio within tolerance.
///
/// The index signal only applies when the probe's own `white_sysindex` was
/// measured (`Some`); a broken `.lnk` resolves to the same generic index as
/// the unknown-extension probe.
pub fn probe_is_generic_white(probe: &IconProbe) -> bool {
    if probe.shell_generic_white || probe.zone_view_white_or_failed {
        return true;
    }
    if let (Some(actual), Some(white)) = (probe.shgfi_sysindex, probe.white_sysindex) {
        if actual == white {
            return true;
        }
    }
    probe.white_sysindex.is_some() && probe.pixel_diff_ratio <= GENERIC_WHITE_MAX_DIFF_RATIO
}

/// v2.10.8: fraction of pixels that differ between two equally sized BGRA
/// buffers (a pixel differs when any channel differs by more than
/// `channel_tolerance`). Returns `1.0` when sizes differ / buffers are empty,
/// so incomparable icons are never mistaken for the same white paper.
pub fn pixel_diff_ratio(a: &[u8], b: &[u8], channel_tolerance: u8) -> f32 {
    if a.len() != b.len() || a.is_empty() || a.len() % 4 != 0 {
        return 1.0;
    }
    let total = a.len() / 4;
    let mut diff = 0usize;
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let differs = pa
            .iter()
            .zip(pb.iter())
            .any(|(x, y)| x.abs_diff(*y) > channel_tolerance);
        if differs {
            diff += 1;
        }
    }
    diff as f32 / total as f32
}

/// v2.10.14: stable label of the focus diagnostic keywords (real-machine work
/// order: Aida64 / VirtualBox / Sandboxie / App).
/// v2.10.15: `airpods` added — the one icon reported as faded while selected;
/// its `.lnk` source (target / IconLocation / sysindex / icon size) is logged
/// in full so the cause can be read off the real-machine log.
pub const FOCUS_MATCH_LABEL: &str = "aida64|virtualbox|sandboxie|App|airpods";

/// v2.10.8: `.lnk` names that get an unconditional focus diagnostic line
/// (file name or full path contains the keyword, case-insensitive).
/// v2.10.14: `App` added beside aida64/virtualbox/sandboxie.
pub fn is_focus_icon_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("aida64")
        || lower.contains("virtualbox")
        || lower.contains("sandboxie")
        || lower.contains("App")
        || lower.contains("airpods")
}

/// v2.10.14: a store / AppX / UWP shortcut whose target is not a plain
/// filesystem executable (`Empty` target or `NotFilesystem` scheme such as
/// `uwp` AUMID / `shell:AppsFolder` / `::{CLSID}`). These must never be
/// rewritten by the icon reset; they are logged in full for focus links.
pub fn is_store_or_appx_shortcut(verdict: &TargetVerdict) -> bool {
    match verdict {
        TargetVerdict::Empty => true,
        TargetVerdict::NotFilesystem { scheme } => matches!(
            scheme.as_str(),
            "uwp" | "shell" | "clsid" | "ms-windows-store"
        ),
        _ => false,
    }
}

/// v2.10.7: verdict for a shortcut with an existing target: is its recorded
/// icon usable, or does the Shell show a white paper?
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconVerdict {
    /// Icon is fine (or the target is not an executable that can carry one).
    Ok,
    /// Explicit `IconLocation` file does not exist after `%VAR%` expansion.
    IconPathMissing { resolved_path: String },
    /// Explicit `IconLocation` file exists but yields no icon at the index.
    IconUnreadable { resolved_path: String, index: i32 },
    /// No explicit `IconLocation`: the target exe's icon (index 0) cannot be
    /// extracted or the Shell draws the generic white-paper icon.
    TargetIconUnavailable {
        resolved_target: String,
        reason: &'static str,
    },
    /// The recorded icon extracts but the Shell still draws the generic
    /// white-paper icon (icon cache / shell association corruption).
    GenericWhiteIcon { resolved_path: String },
}

impl IconVerdict {
    pub fn is_broken(&self) -> bool {
        !matches!(self, Self::Ok)
    }

    pub fn log_name(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::IconPathMissing { .. } => "icon-path-missing",
            Self::IconUnreadable { .. } => "icon-unreadable",
            Self::TargetIconUnavailable { .. } => "target-icon-unavailable",
            Self::GenericWhiteIcon { .. } => "generic-white-icon",
        }
    }

    /// v2.10.9: stable short reason tag for logs (e.g. `icon-not-extractable`,
    /// `generic-white`, `extract-failed`, `shell-no-icon`).
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::IconPathMissing { .. } => "path-missing",
            Self::IconUnreadable { .. } => "icon-unreadable",
            Self::TargetIconUnavailable { reason, .. } => reason,
            Self::GenericWhiteIcon { .. } => "generic-white",
        }
    }
}

/// v2.10.7: decides whether a shortcut whose **target exists** has a usable
/// icon.
///
/// 1. Explicit `IconLocation` (`icon_path_raw` non-empty after trimming):
///    - file missing after `%VAR%` expansion → [`IconVerdict::IconPathMissing`];
///    - file exists but `ExtractIconExW(path, index)` yields nothing at
///      `icon_index` → [`IconVerdict::IconUnreadable`];
///    - icon extracts but the Shell still shows the white-paper generic icon →
///      [`IconVerdict::GenericWhiteIcon`].
/// 2. No explicit `IconLocation`: Windows uses the target's icon at index 0.
///    `target_extractable == false`, a missing shell icon handle, the
///    generic white-paper icon, or `icon_extractable == false` while the
///    target itself extracts (v2.10.9) → [`IconVerdict::TargetIconUnavailable`].
///
/// v2.10.9: the real-machine log line `icon_raw="" icon_index=0
/// icon_extractable=0 target_extractable=1 ... icon_verdict=ok` proves that
/// the empty-`IconLocation` branch let a shortcut through whose icon could
/// not be extracted while the target `.exe` could: `icon_extractable == 0 &&
/// target_extractable == 1` is now broken regardless of whether `icon_raw` is
/// empty. The repair resets `IconLocation` to the target executable (index 0)
/// and forces the Shell to redraw it.
///
/// The caller only invokes this for filesystem targets ending in `.exe` (the
/// only ones whose icon can be reset with `SetIconLocation(target, 0)`).
/// `file_exists` is injected so tests can model the filesystem; the Windows
/// caller passes `Path::new(p).exists()`.
pub fn classify_icon(
    icon_path_raw: &str,
    icon_index: i32,
    target_raw: &str,
    vars: &BTreeMap<String, String>,
    file_exists: &dyn Fn(&str) -> bool,
    probe: IconProbe,
) -> IconVerdict {
    let explicit = icon_path_raw.trim().trim_matches('"');
    if !explicit.is_empty() {
        let (expanded, _) = expand_env_vars(explicit, vars);
        let resolved = expanded.trim().trim_matches('"').to_owned();
        if !file_exists(&resolved) && !probe.icon_extractable {
            // A bare system DLL name (`shell32.dll`) resolves through the
            // Shell search path even though `Path::new` does not find it; a
            // successful extraction keeps that shortcut valid.
            return IconVerdict::IconPathMissing {
                resolved_path: resolved,
            };
        }
        if !probe.icon_extractable {
            return IconVerdict::IconUnreadable {
                resolved_path: resolved,
                index: icon_index,
            };
        }
        if probe_is_generic_white(&probe) {
            return IconVerdict::GenericWhiteIcon {
                resolved_path: resolved,
            };
        }
        return IconVerdict::Ok;
    }
    let (expanded_target, _) = expand_env_vars(target_raw.trim().trim_matches('"'), vars);
    let resolved_target = expanded_target.trim().trim_matches('"').to_owned();
    if !probe.target_extractable {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "extract-failed",
        };
    }
    if !probe.shell_icon_handle {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "shell-no-icon",
        };
    }
    if probe.zone_view_white_or_failed && !probe.shell_generic_white {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "zone-white",
        };
    }
    if probe_is_generic_white(&probe) {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "generic-white",
        };
    }
    if probe.zone_view_white_or_failed {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "zone-white",
        };
    }
    // v2.10.9: no extractable icon while the target exe itself extracts →
    // broken (Aida64 / VirtualBox / Sandboxie were classified `ok` here in
    // v2.10.8). Never falls through to Ok.
    if !probe.icon_extractable {
        return IconVerdict::TargetIconUnavailable {
            resolved_target,
            reason: "icon-not-extractable",
        };
    }
    IconVerdict::Ok
}

/// Human-readable summary line for one shortcut whose icon was reset to the
/// target executable (index 0).
pub fn icon_reset_line(link: &str, old_icon: &str, old_index: i32, target: &str) -> String {
    let old = old_icon.trim();
    let old_label = if old.is_empty() {
        "默认图标".to_owned()
    } else {
        format!("{old} ,{old_index}")
    };
    format!(
        "已重置白纸图标：{}：{} → {} (索引 0)",
        leaf(link),
        old_label,
        target
    )
}

/// One scored replacement executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoredCandidate {
    pub path: String,
    pub source: CandidateSource,
    pub score: i32,
}

/// Result of choosing among the candidates of one shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairChoice {
    /// One candidate is clearly the best: rewire the shortcut to it.
    Unique { path: String, score: i32 },
    /// Several plausible candidates: list them, change nothing.
    Ambiguous {
        best: String,
        best_score: i32,
        runner_up: Option<String>,
        candidates: Vec<String>,
    },
    /// Nothing found: list the shortcut's old target, change nothing.
    NotFound,
}

impl RepairChoice {
    pub fn log_name(&self) -> &'static str {
        match self {
            Self::Unique { .. } => "unique",
            Self::Ambiguous { .. } => "ambiguous",
            Self::NotFound => "not-found",
        }
    }
}

/// True for `shell:...` / `::{CLSID}` / `ms-*:` / `http(s):` / UWP AUMID
/// targets that have no single file on disk and must not be reported as broken.
pub fn non_filesystem_scheme(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    // Shell namespace: `shell:AppsFolder\...`, `shell:::{CLSID}`.
    if lower.starts_with("shell:") {
        return Some("shell".to_owned());
    }
    // GUID namespace paths.
    if value.starts_with("::{") {
        return Some("clsid".to_owned());
    }
    // UWP application user model id (`PackageFamilyName!AppId`).
    if value.contains('!') && !value.contains('\\') && !value.contains('/') {
        return Some("uwp".to_owned());
    }
    // Any `scheme:` that is not a drive letter (`C:`), e.g. `ms-settings:`,
    // `http:`, `https:`, `ftp:`, `mailto:`, `file:` handled separately.
    if let Some(index) = value.find(':') {
        let prefix = &value[..index];
        let drive = prefix.len() == 1
            && prefix
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic());
        if !drive && !prefix.is_empty() && prefix.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '+' || ch == '-' || ch == '.') {
            return Some(prefix.to_ascii_lowercase());
        }
    }
    None
}

/// Expands `%VAR%` references with the provided environment map.
/// Returns the expanded string plus the number of references that could not be
/// resolved (kept verbatim in that case — such a target is judged missing).
pub fn expand_env_vars(raw: &str, vars: &BTreeMap<String, String>) -> (String, u32) {
    let mut out = String::with_capacity(raw.len());
    let mut unresolved = 0u32;
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return (out, unresolved);
        };
        let name = &after[..end];
        if name.is_empty() {
            out.push('%');
            rest = &after[1..];
            continue;
        }
        match lookup_env(name, vars) {
            Some(value) => out.push_str(&value),
            None => {
                unresolved = unresolved.saturating_add(1);
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    (out, unresolved)
}

fn lookup_env(name: &str, vars: &BTreeMap<String, String>) -> Option<String> {
    if let Some(value) = vars.get(name) {
        return Some(value.clone());
    }
    vars.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// File name (with extension) of `path`, when it ends in `.exe`.
pub fn exe_file_name(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let component = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    if component.is_empty() || component.contains('%') {
        return None;
    }
    if component.to_ascii_lowercase().ends_with(".exe") {
        Some(component.to_owned())
    } else {
        None
    }
}

/// Decides what a shortcut target is. `exists` is injected so tests can model
/// the filesystem; the Windows caller passes `Path::new(p).exists()`.
pub fn classify_target(
    raw: &str,
    vars: &BTreeMap<String, String>,
    exists: &dyn Fn(&str) -> bool,
) -> TargetVerdict {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return TargetVerdict::Empty;
    }
    if let Some(scheme) = non_filesystem_scheme(trimmed) {
        return TargetVerdict::NotFilesystem { scheme };
    }
    let (resolved, _unresolved) = expand_env_vars(trimmed, vars);
    let resolved = resolved.trim().trim_matches('"').to_owned();
    // A target that expands to an existing file is fine; so is a literal path
    // that merely contains a `%` which could not be expanded.
    if exists(&resolved) || (resolved != trimmed.trim_matches('"') && exists(trimmed)) {
        return TargetVerdict::Present { resolved };
    }
    TargetVerdict::Missing {
        exe_name: exe_file_name(&resolved),
        resolved,
    }
}

/// Lower-cased alphanumeric keywords of a path component, e.g.
/// `Aida64 Business` → `["aida64", "business"]`.
pub fn keywords(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        } else if !current.is_empty() {
            if current.chars().count() >= MIN_KEYWORD_LEN {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if current.chars().count() >= MIN_KEYWORD_LEN {
        out.push(current);
    }
    out
}

/// A normalized path used for case-insensitive comparisons in scores/logs.
pub fn normalize_path(path: &str) -> String {
    let mut value = path.trim().trim_matches('"').replace('/', "\\");
    while value.len() > 3 && value.ends_with('\\') {
        value.pop();
    }
    value.to_ascii_lowercase()
}

/// The executable's stem without extension (`aida64.exe` → `aida64`).
pub fn exe_stem(path: &str) -> Option<String> {
    let name = exe_file_name(path)?;
    Some(name[..name.len() - 4].to_ascii_lowercase())
}

/// Parent directory name of a path, e.g. `D:\Program Files\Aida64\aida64.exe`
/// → `Aida64`.
pub fn parent_component(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_matches('"');
    let mut parts = trimmed.rsplit(['\\', '/']);
    let _file = parts.next()?;
    let parent = parts.next()?;
    if parent.is_empty() {
        None
    } else {
        Some(parent.to_owned())
    }
}

/// Directory depth below a drive root, used as a mild penalty/`same folder`
/// hint (`C:\Program Files\FinalWire\Aida64 Business\aida64.exe` → 4).
pub fn path_depth(path: &str) -> usize {
    path.trim()
        .trim_matches('"')
        .split(['\\', '/'])
        .filter(|part| !part.is_empty() && !part.ends_with(':'))
        .count()
}

fn drive_of(path: &str) -> Option<char> {
    let trimmed = path.trim().trim_matches('"');
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if first.is_ascii_alphabetic() && chars.next() == Some(':') {
        Some(first.to_ascii_lowercase())
    } else {
        None
    }
}

/// True when one of `keywords` appears as a whole word inside a directory
/// component of `candidate` (`FinalWire\Aida64 Business` contains `aida64`).
pub fn component_keyword_hit(candidate: &str, wanted: &[String]) -> bool {
    if wanted.is_empty() {
        return false;
    }
    let trimmed = candidate.trim().trim_matches('"');
    let components: Vec<&str> = trimmed.split(['\\', '/']).collect();
    // Skip the file name itself; only directory names describe the app.
    for component in components.iter().take(components.len().saturating_sub(1)) {
        let words = keywords(component);
        if words.iter().any(|word| wanted.contains(word)) {
            return true;
        }
    }
    false
}

/// Scores `candidate` as a replacement for `original`.
///
/// Returns `None` when the candidate cannot be the same program (a different
/// executable file name). Otherwise the score is built from evidence the user
/// can check in the log: same exe name (base), the app keyword appearing in the
/// candidate path, a directory named after the app, where the hit came from and
/// how deep/how far it sits.
pub fn score_candidate(
    original: &str,
    candidate: &str,
    source: CandidateSource,
) -> Option<i32> {
    let original_exe = exe_file_name(original)?;
    let candidate_exe = exe_file_name(candidate)?;
    if !original_exe.eq_ignore_ascii_case(&candidate_exe) {
        return None;
    }
    let normalized_candidate = normalize_path(candidate);
    let mut score = 100 + source.bonus();
    if let Some(stem) = exe_stem(original) {
        if !stem.is_empty() && normalized_candidate.contains(&stem) {
            score += 40;
        }
    }
    let mut app_keywords: Vec<String> = Vec::new();
    if let Some(stem) = exe_stem(original) {
        app_keywords.push(stem);
    }
    if let Some(parent) = parent_component(original) {
        app_keywords.extend(keywords(&parent));
    }
    if component_keyword_hit(candidate, &app_keywords) {
        score += 20;
    }
    if let Some(original_drive) = drive_of(original) {
        if drive_of(candidate) == Some(original_drive) {
            score += 5;
        }
    }
    // Deeper hits are less likely to be the app's main executable.
    let depth = path_depth(candidate);
    score -= (depth.min(10) as i32) * 2;
    Some(score)
}

/// De-duplicates (case-insensitively) and ranks candidates best first.
pub fn rank_candidates(
    original: &str,
    hits: &[(String, CandidateSource)],
) -> Vec<ScoredCandidate> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut scored: Vec<ScoredCandidate> = Vec::new();
    for (path, source) in hits {
        let key = normalize_path(path);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        if let Some(score) = score_candidate(original, path, *source) {
            scored.push(ScoredCandidate {
                path: path.clone(),
                source: *source,
                score,
            });
        }
    }
    scored.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.path.cmp(&right.path))
    });
    scored.truncate(MAX_CANDIDATES_PER_LINK);
    scored
}

/// Chooses the repair action from ranked candidates. A single best candidate
/// (or one ahead of the runner-up by [`UNIQUE_SCORE_MARGIN`]) is unique;
/// anything else is reported as ambiguous. Never returns a "delete" action.
pub fn choose_repair(ranked: &[ScoredCandidate]) -> RepairChoice {
    let Some(best) = ranked.first() else {
        return RepairChoice::NotFound;
    };
    let runner_up = ranked.get(1);
    let clearly_best = match runner_up {
        None => true,
        Some(second) => best.score - second.score >= UNIQUE_SCORE_MARGIN,
    };
    if clearly_best {
        RepairChoice::Unique {
            path: best.path.clone(),
            score: best.score,
        }
    } else {
        RepairChoice::Ambiguous {
            best: best.path.clone(),
            best_score: best.score,
            runner_up: runner_up.map(|item| item.path.clone()),
            candidates: ranked.iter().take(6).map(|item| item.path.clone()).collect(),
        }
    }
}

/// Program-folder roots to scan: the two `Program Files` trees, the per-user
/// programs folder and, when present, a second drive's `Program Files`.
/// Missing roots are filtered by the caller (existence is a filesystem fact).
pub fn program_search_roots(vars: &BTreeMap<String, String>) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    for name in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(value) = lookup_env(name, vars) {
            if !value.trim().is_empty() {
                roots.push(value);
            }
        }
    }
    if let Some(local) = lookup_env("LOCALAPPDATA", vars) {
        if !local.trim().is_empty() {
            roots.push(format!(r"{}\Programs", local.trim_end_matches('\\')));
        }
    }
    for drive in ['C', 'D', 'E'] {
        roots.push(format!(r"{drive}:\Program Files"));
        roots.push(format!(r"{drive}:\Program Files (x86)"));
    }
    let mut seen = BTreeSet::new();
    roots.retain(|root| seen.insert(normalize_path(root)));
    roots
}

/// True when an uninstall entry (`DisplayName` / `InstallLocation`) refers to
/// the same app as the broken shortcut, judged by shared keywords of the exe
/// stem, its parent folder and its file name.
pub fn registry_hint_matches(hint: &str, original: &str) -> bool {
    let mut original_keywords: BTreeSet<String> = BTreeSet::new();
    if let Some(stem) = exe_stem(original) {
        original_keywords.insert(stem);
    }
    if let Some(parent) = parent_component(original) {
        original_keywords.extend(keywords(&parent));
    }
    original_keywords.extend(keywords(exe_file_name(original).as_deref().unwrap_or("")));
    if original_keywords.is_empty() {
        return false;
    }
    keywords(hint)
        .into_iter()
        .any(|keyword| original_keywords.contains(&keyword))
}

/// Strips a `,index` suffix and surrounding quotes from a `DisplayIcon` value.
pub fn clean_display_icon(value: &str) -> String {
    let mut text = value.trim().trim_matches('"').to_owned();
    if let Some(index) = text.rfind(',') {
        let suffix = &text[index + 1..];
        if !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_digit() || ch == '-') {
            text.truncate(index);
        }
    }
    text.trim_matches('"').to_owned()
}

/// Human-readable summary line for one repaired shortcut.
pub fn repair_line(link: &str, old_target: &str, new_target: &str) -> String {
    format!(
        "已修复：{}：{} → {}",
        leaf(link),
        old_target,
        new_target
    )
}

/// Human-readable summary line for one shortcut that was left untouched.
pub fn unresolved_line(link: &str, old_target: &str, reason: &str) -> String {
    format!("未处理：{}：{}（{}）", leaf(link), old_target, reason)
}

fn leaf(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_owned()
}

/// True for an existing file whose extension is `.lnk`.
pub fn is_shortcut_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
}

/// v2.10.13: which desktop a `.lnk` lives in. The Public Desktop
/// (`%PUBLIC%\Desktop`) and the per-user Desktop (`%USERPROFILE%\Desktop`)
/// are different folders with different ACLs / icon-cache namespaces, so the
/// reset probe records which kind failed to write instead of letting a
/// read-only Public Desktop shortcut fail silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDesktopClass {
    PublicDesktop,
    UserDesktop,
    ZoneFolderOrOther,
}

impl LinkDesktopClass {
    pub fn log_name(self) -> &'static str {
        match self {
            Self::PublicDesktop => "public-desktop",
            Self::UserDesktop => "user-desktop",
            Self::ZoneFolderOrOther => "zone-folder-or-other",
        }
    }
}

/// v2.10.13: classifies a shortcut path against `%PUBLIC%` / `%USERPROFILE%`.
/// Slash style and letter case are normalised (Windows paths are
/// case-insensitive); a path is only `PublicDesktop` / `UserDesktop` when it
/// sits **inside** that `Desktop` folder (or is the folder itself).
pub fn classify_link_desktop(path: &str, userprofile: &str, public: &str) -> LinkDesktopClass {
    let normalize = |value: &str| -> String {
        value
            .trim()
            .trim_matches('"')
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let target = normalize(path);
    let inside = |folder: &str| -> bool {
        let desktop = normalize(folder);
        if desktop.is_empty() {
            return false;
        }
        target == desktop || target.starts_with(&format!("{desktop}\\"))
    };
    if !public.trim().is_empty() && inside(&format!("{public}\\Desktop")) {
        return LinkDesktopClass::PublicDesktop;
    }
    if !userprofile.trim().is_empty() && inside(&format!("{userprofile}\\Desktop")) {
        return LinkDesktopClass::UserDesktop;
    }
    LinkDesktopClass::ZoneFolderOrOther
}

/// v2.10.13: verifies the read-back of a reset `.lnk`: `IPersistFile::Save` can
/// return success while the stored IconLocation did not change (ACL-protected
/// Public Desktop, redirected folder, cache). Only a matching target path
/// (quotes/whitespace trimmed, case-insensitive) at icon index 0 counts.
pub fn icon_reset_readback_matches(
    after_icon_path: &str,
    after_icon_index: i32,
    target: &str,
) -> bool {
    after_icon_index == 0
        && after_icon_path
            .trim()
            .trim_matches('"')
            .eq_ignore_ascii_case(target.trim().trim_matches('"'))
}

/// v2.10.16: normalizes an expanded executable path for
/// `IShellLinkW::SetIconLocation(path, 0)`: trims whitespace and quotes,
/// converts `/` to `\`, strips the `\\?\` long-path prefix and collapses
/// duplicate separators (keeping a leading UNC `\\`). Some Windows 10/11
/// shortcuts refuse to repaint unless the icon path is the full absolute
/// executable path at index 0.
pub fn normalize_absolute_icon_target(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let unified = trimmed.replace('/', "\\");
    let body = unified.strip_prefix("\\\\?\\").unwrap_or(&unified);
    let unc = body.starts_with("\\\\");
    let mut out = String::with_capacity(body.len());
    if unc {
        out.push_str("\\\\");
    }
    let mut previous_sep = unc;
    for ch in body.chars() {
        if ch == '\\' {
            if !previous_sep {
                out.push(ch);
            }
            previous_sep = true;
        } else {
            out.push(ch);
            previous_sep = false;
        }
    }
    out
}

/// v2.10.16: FNV-1a 64-bit hash used to give each exported icon file a stable,
/// collision-resistant name (pure, deterministic across runs).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// v2.10.16: deterministic `.ico` file name for the icon exported from
/// `target_exe` (the executable's stem sanitized to `[A-Za-z0-9_-]` + 12 hex
/// characters of the FNV-1a hash of the lowercased normalized path + `.ico`).
pub fn icon_export_file_name(target_exe: &str) -> String {
    let normalized = normalize_absolute_icon_target(target_exe);
    let lower = normalized.to_ascii_lowercase();
    let stem = exe_file_name(&normalized)
        .and_then(|name| name.rsplit_once('.').map(|(stem, _)| stem.to_owned()))
        .unwrap_or_else(|| "app".to_owned());
    let mut safe = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            safe.push(ch.to_ascii_lowercase());
        } else if !safe.ends_with('_') {
            safe.push('_');
        }
        if safe.len() >= 32 {
            break;
        }
    }
    let safe = safe.trim_matches('_');
    let safe = if safe.is_empty() { "app" } else { safe };
    let hash = fnv1a64(lower.as_bytes());
    format!("{safe}-{:012x}.ico", hash & 0x0000_ffff_ffff_ffff)
}

/// v2.10.16: builds a real single-image `.ico` file (32bpp BGRA bitmap +
/// 1bpp AND mask, bottom-up DIB rows) from top-down BGRA pixels `width ×
/// height` (e.g. the pixels of `ExtractIconExW(target_exe, 0)`'s large icon).
/// If every input alpha is 0 (a legacy icon without an alpha channel) all
/// pixels become opaque. Returns `None` for invalid dimensions/buffer length.
/// This is the hard-rescue icon source: pointing `SetIconLocation` at a real
/// `.ico` file bypasses whatever makes the Shell keep serving the white paper
/// for the executable's own icon.
pub fn build_ico_from_bgra(
    width: usize,
    height: usize,
    top_down_bgra: &[u8],
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > 256 || height > 256 {
        return None;
    }
    if top_down_bgra.len() != width * height * 4 {
        return None;
    }
    let any_alpha = top_down_bgra.iter().skip(3).step_by(4).any(|a| *a != 0);
    let xor_size = width * height * 4;
    let and_stride = (width + 31) / 32 * 4;
    let and_size = and_stride * height;
    let dib_size = 40 + xor_size + and_size;
    let mut out = Vec::with_capacity(6 + 16 + dib_size);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = icon
    out.extend_from_slice(&1u16.to_le_bytes()); // count
    // ICONDIRENTRY (16 bytes)
    out.push(if width >= 256 { 0 } else { width as u8 });
    out.push(if height >= 256 { 0 } else { height as u8 });
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bit count
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&(6u32 + 16u32).to_le_bytes()); // image offset
    // BITMAPINFOHEADER (40 bytes): biHeight = 2 × height (XOR + AND).
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&((height as i32) * 2).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution / colours
    // XOR bitmap: bottom-up rows of BGRA pixels.
    for y in (0..height).rev() {
        let row = &top_down_bgra[y * width * 4..(y + 1) * width * 4];
        for px in row.chunks_exact(4) {
            out.push(px[0]);
            out.push(px[1]);
            out.push(px[2]);
            out.push(if any_alpha { px[3] } else { 0xff });
        }
    }
    // AND mask: 1bpp, all zero (alpha channel carries transparency; opaque
    // for alpha-less icons as well).
    out.extend(std::iter::repeat(0u8).take(and_size));
    Some(out)
}

/// v2.10.16: minimal structural check of an ICO byte buffer (header + entry +
/// DIB header), used by the unit test and the runtime export verification.
pub fn ico_bytes_are_valid(ico: &[u8]) -> bool {
    if ico.len() < 6 + 16 + 40 {
        return false;
    }
    let u16_at = |offset: usize| u16::from_le_bytes([ico[offset], ico[offset + 1]]);
    let u32_at = |offset: usize| {
        u32::from_le_bytes([
            ico[offset],
            ico[offset + 1],
            ico[offset + 2],
            ico[offset + 3],
        ])
    };
    if u16_at(0) != 0 || u16_at(2) != 1 || u16_at(4) < 1 {
        return false;
    }
    let bytes_in_res = u32_at(6 + 8) as usize;
    let image_offset = u32_at(6 + 12) as usize;
    if image_offset + bytes_in_res != ico.len() || bytes_in_res < 40 {
        return false;
    }
    let dib_size = u32_at(image_offset) as usize;
    dib_size == 40
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn expands_environment_variables_case_insensitively() {
        let env = vars(&[("ProgramFiles", r"C:\Program Files")]);
        let (expanded, unresolved) =
            expand_env_vars(r"%PROGRAMFILES%\FinalWire\Aida64 Business\aida64.exe", &env);
        assert_eq!(
            expanded,
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe"
        );
        assert_eq!(unresolved, 0);
        let (kept, unresolved) = expand_env_vars(r"%NOPE%\x.exe", &env);
        assert_eq!(kept, r"%NOPE%\x.exe");
        assert_eq!(unresolved, 1);
    }

    #[test]
    fn environment_targets_count_as_present_when_expansion_exists() {
        let env = vars(&[("APPDATA", r"C:\Users\dm\AppData\Roaming")]);
        let exists = |path: &str| path == r"C:\Users\dm\AppData\Roaming\Tools\tool.exe";
        let verdict = classify_target(r"%APPDATA%\Tools\tool.exe", &env, &exists);
        assert_eq!(
            verdict,
            TargetVerdict::Present {
                resolved: r"C:\Users\dm\AppData\Roaming\Tools\tool.exe".to_owned()
            }
        );
    }

    #[test]
    fn literal_percent_paths_that_exist_are_present() {
        let env = vars(&[]);
        let exists = |path: &str| path == r"C:\100%\app.exe";
        let verdict = classify_target(r"C:\100%\app.exe", &env, &exists);
        assert!(matches!(verdict, TargetVerdict::Present { .. }), "{verdict:?}");
    }

    #[test]
    fn shell_url_and_uwp_targets_are_never_reported_broken() {
        let env = vars(&[]);
        let exists = |_: &str| false;
        for raw in [
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "ms-settings:display",
            "https://example.com/download",
            "mailto:someone@example.com",
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        ] {
            let verdict = classify_target(raw, &env, &exists);
            assert!(
                matches!(verdict, TargetVerdict::NotFilesystem { .. }),
                "{raw} -> {verdict:?}"
            );
            assert!(!verdict.is_repairable());
        }
        // A plain drive path is still a file target.
        let verdict = classify_target(r"C:\Apps\Tool.exe", &env, &exists);
        assert!(verdict.is_missing());
        assert_eq!(verdict.log_name(), "missing");
    }

    #[test]
    fn missing_target_without_exe_extension_is_not_a_repair_candidate() {
        let env = vars(&[]);
        let exists = |_: &str| false;
        let verdict = classify_target(r"D:\Docs\notes.docx", &env, &exists);
        assert!(verdict.is_missing());
        assert!(!verdict.is_repairable(), "non-exe targets stay untouched");
        let verdict = classify_target(r"D:\Program Files\Aida64\aida64.exe", &env, &exists);
        assert!(verdict.is_repairable());
    }

    #[test]
    fn aida64_case_scores_the_real_install_higher() {
        let original = r"D:\Program Files\Aida64\aida64.exe";
        let hits = vec![
            (
                r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe".to_owned(),
                CandidateSource::ProgramFilesScan,
            ),
            (
                r"C:\Program Files\Other\aida64.exe".to_owned(),
                CandidateSource::ProgramFilesScan,
            ),
            (
                r"C:\Program Files\Different\aida64.exe".to_owned(),
                CandidateSource::ProgramFilesScan,
            ),
            (
                r"C:\Program Files\NotIt\other.exe".to_owned(),
                CandidateSource::ProgramFilesScan,
            ),
        ];
        let ranked = rank_candidates(original, &hits);
        assert_eq!(ranked.len(), 3, "different exe names are rejected");
        assert_eq!(
            ranked[0].path,
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe"
        );
        assert!(ranked[0].score > ranked[1].score);
        let other = score_candidate(
            original,
            r"C:\Program Files\Nothing\aida64.exe",
            CandidateSource::ProgramFilesScan,
        )
        .unwrap();
        assert!(ranked[0].score > other);
        assert_eq!(
            score_candidate(original, r"C:\Program Files\x\aida32.exe", CandidateSource::ProgramFilesScan),
            None
        );
    }

    #[test]
    fn unique_vs_ambiguous_choice_never_implies_deletion() {
        let unique = rank_candidates(
            r"D:\Program Files\Aida64\aida64.exe",
            &[(
                r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe".to_owned(),
                CandidateSource::RegistryInstallLocation,
            )],
        );
        match choose_repair(&unique) {
            RepairChoice::Unique { path, .. } => {
                assert_eq!(path, r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe")
            }
            other => panic!("expected unique, got {other:?}"),
        }
        // Two equally plausible twins in unrelated folders: reported, not changed.
        let twins = rank_candidates(
            r"D:\Program Files\Aida64\aida64.exe",
            &[
                (
                    r"C:\Program Files\Left\aida64.exe".to_owned(),
                    CandidateSource::ProgramFilesScan,
                ),
                (
                    r"C:\Program Files\Right\aida64.exe".to_owned(),
                    CandidateSource::ProgramFilesScan,
                ),
            ],
        );
        match choose_repair(&twins) {
            RepairChoice::Ambiguous { best, runner_up, .. } => {
                assert_ne!(Some(best), runner_up);
            }
            other => panic!("expected ambiguous, got {other:?}"),
        }
        assert_eq!(choose_repair(&[]).log_name(), "not-found");
        // The margin rule: a clearly better registry hit wins over a scan hit.
        let mixed = rank_candidates(
            r"D:\Program Files\Aida64\aida64.exe",
            &[
                (
                    r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe".to_owned(),
                    CandidateSource::RegistryInstallLocation,
                ),
                (
                    r"C:\Program Files\Other\aida64.exe".to_owned(),
                    CandidateSource::ProgramFilesScan,
                ),
            ],
        );
        assert!(matches!(choose_repair(&mixed), RepairChoice::Unique { .. }));
    }

    #[test]
    fn duplicate_candidates_collapse_case_insensitively() {
        let ranked = rank_candidates(
            r"D:\Program Files\Aida64\aida64.exe",
            &[
                (
                    r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe".to_owned(),
                    CandidateSource::RegistryInstallLocation,
                ),
                (
                    r"c:\program files\finalwire\aida64 business\AIDA64.EXE".to_owned(),
                    CandidateSource::ProgramFilesScan,
                ),
            ],
        );
        assert_eq!(ranked.len(), 1);
    }

    #[test]
    fn program_roots_cover_both_program_files_trees_and_user_programs() {
        let env = vars(&[
            ("ProgramFiles", r"C:\Program Files"),
            ("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            ("LOCALAPPDATA", r"C:\Users\dm\AppData\Local"),
        ]);
        let roots = program_search_roots(&env);
        assert!(roots.iter().any(|r| r == r"C:\Program Files"));
        assert!(roots.iter().any(|r| r == r"C:\Program Files (x86)"));
        assert!(roots.iter().any(|r| r == r"C:\Users\dm\AppData\Local\Programs"));
        assert!(roots.iter().any(|r| r.eq_ignore_ascii_case(r"D:\Program Files")));
        let unique: BTreeSet<String> = roots.iter().map(|r| normalize_path(r)).collect();
        assert_eq!(unique.len(), roots.len());
        assert!(program_search_roots(&vars(&[])).len() >= 6);
    }

    #[test]
    fn registry_hint_matching_uses_app_keywords() {
        let original = r"D:\Program Files\Aida64\aida64.exe";
        assert!(registry_hint_matches("AIDA64 Business", original));
        assert!(registry_hint_matches(r"C:\Program Files\FinalWire\Aida64 Business", original));
        assert!(!registry_hint_matches("Microsoft Visual C++ 2015 Redistributable", original));
        assert_eq!(
            clean_display_icon(r#""C:\Program Files\FinalWire\Aida64 Business\aida64.exe",0"#),
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe"
        );
        assert_eq!(
            clean_display_icon(r"C:\Apps\tool.exe,-101"),
            r"C:\Apps\tool.exe"
        );
    }

    #[test]
    fn keyword_and_path_helpers_are_case_and_separator_insensitive() {
        assert_eq!(
            keywords("Aida64_Business-x64"),
            vec!["aida64".to_owned(), "business".to_owned(), "x64".to_owned()]
        );
        assert_eq!(exe_file_name(r"C:\Apps\Tool.EXE"), Some("Tool.EXE".to_owned()));
        assert_eq!(exe_file_name(r"C:\Apps\Tool.dll"), None);
        assert_eq!(exe_stem(r"C:\Apps\Tool.EXE").as_deref(), Some("tool"));
        assert_eq!(
            parent_component(r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe").as_deref(),
            Some("Aida64 Business")
        );
        assert_eq!(path_depth(r"C:\Program Files\Aida64\aida64.exe"), 3);
        assert_eq!(normalize_path(r"C:/Apps/Tool/"), r"c:\apps\tool");
        assert!(is_shortcut_path(Path::new(r"C:\x\Tool.LNK")));
        assert!(!is_shortcut_path(Path::new(r"C:\x\Tool.exe")));
    }

    #[test]
    fn summary_lines_name_the_shortcut_and_targets() {
        let fixed = repair_line(
            r"C:\Users\dm\OneDrive\文档\桌面\2.1.工具\Aida64.lnk",
            r"D:\Program Files\Aida64\aida64.exe",
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe",
        );
        assert!(fixed.starts_with("已修复：Aida64.lnk："));
        assert!(fixed.contains("FinalWire"));
        let pending = unresolved_line(
            r"C:\Users\dm\OneDrive\文档\桌面\2.1.工具\Old.lnk",
            r"D:\Gone\old.exe",
            "未找到同名程序",
        );
        assert!(pending.contains("Old.lnk"));
        assert!(pending.contains(r"D:\Gone\old.exe"));
        let icon = icon_reset_line(
            r"C:\Users\dm\OneDrive\文档\桌面\2.1.工具\Aida64.lnk",
            r"D:\Program Files\Aida64\aida64.exe",
            3,
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe",
        );
        assert!(icon.starts_with("已重置白纸图标：Aida64.lnk："));
        assert!(icon.contains("D:\\Program Files\\Aida64\\aida64.exe ,3"));
        assert!(icon.ends_with(r"→ C:\Program Files\FinalWire\Aida64 Business\aida64.exe (索引 0)"));
        let default_icon = icon_reset_line(r"X:\zone\Tool.lnk", "", 0, r"C:\Apps\tool.exe");
        assert!(default_icon.contains("默认图标 → C:\\Apps\\tool.exe (索引 0)"));
    }

    #[test]
    fn icon_path_pointing_at_a_missing_file_is_a_broken_icon_location() {
        let env = vars(&[("ProgramFiles", r"C:\Program Files")]);
        // Target exists, explicit IconLocation points to an old exe path that
        // is gone (the Aida64 / VirtualBox / Sandboxie white-paper case).
        let exists = |_: &str| false;
        let probe = IconProbe {
            icon_extractable: false,
            target_extractable: true,
            shell_icon_handle: true,
            shell_generic_white: true,
            ..IconProbe::default()
        };
        let verdict = classify_icon(
            r"%ProgramFiles%\Gone\oldicon.exe",
            2,
            r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe",
            &env,
            &exists,
            probe,
        );
        assert_eq!(
            verdict,
            IconVerdict::IconPathMissing {
                resolved_path: r"C:\Program Files\Gone\oldicon.exe".to_owned()
            }
        );
        assert!(verdict.is_broken());
        assert_eq!(verdict.log_name(), "icon-path-missing");
    }

    #[test]
    fn existing_target_with_unreadable_or_generic_icon_location_is_broken() {
        let env = vars(&[]);
        let target = r"C:\Program Files\Oracle\VirtualBox\VirtualBox.exe";
        let exists = |path: &str| {
            path.eq_ignore_ascii_case(r"C:\Windows\System32\imageres.dll")
                || path.eq_ignore_ascii_case(r"C:\Windows\System32\shell32.dll")
        };
        // Icon file exists (e.g. an old system DLL) but the recorded index
        // yields no icon at all.
        let unreadable = classify_icon(
            r"C:\Windows\System32\imageres.dll",
            9876,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: false,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: true,
                ..IconProbe::default()
            },
        );
        assert_eq!(
            unreadable,
            IconVerdict::IconUnreadable {
                resolved_path: r"C:\Windows\System32\imageres.dll".to_owned(),
                index: 9876
            }
        );
        assert_eq!(unreadable.log_name(), "icon-unreadable");
        // Icon extracts, but the Shell still draws the white-paper generic
        // icon (icon cache corruption) → still broken.
        let cached = classify_icon(
            r"C:\Windows\System32\shell32.dll",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: true,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: true,
                ..IconProbe::default()
            },
        );
        assert_eq!(
            cached,
            IconVerdict::GenericWhiteIcon {
                resolved_path: r"C:\Windows\System32\shell32.dll".to_owned()
            }
        );
        assert_eq!(cached.log_name(), "generic-white-icon");
        // A genuinely valid explicit icon stays untouched.
        let ok = classify_icon(
            r"C:\Windows\System32\shell32.dll",
            3,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: true,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: false,
                shgfi_sysindex: Some(50),
                white_sysindex: Some(0),
                pixel_diff_ratio: 0.8,
                ..IconProbe::default()
            },
        );
        assert_eq!(ok, IconVerdict::Ok);
        assert!(!ok.is_broken());
        assert_eq!(ok.log_name(), "ok");
    }

    #[test]
    fn empty_icon_location_falls_back_to_the_target_icon_and_flags_white_paper() {
        let env = vars(&[("ProgramFiles", r"C:\Program Files")]);
        let target = r"%ProgramFiles%\Sandboxie-Plus\Sandboxie.exe";
        let resolved = r"C:\Program Files\Sandboxie-Plus\Sandboxie.exe";
        let exists = |_: &str| true;
        // Target exe yields no icon at index 0.
        let failed = classify_icon(
            "",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: false,
                target_extractable: false,
                shell_icon_handle: true,
                shell_generic_white: true,
                ..IconProbe::default()
            },
        );
        assert_eq!(
            failed,
            IconVerdict::TargetIconUnavailable {
                resolved_target: resolved.to_owned(),
                reason: "extract-failed"
            }
        );
        assert_eq!(failed.log_name(), "target-icon-unavailable");
        // Target extracts, Shell handle exists, but it is the white paper.
        let white = classify_icon(
            "",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: false,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: true,
                ..IconProbe::default()
            },
        );
        assert_eq!(
            white,
            IconVerdict::TargetIconUnavailable {
                resolved_target: resolved.to_owned(),
                reason: "generic-white"
            }
        );
        // No shell icon handle at all.
        let no_handle = classify_icon(
            "",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: false,
                target_extractable: true,
                shell_icon_handle: false,
                shell_generic_white: false,
                ..IconProbe::default()
            },
        );
        assert_eq!(
            no_handle,
            IconVerdict::TargetIconUnavailable {
                resolved_target: resolved.to_owned(),
                reason: "shell-no-icon"
            }
        );
        // v2.10.9: empty IconLocation + icon_extractable=false + target
        // extractable is broken even when the white-paper probes are false.
        let unextractable = classify_icon(
            "",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: false,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: false,
                ..IconProbe::default()
            },
        );
        assert!(unextractable.is_broken());
        assert_eq!(
            unextractable,
            IconVerdict::TargetIconUnavailable {
                resolved_target: resolved.to_owned(),
                reason: "icon-not-extractable"
            }
        );
        // Only an extractable icon keeps an empty-IconLocation shortcut Ok.
        let ok = classify_icon(
            "",
            0,
            target,
            &env,
            &exists,
            IconProbe {
                icon_extractable: true,
                target_extractable: true,
                shell_icon_handle: true,
                shell_generic_white: false,
                ..IconProbe::default()
            },
        );
        assert_eq!(ok, IconVerdict::Ok);
    }

    #[test]
    fn empty_icon_raw_with_unextractable_icon_and_extractable_target_is_broken() {
        // v2.10.9 regression: real-machine log of Aida64 / VirtualBox /
        // Sandboxie — icon_raw="" icon_index=0 icon_extractable=0
        // target_extractable=1 was classified `ok`; it must be broken.
        let env = vars(&[]);
        let target = r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe";
        let exists = |_: &str| true;
        let probe = IconProbe {
            icon_extractable: false,
            target_extractable: true,
            shell_icon_handle: true,
            shell_generic_white: false,
            shgfi_sysindex: Some(42),
            white_sysindex: Some(0),
            pixel_diff_ratio: 0.63,
            zone_view_white_or_failed: false,
        };
        let verdict = classify_icon("", 0, target, &env, &exists, probe);
        assert!(verdict.is_broken());
        assert_ne!(verdict, IconVerdict::Ok);
        assert_eq!(verdict.log_name(), "target-icon-unavailable");
        assert_eq!(
            verdict,
            IconVerdict::TargetIconUnavailable {
                resolved_target: target.to_owned(),
                reason: "icon-not-extractable",
            }
        );
        // Even an index-only healthy probe (different sysindex, no white
        // signal) must stay broken: the gate is icon_extractable=0 &&
        // target_extractable=1, nothing else.
        let index_only = IconProbe {
            shgfi_sysindex: Some(77),
            white_sysindex: Some(0),
            pixel_diff_ratio: 0.9,
            ..probe
        };
        assert!(classify_icon("", 0, target, &env, &exists, index_only).is_broken());
    }

    #[test]
    fn sysindex_equality_flags_generic_white_even_when_pixel_flags_are_false() {
        let env = vars(&[]);
        let target = r"C:\Program Files\Oracle\VirtualBox\VirtualBox.exe";
        let exists = |_: &str| true;
        // v2.10.8: aida64/virtualbox/sandboxie case — target exe exists and
        // extracts, the Shell returns the generic image-list index (same as
        // the unknown-extension probe) while the raw byte comparison missed.
        let probe = IconProbe {
            icon_extractable: false,
            target_extractable: true,
            shell_icon_handle: true,
            shell_generic_white: false,
            shgfi_sysindex: Some(0),
            white_sysindex: Some(0),
            pixel_diff_ratio: 0.9,
            zone_view_white_or_failed: false,
        };
        let verdict = classify_icon("", 0, target, &env, &exists, probe);
        assert_eq!(
            verdict,
            IconVerdict::TargetIconUnavailable {
                resolved_target: target.to_owned(),
                reason: "generic-white"
            }
        );
        assert!(probe_is_generic_white(&probe));
        // A different index with a large pixel difference is healthy — when
        // the icon itself is extractable (v2.10.9: icon_extractable=0 &&
        // target_extractable=1 is broken on its own).
        let healthy = IconProbe {
            icon_extractable: true,
            shgfi_sysindex: Some(50),
            white_sysindex: Some(0),
            pixel_diff_ratio: 0.75,
            ..probe
        };
        assert!(!probe_is_generic_white(&healthy));
        assert_eq!(classify_icon("", 0, target, &env, &exists, healthy), IconVerdict::Ok);
        let healthy_but_unextractable = IconProbe {
            icon_extractable: false,
            ..healthy
        };
        assert!(classify_icon("", 0, target, &env, &exists, healthy_but_unextractable).is_broken());
    }

    #[test]
    fn pixel_diff_ratio_tolerates_single_pixel_and_alpha_channel_noise() {
        let white: Vec<u8> = vec![255, 255, 255, 255].repeat(100);
        let mut almost = white.clone();
        // one pixel slightly off in alpha, one channel noise within tolerance
        almost[3] = 247;
        almost[4] = 240;
        let ratio = pixel_diff_ratio(&white, &almost, ICON_PIXEL_CHANNEL_TOLERANCE);
        assert_eq!(ratio, 0.0);
        // 1 of 100 pixels clearly different -> 1% <= 2% threshold -> similar.
        let mut one = white.clone();
        one[0..4].copy_from_slice(&[0, 0, 0, 255]);
        let ratio_one = pixel_diff_ratio(&white, &one, ICON_PIXEL_CHANNEL_TOLERANCE);
        assert!((ratio_one - 0.01).abs() < 1e-6);
        let probe = IconProbe {
            white_sysindex: Some(0),
            pixel_diff_ratio: ratio_one,
            ..IconProbe::default()
        };
        assert!(probe_is_generic_white(&probe));
        // Different icon: many pixels differ -> above tolerance.
        let mut different = white.clone();
        for chunk in different.chunks_exact_mut(4).take(50) {
            chunk[0] = 0;
            chunk[1] = 0;
            chunk[2] = 0;
        }
        let ratio_many = pixel_diff_ratio(&white, &different, ICON_PIXEL_CHANNEL_TOLERANCE);
        assert!((ratio_many - 0.5).abs() < 1e-6);
        let probe2 = IconProbe {
            white_sysindex: Some(0),
            pixel_diff_ratio: ratio_many,
            ..IconProbe::default()
        };
        assert!(!probe_is_generic_white(&probe2));
        // Mismatched sizes are never comparable -> ratio 1.0.
        assert_eq!(pixel_diff_ratio(&white, &white[..8], 24), 1.0);
    }

    #[test]
    fn focus_icon_names_match_case_insensitively() {
        assert!(is_focus_icon_name(r"C:\Desktop\2.1.系统工具\Aida64.lnk"));
        assert!(is_focus_icon_name(r"C:\x\VIRTUALBOX.lnk"));
        assert!(is_focus_icon_name(r"C:\x\Sandboxie-Plus.lnk"));
        assert!(is_focus_icon_name(r"C:\x\App.lnk"));
        assert!(is_focus_icon_name(r"C:\x\APP-Desktop.lnk"));
        assert!(is_focus_icon_name(r"C:\Desktop\AirPods.lnk"));
        assert!(is_focus_icon_name(r"C:\x\AIRPODS PRO.lnk"));
        assert!(!is_focus_icon_name(r"C:\x\Chrome.lnk"));
        assert!(FOCUS_MATCH_LABEL.contains("App"));
        assert!(FOCUS_MATCH_LABEL.contains("aida64"));
        assert!(FOCUS_MATCH_LABEL.contains("virtualbox"));
        assert!(FOCUS_MATCH_LABEL.contains("sandboxie"));
        assert!(FOCUS_MATCH_LABEL.contains("airpods"));
    }

    #[test]
    fn v21014_store_appx_shortcuts_are_classified_and_never_rewritten() {
        let vars = BTreeMap::new();
        let exists = |_: &str| false;
        let empty = classify_target("", &vars, &exists);
        let uwp = classify_target("App.Package_123!App", &vars, &exists);
        let shell = classify_target(r"shell:AppsFolder\App!App", &vars, &exists);
        let exe = classify_target(r"C:\Program Files\App\App.exe", &vars, &exists);
        assert_eq!(empty, TargetVerdict::Empty);
        assert!(matches!(&uwp, TargetVerdict::NotFilesystem { scheme } if scheme == "uwp"));
        assert!(matches!(&shell, TargetVerdict::NotFilesystem { scheme } if scheme == "shell"));
        assert!(is_store_or_appx_shortcut(&empty));
        assert!(is_store_or_appx_shortcut(&uwp));
        assert!(is_store_or_appx_shortcut(&shell));
        assert!(!is_store_or_appx_shortcut(&exe));
        // A store/AppX shortcut is not a missing-target repair candidate.
        assert!(!uwp.is_missing());
        assert!(!uwp.is_repairable());
        assert!(!empty.is_repairable());
    }

    #[test]
    fn v21013_link_desktop_classification_covers_public_and_user_desktops() {
        let user = r"C:\Users\Zheng";
        let public = r"C:\Users\Public";
        assert_eq!(
            classify_link_desktop(r"C:\Users\Public\Desktop\Aida64.lnk", user, public),
            LinkDesktopClass::PublicDesktop
        );
        assert_eq!(
            classify_link_desktop("c:/users/public/desktop/aida64.lnk", user, public),
            LinkDesktopClass::PublicDesktop
        );
        assert_eq!(
            classify_link_desktop(r"C:\Users\Zheng\Desktop\VirtualBox.lnk", user, public),
            LinkDesktopClass::UserDesktop
        );
        assert_eq!(
            classify_link_desktop(r"C:\Users\Zheng\Desktop\2.1.常用工具\Sandboxie.lnk", user, public),
            LinkDesktopClass::UserDesktop
        );
        assert_eq!(
            classify_link_desktop(r"D:\OneDrive\文档\桌面\2.1.游戏\Game.lnk", user, public),
            LinkDesktopClass::ZoneFolderOrOther
        );
        // A sibling folder whose name only starts with "Desktop" is not inside.
        assert_eq!(
            classify_link_desktop(r"C:\Users\Public\Desktop_backup\A.lnk", user, public),
            LinkDesktopClass::ZoneFolderOrOther
        );
        // Empty environment variables never match anything.
        assert_eq!(
            classify_link_desktop(r"C:\Users\Zheng\Desktop\A.lnk", "", ""),
            LinkDesktopClass::ZoneFolderOrOther
        );
        assert_eq!(LinkDesktopClass::PublicDesktop.log_name(), "public-desktop");
        assert_eq!(LinkDesktopClass::UserDesktop.log_name(), "user-desktop");
    }

    #[test]
    fn v21013_icon_reset_readback_requires_target_and_index_zero() {
        let target = r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe";
        assert!(icon_reset_readback_matches(target, 0, target));
        assert!(icon_reset_readback_matches(
            &format!("\"{target}\""),
            0,
            target
        ));
        assert!(icon_reset_readback_matches(
            &target.to_ascii_lowercase(),
            0,
            target
        ));
        // Wrong index / stale icon / empty read-back are silent-failure catches.
        assert!(!icon_reset_readback_matches(target, 2, target));
        assert!(!icon_reset_readback_matches(r"C:\Old\old.exe", 0, target));
        assert!(!icon_reset_readback_matches("", 0, target));
        assert!(!icon_reset_readback_matches(target, 0, ""));
    }

    #[test]
    fn v21016_normalize_absolute_icon_target_strips_quotes_slashes_and_prefix() {
        assert_eq!(
            normalize_absolute_icon_target(" \"C:/Program Files/FinalWire/aida64.exe\" "),
            r"C:\Program Files\FinalWire\aida64.exe"
        );
        assert_eq!(
            normalize_absolute_icon_target(r"\\?\C:\Program Files\Oracle\VirtualBox\VirtualBox.exe"),
            r"C:\Program Files\Oracle\VirtualBox\VirtualBox.exe"
        );
        assert_eq!(
            normalize_absolute_icon_target(r"C:\\Program Files\\Sandboxie\\Sandboxie.exe"),
            r"C:\Program Files\Sandboxie\Sandboxie.exe"
        );
        // UNC prefix is preserved (two leading backslashes, rest collapsed).
        assert_eq!(
            normalize_absolute_icon_target(r"\\\\server\\share//app.exe"),
            r"\\server\share\app.exe"
        );
        assert_eq!(normalize_absolute_icon_target("  "), "");
    }

    #[test]
    fn v21016_icon_export_file_name_is_stable_sanitized_and_unique_per_path() {
        let target = r"C:\Program Files\FinalWire\Aida64 Business\aida64.exe";
        let name = icon_export_file_name(target);
        assert!(name.ends_with(".ico"), "name={name}");
        assert!(name.starts_with("aida64-"), "name={name}");
        assert_eq!(name, icon_export_file_name(&format!("\"{target}\"")));
        assert_eq!(name, icon_export_file_name(&target.to_ascii_lowercase()));
        assert_eq!(name, icon_export_file_name(&target.replace('\\', "/")));
        let other = icon_export_file_name(r"C:\Program Files\Oracle\VirtualBox\VirtualBox.exe");
        assert_ne!(name, other);
        assert!(other.starts_with("virtualbox-"));
        // Only safe file-name characters.
        let weird = icon_export_file_name(r"C:\Program Files\My Tools\my app (x64)! .exe");
        assert!(weird.ends_with(".ico"));
        assert!(weird.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')));
        assert!(weird.starts_with("my_app_x64"));
        // Stable across calls (pure).
        assert_eq!(name, icon_export_file_name(target));
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn v21016_ico_builder_writes_valid_header_and_bottom_up_pixels() {
        // 2×2 top-down BGRA: top row = red, green (alpha 128/255); bottom row blue, white.
        let pixels = vec![
            0, 0, 255, 128, // red
            0, 255, 0, 255, // green
            255, 0, 0, 255, // blue
            255, 255, 255, 255, // white
        ];
        let ico = build_ico_from_bgra(2, 2, &pixels).expect("ico bytes");
        assert!(ico_bytes_are_valid(&ico));
        assert_eq!(&ico[0..2], &[0, 0]); // reserved
        assert_eq!(&ico[2..4], &[1, 0]); // type icon
        assert_eq!(&ico[4..6], &[1, 0]); // one image
        assert_eq!(ico[6], 2); // width
        assert_eq!(ico[7], 2); // height
        assert_eq!(&ico[6..10], &[2, 2, 0, 0]); // width, height, colours, reserved
        assert_eq!(&ico[10..12], &[1, 0]); // wPlanes
        assert_eq!(&ico[12..14], &[32, 0]); // wBitCount
        let image_offset = 22usize;
        assert_eq!(&ico[14..18], &(64u32).to_le_bytes()); // dwBytesInRes = 40+16+8
        assert_eq!(&ico[18..22], &(image_offset as u32).to_le_bytes());
        // BITMAPINFOHEADER at offset 22: biSize 40, biWidth 2, biHeight 4, BI_RGB.
        assert_eq!(&ico[22..26], &40u32.to_le_bytes());
        assert_eq!(i32::from_le_bytes(ico[26..30].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(ico[30..34].try_into().unwrap()), 4);
        assert_eq!(&ico[38..42], &0u32.to_le_bytes());
        // First XOR row is the BOTTOM input row (blue then white).
        let xor_start = image_offset + 40;
        assert_eq!(&ico[xor_start..xor_start + 4], &[255, 0, 0, 255]);
        assert_eq!(&ico[xor_start + 4..xor_start + 8], &[255, 255, 255, 255]);
        // Second XOR row is the top input row (red with alpha 128, green).
        assert_eq!(&ico[xor_start + 8..xor_start + 12], &[0, 0, 255, 128]);
        assert_eq!(&ico[xor_start + 12..xor_start + 16], &[0, 255, 0, 255]);
        // AND mask: 2 rows × 4-byte stride, all zero.
        assert_eq!(ico.len(), xor_start + 16 + 8);
        // Alpha-less (all zero alpha) legacy icon becomes fully opaque.
        let legacy = vec![1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0, 10, 11, 12, 0];
        let ico = build_ico_from_bgra(2, 2, &legacy).unwrap();
        let xor_start = image_offset + 40;
        assert!(ico[xor_start..xor_start + 16]
            .chunks_exact(4)
            .all(|px| px[3] == 0xff));
        // Invalid inputs are rejected, never panic.
        assert!(build_ico_from_bgra(0, 2, &pixels).is_none());
        assert!(build_ico_from_bgra(300, 2, &pixels).is_none());
        assert!(build_ico_from_bgra(2, 2, &pixels[..15]).is_none());
        assert!(!ico_bytes_are_valid(b"not an ico"));
    }

    #[test]
    fn v21017_zone_view_white_paper_marks_present_exe_broken() {
        // Aida64 / VirtualBox / Sandboxie: .lnk and target exe intact, all
        // SHGetFileInfo probes pass, but the partition view's own image-list
        // extraction renders the white paper. classify_icon must list them.
        let vars = BTreeMap::new();
        let exists = |candidate: &str| candidate.eq_ignore_ascii_case(r"C:\Apps\Aida64\aida64.exe");
        let probe = IconProbe {
            icon_extractable: false,
            target_extractable: true,
            shell_icon_handle: true,
            shell_generic_white: false,
            shgfi_sysindex: Some(42),
            white_sysindex: Some(7),
            pixel_diff_ratio: 0.9,
            zone_view_white_or_failed: true,
        };
        let verdict = classify_icon(
            "",
            0,
            r"C:\Apps\Aida64\aida64.exe",
            &vars,
            &exists,
            probe,
        );
        assert!(verdict.is_broken());
        assert_eq!(verdict.reason(), "zone-white");
        assert!(probe_is_generic_white(&probe));
        // Without the zone-view signal the same probe stays ok (backward
        // compatibility of the new signal).
        let mut ok_probe = probe;
        ok_probe.zone_view_white_or_failed = false;
        ok_probe.icon_extractable = true;
        let ok = classify_icon(
            "",
            0,
            r"C:\Apps\Aida64\aida64.exe",
            &vars,
            &exists,
            ok_probe,
        );
        assert_eq!(ok, IconVerdict::Ok);
    }
}
