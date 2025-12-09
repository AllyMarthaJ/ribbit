use crate::config::{CommandConfig, GroupConfig, GroupRule, expand_summary};
use crate::types::{Recording, OutputEvent};
use ratatui::style::Color;

#[derive(Debug)]
pub struct Group {
    pub name: String,
    pub color: Color,
    pub lines: Vec<String>,
    pub events: Vec<OutputEvent>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub collapsed: bool,
    pub summary: String,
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

                        let summary = expand_summary(
                            &group_config.summary_template,
                            line,
                            Some(&captures),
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

                        groups.push(Group {
                            name: group_config.name.clone(),
                            color: group_config.color,
                            lines: vec![line.clone()],
                            events: vec![OutputEvent {
                                time_ms,
                                data: line.clone(),
                            }],
                            start_ms: time_ms,
                            end_ms: time_ms,
                            collapsed: group_config.collapsed,
                            summary,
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

                        let summary = expand_summary(
                            &group_config.summary_template,
                            &group_lines[0],
                            start_captures.as_ref(),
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

                        groups.push(Group {
                            name: group_config.name.clone(),
                            color: group_config.color,
                            lines: group_lines,
                            events: group_events,
                            start_ms: start_time,
                            end_ms: end_time,
                            collapsed: group_config.collapsed,
                            summary,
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
            groups.push(Group {
                name: "other".to_string(),
                color: Color::DarkGray,
                lines: vec![line.clone()],
                events: vec![OutputEvent {
                    time_ms,
                    data: line.clone(),
                }],
                start_ms: time_ms,
                end_ms: time_ms,
                collapsed: config.default_collapsed,
                summary: "1 line".to_string(),
            });
            i += 1;
        }
    }

    groups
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
    let ansi_regex = regex::Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]").unwrap();
    ansi_regex.replace_all(s, "").to_string()
}

impl Group {
    pub fn is_active(&self, position_ms: u64) -> bool {
        position_ms >= self.start_ms && position_ms <= self.end_ms
    }

    pub fn is_past(&self, position_ms: u64) -> bool {
        position_ms > self.end_ms
    }
}
