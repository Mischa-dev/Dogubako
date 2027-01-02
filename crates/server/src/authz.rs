//! Authorization: roles, per-principal policies and token scopes.
//!
//! Effective access = principal policy ∩ token scope (when authenticating
//! with a scoped API token). The result is enforced inside the engine for
//! every invocation, regardless of interface (UI, HTTP, MCP).

use dogubako_core::policy::PermissionSet;
use dogubako_core::spec::{Permission, ToolSpec};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Admin,
    User,
    Agent,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "owner" => Some(Role::Owner),
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            "agent" => Some(Role::Agent),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::User => "user",
            Role::Agent => "agent",
        }
    }
    pub fn is_admin(&self) -> bool {
        matches!(self, Role::Owner | Role::Admin)
    }
}

/// What a principal (or a token) may do.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Policy {
    /// Allowed tool patterns: `*`, `image.*`, `video.compress`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Denied tool patterns (override allow).
    #[serde(default)]
    pub deny: Vec<String>,
    /// Extra capabilities (network, host_fs_read, ...).
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_jobs: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_upload_mb: Option<u64>,
    /// MCP discovery mode override ("full" / "compact").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_discovery: Option<String>,
}

/// Whether an allow rule covers `spec`, under its own id or under one of
/// the ids it replaced (`audio.*` granted `audio.extract_from_video`, now
/// `video.extract_audio`; `dev.hash` grants `files.hash`).
pub fn pattern_matches(pattern: &str, spec: &ToolSpec) -> bool {
    identities(spec).any(|i| matches_as(pattern, spec, i))
}

/// The names a tool can be granted under: its own id, then each retired id
/// it replaced that was not a narrower view of it (a grant for `system.cpu`
/// must not open every System Info section).
fn identities(spec: &ToolSpec) -> impl Iterator<Item = Option<&'static str>> + '_ {
    std::iter::once(None).chain(
        dogubako_core::aliases::retired_for(&spec.id)
            .filter(|old| !dogubako_core::aliases::narrows(old))
            .map(Some),
    )
}

/// Whether `pattern` names `spec` as itself (`None`) or as retired id `old`.
fn matches_as(pattern: &str, spec: &ToolSpec, ident: Option<&str>) -> bool {
    let p = pattern.trim();
    if p == "*" {
        return true;
    }
    let (id, cat) = match ident {
        None => (spec.id.as_str(), spec.category.id()),
        Some(old) => (old, old.split('.').next().unwrap_or("")),
    };
    if let Some(c) = p.strip_prefix("category:") {
        return cat == c;
    }
    if let Some(prefix) = p.strip_suffix(".*") {
        return id.starts_with(&format!("{prefix}.")) || cat == prefix;
    }
    id == p || ident.is_some_and(|old| dogubako_core::aliases::mcp_name(old) == p)
}

/// A deny rule that covers the tool under any id it ever had, narrower
/// retired views included, always applies. A merged tool's later tasks are
/// not retired views here: each run is checked as its task's own tool, and
/// only the merged tool's exact id blocks them all.
fn deny_matches(pattern: &str, spec: &ToolSpec) -> bool {
    matches_as(pattern, spec, None)
        || dogubako_core::merged::denies_whole(pattern, &spec.id)
        || dogubako_core::aliases::retired_for(&spec.id)
            // A merged tool's tasks are checked as their own tools.
            .filter(|old| dogubako_core::merged::retired(old).is_none())
            .any(|old| matches_as(pattern, spec, Some(old)))
}

impl Policy {
    /// Defaults by role (least privilege for agents: nothing).
    pub fn for_role(role: Role) -> Policy {
        match role {
            Role::Owner | Role::Admin => Policy {
                allow: vec!["*".into()],
                permissions: Permission::ALL.to_vec(),
                ..Default::default()
            },
            Role::User => Policy {
                allow: vec!["*".into()],
                permissions: vec![Permission::Network],
                ..Default::default()
            },
            Role::Agent => Policy::default(),
        }
    }

    pub fn allows_tool(&self, spec: &ToolSpec) -> bool {
        identities(spec).any(|i| self.allows_as(spec, i))
    }

    /// `allows_tool` under one of the tool's names (see `identities`).
    fn allows_as(&self, spec: &ToolSpec, ident: Option<&str>) -> bool {
        self.allow.iter().any(|p| matches_as(p, spec, ident))
            && !self.deny.iter().any(|p| deny_matches(p, spec))
    }

    pub fn validate(&self) -> Result<(), String> {
        for p in self.allow.iter().chain(self.deny.iter()) {
            let ok = p == "*"
                || p.strip_prefix("category:")
                    .map(|c| dogubako_core::spec::Category::parse(c).is_some())
                    .unwrap_or(false)
                || p.chars().all(|c| {
                    c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || matches!(c, '.' | '_' | '-' | '*')
                });
            if !ok {
                return Err(format!("invalid tool pattern '{p}'"));
            }
        }
        if let Some(m) = &self.mcp_discovery {
            if m != "full" && m != "compact" {
                return Err("mcp_discovery must be 'full' or 'compact'".into());
            }
        }
        Ok(())
    }
}

/// An authenticated caller.
#[derive(Debug, Clone, Serialize)]
pub struct Principal {
    pub user_id: String,
    pub username: String,
    pub role: Role,
    pub policy: Policy,
    /// Scope of the API token used, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_scope: Option<Policy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_id: Option<String>,
    /// "session", "token" or "none" (auth disabled).
    pub via: &'static str,
    #[serde(skip)]
    pub csrf: Option<String>,
}

impl Principal {
    /// Administrative access requires an admin role and no token scope:
    /// a scoped token never carries admin rights, even with `allow: ["*"]`,
    /// so it cannot be used to mint an unrestricted token.
    pub fn is_admin(&self) -> bool {
        self.role.is_admin() && self.token_scope.is_none()
    }

    /// The author a dev tool installed by this principal is recorded under:
    /// the token for token requests, else the user (the local owner when
    /// auth is off).
    pub fn author_key(&self) -> String {
        match (&self.token_id, self.via) {
            (Some(t), _) => format!("token:{t}"),
            (None, "none") => dogubako_core::manifest::LOCAL_AUTHOR.into(),
            (None, _) => format!("user:{}", self.user_id),
        }
    }

    /// Dev tools are visible only to their author. Hand-placed ones
    /// (author `local`) belong to the owner signed in as a human.
    pub fn is_author(&self, spec: &ToolSpec) -> bool {
        self.is_author_key(spec.author.as_deref())
    }

    /// Whether a dev tool recorded as installed by `author` is this principal's.
    pub fn is_author_key(&self, author: Option<&str>) -> bool {
        let author = author.unwrap_or(dogubako_core::manifest::LOCAL_AUTHOR);
        author == self.author_key()
            || (author == dogubako_core::manifest::LOCAL_AUTHOR
                && self.role == Role::Owner
                && self.token_id.is_none())
    }

    /// A human owner or admin signed in (or the local owner), never a token:
    /// who may promote a dev tool to trusted.
    pub fn is_human_admin(&self) -> bool {
        self.is_admin() && self.token_id.is_none() && matches!(self.via, "session" | "none")
    }

    /// `can_use` for a call made by tool id `requested`: a grant for a
    /// narrower retired id (`system.cpu`) admits a call by that id, which runs
    /// only its own operation; deny rules for the new tool still apply.
    ///
    /// `spec` is what the call runs: for a merged tool, the chosen task's own
    /// spec ([`dogubako_core::tool::Tool::spec_for`]), so a grant for
    /// `pdf.protect` does not run its Remove password task and `dev.*` does
    /// not run the Hexdump task that came from `files.hexdump`.
    pub fn can_use_via(&self, spec: &ToolSpec, requested: &str) -> bool {
        if self.can_run(spec) {
            return true;
        }
        let Some(old) = dogubako_core::aliases::narrow_grant(requested, &spec.id) else {
            return false;
        };
        let mut narrow = spec.clone();
        narrow.id = old.to_string();
        let denied = |p: &Policy| p.deny.iter().any(|d| deny_matches(d, spec));
        self.can_run(&narrow)
            && !denied(&self.policy)
            && !self.token_scope.as_ref().is_some_and(denied)
    }

    /// Whether the tool is offered to this principal: it may run the tool,
    /// or, for a merged tool, at least one of its tasks (each task checked
    /// as its own tool). Runs check the chosen task with [`Self::can_use_via`].
    pub fn can_use(&self, spec: &ToolSpec) -> bool {
        self.can_run(spec)
            || dogubako_core::merged::task_views(spec)
                .iter()
                .any(|v| self.can_run(v))
    }

    /// Whether the principal may run `spec` itself (a merged tool's first
    /// task, or one task's own spec).
    fn can_run(&self, spec: &ToolSpec) -> bool {
        if spec.dev && !self.is_author(spec) {
            return false;
        }
        // Account and token must grant the tool under the same name: an
        // account allowed `audio.*` with a token scoped to `video.*` never
        // had a retired tool both allowed. A token that names this tool by
        // its exact id selected it, so any grant the account has will do.
        let Some(t) = self.token_scope.as_ref() else {
            return self.policy.allows_tool(spec);
        };
        let selected = t.allow.iter().any(|p| p.trim() == spec.id)
            && !t.deny.iter().any(|p| deny_matches(p, spec));
        (selected && self.policy.allows_tool(spec))
            || identities(spec).any(|i| self.policy.allows_as(spec, i) && t.allows_as(spec, i))
    }

    /// Granted capabilities, intersected with the token scope and with what
    /// the instance enables (host fs only when roots are configured).
    pub fn permissions(&self, host_fs_enabled: bool) -> PermissionSet {
        PermissionSet::from_iter(self.policy.permissions.iter().copied().filter(|p| {
            let instance_ok =
                host_fs_enabled || !matches!(p, Permission::HostFsRead | Permission::HostFsWrite);
            let token_ok = self
                .token_scope
                .as_ref()
                .map(|t| t.permissions.contains(p))
                .unwrap_or(true);
            instance_ok && token_ok
        }))
    }

    /// Concurrent-job limit of the user (shared by all their sessions and
    /// tokens).
    pub fn concurrency(&self, default: usize) -> usize {
        self.policy.max_concurrent_jobs.unwrap_or(default).max(1)
    }

    /// An additional, narrower concurrent-job limit set on the token scope
    /// (never wider than the user's own limit).
    pub fn token_concurrency(&self, default: usize) -> Option<usize> {
        self.token_scope
            .as_ref()
            .and_then(|t| t.max_concurrent_jobs)
            .map(|n| n.clamp(1, self.concurrency(default)))
    }

    /// Storage quota: the user's quota, narrowed by the token scope.
    pub fn quota_bytes(&self, default_mb: u64) -> u64 {
        let mb = self.policy.quota_mb.unwrap_or(default_mb);
        let mb = match self.token_scope.as_ref().and_then(|t| t.quota_mb) {
            Some(t) => mb.min(t),
            None => mb,
        };
        mb.saturating_mul(1024 * 1024)
    }

    /// Upload limit: the instance limit, narrowed by the user's policy and
    /// the token scope.
    pub fn max_upload_bytes(&self, default_mb: u64) -> u64 {
        let mut mb = self
            .policy
            .max_upload_mb
            .unwrap_or(default_mb)
            .min(default_mb);
        if let Some(t) = self.token_scope.as_ref().and_then(|t| t.max_upload_mb) {
            mb = mb.min(t);
        }
        mb.saturating_mul(1024 * 1024)
    }

    pub fn mcp_discovery(&self) -> Option<&str> {
        self.token_scope
            .as_ref()
            .and_then(|t| t.mcp_discovery.as_deref())
            .or(self.policy.mcp_discovery.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dogubako_core::spec::Category;

    fn spec(id: &str, cat: Category) -> ToolSpec {
        ToolSpec::new(id, id, cat)
    }

    #[test]
    fn patterns() {
        let s = spec("image.convert", Category::Image);
        assert!(pattern_matches("*", &s));
        assert!(pattern_matches("image.*", &s));
        assert!(pattern_matches("category:image", &s));
        assert!(pattern_matches("image.convert", &s));
        assert!(!pattern_matches("image.conv", &s));
        assert!(!pattern_matches("video.*", &s));
    }

    #[test]
    fn retired_ids_in_rules() {
        let hash = spec("files.hash", Category::Files);
        assert!(pattern_matches("dev.hash", &hash));
        assert!(deny_matches("dev.hash", &hash));
        // Wildcards and categories that covered a retired id still do.
        assert!(pattern_matches("dev.*", &hash));
        assert!(pattern_matches("category:dev", &hash));
        assert!(deny_matches("dev.*", &hash));
        assert!(deny_matches("dev_hash", &hash));
        let video = spec("video.extract_audio", Category::Video);
        assert!(pattern_matches("audio.*", &video));
        assert!(!pattern_matches("text.*", &hash));
        // A grant for one system view does not open every section.
        let sys = spec("system.overview", Category::System);
        assert!(!pattern_matches("system.cpu", &sys));
        assert!(deny_matches("system.cpu", &sys));
        let archive = spec("files.archive_extract", Category::Files);
        assert!(!pattern_matches("files.archive_list", &archive));
    }

    fn agent(allow: &[&str], deny: &[&str]) -> Principal {
        Principal {
            user_id: "a".into(),
            username: "bot".into(),
            role: Role::Agent,
            policy: Policy {
                allow: allow.iter().map(|s| s.to_string()).collect(),
                deny: deny.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            token_scope: None,
            token_id: None,
            via: "token",
            csrf: None,
        }
    }

    /// Runs of a merged tool are checked as the chosen task's own tool
    /// (`Tool::spec_for` hands over that task's spec), so every rule means
    /// what it meant before the merge.
    #[test]
    fn merged_tasks_are_authorized_as_their_own_tools() {
        let protect = spec("pdf.protect", Category::Pdf);
        let unlock = spec("pdf.unlock", Category::Pdf);
        let p = agent(&["pdf.protect"], &[]);
        assert!(p.can_use_via(&protect, "pdf.protect"));
        assert!(!p.can_use_via(&unlock, "pdf.protect"));
        assert!(!p.can_use_via(&unlock, "pdf.unlock"));
        // A wildcard of the merged tool's category does not reach a task
        // that came from another category.
        let hexdump = spec("files.hexdump", Category::Files);
        let dev = agent(&["dev.*"], &[]);
        assert!(!dev.can_use_via(&hexdump, "dev.base64"));
        assert!(dev.can_use_via(&spec("dev.base64", Category::Dev), "dev.base64"));
        let files = agent(&["category:files"], &[]);
        assert!(files.can_use_via(&hexdump, "files.hexdump"));
        assert!(files.can_use_via(&hexdump, "dev.base64"));
        let compose = spec("design.compose", Category::Design);
        assert!(!agent(&["image.*"], &[]).can_use_via(&compose, "image.watermark"));
        let audio_info = spec("audio.info", Category::Audio);
        assert!(!agent(&["video.*"], &[]).can_use_via(&audio_info, "video.info"));
        assert!(agent(&["audio.info"], &[]).can_use_via(&audio_info, "video.info"));
    }

    #[test]
    fn deny_rules_block_only_what_they_named() {
        // Denying the old unlock tool leaves adding passwords alone.
        let p = agent(&["*"], &["pdf.unlock"]);
        assert!(p.can_use_via(&spec("pdf.protect", Category::Pdf), "pdf.protect"));
        assert!(!p.can_use_via(&spec("pdf.unlock", Category::Pdf), "pdf.protect"));
        let p = agent(&["*"], &["dev.*"]);
        assert!(p.can_use_via(&spec("text.escape", Category::Text), "text.escape"));
        assert!(!p.can_use_via(&spec("dev.url_encode", Category::Dev), "text.escape"));
        let p = agent(&["*"], &["design.*"]);
        assert!(p.can_use_via(&spec("image.watermark", Category::Image), "image.watermark"));
        // Denying the merged tool by its exact id blocks every task.
        let p = agent(&["*"], &["pdf.protect"]);
        assert!(!p.can_use_via(&spec("pdf.unlock", Category::Pdf), "pdf.unlock"));
        assert!(!agent(&["*"], &["pdf_protect"])
            .can_use_via(&spec("pdf.unlock", Category::Pdf), "pdf.protect"));
    }

    #[test]
    fn merged_tools_are_listed_to_anyone_granted_a_task() {
        let json = spec("dev.json", Category::Dev);
        let p = agent(&["dev.yaml"], &[]);
        assert!(p.can_use(&json));
        assert!(!p.can_use_via(&json, "dev.json"));
        assert!(p.can_use_via(&spec("dev.yaml", Category::Dev), "dev.json"));
        let base64 = spec("dev.base64", Category::Dev);
        assert!(agent(&["category:files"], &[]).can_use(&base64));
        assert!(!agent(&["category:files"], &["dev.base64"]).can_use(&base64));
        assert!(!agent(&["image.*"], &[]).can_use(&base64));
    }

    #[test]
    fn account_and_token_must_grant_the_same_name() {
        let video = ToolSpec::new("video.extract_audio", "Extract Audio", Category::Video);
        let mut p = Principal {
            user_id: "a".into(),
            username: "bot".into(),
            role: Role::Agent,
            policy: Policy {
                allow: vec!["audio.*".into()],
                ..Default::default()
            },
            token_scope: Some(Policy {
                allow: vec!["video.*".into()],
                ..Default::default()
            }),
            token_id: Some("t".into()),
            via: "token",
            csrf: None,
        };
        // Neither the old audio tool nor the video tool was allowed by both.
        assert!(!p.can_use(&video));
        // A token made for the tool by its current id works.
        p.token_scope = Some(Policy {
            allow: vec!["video.extract_audio".into()],
            ..Default::default()
        });
        assert!(p.can_use(&video));
        p.token_scope = Some(Policy {
            allow: vec!["audio.extract_from_video".into()],
            ..Default::default()
        });
        assert!(p.can_use(&video));
    }

    #[test]
    fn narrow_retired_grants_admit_only_calls_by_that_id() {
        let sys = ToolSpec::new("system.overview", "System Info", Category::System);
        let mut agent = Principal {
            user_id: "a".into(),
            username: "cpubot".into(),
            role: Role::Agent,
            policy: Policy {
                allow: vec!["system.cpu".into()],
                ..Default::default()
            },
            token_scope: None,
            token_id: None,
            via: "token",
            csrf: None,
        };
        assert!(!agent.can_use(&sys));
        assert!(!agent.can_use_via(&sys, "system.overview"));
        assert!(!agent.can_use_via(&sys, "system.network_interfaces"));
        assert!(agent.can_use_via(&sys, "system.cpu"));
        agent.policy.deny = vec!["system.overview".into()];
        assert!(!agent.can_use_via(&sys, "system.cpu"));
    }

    #[test]
    fn agent_least_privilege_and_scopes() {
        let img = spec("image.resize", Category::Image);
        let sys = spec("system.battery", Category::System);
        let agent = Principal {
            user_id: "a".into(),
            username: "imgbot".into(),
            role: Role::Agent,
            policy: Policy {
                allow: vec!["image.*".into()],
                deny: vec!["image.ocr".into()],
                ..Default::default()
            },
            token_scope: None,
            token_id: None,
            via: "token",
            csrf: None,
        };
        assert!(agent.can_use(&img));
        assert!(!agent.can_use(&sys));
        assert!(!agent.can_use(&spec("image.ocr", Category::Image)));
        assert!(agent.permissions(true).0.is_empty());
        assert!(!Principal {
            policy: Policy::for_role(Role::Agent),
            ..agent.clone()
        }
        .can_use(&img));

        // token narrower than the user
        let mut admin = Principal {
            role: Role::Admin,
            policy: Policy::for_role(Role::Admin),
            ..agent
        };
        admin.token_scope = Some(Policy {
            allow: vec!["image.resize".into()],
            permissions: vec![Permission::Network],
            ..Default::default()
        });
        assert!(admin.can_use(&img));
        assert!(!admin.can_use(&sys));
        assert!(!admin.is_admin(), "scoped tokens do not carry admin rights");
        let mut wildcard = admin.clone();
        wildcard.token_scope = Some(Policy {
            allow: vec!["*".into()],
            deny: vec!["system.*".into()],
            ..Default::default()
        });
        assert!(
            !wildcard.is_admin(),
            "a wildcard-scoped token still carries no admin rights"
        );
        wildcard.token_scope = None;
        assert!(wildcard.is_admin());
        let perms = admin.permissions(false);
        assert!(perms.has(Permission::Network));
        assert!(!perms.has(Permission::SystemInfo));
        assert!(!perms.has(Permission::HostFsRead));
    }

    #[test]
    fn dev_tools_only_for_their_author() {
        let mut dev = spec("text.wip", Category::Text);
        dev.dev = true;
        dev.author = Some("token:t1".into());
        let owner = Principal {
            user_id: "o".into(),
            username: "owner".into(),
            role: Role::Owner,
            policy: Policy::for_role(Role::Owner),
            token_scope: None,
            token_id: None,
            via: "session",
            csrf: None,
        };
        let with_token = |tid: &str| Principal {
            token_id: Some(tid.into()),
            via: "token",
            ..owner.clone()
        };
        assert!(with_token("t1").can_use(&dev));
        assert!(!with_token("t2").can_use(&dev), "another token");
        assert!(!owner.can_use(&dev), "the owner's session is not the token");
        assert_eq!(with_token("t1").author_key(), "token:t1");
        assert_eq!(owner.author_key(), "user:o");

        dev.author = Some("user:o".into());
        assert!(owner.can_use(&dev));
        assert!(!with_token("t1").can_use(&dev));
        let admin = Principal {
            user_id: "a".into(),
            role: Role::Admin,
            policy: Policy::for_role(Role::Admin),
            ..owner.clone()
        };
        assert!(!admin.can_use(&dev), "other users never see it");

        dev.author = Some(dogubako_core::manifest::LOCAL_AUTHOR.into());
        assert!(owner.can_use(&dev), "hand-placed dev tools are the owner's");
        assert!(!admin.can_use(&dev));
        assert!(!with_token("t1").can_use(&dev));

        assert!(owner.is_human_admin());
        assert!(admin.is_human_admin());
        assert!(!with_token("t1").is_human_admin(), "never through a token");
        assert!(!Principal {
            role: Role::User,
            policy: Policy::for_role(Role::User),
            ..owner.clone()
        }
        .is_human_admin());
    }

    #[test]
    fn token_limits_only_narrow() {
        let mut p = Principal {
            user_id: "u".into(),
            username: "u".into(),
            role: Role::User,
            policy: Policy {
                quota_mb: Some(100),
                max_upload_mb: Some(50),
                max_concurrent_jobs: Some(2),
                ..Policy::for_role(Role::User)
            },
            token_scope: None,
            token_id: None,
            via: "session",
            csrf: None,
        };
        const MB: u64 = 1024 * 1024;
        assert_eq!(p.quota_bytes(500), 100 * MB);
        assert_eq!(p.max_upload_bytes(200), 50 * MB);
        assert_eq!(p.token_concurrency(4), None);
        p.token_scope = Some(Policy {
            allow: vec!["*".into()],
            quota_mb: Some(10),
            max_upload_mb: Some(5),
            max_concurrent_jobs: Some(1),
            ..Default::default()
        });
        assert_eq!(p.quota_bytes(500), 10 * MB);
        assert_eq!(p.max_upload_bytes(200), 5 * MB);
        assert_eq!(p.concurrency(4), 2, "the user's limit is shared");
        assert_eq!(p.token_concurrency(4), Some(1));
        // A token cannot widen the user's limits.
        p.token_scope = Some(Policy {
            allow: vec!["*".into()],
            quota_mb: Some(1000),
            max_upload_mb: Some(1000),
            max_concurrent_jobs: Some(9),
            ..Default::default()
        });
        assert_eq!(p.quota_bytes(500), 100 * MB);
        assert_eq!(p.max_upload_bytes(200), 50 * MB);
        assert_eq!(p.token_concurrency(4), Some(2));
    }
}
