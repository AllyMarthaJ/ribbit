use crate::config::{ConfigFile, get_config_path_for_command};
use crate::grouped::strip_ansi;
use crate::record;
use crate::types::Recording;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Which LLM backend to use
#[derive(Debug)]
pub enum LlmBackend {
    ClaudeCli,
    AnthropicApi { api_key: String },
}

/// Detect which LLM backend is available
fn detect_backend() -> Result<LlmBackend> {
    // Try claude CLI first
    let claude_check = Command::new("claude")
        .arg("--version")
        .output();

    if claude_check.is_ok() {
        return Ok(LlmBackend::ClaudeCli);
    }

    // Fall back to API key
    if let Ok(api_key) = std::env::var("ANTHROPIC_API_KEY") {
        return Ok(LlmBackend::AnthropicApi { api_key });
    }

    anyhow::bail!(
        "No LLM backend available.\n\n\
         To use this feature, either:\n\
         1. Install Claude CLI: https://docs.anthropic.com/en/docs/claude-code\n\
         2. Set ANTHROPIC_API_KEY environment variable"
    )
}

/// Prepare recording output for LLM analysis
fn prepare_output_for_analysis(recording: &Recording) -> String {
    let mut lines: Vec<String> = Vec::new();

    for event in &recording.events {
        let clean = strip_ansi(&event.data);
        for line in clean.lines() {
            let trimmed = line.trim_end();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_string());
            }
        }
    }

    // Deduplicate consecutive identical lines (common in progress indicators)
    let mut deduped: Vec<String> = Vec::new();
    let mut prev: Option<&str> = None;
    let mut repeat_count = 0;

    for line in &lines {
        if Some(line.as_str()) == prev {
            repeat_count += 1;
        } else {
            if repeat_count > 1 {
                deduped.push(format!("  ... ({} more identical lines)", repeat_count - 1));
            }
            deduped.push(line.clone());
            prev = Some(line);
            repeat_count = 1;
        }
    }
    if repeat_count > 1 {
        deduped.push(format!("  ... ({} more identical lines)", repeat_count - 1));
    }

    // Truncate if too long (keep first and last portions)
    const MAX_LINES: usize = 500;
    if deduped.len() > MAX_LINES {
        let head = &deduped[..MAX_LINES / 2];
        let tail = &deduped[deduped.len() - MAX_LINES / 2..];
        let mut truncated = head.to_vec();
        truncated.push(format!("\n... ({} lines omitted) ...\n", deduped.len() - MAX_LINES));
        truncated.extend(tail.iter().cloned());
        return truncated.join("\n");
    }

    deduped.join("\n")
}

/// Build the LLM prompt for analysis
fn build_analysis_prompt(output: &str, command_name: &str) -> String {
    format!(r#"You are analyzing terminal output from a command-line tool to generate a configuration file for "ribbit", a terminal recording replay tool.

The configuration file defines "groups" that organize terminal output into collapsible sections during replay. Each group has:
- name: A short identifier for the group type (lowercase, no spaces)
- color: A color name (red, green, blue, cyan, yellow, magenta, white, gray)
- pattern: A regex that matches single-line output (use this OR start/end, not both)
- start/end: Regexes for multi-line sections (use this OR pattern, not both)
- summary: A template for the collapsed view. Can use:
  - {{first_line}}: The first line of the group
  - {{line_count}}: Number of lines
  - $0: The full matched line
  - $1-$9: Capture groups from the regex
- collapsed: Optional boolean (default true)
- bundle: Optional boolean - if true, consecutive matches are merged into one group
- bundle_summary: Summary template for bundled groups, use {{count}} for number of items
- ignore: Optional boolean - if true, matches are consumed but not shown (for noisy output like progress bars)

IMPORTANT RULES:
1. Regexes must be valid Rust regex syntax
2. Double-escape backslashes in YAML: use \\\\ for a literal backslash, \\s for whitespace, etc.
3. Use capture groups () to extract useful information for summaries
4. Prefer specific patterns over generic ones
5. Order groups from most specific to least specific (errors before general output)
6. Use multi-line (start/end) for sections with consistent delimiters like compiler errors or test output blocks

Example configuration:

```yaml
default_collapsed: true
groups:
  - name: error
    color: red
    start: "^error(\\[.*\\])?:"
    end: "^\\s*$"
    summary: "{{first_line}}"
    collapsed: false
  - name: warning
    color: yellow
    start: "^warning(\\[.*\\])?:"
    end: "^\\s*$"
    summary: "{{first_line}}"
  - name: test_pass
    color: green
    pattern: "^\\s*(PASS|ok)\\s+(.+)$"
    summary: "$0"
  - name: test_fail
    color: red
    pattern: "^\\s*(FAIL|FAILED)\\s+(.+)$"
    summary: "$0"
    collapsed: false
  - name: compiling
    color: cyan
    pattern: "^\\s*Compiling\\s+(\\S+)\\s+v(\\S+)"
    summary: "Compiling $1 v$2"
    bundle: true
    bundle_summary: "Compiled {{count}} crates"
```

Here is the terminal output from running `{command_name}`:

---
{output}
---

Analyze this output and generate a YAML configuration that:
1. Groups related lines together (e.g., test results, compilation output, warnings, errors)
2. Uses appropriate colors (green for success, red for errors, yellow for warnings, cyan for info)
3. Creates meaningful summaries that give context at a glance
4. Identifies repeating patterns that benefit from grouping
5. Keeps errors and failures expanded (collapsed: false)
6. Uses bundle: true for groups that appear many times consecutively (like "Compiling" or "Downloading" lines)
7. Uses ignore: true for noisy output like progress bars that update frequently

Return ONLY the YAML configuration, no explanation. Start with ```yaml and end with ```.
"#, command_name = command_name, output = output)
}

/// Extract YAML from LLM response (handles markdown code blocks)
fn extract_yaml(response: &str) -> Result<String> {
    // Look for ```yaml ... ``` block
    if let Some(start) = response.find("```yaml") {
        let yaml_start = start + 7;
        if let Some(end) = response[yaml_start..].find("```") {
            return Ok(response[yaml_start..yaml_start + end].trim().to_string());
        }
    }

    // Try to find ``` block without language specifier
    if let Some(start) = response.find("```") {
        let yaml_start = start + 3;
        // Skip language identifier if present
        let content_start = if let Some(newline_pos) = response[yaml_start..].find('\n') {
            yaml_start + newline_pos + 1
        } else {
            yaml_start
        };
        if let Some(end) = response[content_start..].find("```") {
            return Ok(response[content_start..content_start + end].trim().to_string());
        }
    }

    // Assume the whole response is YAML
    Ok(response.trim().to_string())
}

/// Validate that all regexes in the config compile
fn validate_config(config: &ConfigFile) -> Result<()> {
    for group in &config.groups {
        if let Some(ref pattern) = group.pattern {
            regex::Regex::new(pattern)
                .with_context(|| format!("Invalid regex in group '{}' pattern: {}", group.name, pattern))?;
        }
        if let Some(ref start) = group.start {
            regex::Regex::new(start)
                .with_context(|| format!("Invalid regex in group '{}' start: {}", group.name, start))?;
        }
        if let Some(ref end) = group.end {
            regex::Regex::new(end)
                .with_context(|| format!("Invalid regex in group '{}' end: {}", group.name, end))?;
        }
    }
    Ok(())
}

/// Call claude CLI
fn call_claude_cli(prompt: &str) -> Result<String> {
    let output = Command::new("claude")
        .args(["-p", prompt, "--output-format", "text"])
        .output()
        .with_context(|| "Failed to run claude CLI")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("claude CLI failed: {}", stderr);
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Call Anthropic API directly
fn call_anthropic_api(prompt: &str, api_key: &str) -> Result<String> {
    let client = reqwest::blocking::Client::new();

    let response = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-20250514",
            "max_tokens": 4096,
            "messages": [{
                "role": "user",
                "content": prompt
            }]
        }))
        .send()
        .with_context(|| "Failed to send API request")?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        anyhow::bail!("API returned {}: {}", status, body);
    }

    let json: serde_json::Value = response.json()
        .with_context(|| "Failed to parse API response")?;

    json["content"][0]["text"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("Unexpected API response format"))
}

/// Call LLM with the appropriate backend
fn call_llm(backend: &LlmBackend, prompt: &str) -> Result<String> {
    match backend {
        LlmBackend::ClaudeCli => call_claude_cli(prompt),
        LlmBackend::AnthropicApi { api_key } => call_anthropic_api(prompt, api_key),
    }
}

/// Analyze a recording and generate a config
fn analyze_recording(recording: &Recording) -> Result<ConfigFile> {
    let backend = detect_backend()?;

    let backend_name = match &backend {
        LlmBackend::ClaudeCli => "claude CLI",
        LlmBackend::AnthropicApi { .. } => "Anthropic API",
    };
    eprintln!("Using LLM backend: {}", backend_name);

    let command_name = recording.command.first()
        .map(|s| s.as_str())
        .unwrap_or("unknown");

    let output = prepare_output_for_analysis(recording);
    let prompt = build_analysis_prompt(&output, command_name);

    eprintln!("Analyzing output patterns...");
    let response = call_llm(&backend, &prompt)?;

    let yaml_str = extract_yaml(&response)
        .with_context(|| "Failed to extract YAML from LLM response")?;

    let config: ConfigFile = serde_yaml::from_str(&yaml_str)
        .with_context(|| format!("Failed to parse generated YAML:\n{}", yaml_str))?;

    validate_config(&config)?;

    Ok(config)
}

/// Save config to file
fn save_config(config: &ConfigFile, command_name: &str, output_path: Option<&PathBuf>) -> Result<PathBuf> {
    let path = match output_path {
        Some(p) => p.clone(),
        None => get_config_path_for_command(command_name)?,
    };

    let yaml = serde_yaml::to_string(config)
        .with_context(|| "Failed to serialize config to YAML")?;

    std::fs::write(&path, &yaml)
        .with_context(|| format!("Failed to write config to {}", path.display()))?;

    Ok(path)
}

/// Run the analyze command
pub fn run_analyze(recording_path: &Path, output: Option<&PathBuf>, dry_run: bool) -> Result<()> {
    eprintln!("Loading recording from {}...", recording_path.display());

    let recording = Recording::load(&recording_path.to_path_buf())
        .with_context(|| format!("Failed to load recording from {}", recording_path.display()))?;

    let command_name = recording.command.first()
        .map(|s| s.as_str())
        .unwrap_or("unknown");

    eprintln!("  Command: {}", recording.command.join(" "));
    eprintln!("  Duration: {:.1}s", recording.duration_ms as f64 / 1000.0);
    eprintln!("  Events: {}", recording.events.len());
    eprintln!();

    let config = analyze_recording(&recording)?;

    let yaml = serde_yaml::to_string(&config)?;
    eprintln!("\nGenerated configuration:");
    eprintln!("----------------------------------------");
    println!("{}", yaml);
    eprintln!("----------------------------------------");

    if dry_run {
        eprintln!("\n(Dry run - config not saved)");
    } else {
        let saved_path = save_config(&config, command_name, output)?;
        eprintln!("\nConfig saved to: {}", saved_path.display());
        eprintln!("\nTry it out:");
        eprintln!("  ribbit replay {}", recording_path.display());
    }

    Ok(())
}

/// Run the init command (record then analyze)
pub fn run_init(command: &[String], output: Option<&PathBuf>) -> Result<()> {
    if command.is_empty() {
        anyhow::bail!("No command specified. Usage: ribbit init -- <command> [args...]");
    }

    eprintln!("Recording {}...\n", command.join(" "));

    // Run the recording
    let result = record::run(command)?;

    eprintln!();

    // Now analyze it
    run_analyze(&result.path, output, false)
}
