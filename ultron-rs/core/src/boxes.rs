//! The ready-made tool boxes of the "Tools" window: the owner chooses one and gives its key, instead of copying a command.
//! Each is the way its own maker describes. Nothing here is started or asked before the owner adds it.
use crate::mcp::Server;
use serde_json::{json, Value};

/// What the owner still has to give.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Needs {
    Nothing,
    /// it works without one, a free key only lets it do more
    Maybe,
    Key,
    Folder,
}

pub struct Ready {
    pub id: &'static str,
    name: &'static str,
    about: &'static str,
    needs: Needs,
    /// what to write in the empty box
    hint: &'static str,
    /// where the key is
    pub page: &'static str,
    /// an address, or a command; `{}` is the folder
    start: &'static str,
    /// how the key is given; `{}` is the key
    key: &'static str,
    /// a program on this PC that talks to the internet: not used with "Local only"
    online: bool,
}

const BEARER: &str = "Authorization: Bearer {}";
/// The browser that is there already: nothing has to be downloaded.
const BROWSER: &str = if cfg!(windows) { "npx -y @playwright/mcp@latest --browser msedge" } else { "npx -y @playwright/mcp@latest --browser chrome" };
const COMPOSIO: &str = "https://connect.composio.dev/mcp";
const COMPOSIO_KEY: &str = "x-consumer-api-key: {}";
pub const READY: [Ready; 21] = [
    Ready { id: "firecrawl", name: "Firecrawl", about: "Searches the web and reads whole pages.", needs: Needs::Key, hint: "Key (starts with fc-)", page: "https://www.firecrawl.dev/app/api-keys",
            start: "https://mcp.firecrawl.dev/v2/mcp", key: BEARER, online: true },
    Ready { id: "perplexity", name: "Perplexity", about: "Answers from the web of today, with its sources. Its key uses credit you buy there.", needs: Needs::Key, hint: "Key (starts with pplx-)", page: "https://console.perplexity.ai",
            start: "https://api.perplexity.ai/mcp", key: BEARER, online: true },
    Ready { id: "composio", name: "Composio", about: "One key for many apps: Gmail, Slack, Notion, GitHub… You connect each app on its website.", needs: Needs::Key, hint: "Key (starts with ck_)", page: "https://dashboard.composio.dev",
            start: COMPOSIO, key: COMPOSIO_KEY, online: true },
    Ready { id: "instagram", name: "Instagram", about: "Through Composio, as Instagram has no tool box of its own. Only for a Business or Creator account: connect it on Composio's website.", needs: Needs::Key, hint: "Composio key (starts with ck_)", page: "https://dashboard.composio.dev",
            start: COMPOSIO, key: COMPOSIO_KEY, online: true },
    // made by a volunteer: always this version, not whatever comes later
    Ready { id: "discord", name: "Discord", about: "Reads and writes in your servers, as a bot you create and invite. Made by a volunteer, not by Discord. Needs Node.js.", needs: Needs::Key, hint: "The token of your bot", page: "https://discord.com/developers/applications",
            start: "npx -y mcp-discord@1.5.4", key: "DISCORD_TOKEN={}", online: true },
    Ready { id: "heygen", name: "HeyGen", about: "Videos with a talking avatar. Each video uses your HeyGen credit. Needs uv.", needs: Needs::Key, hint: "HeyGen key", page: "https://platform.heygen.com/api-keys",
            start: "uvx heygen-mcp", key: "HEYGEN_API_KEY={}", online: true },
    Ready { id: "notion", name: "Notion", about: "Your Notion pages: finds, reads and writes those you share with the key. Needs Node.js.", needs: Needs::Key, hint: "Key (starts with ntn_)", page: "https://www.notion.so/profile/integrations",
            start: "npx -y @notionhq/notion-mcp-server", key: "NOTION_TOKEN={}", online: true },
    Ready { id: "files", name: "Files", about: "Reads and writes files in one folder, and nowhere else. Needs Node.js.", needs: Needs::Folder, hint: "Folder, like C:\\Notes", page: "",
            start: "npx -y @modelcontextprotocol/server-filesystem {}", key: "", online: false },
    Ready { id: "memory", name: "Memory", about: "A notebook on this PC where the AIs keep facts and how they are linked. Needs Node.js.", needs: Needs::Nothing, hint: "", page: "",
            start: "npx -y @modelcontextprotocol/server-memory", key: "", online: false },
    Ready { id: "browser", name: "Browser", about: "Opens websites in a window of its own and clicks, reads and fills in there. By Microsoft. Needs Node.js, and Edge (Windows) or Chrome.", needs: Needs::Nothing, hint: "", page: "",
            start: BROWSER, key: "", online: true },
    Ready { id: "documents", name: "Documents", about: "Reads PDF, Word, PowerPoint and Excel files, and web pages. By Microsoft. Needs uv.", needs: Needs::Nothing, hint: "", page: "",
            start: "uvx markitdown-mcp", key: "", online: true }, // it opens web addresses too
    // made by a volunteer: always this version. All its tools would be too many for a small brain
    Ready { id: "excel", name: "Excel", about: "Makes and changes Excel files in one folder, without Excel. Made by a volunteer, not by Microsoft. Needs uv.", needs: Needs::Folder, hint: "Folder, like C:\\Budget", page: "",
            start: "uvx excel-mcp-server@2.6.4 stdio --tools workbooks,sheets,data --allow-dir {}", key: "", online: false },
    Ready { id: "github", name: "GitHub", about: "Your projects: code, issues, pull requests. It can do what you tick when you make the key.", needs: Needs::Key, hint: "Key (starts with github_pat_)", page: "https://github.com/settings/personal-access-tokens",
            start: "https://api.githubcopilot.com/mcp/", key: BEARER, online: true },
    Ready { id: "huggingface", name: "Hugging Face", about: "Finds AI models, data and papers. A free key also shows your own.", needs: Needs::Maybe, hint: "Key (starts with hf_), or leave empty", page: "https://huggingface.co/settings/tokens",
            start: "https://huggingface.co/mcp", key: BEARER, online: true },
    Ready { id: "exa", name: "Exa", about: "Searches the web and reads pages. Works without a key; with one it can do more.", needs: Needs::Maybe, hint: "Key, or leave empty", page: "https://dashboard.exa.ai/api-keys",
            start: "https://mcp.exa.ai/mcp", key: BEARER, online: true },
    Ready { id: "tavily", name: "Tavily", about: "Searches the web, made for AIs.", needs: Needs::Key, hint: "Key (starts with tvly-)", page: "https://app.tavily.com",
            start: "https://mcp.tavily.com/mcp/", key: BEARER, online: true },
    Ready { id: "context7", name: "Context7", about: "The newest manuals of programming tools, so the AIs write code that works today. Works without a key; a free one allows more questions.", needs: Needs::Maybe, hint: "Key, or leave empty", page: "https://context7.com/dashboard",
            start: "https://mcp.context7.com/mcp", key: BEARER, online: true },
    Ready { id: "deepwiki", name: "DeepWiki", about: "Explains any public GitHub project. Free, without a key.", needs: Needs::Nothing, hint: "", page: "",
            start: "https://mcp.deepwiki.com/mcp", key: "", online: true },
    Ready { id: "microsoft-learn", name: "Microsoft Learn", about: "Microsoft's own help for Windows, Office, Azure and code. Free, without a key.", needs: Needs::Nothing, hint: "", page: "",
            start: "https://learn.microsoft.com/api/mcp", key: "", online: true },
    Ready { id: "airtable", name: "Airtable", about: "Your Airtable tables: reads and changes what you tick when you make the key.", needs: Needs::Key, hint: "Key (starts with pat)", page: "https://airtable.com/create/tokens",
            start: "https://mcp.airtable.com/mcp", key: BEARER, online: true },
    Ready { id: "elevenlabs", name: "ElevenLabs", about: "Voices, sounds and music, saved on your desktop. Uses your ElevenLabs credit. Needs uv.", needs: Needs::Key, hint: "ElevenLabs key", page: "https://elevenlabs.io/app/settings/api-keys",
            start: "uvx elevenlabs-mcp", key: "ELEVENLABS_API_KEY={}", online: true },
];

pub fn find(id: &str) -> Option<&'static Ready> {
    READY.iter().find(|r| r.id == id)
}

/// For the dashboard.
pub fn list() -> Value {
    json!(READY.iter().map(|r| json!({"id": r.id, "name": r.name, "about": r.about, "hint": r.hint, "page": !r.page.is_empty(), "online": r.online, "secret": matches!(r.needs, Needs::Key | Needs::Maybe)})).collect::<Vec<_>>())
}

impl Ready {
    /// `given`: the key or the folder.
    pub fn server(&self, given: &str) -> Result<Server, &'static str> {
        let mut given = given.trim().trim_matches('"').trim();
        let mut s = Server { name: self.id.into(), on: true, online: self.online, ..Default::default() };
        match self.needs {
            Needs::Nothing => {}
            Needs::Maybe if given.is_empty() => {}
            Needs::Key | Needs::Maybe => {
                // copied together with what stands before it
                given = given.rsplit([' ', '=']).next().unwrap_or("");
                if given.is_empty() { return Err("no_key") }
                if !given.chars().all(|c| c.is_ascii_graphic()) { return Err("bad_key") }
                s.key = self.key.replace("{}", given);
            }
            Needs::Folder => {
                if given.is_empty() { return Err("no_folder") }
                let p = std::path::Path::new(given);
                if !p.is_absolute() || !p.is_dir() { return Err("bad_folder") }
            }
        }
        // the folder stays one word, whatever is in it
        if self.start.contains("://") { s.url = self.start.into() } else { s.command = self.start.split(' ').map(|w| if w == "{}" { given.into() } else { w.into() }).collect() }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_of_them_is_whole() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("my notes");
        std::fs::create_dir(&folder).unwrap();
        for r in &READY {
            let given = match r.needs { Needs::Key | Needs::Maybe => "abc-123_x", Needs::Folder => folder.to_str().unwrap(), Needs::Nothing => "" };
            let s = r.server(given).unwrap();
            assert!(s.url.starts_with("https://") != (s.command.len() > 1), "{}", r.id);
            let keyed = matches!(r.needs, Needs::Key | Needs::Maybe);
            assert_eq!(s.key.contains("abc-123_x"), keyed);
            assert!(!format!("{:?}{}", s.command, s.key).contains("{}"));
            assert_eq!(s.here(), !r.online); // "Local only" leaves out all that goes out, a program too
            assert_eq!(keyed, r.page.starts_with("https://"));
            assert_eq!(READY.iter().filter(|o| o.id == r.id || o.name == r.name).count(), 1);
            assert!(s.url.is_empty() || r.online);
            assert!(crate::boxes::find(r.id).is_some() && !r.about.is_empty());
        }
        let s = find("files").unwrap().server(&format!(" \"{}\" ", folder.display())).unwrap();
        assert_eq!(s.command.last().unwrap(), folder.to_str().unwrap());
    }
    #[test]
    fn a_key_as_it_is_copied() {
        let key = |id: &str, g: &str| find(id).unwrap().server(g).map(|s| s.key);
        assert_eq!(key("firecrawl", " Bearer fc-1 ").unwrap(), "Authorization: Bearer fc-1");
        assert_eq!(key("discord", "DISCORD_TOKEN=a.b").unwrap(), "DISCORD_TOKEN=a.b");
        assert_eq!(key("composio", "ck_1").unwrap(), "x-consumer-api-key: ck_1");
        assert_eq!(key("notion", " ").unwrap_err(), "no_key");
        assert_eq!(key("exa", " ").unwrap(), ""); // it works without one: no empty key is sent
        assert_eq!(key("exa", "k-1").unwrap(), "Authorization: Bearer k-1");
        assert_eq!(key("huggingface", "a\nb").unwrap_err(), "bad_key");
        assert_eq!(key("notion", "a\nPATH=b\nc").unwrap_err(), "bad_key"); // one key, not more settings
        assert_eq!(key("files", "").unwrap_err(), "no_folder");
        assert_eq!(key("files", "Notes").unwrap_err(), "bad_folder");
    }
}
