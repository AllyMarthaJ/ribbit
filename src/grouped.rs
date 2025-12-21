use crate::config::{CommandConfig, GroupRule, Transform, expand_summary_with_captures};
use ribbit_lib::{Recording, OutputEvent};
use ratatui::style::Color;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Group {
    pub name: String,
    pub color: Color,
    pub lines: Vec<String>,
    /// Display lines (after transforms applied)
    pub display_lines: Vec<String>,
    pub events: Vec<OutputEvent>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub collapsed: bool,
    pub summary: String,
    /// Tags for filtering and categorization
    pub tags: Vec<String>,
    /// Named captures extracted from regex matches
    pub captures: HashMap<String, String>,
    /// Nested child groups
    pub children: Vec<Group>,
    /// Nesting depth (0 = top-level)
    pub depth: usize,
}

#[derive(Debug)]
pub struct GroupedRecording {
    pub recording: Recording,
    pub groups: Vec<Group>,
}

impl GroupedRecording {
    pub fn from_recording(recording: Recording, config: &CommandConfig) -> Self {
        let groups = group_events(&recording.events, config);
        Self { recording, groups }
    }
}

/// Apply transform to lines if one is specified
fn apply_transform(transform: &Option<Transform>, lines: &[String]) -> Vec<String> {
    match transform {
        Some(t) => t.apply(lines),
        None => lines.to_vec(),
    }
}

fn group_events(events: &[OutputEvent], config: &CommandConfig) -> Vec<Group> {
    // First, collect all lines with their timestamps
    let mut all_lines: Vec<(u64, String)> = Vec::new();

    for event in events {
        // Strip ANSI escape codes for matching purposes
        let clean_data = strip_ansi(&event.data);
        for line in clean_data.lines() {
            if !line.trim().is_empty() {
                all_lines.push((event.time_ms, line.to_string()));
            }
        }
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut i = 0;

    while i < all_lines.len() {
        let (time_ms, ref line) = all_lines[i];

        // Try to match against each group config
        let mut matched = false;

        for group_config in &config.groups {
            match &group_config.rule {
                GroupRule::SingleLine { pattern } => {
                    if let Some(captures) = pattern.captures(line) {
                        // Skip ignored groups
                        if group_config.ignore {
                            matched = true;
                            i += 1;
                            break;
                        }

                        let (summary, named_captures) = expand_summary_with_captures(
                            &group_config.summary_template,
                            line,
                            Some(&captures),
                            Some(pattern),
                            &[line.clone()],
                        );

                        // Check if we should bundle with previous group
                        if group_config.bundle {
                            if let Some(last) = groups.last_mut() {
                                if last.name == group_config.name {
                                    // Merge into previous group
                                    last.lines.push(line.clone());
                                    last.events.push(OutputEvent {
                                        time_ms,
                                        data: line.clone(),
                                    });
                                    last.end_ms = time_ms;
                                    // Update summary with bundle count
                                    last.summary = expand_bundle_summary(
                                        group_config.bundle_summary.as_deref(),
                                        &group_config.name,
                                        last.lines.len(),
                                    );
                                    matched = true;
                                    i += 1;
                                    break;
                                }
                            }
                        }

                        let lines_vec = vec![line.clone()];
                        let display_lines = apply_transform(&group_config.transform, &lines_vec);

                        groups.push(Group {
                            name: group_config.name.clone(),
                            color: group_config.color,
                            lines: lines_vec,
                            display_lines,
                            events: vec![OutputEvent {
                                time_ms,
                                data: line.clone(),
                            }],
                            start_ms: time_ms,
                            end_ms: time_ms,
                            collapsed: group_config.collapsed,
                            summary,
                            tags: group_config.tags.clone(),
                            captures: named_captures,
                            children: Vec::new(),
                            depth: 0,
                        });

                        matched = true;
                        i += 1;
                        break;
                    }
                }
                GroupRule::MultiLine { start, end } => {
                    if start.is_match(line) {
                        // Start of a multi-line group
                        let start_captures = start.captures(line);
                        let mut group_lines = vec![line.clone()];
                        let mut group_events = vec![OutputEvent {
                            time_ms,
                            data: line.clone(),
                        }];
                        let start_time = time_ms;
                        let mut end_time = time_ms;

                        i += 1;

                        // Collect lines until we hit the end pattern or another start
                        while i < all_lines.len() {
                            let (next_time, ref next_line) = all_lines[i];

                            // Check if this line starts a new group (of any type)
                            let starts_new_group = config.groups.iter().any(|gc| {
                                match &gc.rule {
                                    GroupRule::SingleLine { pattern } => pattern.is_match(next_line),
                                    GroupRule::MultiLine { start: s, .. } => s.is_match(next_line),
                                }
                            });

                            // Check if we hit the end pattern
                            if end.is_match(next_line) || starts_new_group {
                                break;
                            }

                            group_lines.push(next_line.clone());
                            group_events.push(OutputEvent {
                                time_ms: next_time,
                                data: next_line.clone(),
                            });
                            end_time = next_time;
                            i += 1;
                        }

                        // Skip ignored groups (but still consume the lines)
                        if group_config.ignore {
                            matched = true;
                            break;
                        }

                        let (summary, named_captures) = expand_summary_with_captures(
                            &group_config.summary_template,
                            &group_lines[0],
                            start_captures.as_ref(),
                            Some(start),
                            &group_lines,
                        );

                        // Check if we should bundle with previous group
                        if group_config.bundle {
                            if let Some(last) = groups.last_mut() {
                                if last.name == group_config.name {
                                    // Merge into previous group
                                    let item_count = count_bundle_items(last) + 1;
                                    last.lines.extend(group_lines);
                                    last.events.extend(group_events);
                                    last.end_ms = end_time;
                                    last.summary = expand_bundle_summary(
                                        group_config.bundle_summary.as_deref(),
                                        &group_config.name,
                                        item_count,
                                    );
                                    matched = true;
                                    break;
                                }
                            }
                        }

                        let display_lines = apply_transform(&group_config.transform, &group_lines);

                        // Process child groups if defined
                        let children = if !group_config.children.is_empty() {
                            process_children(&group_lines, &group_events, &group_config.children, 1)
                        } else {
                            Vec::new()
                        };

                        groups.push(Group {
                            name: group_config.name.clone(),
                            color: group_config.color,
                            lines: group_lines,
                            display_lines,
                            events: group_events,
                            start_ms: start_time,
                            end_ms: end_time,
                            collapsed: group_config.collapsed,
                            summary,
                            tags: group_config.tags.clone(),
                            captures: named_captures,
                            children,
                            depth: 0,
                        });

                        matched = true;
                        break;
                    }
                }
            }
        }

        // If no group matched, create an "other" group
        if !matched {
            // Try to merge with previous "other" group if it exists
            if let Some(last) = groups.last_mut() {
                if last.name == "other" {
                    last.lines.push(line.clone());
                    last.display_lines.push(line.clone());
                    last.events.push(OutputEvent {
                        time_ms,
                        data: line.clone(),
                    });
                    last.end_ms = time_ms;
                    last.summary = format!("{} lines", last.lines.len());
                    i += 1;
                    continue;
                }
            }

            // Create new "other" group
            let lines_vec = vec![line.clone()];
            groups.push(Group {
                name: "other".to_string(),
                color: Color::DarkGray,
                lines: lines_vec.clone(),
                display_lines: lines_vec,
                events: vec![OutputEvent {
                    time_ms,
                    data: line.clone(),
                }],
                start_ms: time_ms,
                end_ms: time_ms,
                collapsed: config.default_collapsed,
                summary: "1 line".to_string(),
                tags: Vec::new(),
                captures: HashMap::new(),
                children: Vec::new(),
                depth: 0,
            });
            i += 1;
        }
    }

    groups
}

/// Process child groups within a parent's lines
fn process_children(
    parent_lines: &[String],
    parent_events: &[OutputEvent],
    child_configs: &[crate::config::GroupConfig],
    depth: usize,
) -> Vec<Group> {
    use crate::config::GroupRule;

    let mut children: Vec<Group> = Vec::new();
    let mut i = 0;

    while i < parent_lines.len() {
        let line = &parent_lines[i];
        let event = &parent_events.get(i);
        let time_ms = event.map(|e| e.time_ms).unwrap_or(0);

        let mut matched = false;

        for child_config in child_configs {
            match &child_config.rule {
                GroupRule::SingleLine { pattern } => {
                    if let Some(captures) = pattern.captures(line) {
                        if child_config.ignore {
                            matched = true;
                            i += 1;
                            break;
                        }

                        let (summary, named_captures) = expand_summary_with_captures(
                            &child_config.summary_template,
                            line,
                            Some(&captures),
                            Some(pattern),
                            &[line.clone()],
                        );

                        // Check if we should bundle with previous group
                        if child_config.bundle {
                            if let Some(last) = children.last_mut() {
                                if last.name == child_config.name {
                                    last.lines.push(line.clone());
                                    last.display_lines.push(line.clone());
                                    if let Some(ev) = event {
                                        last.events.push((*ev).clone());
                                    }
                                    last.end_ms = time_ms;
                                    last.summary = expand_bundle_summary(
                                        child_config.bundle_summary.as_deref(),
                                        &child_config.name,
                                        last.lines.len(),
                                    );
                                    matched = true;
                                    i += 1;
                                    break;
                                }
                            }
                        }

                        let lines_vec = vec![line.clone()];
                        let display_lines = apply_transform(&child_config.transform, &lines_vec);

                        children.push(Group {
                            name: child_config.name.clone(),
                            color: child_config.color,
                            lines: lines_vec,
                            display_lines,
                            events: event.map(|e| vec![e.clone()]).unwrap_or_default(),
                            start_ms: time_ms,
                            end_ms: time_ms,
                            collapsed: child_config.collapsed,
                            summary,
                            tags: child_config.tags.clone(),
                            captures: named_captures,
                            children: Vec::new(),
                            depth,
                        });

                        matched = true;
                        i += 1;
                        break;
                    }
                }
                GroupRule::MultiLine { start, end } => {
                    if start.is_match(line) {
                        let start_captures = start.captures(line);
                        let mut group_lines = vec![line.clone()];
                        let mut group_events: Vec<OutputEvent> = event.map(|e| vec![e.clone()]).unwrap_or_default();
                        let start_time = time_ms;
                        let mut end_time = time_ms;

                        i += 1;

                        while i < parent_lines.len() {
                            let next_line = &parent_lines[i];
                            let next_event = parent_events.get(i);
                            let next_time = next_event.map(|e| e.time_ms).unwrap_or(0);

                            if end.is_match(next_line) {
                                break;
                            }

                            // Check if this starts a new child group
                            let starts_new = child_configs.iter().any(|cc| {
                                match &cc.rule {
                                    GroupRule::SingleLine { pattern } => pattern.is_match(next_line),
                                    GroupRule::MultiLine { start: s, .. } => s.is_match(next_line),
                                }
                            });

                            if starts_new {
                                break;
                            }

                            group_lines.push(next_line.clone());
                            if let Some(ev) = next_event {
                                group_events.push(ev.clone());
                            }
                            end_time = next_time;
                            i += 1;
                        }

                        if child_config.ignore {
                            matched = true;
                            break;
                        }

                        let (summary, named_captures) = expand_summary_with_captures(
                            &child_config.summary_template,
                            &group_lines[0],
                            start_captures.as_ref(),
                            Some(start),
                            &group_lines,
                        );

                        let display_lines = apply_transform(&child_config.transform, &group_lines);

                        // Recursively process nested children
                        let nested_children = if !child_config.children.is_empty() {
                            process_children(&group_lines, &group_events, &child_config.children, depth + 1)
                        } else {
                            Vec::new()
                        };

                        children.push(Group {
                            name: child_config.name.clone(),
                            color: child_config.color,
                            lines: group_lines,
                            display_lines,
                            events: group_events,
                            start_ms: start_time,
                            end_ms: end_time,
                            collapsed: child_config.collapsed,
                            summary,
                            tags: child_config.tags.clone(),
                            captures: named_captures,
                            children: nested_children,
                            depth,
                        });

                        matched = true;
                        break;
                    }
                }
            }
        }

        if !matched {
            i += 1;
        }
    }

    children
}

/// Expand bundle summary template, replacing {count} with the item count
fn expand_bundle_summary(template: Option<&str>, group_name: &str, count: usize) -> String {
    match template {
        Some(t) => t.replace("{count}", &count.to_string()),
        None => format!("{} ({} items)", group_name, count),
    }
}

/// Count the number of bundled items in a group (for multi-line groups)
/// This is a heuristic - we count based on how many times the group was merged
fn count_bundle_items(group: &Group) -> usize {
    // For single-line bundles, lines.len() is the count
    // For multi-line bundles, we stored multiple items' lines together
    // We'll use a simple heuristic: check if summary contains a count
    if let Some(count_str) = group.summary.split('(').nth(1) {
        if let Some(num) = count_str.split_whitespace().next() {
            if let Ok(n) = num.parse::<usize>() {
                return n;
            }
        }
    }
    1 // Default to 1 if we can't determine
}

pub fn strip_ansi(s: &str) -> String {
    use std::sync::LazyLock;
    static ANSI_REGEX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]|\x1b\][^\x07]*\x07|\x1bP[^\x1b]*\x1b\\|\x1b[()][0-9A-Z]").unwrap()
    });
    ANSI_REGEX.replace_all(s, "").to_string()
}

impl Group {
    pub fn is_active(&self, position_ms: u64) -> bool {
        position_ms >= self.start_ms && position_ms <= self.end_ms
    }

    pub fn is_past(&self, position_ms: u64) -> bool {
        position_ms > self.end_ms
    }
}
