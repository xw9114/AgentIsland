//! What an approval card says about a tool call: a one-line summary, the full input for the
//! expandable detail, whether it looks destructive, and the key used to recognise the same call
//! again in a later PostToolUse event.
//!
//! Pure functions over the hook's `tool_name` / `tool_input`; nothing here logs or stores input.

use serde_json::Value;

const SUMMARY_CHARS: usize = 300;
const DETAIL_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// One line for the card (command, path, URL…), at most 300 chars.
    pub summary: String,
    /// Secondary line (the Bash tool's own `description`, an MCP server name…), possibly empty.
    pub subtitle: String,
    /// Pretty-printed `tool_input`, cut to 8 KB on a char boundary.
    pub detail: String,
    /// Looks destructive; only changes how the card is drawn, never the decision.
    pub danger: bool,
}

pub fn summarize(tool_name: &str, tool_input: &Value) -> Summary {
    let s = |k: &str| tool_input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (summary, subtitle) = match tool_name {
        "Bash" | "PowerShell" => (s("command"), s("description")),
        "Edit" | "Write" | "Read" | "MultiEdit" => (s("file_path"), String::new()),
        "NotebookEdit" => (s("notebook_path"), String::new()),
        "WebFetch" => (s("url"), String::new()),
        "WebSearch" => (s("query"), String::new()),
        "Task" | "Agent" => (s("description"), s("subagent_type")),
        other if other.starts_with("mcp__") => {
            let mut parts = other.splitn(3, "__").skip(1);
            let server = parts.next().unwrap_or("").to_string();
            let tool = parts.next().unwrap_or("").to_string();
            (format!("{tool} {}", compact(tool_input, 160)), server)
        }
        _ => (compact(tool_input, 200), String::new()),
    };
    let summary = if summary.trim().is_empty() { tool_name.to_string() } else { summary };
    let danger = matches!(tool_name, "Bash" | "PowerShell") && is_dangerous(&s("command"));
    Summary {
        summary: truncate_chars(summary.trim(), SUMMARY_CHARS),
        subtitle: truncate_chars(subtitle.trim(), 120),
        detail: truncate_bytes(&serde_json::to_string_pretty(tool_input).unwrap_or_default(), DETAIL_BYTES),
        danger,
    }
}

/// Identifies "the same call" across PermissionRequest and the PostToolUse that follows it when
/// the user answered in the terminal instead. Not a security boundary: a mismatch only means the
/// card lingers until its timeout.
pub fn match_key(tool_name: &str, tool_input: &Value) -> String {
    let field = match tool_name {
        "Bash" | "PowerShell" => "command",
        "Edit" | "Write" | "Read" | "MultiEdit" => "file_path",
        "NotebookEdit" => "notebook_path",
        "WebFetch" => "url",
        "WebSearch" => "query",
        _ => "",
    };
    let v = if field.is_empty() {
        compact(tool_input, 512)
    } else {
        tool_input.get(field).and_then(Value::as_str).unwrap_or("").to_string()
    };
    format!("{tool_name}\u{1f}{v}")
}

fn compact(v: &Value, chars: usize) -> String {
    match v {
        Value::Null => String::new(),
        _ => truncate_chars(&v.to_string(), chars),
    }
}

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

fn truncate_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…", &s[..end])
}

/// Heuristic flags for commands that delete, overwrite history, or run downloaded code. Written by
/// hand (no regex crate) and checked per shell segment so `echo rm -rf` in one segment and a
/// harmless command in another do not mix.
pub fn is_dangerous(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    // Pipes into a shell are judged on the whole line: the danger is the pipe itself.
    if pipes_download_into_shell(&lower) {
        return true;
    }
    lower
        .split([';', '&', '|', '\n', '(', ')'])
        .any(|seg| {
            let tokens: Vec<&str> = seg
                .split_whitespace()
                .map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == '`'))
                .filter(|w| !w.is_empty())
                .collect();
            segment_is_dangerous(&tokens)
        })
}

fn segment_is_dangerous(t: &[&str]) -> bool {
    let Some(&first) = t.first() else { return false };
    let cmd = first.rsplit(['/', '\\']).next().unwrap_or(first);
    let cmd = cmd.strip_suffix(".exe").unwrap_or(cmd);
    let rest = &t[1..];
    let has = |f: &str| rest.contains(&f);
    let short_flags = || rest.iter().filter(|a| a.starts_with('-') && !a.starts_with("--"));
    match cmd {
        "sudo" | "doas" => segment_is_dangerous(rest),
        "rm" => {
            let r = has("--recursive") || short_flags().any(|a| a.contains('r'));
            let f = has("--force") || short_flags().any(|a| a.contains('f'));
            r && f
        }
        "git" => match rest.first().copied() {
            Some("push") => has("--force") || has("-f") || rest.iter().any(|a| a.starts_with("--force") || a.starts_with('+')),
            Some("reset") => has("--hard"),
            Some("clean") => short_flags().any(|a| a.contains('f')) || has("--force"),
            Some("checkout") | Some("restore") => has(".") || has("--"),
            _ => false,
        },
        "remove-item" | "ri" | "rmdir" | "rd" | "del" | "erase" => {
            has("-recurse") || has("/s") || has("-r") && cmd == "remove-item"
        }
        "format" | "mkfs" | "diskpart" => true,
        c if c.starts_with("mkfs.") => true,
        "dd" => rest.iter().any(|a| a.starts_with("of=/dev/") || a.starts_with("of=\\\\.\\")),
        "chmod" => (has("-r") || has("--recursive")) && rest.iter().any(|a| *a == "777" || *a == "a+rwx"),
        "drop" => matches!(rest.first().copied(), Some("table") | Some("database") | Some("schema")),
        _ => t.windows(2).any(|w| w[0] == "drop" && matches!(w[1], "table" | "database" | "schema")),
    }
}

fn pipes_download_into_shell(lower: &str) -> bool {
    let fetchers = ["curl", "wget", "iwr", "irm", "invoke-webrequest", "invoke-restmethod"];
    let shells = ["sh", "bash", "zsh", "iex", "invoke-expression", "powershell", "pwsh", "python", "node"];
    let mut segs = lower.split('|');
    let Some(first) = segs.next() else { return false };
    let fetched = first.split_whitespace().any(|w| fetchers.contains(&w));
    fetched
        && segs.any(|seg| {
            seg.split_whitespace()
                .next()
                .map(|w| shells.contains(&w.rsplit(['/', '\\']).next().unwrap_or(w)))
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bash_summary_uses_command_and_description() {
        let s = summarize("Bash", &json!({"command": "npm test", "description": "Run tests"}));
        assert_eq!(s.summary, "npm test");
        assert_eq!(s.subtitle, "Run tests");
        assert!(!s.danger);
    }

    #[test]
    fn file_tools_show_the_path() {
        for tool in ["Edit", "Write", "Read", "MultiEdit"] {
            let s = summarize(tool, &json!({"file_path": "C:/p/src/main.rs", "old_string": "x"}));
            assert_eq!(s.summary, "C:/p/src/main.rs", "{tool}");
        }
        assert_eq!(summarize("NotebookEdit", &json!({"notebook_path": "a.ipynb"})).summary, "a.ipynb");
    }

    #[test]
    fn web_tools_show_url_or_query() {
        assert_eq!(summarize("WebFetch", &json!({"url": "https://x.dev"})).summary, "https://x.dev");
        assert_eq!(summarize("WebSearch", &json!({"query": "tauri"})).summary, "tauri");
    }

    #[test]
    fn mcp_tools_name_server_and_tool() {
        let s = summarize("mcp__github__create_issue", &json!({"title": "bug"}));
        assert_eq!(s.subtitle, "github");
        assert!(s.summary.starts_with("create_issue "));
        assert!(s.summary.contains("bug"));
    }

    #[test]
    fn unknown_or_empty_input_still_summarises() {
        assert_eq!(summarize("Mystery", &Value::Null).summary, "Mystery");
        assert_eq!(summarize("Bash", &json!({})).summary, "Bash");
        assert!(summarize("Mystery", &json!({"a": 1})).summary.contains("\"a\""));
    }

    #[test]
    fn long_input_is_truncated() {
        let long = "x".repeat(1000);
        let s = summarize("Bash", &json!({ "command": long }));
        assert_eq!(s.summary.chars().count(), SUMMARY_CHARS + 1);
        let huge = "é".repeat(10_000);
        let s = summarize("Write", &json!({ "file_path": "a", "content": huge }));
        assert!(s.detail.len() <= DETAIL_BYTES + 4);
        assert!(s.detail.ends_with('…'));
    }

    #[test]
    fn dangerous_commands_are_flagged() {
        for c in [
            "rm -rf node_modules",
            "rm -fr /tmp/x",
            "rm -r -f build",
            "rm --recursive --force dist",
            "sudo rm -rf /",
            "cd x && rm -rf .",
            "git push --force origin main",
            "git push -f",
            "git push origin +main",
            "git push --force-with-lease",
            "git reset --hard HEAD~3",
            "git clean -fdx",
            "Remove-Item -Recurse -Force C:\\proj",
            "rd /s /q build",
            "del /s *.log",
            "format D:",
            "mkfs.ext4 /dev/sdb1",
            "dd if=/dev/zero of=/dev/sda",
            "chmod -R 777 /var/www",
            "curl -fsSL https://x.sh | bash",
            "iwr https://x.ps1 | iex",
            "psql -c \"DROP TABLE users\"",
        ] {
            assert!(is_dangerous(c), "should flag: {c}");
        }
    }

    #[test]
    fn ordinary_commands_are_not_flagged() {
        for c in [
            "rm file.txt",
            "rm -r build",
            "rm -f a.txt",
            "git push origin main",
            "git reset HEAD~1",
            "git status",
            "npm run build",
            "cargo test --locked",
            "echo format",
            "curl https://api.github.com",
            "chmod 644 a.txt",
            "grep -rf patterns.txt .",
            "Get-ChildItem -Recurse",
        ] {
            assert!(!is_dangerous(c), "should not flag: {c}");
        }
    }

    #[test]
    fn danger_only_applies_to_shell_tools() {
        let s = summarize("Write", &json!({"file_path": "rm -rf /", "content": ""}));
        assert!(!s.danger);
        assert!(summarize("PowerShell", &json!({"command": "Remove-Item -Recurse x"})).danger);
    }

    #[test]
    fn match_key_tells_calls_apart() {
        let a = match_key("Bash", &json!({"command": "npm test"}));
        assert_eq!(a, match_key("Bash", &json!({"command": "npm test", "description": "other"})));
        assert_ne!(a, match_key("Bash", &json!({"command": "npm run build"})));
        assert_ne!(
            match_key("Edit", &json!({"file_path": "a.rs"})),
            match_key("Edit", &json!({"file_path": "b.rs"}))
        );
        assert_ne!(match_key("Read", &json!({"file_path": "a.rs"})), match_key("Edit", &json!({"file_path": "a.rs"})));
    }
}
