use anyhow::{Context, Result};
use regex::Regex;
use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Deserialize, Serialize)]
pub struct ConfigFile {
    pub groups: Vec<GroupConfigRaw>,
    #[serde(default = "default_collapsed")]
    pub default_collapsed: bool,
}

fn default_collapsed() -> bool {
    true
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GroupConfigRaw {
    pub name: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(default = "default_summary")]
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    /// Bundle consecutive matches of this group into one
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bundle: bool,
    /// Summary template for bundled groups (use {count} for number of items)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_summary: Option<String>,
    /// Ignore this group entirely (don't show in output)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore: bool,
    /// Tags for filtering and categorization
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Transform to apply to matched content
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<String>,
    /// Nested child groups (only for multi-line groups)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<GroupConfigRaw>,
}

fn default_color() -> String {
    "white".to_string()
}

fn default_summary() -> String {
    "{first_line}".to_string()
}

#[derive(Debug)]
pub struct GroupConfig {
    pub name: String,
    pub color: Color,
    pub rule: GroupRule,
    pub summary_template: String,
    pub collapsed: bool,
    /// Bundle consecutive matches into one group
    pub bundle: bool,
    /// Summary template for bundled groups (use {count} for number of items)
    pub bundle_summary: Option<String>,
    /// Ignore this group entirely (don't show in output)
    pub ignore: bool,
    /// Tags for filtering and categorization
    pub tags: Vec<String>,
    /// Transform to apply to matched content
    pub transform: Option<Transform>,
    /// Nested child groups (only for multi-line groups)
    pub children: Vec<GroupConfig>,
}

#[derive(Debug)]
pub enum GroupRule {
    SingleLine { pattern: Regex },
    MultiLine { start: Regex, end: Regex },
}

/// Transforms that can be applied to matched content
#[derive(Debug, Clone)]
pub enum Transform {
    /// Replace home directory with ~, shorten long paths
    TruncatePath,
    /// Show first and last N lines of stack traces
    CollapseStack { keep_first: usize, keep_last: usize },
    /// Remove consecutive duplicate lines
    DedupeLines,
    /// Remove timestamp prefixes
    StripTimestamps,
}

impl Transform {
    /// Parse a transform from a string
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "truncate_path" => Some(Transform::TruncatePath),
            "collapse_stack" => Some(Transform::CollapseStack { keep_first: 3, keep_last: 2 }),
            "dedupe_lines" => Some(Transform::DedupeLines),
            "strip_timestamps" => Some(Transform::StripTimestamps),
            _ => None,
        }
    }

    /// Apply the transform to a list of lines
    pub fn apply(&self, lines: &[String]) -> Vec<String> {
        match self {
            Transform::TruncatePath => {
                let home = dirs::home_dir()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                lines.iter()
                    .map(|line| line.replace(&home, "~"))
                    .collect()
            }
            Transform::CollapseStack { keep_first, keep_last } => {
                if lines.len() <= keep_first + keep_last {
                    return lines.to_vec();
                }
                let mut result = Vec::new();
                result.extend(lines.iter().take(*keep_first).cloned());
                let omitted = lines.len() - keep_first - keep_last;
                result.push(format!("    ... ({} frames omitted) ...", omitted));
                result.extend(lines.iter().skip(lines.len() - keep_last).cloned());
                result
            }
            Transform::DedupeLines => {
                let mut result = Vec::new();
                let mut prev: Option<&str> = None;
                let mut repeat_count = 0;
                for line in lines {
                    if Some(line.as_str()) == prev {
                        repeat_count += 1;
                    } else {
                        if repeat_count > 1 {
                            result.push(format!("    ... ({} more identical lines)", repeat_count - 1));
                        }
                        result.push(line.clone());
                        prev = Some(line);
                        repeat_count = 1;
                    }
                }
                if repeat_count > 1 {
                    result.push(format!("    ... ({} more identical lines)", repeat_count - 1));
                }
                result
            }
            Transform::StripTimestamps => {
                // Common timestamp patterns: [2024-01-01 12:34:56], 12:34:56, 2024-01-01T12:34:56
                let ts_regex = regex::Regex::new(
                    r"^\s*(\[?\d{4}-\d{2}-\d{2}[T ]?\d{2}:\d{2}:\d{2}(\.\d+)?\]?\s*|\d{2}:\d{2}:\d{2}(\.\d+)?\s*)"
                ).unwrap();
                lines.iter()
                    .map(|line| ts_regex.replace(line, "").to_string())
                    .collect()
            }
        }
    }
}

#[derive(Debug)]
pub struct CommandConfig {
    pub groups: Vec<GroupConfig>,
    pub default_collapsed: bool,
}

impl CommandConfig {
    pub fn load(command: &str) -> Option<Self> {
        let config_path = get_config_path(command)?;

        if !config_path.exists() {
            return None;
        }

        match Self::load_from_path(&config_path) {
            Ok(config) => Some(config),
            Err(e) => {
                eprintln!("Warning: Failed to load config {}: {}", config_path.display(), e);
                None
            }
        }
    }

    fn load_from_path(path: &PathBuf) -> Result<Self> {
        let contents = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;

        let raw: ConfigFile = serde_yaml::from_str(&contents)
            .with_context(|| "Failed to parse YAML config")?;

        let groups = raw.groups
            .into_iter()
            .filter_map(|g| match GroupConfig::from_raw(g, raw.default_collapsed) {
                Ok(gc) => Some(gc),
                Err(e) => {
                    eprintln!("Warning: Skipping invalid group config: {}", e);
                    None
                }
            })
            .collect();

        Ok(Self {
            groups,
            default_collapsed: raw.default_collapsed,
        })
    }
}

impl GroupConfig {
    fn from_raw(raw: GroupConfigRaw, default_collapsed: bool) -> Result<Self> {
        let color = parse_color(&raw.color);

        let rule = if let Some(pattern) = raw.pattern {
            let regex = Regex::new(&pattern)
                .with_context(|| format!("Invalid pattern regex: {}", pattern))?;
            GroupRule::SingleLine { pattern: regex }
        } else if let (Some(start), Some(end)) = (raw.start, raw.end) {
            let start_regex = Regex::new(&start)
                .with_context(|| format!("Invalid start regex: {}", start))?;
            let end_regex = Regex::new(&end)
                .with_context(|| format!("Invalid end regex: {}", end))?;
            GroupRule::MultiLine { start: start_regex, end: end_regex }
        } else {
            anyhow::bail!("Group '{}' must have either 'pattern' or both 'start' and 'end'", raw.name);
        };

        let transform = raw.transform.as_ref().and_then(|s| Transform::parse(s));

        // Recursively parse children
        let children: Vec<GroupConfig> = raw.children
            .into_iter()
            .filter_map(|child| {
                match GroupConfig::from_raw(child, default_collapsed) {
                    Ok(gc) => Some(gc),
                    Err(e) => {
                        eprintln!("Warning: Skipping invalid child group: {}", e);
                        None
                    }
                }
            })
            .collect();

        Ok(Self {
            name: raw.name,
            color,
            rule,
            summary_template: raw.summary,
            collapsed: raw.collapsed.unwrap_or(default_collapsed),
            bundle: raw.bundle,
            bundle_summary: raw.bundle_summary,
            ignore: raw.ignore,
            tags: raw.tags,
            transform,
            children,
        })
    }
}

fn get_config_path(command: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(home.join(".ribbit").join("config").join(format!("{}.yml", command)))
}

/// Get the config directory, creating it if it doesn't exist
pub fn get_config_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("Could not find home directory"))?;
    let config_dir = home.join(".ribbit").join("config");
    std::fs::create_dir_all(&config_dir)?;
    Ok(config_dir)
}

/// Get the config path for a command
pub fn get_config_path_for_command(command: &str) -> Result<PathBuf> {
    let config_dir = get_config_dir()?;
    Ok(config_dir.join(format!("{}.yml", command)))
}

fn parse_color(s: &str) -> Color {
    match s.to_lowercase().as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "darkgray" | "darkgrey" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "white" => Color::White,
        s if s.starts_with('#') => {
            // Parse hex color #RRGGBB
            if let Ok(hex) = u32::from_str_radix(&s[1..], 16) {
                let r = ((hex >> 16) & 0xFF) as u8;
                let g = ((hex >> 8) & 0xFF) as u8;
                let b = (hex & 0xFF) as u8;
                Color::Rgb(r, g, b)
            } else {
                Color::White
            }
        }
        _ => Color::White,
    }
}

/// Expand summary with named captures support
/// Named captures use {name} syntax (e.g., {crate}, {version})
pub fn expand_summary_with_captures(
    template: &str,
    matched_line: &str,
    captures: Option<&regex::Captures>,
    regex: Option<&Regex>,
    lines: &[String]
) -> (String, std::collections::HashMap<String, String>) {
    let mut result = template.to_string();
    let mut named_captures = std::collections::HashMap::new();

    // Replace $0 with the full matched line
    result = result.replace("$0", matched_line);

    // Replace numbered and named captures
    if let (Some(caps), Some(re)) = (captures, regex) {
        // Handle numbered captures ($1, $2, etc.)
        for i in 1..=9 {
            let placeholder = format!("${}", i);
            if let Some(m) = caps.get(i) {
                result = result.replace(&placeholder, m.as_str());
            } else {
                result = result.replace(&placeholder, "");
            }
        }

        // Handle named captures ({name})
        for name in re.capture_names().flatten() {
            if let Some(m) = caps.name(name) {
                let value = m.as_str().to_string();
                let placeholder = format!("{{{}}}", name);
                result = result.replace(&placeholder, &value);
                named_captures.insert(name.to_string(), value);
            }
        }
    }

    // Replace {first_line}
    let first_line = lines.first().map(|s| s.as_str()).unwrap_or("");
    result = result.replace("{first_line}", first_line.trim());

    // Replace {line_count}
    result = result.replace("{line_count}", &lines.len().to_string());

    (result, named_captures)
}
