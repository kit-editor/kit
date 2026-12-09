//! How the version-control view sorts changed files: test code apart, the rest into the
//! user's own groups ("Controllers", "Public API", …). A group is a list of rules; a file
//! belongs to the first group with a rule it matches.
//!
//! A rule's pattern without a `/` matches the file name (`*Controller.kt`), one with a
//! `/` the path in the worktree (`knowledge-base/graphql/schema.graphql`, `**/db/**`), as
//! in `.gitignore`. A rule can also ask for the file's text to match a regex
//! (`**/*.kt contains @GraphType`): that finds files no name gives away.

use globset::{GlobBuilder, GlobMatcher};
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitSettings {
    /// What counts as test code: hidden in the list unless asked for.
    pub test_patterns: Vec<String>,
    pub groups: Vec<ChangeGroup>,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self { test_patterns: DEFAULT_TEST_PATTERNS.iter().map(|p| p.to_string()).collect(), groups: Vec::new() }
    }
}

pub const DEFAULT_TEST_PATTERNS: &[&str] = &[
    "**/src/test/**",
    "**/src/testFixtures/**",
    "**/src/integrationTest/**",
    "**/__tests__/**",
    "*Test.kt",
    "*Tests.kt",
    "*IT.kt",
    "*Test.java",
    "*IT.java",
    "*.spec.ts",
    "*.test.ts",
    "*.spec.js",
    "*.test.js",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeGroup {
    pub name: String,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub path: String,
    /// A regex the file's text must match as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
}

/// Separates a rule's pattern from its regex when written on one line.
const CONTAINS: &str = " contains ";

impl Rule {
    /// `pattern` or `pattern contains regex`, as the settings page writes it.
    pub fn parse(line: &str) -> Result<Rule, String> {
        let (path, contains) = match line.split_once(CONTAINS) {
            Some((p, c)) => (p.trim(), Some(c.trim().to_string()).filter(|c| !c.is_empty())),
            None => (line.trim(), None),
        };
        pattern(path)?;
        if let Some(c) = &contains {
            Regex::new(c).map_err(|_| tf!("Invalid regex: {regex}", regex = c))?;
        }
        Ok(Rule { path: path.to_string(), contains })
    }

    pub fn line(&self) -> String {
        match &self.contains {
            Some(c) => format!("{}{CONTAINS}{c}", self.path),
            None => self.path.clone(),
        }
    }
}

/// One pattern per non-empty line.
pub fn parse_lines<T>(text: &str, parse: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(parse).collect()
}

pub fn parse_pattern(line: &str) -> Result<String, String> {
    pattern(line).map(|_| line.to_string())
}

enum Pattern {
    Name(GlobMatcher),
    Path(GlobMatcher),
}

fn pattern(text: &str) -> Result<Pattern, String> {
    if text.is_empty() {
        return Err(crate::t("Empty pattern").into());
    }
    let glob = GlobBuilder::new(text.trim_start_matches('/'))
        .literal_separator(true)
        .build()
        .map_err(|_| tf!("Invalid pattern: {pattern}", pattern = text))?
        .compile_matcher();
    Ok(if text.contains('/') { Pattern::Path(glob) } else { Pattern::Name(glob) })
}

impl Pattern {
    /// `path` is relative to the worktree; an unversioned folder ends in `/`.
    fn matches(&self, path: &str) -> bool {
        match self {
            Pattern::Name(g) => path.trim_end_matches('/').rsplit('/').next().is_some_and(|n| g.is_match(n)),
            // A folder entry stands for what is inside it, so `**/src/test/**` takes `src/test/`.
            Pattern::Path(g) => g.is_match(path.trim_end_matches('/')) || (path.ends_with('/') && g.is_match(format!("{path}x"))),
        }
    }
}

/// Where a changed file goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Class {
    pub test: bool,
    /// Index into the groups; `None` is "Other".
    pub group: Option<usize>,
}

/// The settings compiled; rules that do not compile are left out.
pub struct Classifier {
    tests: Vec<Pattern>,
    groups: Vec<Vec<(Pattern, Option<Regex>)>>,
}

impl Classifier {
    pub fn new(settings: &GitSettings) -> Self {
        let tests = settings.test_patterns.iter().filter_map(|p| pattern(p).ok()).collect();
        let groups = settings
            .groups
            .iter()
            .map(|g| {
                g.rules
                    .iter()
                    .filter_map(|r| {
                        let contains = match &r.contains {
                            Some(c) => Some(Regex::new(c).ok()?),
                            None => None,
                        };
                        Some((pattern(&r.path).ok()?, contains))
                    })
                    .collect()
            })
            .collect();
        Self { tests, groups }
    }

    /// `text` reads the file, once, and only when a rule asks for it.
    pub fn classify(&self, path: &str, text: impl FnOnce() -> Option<String>) -> Class {
        if self.is_test(path) {
            return Class { test: true, group: None };
        }
        let mut text = Some(text);
        let mut read: Option<Option<String>> = None;
        let group = self.groups.iter().position(|rules| {
            rules.iter().any(|(p, contains)| {
                p.matches(path)
                    && match contains {
                        None => true,
                        Some(re) => read.get_or_insert_with(|| text.take().and_then(|f| f())).as_deref().is_some_and(|t| re.is_match(t)),
                    }
            })
        });
        Class { test: false, group }
    }

    pub fn is_test(&self, path: &str) -> bool {
        self.tests.iter().any(|p| p.matches(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(groups: &[(&str, &[&str])]) -> GitSettings {
        GitSettings {
            groups: groups
                .iter()
                .map(|(name, rules)| ChangeGroup { name: name.to_string(), rules: rules.iter().map(|r| Rule::parse(r).unwrap()).collect() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn tests_are_found_by_folder_or_name() {
        let c = Classifier::new(&GitSettings::default());
        let test = |p: &str| c.classify(p, || None).test;
        assert!(test("marcando-api-service/src/test/kotlin/be/x/BasketServiceTest.kt"));
        assert!(test("api/src/main/kotlin/TenantControllerIT.kt"));
        assert!(test("web/src/basket.spec.ts"));
        assert!(test("marcando-api-service/src/test/"), "an unversioned test folder");
        assert!(!test("marcando-api-service/src/main/kotlin/be/x/TestDataBuilder.kt"));
        assert!(!test("api/src/main/kotlin/Contest.kt"));
    }

    #[test]
    fn a_file_goes_to_the_first_group_that_takes_it() {
        let s = settings(&[
            ("Public API", &["knowledge-base/graphql/schema.graphql", "*.kt contains @Graph(Type|InputType)\\b"]),
            ("Controllers", &["*Controller.kt"]),
            ("Repositories", &["*Repository.kt", "**/db/migration/**"]),
        ]);
        let c = Classifier::new(&s);
        let group = |p: &str, text: &str| c.classify(p, || Some(text.to_string())).group;
        assert_eq!(group("knowledge-base/graphql/schema.graphql", ""), Some(0));
        assert_eq!(group("knowledge-base/other/schema.graphql", ""), None, "a pattern with a / is the whole path");
        assert_eq!(group("svc/src/main/kotlin/Tenant.kt", "@GraphType\ndata class Tenant"), Some(0));
        assert_eq!(group("svc/src/main/kotlin/TenantController.kt", "@GraphType\nclass TenantController"), Some(0));
        assert_eq!(group("svc/src/main/kotlin/TenantController.kt", "@RestController"), Some(1));
        assert_eq!(group("svc/src/main/kotlin/Helper.kt", "@GraphIgnored val x = 1"), None);
        assert_eq!(group("svc/src/main/resources/db/migration/V42__tenant.sql", ""), Some(2));
        assert_eq!(group("svc/src/main/kotlin/TenantService.kt", ""), None);
    }

    #[test]
    fn the_text_is_read_only_when_a_rule_needs_it() {
        let c = Classifier::new(&settings(&[("Controllers", &["*Controller.kt"]), ("API", &["*.kt contains @GraphType"])]));
        let read = std::cell::Cell::new(0);
        let text = || {
            read.set(read.get() + 1);
            Some("@GraphType".to_string())
        };
        assert_eq!(c.classify("a/BController.kt", text).group, Some(0));
        assert_eq!(read.get(), 0);
        assert_eq!(c.classify("a/Tenant.kt", text).group, Some(1));
        assert_eq!(c.classify("a/schema.graphql", text).group, None);
        assert_eq!(read.get(), 1);
    }

    #[test]
    fn a_rule_reads_back_as_the_line_it_came_from() {
        for line in ["*Controller.kt", "**/*.kt contains @Graph(Type|InputType)\\b"] {
            assert_eq!(Rule::parse(line).unwrap().line(), line);
        }
        assert!(Rule::parse("*.kt contains @Graph(").is_err());
        assert!(Rule::parse("src/[").is_err());
        assert_eq!(parse_lines("  a.kt\n\n b.kt ", parse_pattern).unwrap(), ["a.kt", "b.kt"]);
    }
}
