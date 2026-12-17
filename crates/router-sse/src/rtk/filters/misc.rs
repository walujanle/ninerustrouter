//! The log, truncation, numbered-read and build-output filters.

use std::sync::LazyLock;

use regex::Regex;

use super::{SMART_TRUNCATE_HEAD, SMART_TRUNCATE_MIN_LINES, SMART_TRUNCATE_TAIL};

/// Collapse repeated log lines and blank-line runs.
pub fn dedup_log(input: &str) -> String {
    let lines: Vec<&str> = input.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut prev: Option<&str> = None;
    let mut run_count = 0usize;
    let mut blank_streak = 0usize;

    for line in lines {
        if line.trim().is_empty() {
            if blank_streak < 1 {
                out.push(line.to_string());
            }
            blank_streak += 1;
            if prev.is_some() && run_count > 1 {
                out.push(format!("  ... ({} duplicate lines)", run_count - 1));
            }
            prev = None;
            run_count = 0;
            continue;
        }
        blank_streak = 0;
        if prev == Some(line) {
            run_count += 1;
            continue;
        }
        if prev.is_some() && run_count > 1 {
            out.push(format!("  ... ({} duplicate lines)", run_count - 1));
        }
        out.push(line.to_string());
        prev = Some(line);
        run_count = 1;
    }
    if prev.is_some() && run_count > 1 {
        out.push(format!("  ... ({} duplicate lines)", run_count - 1));
    }
    out.join("\n")
}

/// `smartTruncate(input)`.
pub fn smart_truncate(input: &str) -> String {
    let lines: Vec<&str> = input.split('\n').collect();
    if lines.len() < SMART_TRUNCATE_MIN_LINES {
        return input.to_string();
    }
    let head = &lines[..SMART_TRUNCATE_HEAD];
    let tail = &lines[lines.len() - SMART_TRUNCATE_TAIL..];
    let cut = lines.len() - head.len() - tail.len();
    let mut out: Vec<&str> = head.to_vec();
    // The cut marker is owned; build the tail into a Vec<String> join instead.
    let mut pieces: Vec<String> = out.drain(..).map(str::to_string).collect();
    pieces.push(format!("... +{cut} lines truncated"));
    pieces.extend(tail.iter().map(|s| s.to_string()));
    pieces.join("\n")
}

/// `READ_NUMBERED_LINE_RE`.
static READ_NUMBERED_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\d+\|").expect("static pattern"));

/// `readNumbered(input)`. The hit-ratio shape check lives in autodetect; here we
/// only truncate.
pub fn read_numbered(input: &str) -> String {
    let lines: Vec<&str> = input.split('\n').collect();
    if lines.len() < SMART_TRUNCATE_MIN_LINES {
        return input.to_string();
    }
    let head = &lines[..SMART_TRUNCATE_HEAD];
    let tail = &lines[lines.len() - SMART_TRUNCATE_TAIL..];
    let cut = lines.len() - head.len() - tail.len();
    let mut pieces: Vec<String> = head.iter().map(|s| s.to_string()).collect();
    pieces.push(format!("... +{cut} lines truncated (file continues)"));
    pieces.extend(tail.iter().map(|s| s.to_string()));
    pieces.join("\n")
}

/// `READ_NUMBERED_LINE_RE`, exposed for autodetect.
pub fn is_line_numbered_line(line: &str) -> bool {
    READ_NUMBERED_LINE_RE.is_match(line)
}

/// Collapse consecutive build progress messages while keeping diagnostics in order.
pub fn build_output(input: &str) -> String {
    fn progress(line: &str) -> Option<&'static str> {
        let line = line.trim_start();
        if line.starts_with("Compiling ") {
            Some("Compiled")
        } else if line.starts_with("Downloading ") {
            Some("Downloaded")
        } else if line.starts_with("npm warn deprecated ") {
            Some("Deprecated")
        } else {
            None
        }
    }

    let mut lines = input.split('\n').peekable();
    let mut output = Vec::new();
    while let Some(line) = lines.next() {
        let Some(kind) = progress(line) else {
            output.push(std::borrow::Cow::Borrowed(line));
            continue;
        };
        let mut count = 1;
        let mut last = line;
        while let Some(next) = lines.next_if(|next| progress(next) == Some(kind)) {
            last = next;
            count += 1;
        }
        if count >= 3 {
            let summary = if kind == "Deprecated" {
                format!(
                    "{line}\n... +{} more deprecated packages\n{last}",
                    count - 2
                )
            } else {
                format!("{kind} {count} packages")
            };
            output.push(std::borrow::Cow::Owned(summary));
        } else {
            output.push(std::borrow::Cow::Borrowed(line));
            if count == 2 {
                output.push(std::borrow::Cow::Borrowed(last));
            }
        }
    }
    output.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_log_collapses_consecutive_duplicates() {
        let mut input = vec!["repeated log line A"; 20].join("\n");
        input.push_str("\nunique\n");
        input.push_str(&["another dup"; 10].join("\n"));
        let out = dedup_log(&input);
        assert!(out.contains("repeated log line A"));
        assert!(out.contains("duplicate lines"));
        assert!(out.len() < input.len());
    }

    #[test]
    fn smart_truncate_keeps_head_and_tail() {
        let lines: Vec<String> = (0..400).map(|i| format!("line {i}")).collect();
        let input = lines.join("\n");
        let out = smart_truncate(&input);
        assert!(out.contains("line 0"));
        assert!(out.contains("line 399"));
        assert!(out.contains("lines truncated"));
        assert!(out.len() < input.len());
    }

    #[test]
    fn smart_truncate_passes_small_input() {
        let input = (0..10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(smart_truncate(&input), input);
    }

    #[test]
    fn read_numbered_compacts_long_dump() {
        let lines: Vec<String> = (1..=400).map(|i| format!("  {i}|content {i}")).collect();
        let input = lines.join("\n");
        let out = read_numbered(&input);
        assert!(out.contains("1|content 1"));
        assert!(out.contains("400|content 400"));
        assert!(out.contains("lines truncated"));
        assert!(out.len() < input.len());
    }

    #[test]
    fn build_output_keeps_errors_and_summary() {
        let mut lines = Vec::new();
        for i in 1..=20 {
            lines.push(format!("   Compiling package-{i} v1.0.{i}"));
        }
        lines.push(
            "    Finished `dev` profile [unoptimized + debuginfo] target(s) in 12.34s".into(),
        );
        let input = lines.join("\n");
        let out = build_output(&input);
        assert!(out.contains("Compiled 20 packages"));
        assert!(out.contains("Finished"));
        assert!(out.len() < input.len());
    }

    #[test]
    fn build_output_keeps_npm_errors_and_deprecations() {
        let input = [
            "npm warn deprecated har-validator@5.1.5: this library is no longer supported",
            "npm warn deprecated uuid@3.4.0: uuid@10 and below is no longer supported",
            "npm warn deprecated request@2.88.2: request has been deprecated",
            "npm warn deprecated inflight@1.0.6: This module is not supported",
            "added 47 packages, and audited 48 packages in 13s",
            "4 vulnerabilities (2 moderate, 2 critical)",
        ]
        .join("\n");
        let out = build_output(&input);
        assert!(out.contains("more deprecated packages"));
        assert!(out.contains("added 47 packages"));
    }
}
