use std::collections::HashSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use clap::ValueEnum;

const SKILL_MD: &str = include_str!("../skills/pecker/SKILL.md");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ValueEnum)]
pub enum SkillAgent {
    /// Shared Agent Skills format (~/.agents/skills).
    AgentSkills,
    /// Anthropic Claude Code.
    #[value(name = "claude-code", alias = "claude")]
    ClaudeCode,
    /// OpenAI Codex.
    Codex,
    /// Cursor.
    Cursor,
    /// Google Gemini CLI.
    #[value(name = "gemini-cli", alias = "gemini")]
    GeminiCli,
    /// GitHub Copilot.
    #[value(name = "github-copilot", alias = "copilot")]
    GitHubCopilot,
    /// JetBrains Junie.
    Junie,
    /// AWS Kiro.
    Kiro,
    /// OpenCode.
    OpenCode,
}

impl SkillAgent {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::AgentSkills => "Agent Skills",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::GeminiCli => "Gemini CLI",
            Self::GitHubCopilot => "GitHub Copilot",
            Self::Junie => "Junie",
            Self::Kiro => "Kiro",
            Self::OpenCode => "OpenCode",
        }
    }

    fn install_path(self, home: &Path) -> PathBuf {
        match self {
            Self::AgentSkills => home.join(".agents/skills/pecker"),
            Self::ClaudeCode => home.join(".claude/skills/pecker"),
            Self::Codex => home.join(".codex/skills/pecker"),
            Self::Cursor => home.join(".cursor/skills/pecker"),
            Self::GeminiCli => home.join(".gemini/skills/pecker"),
            Self::GitHubCopilot => home.join(".copilot/skills/pecker"),
            Self::Junie => home.join(".junie/skills/pecker"),
            Self::Kiro => home.join(".kiro/skills/pecker"),
            Self::OpenCode => home.join(".config/opencode/skills/pecker"),
        }
    }
}

#[derive(Debug)]
pub struct SkillInstallation {
    pub agent: SkillAgent,
    pub path: PathBuf,
}

pub fn install_skills(requested: &[SkillAgent]) -> io::Result<Vec<SkillInstallation>> {
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not determine home directory",
            )
        })?;
    install_skills_in(&home, requested, |name| env::var_os(name))
}

fn install_skills_in(
    home: &Path,
    requested: &[SkillAgent],
    env_var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> io::Result<Vec<SkillInstallation>> {
    let agents = if requested.is_empty() {
        vec![
            detect_agent(&env_var).unwrap_or(SkillAgent::AgentSkills),
            SkillAgent::ClaudeCode,
        ]
    } else {
        requested.to_vec()
    };
    let mut seen = HashSet::new();
    let mut installations = Vec::new();

    for agent in agents {
        if !seen.insert(agent) {
            continue;
        }
        let path = agent.install_path(home);
        fs::create_dir_all(&path)?;
        let destination = path.join("SKILL.md");
        let temporary = path.join(".SKILL.md.tmp");
        let content = SKILL_MD.replace(
            "version: 0.0.0",
            &format!("version: {}", env!("CARGO_PKG_VERSION")),
        );
        fs::write(&temporary, content)?;
        fs::rename(&temporary, &destination)?;
        installations.push(SkillInstallation { agent, path });
    }

    Ok(installations)
}

fn detect_agent(env_var: &impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<SkillAgent> {
    if let Some(value) = env_var("AI_AGENT") {
        let normalized = normalize_agent(&value.to_string_lossy());
        if let Some(agent) = parse_agent(&normalized) {
            return Some(agent);
        }
    }
    [
        ("CLAUDE_CODE", SkillAgent::ClaudeCode),
        ("CLAUDECODE", SkillAgent::ClaudeCode),
        ("CODEX_SANDBOX", SkillAgent::Codex),
        ("CODEX_CI", SkillAgent::Codex),
        ("CODEX_THREAD_ID", SkillAgent::Codex),
        ("CURSOR_AGENT", SkillAgent::Cursor),
        ("GEMINI_CLI", SkillAgent::GeminiCli),
        ("COPILOT_AGENT", SkillAgent::GitHubCopilot),
        ("OPENCODE_CLIENT", SkillAgent::OpenCode),
        ("OPENCODE", SkillAgent::OpenCode),
    ]
    .into_iter()
    .find_map(|(name, agent)| {
        env_var(name)
            .filter(|value| !value.is_empty())
            .map(|_| agent)
    })
}

fn normalize_agent(value: &str) -> String {
    value
        .trim()
        .split('@')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .split(|character: char| character == '_' || character == '-' || character.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn parse_agent(value: &str) -> Option<SkillAgent> {
    Some(match value {
        "agent-skills" | "agents" => SkillAgent::AgentSkills,
        "claude" | "claude-code" => SkillAgent::ClaudeCode,
        "codex" => SkillAgent::Codex,
        "cursor" | "cursor-cli" => SkillAgent::Cursor,
        "gemini" | "gemini-cli" => SkillAgent::GeminiCli,
        "copilot" | "github-copilot" | "github-copilot-cli" => SkillAgent::GitHubCopilot,
        "junie" => SkillAgent::Junie,
        "kiro" | "kiro-cli" => SkillAgent::Kiro,
        "opencode" => SkillAgent::OpenCode,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn installs_selected_agents_and_injects_version() {
        let home = tempfile::tempdir().unwrap();
        let installations = install_skills_in(
            home.path(),
            &[SkillAgent::Codex, SkillAgent::OpenCode, SkillAgent::Codex],
            |_| None,
        )
        .unwrap();

        assert_eq!(installations.len(), 2);
        for installation in installations {
            let content = fs::read_to_string(installation.path.join("SKILL.md")).unwrap();
            assert!(content.contains("name: pecker"));
            assert!(content.contains(&format!("version: {}", env!("CARGO_PKG_VERSION"))));
            assert!(content.contains("Use Pecker's blocking one-shot workflow"));
            assert!(content.contains("Exit code `0` means the user submitted the review"));
            assert!(content.contains("include a direct, clearly labeled answer"));
        }
    }

    #[test]
    fn detects_the_driving_agent_for_a_bare_install() {
        let home = tempfile::tempdir().unwrap();
        let installations = install_skills_in(home.path(), &[], |name| {
            (name == "CODEX_THREAD_ID").then(|| OsString::from("present"))
        })
        .unwrap();

        assert_eq!(installations.len(), 2);
        assert_eq!(installations[0].agent, SkillAgent::Codex);
        assert!(installations[0].path.ends_with(".codex/skills/pecker"));
        assert_eq!(installations[1].agent, SkillAgent::ClaudeCode);
        assert!(installations[1].path.ends_with(".claude/skills/pecker"));
    }

    #[test]
    fn bare_install_uses_the_shared_agent_skills_format_without_detection() {
        let home = tempfile::tempdir().unwrap();
        let installations = install_skills_in(home.path(), &[], |_| None).unwrap();

        assert_eq!(installations[0].agent, SkillAgent::AgentSkills);
        assert!(installations[0].path.ends_with(".agents/skills/pecker"));
        assert_eq!(installations.len(), 2);
        assert_eq!(installations[1].agent, SkillAgent::ClaudeCode);
    }

    #[test]
    fn detected_claude_installs_once_and_explicit_agents_stay_selective() {
        let home = tempfile::tempdir().unwrap();
        let detected = install_skills_in(home.path(), &[], |name| {
            (name == "CLAUDE_CODE").then(|| OsString::from("1"))
        })
        .unwrap();
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].agent, SkillAgent::ClaudeCode);
        assert!(detected[0].path.join("SKILL.md").exists());
        let explicit = install_skills_in(home.path(), &[SkillAgent::Codex], |_| None).unwrap();
        assert_eq!(explicit.len(), 1);
        assert_eq!(explicit[0].agent, SkillAgent::Codex);
    }
}
