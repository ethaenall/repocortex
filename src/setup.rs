//! `repocortex init`: wire a freshly indexed repository into Claude Code.
//!
//! Writes (merging, never clobbering) two files in the repository:
//! * `.mcp.json` gets an `mcpServers.repocortex` entry for the MCP tools;
//! * `.claude/settings.json` gets a `PreToolUse` hook on `Edit|MultiEdit|Write`
//!   that runs `repocortex hook`, so the agent sees local rankings, tests, hidden
//!   co-change partners and lessons before every edit.
//!
//! Running it again replaces RepoCortex's own entries and leaves every other
//! server, hook and setting untouched.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{json, Map, Value as Json};

fn read_json(path: &Path) -> Result<Json> {
    match std::fs::read_to_string(path) {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => serde_json::from_str(&s).with_context(|| format!("{} is not valid JSON; fix or remove it and rerun", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}

fn write_json(path: &Path, v: &Json) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(v)? + "\n")?;
    Ok(())
}

fn obj(v: &mut Json) -> &mut Map<String, Json> {
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().unwrap()
}

/// Install the MCP server and/or the edit hook into `repo`. `db_rel` is the
/// store path relative to the repository root; `exe` the repocortex binary.
pub fn install(repo: &Path, db_rel: &str, exe: &str, mcp: bool, hook: bool) -> Result<Json> {
    let mut written = Vec::new();
    if mcp {
        let path = repo.join(".mcp.json");
        let mut v = read_json(&path)?;
        let servers = obj(obj(&mut v).entry("mcpServers").or_insert(json!({})));
        servers.insert(
            "repocortex".into(),
            json!({"command": exe, "args": ["mcp", "--db", format!("./{db_rel}")]}),
        );
        write_json(&path, &v)?;
        written.push(path.display().to_string());
    }
    if hook {
        let path = repo.join(".claude").join("settings.json");
        let mut v = read_json(&path)?;
        let hooks = obj(obj(&mut v).entry("hooks").or_insert(json!({})));
        let pre = hooks.entry("PreToolUse").or_insert(json!([]));
        if !pre.is_array() {
            *pre = json!([]);
        }
        let arr = pre.as_array_mut().unwrap();
        // drop our previous entry (if any) so reruns stay idempotent
        for entry in arr.iter_mut() {
            if let Some(hs) = entry.get_mut("hooks").and_then(Json::as_array_mut) {
                hs.retain(|h| !h["command"].as_str().is_some_and(|c| c.contains("repocortex") && c.contains(" hook")));
            }
        }
        arr.retain(|e| e.get("hooks").and_then(Json::as_array).is_none_or(|h| !h.is_empty()));
        arr.push(json!({
            "matcher": "Edit|MultiEdit|Write",
            "hooks": [{
                "type": "command",
                "command": format!("\"{exe}\" hook --db \"$CLAUDE_PROJECT_DIR/{db_rel}\""),
                "timeout": 10
            }]
        }));
        write_json(&path, &v)?;
        written.push(path.display().to_string());
    }
    Ok(json!({"written": written}))
}
