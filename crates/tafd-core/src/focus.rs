use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_IDLE_PAUSE_MS: u64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FocusMode {
    /// Play across all applications (no focus monitor thread spawned).
    #[default]
    All,
    /// Play only when the foreground window matches the rules.
    Allowlist,
    /// Play everywhere except when the foreground window matches the rules.
    Denylist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MatchPolicy {
    /// Match if either `processes` or `title_contains` matches (when both are non-empty).
    #[default]
    Any,
    /// Require both `processes` and `title_contains` to match (when both are non-empty).
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusConfig {
    #[serde(default)]
    pub mode: FocusMode,
    #[serde(default)]
    pub processes: Vec<String>,
    #[serde(default)]
    pub title_contains: Vec<String>,
    #[serde(default)]
    pub match_policy: MatchPolicy,
    #[serde(default = "default_idle_pause_ms")]
    pub idle_pause_ms: u64,
}

impl Default for FocusConfig {
    fn default() -> Self {
        Self {
            mode: FocusMode::All,
            processes: Vec::new(),
            title_contains: Vec::new(),
            match_policy: MatchPolicy::Any,
            idle_pause_ms: DEFAULT_IDLE_PAUSE_MS,
        }
    }
}

fn default_idle_pause_ms() -> u64 {
    DEFAULT_IDLE_PAUSE_MS
}

/// Normalize a process path or executable name across platforms:
/// strips directory components, lowercases, and strips a trailing `.exe`.
pub fn normalize_process_name(raw: &str) -> String {
    let trimmed = raw.trim();
    // Handle both Windows `\` and Unix `/` separators regardless of host OS.
    let file_name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let lower = Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name)
        .to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Compiled, allocation-free-on-query focus rule evaluator.
#[derive(Debug, Clone)]
pub struct FocusRule {
    mode: FocusMode,
    processes: Vec<String>,
    title_contains: Vec<String>,
    match_policy: MatchPolicy,
}

impl FocusRule {
    pub fn from_config(config: &FocusConfig) -> Self {
        let processes = config
            .processes
            .iter()
            .map(|p| normalize_process_name(p))
            .filter(|p| !p.is_empty())
            .collect();
        let title_contains = config
            .title_contains
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();

        Self {
            mode: config.mode,
            processes,
            title_contains,
            match_policy: config.match_policy,
        }
    }

    pub fn mode(&self) -> FocusMode {
        self.mode
    }

    /// Evaluate whether audio feedback should be enabled for the given foreground window.
    pub fn should_enable(&self, process_name: &str, window_title: &str) -> bool {
        match self.mode {
            FocusMode::All => true,
            FocusMode::Allowlist => self.matches_target(process_name, window_title),
            FocusMode::Denylist => !self.matches_target(process_name, window_title),
        }
    }

    fn matches_target(&self, process_name: &str, window_title: &str) -> bool {
        let has_proc = !self.processes.is_empty();
        let has_title = !self.title_contains.is_empty();

        if !has_proc && !has_title {
            return false;
        }

        let proc_matched = if has_proc {
            let norm = normalize_process_name(process_name);
            self.processes.iter().any(|p| p == &norm)
        } else {
            false
        };

        let title_matched = if has_title {
            let title_lower = window_title.to_ascii_lowercase();
            self.title_contains.iter().any(|sub| title_lower.contains(sub))
        } else {
            false
        };

        match (has_proc, has_title) {
            (true, false) => proc_matched,
            (false, true) => title_matched,
            (true, true) => match self.match_policy {
                MatchPolicy::Any => proc_matched || title_matched,
                MatchPolicy::All => proc_matched && title_matched,
            },
            (false, false) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_process_names_cross_platform() {
        assert_eq!(normalize_process_name(r"C:\Program Files\Rio\rio.exe"), "rio");
        assert_eq!(normalize_process_name("RIO.EXE"), "rio");
        assert_eq!(normalize_process_name("/usr/bin/rio"), "rio");
        assert_eq!(normalize_process_name("WindowsTerminal"), "windowsterminal");
    }

    #[test]
    fn allowlist_and_denylist_rules() {
        let cfg = FocusConfig {
            mode: FocusMode::Allowlist,
            processes: vec!["rio".into()],
            title_contains: vec![],
            match_policy: MatchPolicy::Any,
            idle_pause_ms: 2000,
        };
        let rule = FocusRule::from_config(&cfg);
        assert!(rule.should_enable(r"C:\Program Files\Rio\rio.exe", "brush"));
        assert!(!rule.should_enable("chrome.exe", "Google"));

        let deny_cfg = FocusConfig {
            mode: FocusMode::Denylist,
            ..cfg
        };
        let deny_rule = FocusRule::from_config(&deny_cfg);
        assert!(!deny_rule.should_enable("rio.exe", "brush"));
        assert!(deny_rule.should_enable("chrome.exe", "Google"));
    }

    #[test]
    fn match_policy_all_requires_both() {
        let cfg = FocusConfig {
            mode: FocusMode::Allowlist,
            processes: vec!["rio".into()],
            title_contains: vec!["brush".into()],
            match_policy: MatchPolicy::All,
            idle_pause_ms: 2000,
        };
        let rule = FocusRule::from_config(&cfg);
        assert!(rule.should_enable("rio.exe", "brush - C:\\Users\\winnie"));
        assert!(!rule.should_enable("rio.exe", "powershell"));
        assert!(!rule.should_enable("notepad.exe", "brush.txt"));
    }
}
